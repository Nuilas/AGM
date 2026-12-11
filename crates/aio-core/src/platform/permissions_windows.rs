use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    mem::{size_of, zeroed},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        Authorization::{
            EXPLICIT_ACCESS_W, GetSecurityInfo, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS,
            SetEntriesInAclW, SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
        },
        CopySid, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation, GetLengthSid,
        GetTokenInformation, IsValidSid, IsWellKnownSid, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
        WinBuiltinAdministratorsSid,
    },
    Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
    },
    System::{
        SystemServices::MAXIMUM_ALLOWED,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

// winnt.h: ACCESS_ALLOWED_ACE_TYPE = 0x00; windows-sys 0.59 bu sabiti dışa aktarmıyor.
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}
struct Sid {
    words: Vec<usize>,
}
impl Sid {
    fn ptr(&self) -> PSID {
        self.words.as_ptr().cast_mut().cast()
    }
}

fn current_sid() -> Result<Sid> {
    unsafe {
        let mut raw = null_mut();
        ensure!(
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) != 0,
            "Kullanıcı güvenlik belirteci açılamadı."
        );
        let handle = Handle(raw);
        let mut needed = 0;
        GetTokenInformation(handle.0, TokenUser, null_mut(), 0, &mut needed);
        ensure!(
            needed > 0 && needed < 64 * 1024,
            "Kullanıcı SID boyutu geçersiz."
        );
        let mut token = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        ensure!(
            GetTokenInformation(
                handle.0,
                TokenUser,
                token.as_mut_ptr().cast(),
                needed,
                &mut needed
            ) != 0,
            "Kullanıcı SID okunamadı."
        );
        let user = &*token.as_ptr().cast::<TOKEN_USER>();
        ensure!(IsValidSid(user.User.Sid) != 0, "Kullanıcı SID geçersiz.");
        let length = GetLengthSid(user.User.Sid);
        let sid = Sid {
            words: vec![0usize; (length as usize).div_ceil(size_of::<usize>())],
        };
        ensure!(
            CopySid(length, sid.ptr(), user.User.Sid) != 0,
            "Kullanıcı SID kopyalanamadı."
        );
        Ok(sid)
    }
}

fn open_security_file(path: &Path, change: bool, is_dir: bool) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(if change {
            MAXIMUM_ALLOWED
        } else {
            READ_CONTROL | FILE_READ_ATTRIBUTES
        })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .context("Dosyanın Windows güvenlik tanıtıcısı açılamadı.")?;
    let metadata = file
        .metadata()
        .context("Açılan dosyanın öznitelikleri okunamadı.")?;
    ensure!(
        metadata.file_attributes() & 0x400 == 0,
        "Güvenli dosya yolu reparse point olamaz."
    );
    ensure!(
        if is_dir {
            metadata.is_dir()
        } else {
            metadata.is_file()
        },
        "Açılan nesnenin türü değişmiş; izinler değiştirilmedi."
    );
    Ok(file)
}

struct Descriptor {
    _allocation: Local,
    owner: PSID,
    acl: *mut ACL,
}
impl Descriptor {
    fn read(file: &File) -> Result<Self> {
        unsafe {
            let mut raw = null_mut();
            let mut owner = null_mut();
            let mut acl = null_mut();
            let status = GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut acl,
                null_mut(),
                &mut raw,
            );
            let allocation = Local(raw);
            ensure!(
                status == 0,
                "Windows sahiplik/DACL bilgisi okunamadı (Windows {status})."
            );
            ensure!(
                !owner.is_null() && IsValidSid(owner) != 0,
                "Dosyanın Windows sahibi doğrulanamadı."
            );
            Ok(Self {
                _allocation: allocation,
                owner,
                acl,
            })
        }
    }
}

fn ace_count(acl: *mut ACL) -> Result<u32> {
    ensure!(!acl.is_null(), "Dosyanın DACL koruması yok.");
    unsafe {
        let mut info: ACL_SIZE_INFORMATION = zeroed();
        ensure!(
            GetAclInformation(
                acl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation
            ) != 0,
            "Dosya DACL doğrulanamadı."
        );
        Ok(info.AceCount)
    }
}

