use super::*;
use windows_sys::Win32::Security::{CreateWellKnownSid, WELL_KNOWN_SID_TYPE, WinLocalSystemSid};

fn known_sid(kind: WELL_KNOWN_SID_TYPE) -> Sid {
    let sid = Sid {
        words: vec![0usize; 68usize.div_ceil(size_of::<usize>())],
    };
    let mut length = 68;
    assert_ne!(
        unsafe { CreateWellKnownSid(kind, null_mut(), sid.ptr(), &mut length) },
        0
    );
    sid
}

struct TestAcl {
    ptr: *mut ACL,
    _allocation: Local,
}
fn user_acl(sid: &Sid, mask: u32) -> TestAcl {
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: mask,
        grfAccessMode: SET_ACCESS,
        grfInheritance: 3,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: sid.ptr().cast(),
        },
    };
    let mut acl = null_mut();
    assert_eq!(unsafe { SetEntriesInAclW(1, &entry, null(), &mut acl) }, 0);
    TestAcl {
        ptr: acl,
        _allocation: Local(acl.cast()),
    }
}

#[test]
fn current_user_owner_never_requires_an_owner_change() {
    let user = current_sid().unwrap();
    assert!(!owner_update_required(user.ptr(), null_mut(), &user).unwrap());
}

#[test]
fn administrators_owner_requires_existing_full_control_for_the_individual_user() {
    let user = current_sid().unwrap();
    let admins = known_sid(WinBuiltinAdministratorsSid);
    let acl = user_acl(&user, FILE_ALL_ACCESS);
    assert!(owner_update_required(admins.ptr(), acl.ptr, &user).unwrap());
    let limited = user_acl(&user, READ_CONTROL | FILE_READ_ATTRIBUTES);
    assert!(owner_update_required(admins.ptr(), limited.ptr, &user).is_err());
}

#[test]
fn group_access_or_a_missing_acl_cannot_authorize_adoption() {
    let user = current_sid().unwrap();
    let admins = known_sid(WinBuiltinAdministratorsSid);
    let acl = user_acl(&admins, FILE_ALL_ACCESS);
    assert!(owner_update_required(admins.ptr(), acl.ptr, &user).is_err());
    assert!(owner_update_required(admins.ptr(), null_mut(), &user).is_err());
}

#[test]
fn a_different_owner_is_rejected_even_with_full_user_access() {
    let user = current_sid().unwrap();
    let other = known_sid(WinLocalSystemSid);
    let acl = user_acl(&user, FILE_ALL_ACCESS);
    assert!(owner_update_required(other.ptr(), acl.ptr, &user).is_err());
}

#[test]
fn securing_a_user_file_preserves_its_bytes_and_produces_a_private_acl() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("private.json");
    let bytes = b"exact fixture bytes, not a user credential";
    std::fs::write(&path, bytes).unwrap();
    super::super::secure_path(&path, false).unwrap();
    check(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let file = open_security_file(&path, false, false).unwrap();
    let descriptor = Descriptor::read(&file).unwrap();
    assert_eq!(ace_count(descriptor.acl).unwrap(), 1);
}

fn assign_administrators_owner(path: &Path, is_dir: bool) {
    let file = open_security_file(path, true, is_dir).unwrap();
    let admins = known_sid(WinBuiltinAdministratorsSid);
    let status = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            admins.ptr(),
            null_mut(),
            null(),
            null(),
        )
    };
    assert_eq!(
        status, 0,
        "Bu fixture Administrators SID'sine sahiplik atayabilen Windows test oturumu gerektirir."
    );
    let descriptor = Descriptor::read(&file).unwrap();
    assert_ne!(
        unsafe { IsWellKnownSid(descriptor.owner, WinBuiltinAdministratorsSid) },
        0
    );
}

#[test]
#[ignore = "Fixture için Administrators grup sahipliği atanabilmeli; yerel native regresyonda açıkça çalıştırılır."]
fn admin_owned_file_is_normalized_without_changing_contents() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("private.json");
    let bytes = b"preserved administrator-default file contents";
    std::fs::write(&path, bytes).unwrap();
    assign_administrators_owner(&path, false);
    super::super::secure_path(&path, false).unwrap();
    check(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
#[ignore = "Fixture için Administrators grup sahipliği atanabilmeli; yerel native regresyonda açıkça çalıştırılır."]
fn admin_owned_storage_initializes_and_preserves_existing_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("aio");
    std::fs::create_dir_all(root.join("profiles")).unwrap();
    std::fs::create_dir_all(root.join("quota_cache")).unwrap();
    let marker = root.join("keep.me");
    std::fs::write(&marker, b"must not be removed or rewritten").unwrap();
    let lock = root.join("keyring.lock");
    std::fs::write(&lock, b"existing lock contents").unwrap();
    for path in [&root, &root.join("profiles"), &root.join("quota_cache")] {
        assign_administrators_owner(path, true);
    }
    assign_administrators_owner(&lock, false);
    let storage = crate::Storage::new(root.clone()).unwrap();
    let directory = open_security_file(storage.root(), false, true).unwrap();
    check_open(&directory, &current_sid().unwrap()).unwrap();
    check(&lock).unwrap();
    assert_eq!(
        std::fs::read(marker).unwrap(),
        b"must not be removed or rewritten"
    );
    assert_eq!(std::fs::read(lock).unwrap(), b"existing lock contents");
}