fn allowed_ace(acl: *mut ACL, index: u32) -> Result<Option<(PSID, u32)>> {
    unsafe {
        let mut ace = null_mut();
        ensure!(
            GetAce(acl, index, &mut ace) != 0 && !ace.is_null(),
            "Dosya ACE okunamadı."
        );
        let header = &*ace.cast::<ACE_HEADER>();
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE {
            return Ok(None);
        }
        ensure!(header.AceSize >= 16, "Dosya ACE boyutu geçersiz.");
        let allowed = &*ace.cast::<ACCESS_ALLOWED_ACE>();
        let trustee: PSID = (&allowed.SidStart as *const u32).cast_mut().cast();
        ensure!(
            IsValidSid(trustee) != 0 && GetLengthSid(trustee) + 8 <= u32::from(header.AceSize),
            "Dosya ACE içindeki SID geçersiz."
        );
        Ok(Some((trustee, allowed.Mask)))
    }
}

fn owner_update_required(owner: PSID, acl: *mut ACL, sid: &Sid) -> Result<bool> {
    unsafe {
        ensure!(
            !owner.is_null() && IsValidSid(owner) != 0,
            "Dosyanın Windows sahibi geçersiz."
        );
        if EqualSid(owner, sid.ptr()) != 0 {
            return Ok(false);
        }
        ensure!(
            IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0,
            "Dosya başka bir Windows kullanıcısına ait; sahiplik değiştirilmedi."
        );
        let mut full_user_access = false;
        for index in 0..ace_count(acl)? {
            let Some((trustee, mask)) = allowed_ace(acl, index)? else {
                bail!(
                    "Administrators sahipliği için mevcut kullanıcı erişimi güvenle doğrulanamadı."
                );
            };
            full_user_access |=
                EqualSid(trustee, sid.ptr()) != 0 && mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS;
        }
        ensure!(
            full_user_access,
            "Administrators sahibi olan nesnede mevcut kullanıcıya zaten tam erişim verilmemiş; sahiplik değiştirilmedi."
        );
        Ok(true)
    }
}

fn check_open(file: &File, sid: &Sid) -> Result<()> {
    let descriptor = Descriptor::read(file)?;
    unsafe {
        ensure!(
            EqualSid(descriptor.owner, sid.ptr()) != 0,
            "Dosya geçerli Windows kullanıcısına ait değil."
        );
        let mut has_owner = false;
        for index in 0..ace_count(descriptor.acl)? {
            let Some((trustee, mask)) = allowed_ace(descriptor.acl, index)? else {
                bail!("Dosya DACL biçimi owner-only olarak doğrulanamıyor.");
            };
            ensure!(
                EqualSid(trustee, sid.ptr()) != 0,
                "Dosyaya başka Windows kullanıcıları veya grupları erişebiliyor; owner-only DACL gerekiyor."
            );
            has_owner |= mask != 0;
        }
        ensure!(has_owner, "Dosya sahibinin erişim ACE kaydı yok.");
    }
    Ok(())
}

pub(super) fn secure(path: &Path, is_dir: bool) -> Result<()> {
    let file = open_security_file(path, true, is_dir)?;
    let sid = current_sid()?;
    let descriptor = Descriptor::read(&file)?;
    let update_owner = owner_update_required(descriptor.owner, descriptor.acl, &sid)?;
    unsafe {
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: if is_dir { 3 } else { 0 },
            Trustee: TRUSTEE_W {
                pMultipleTrustee: null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_USER,
                ptstrName: sid.ptr().cast(),
            },
        };
        let mut acl = null_mut();
        let status = SetEntriesInAclW(1, &entry, null(), &mut acl);
        let _acl = Local(acl.cast());
        ensure!(
            status == 0 && !acl.is_null(),
            "Kullanıcı DACL oluşturulamadı (Windows {status})."
        );
        // Ayrıcalık etkinleştirilmez; yalnız açık tanıtıcının mevcut erişim hakları kullanılabilir.
        let status = SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION
                | if update_owner {
                    OWNER_SECURITY_INFORMATION
                } else {
                    0
                },
            if update_owner { sid.ptr() } else { null_mut() },
            null_mut(),
            acl,
            null(),
        );
        ensure!(
            status == 0,
            "Kullanıcıya özel sahiplik/DACL uygulanamadı (Windows {status})."
        );
    }
    check_open(&file, &sid)
}

pub(super) fn check(path: &Path) -> Result<()> {
    let file = open_security_file(path, false, false)?;
    check_open(&file, &current_sid()?)
}

#[cfg(test)]
#[path = "permissions_windows_tests.rs"]
mod tests;
