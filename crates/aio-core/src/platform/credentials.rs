//! Windows kasa hedefi `service + ":" + username` biçimindedir; başka adlar tahmin edilmez.
//! Go keyring kayıtları UTF-16 parola değil, ham UTF-8 CredentialBlob baytları kullanır.
//! Eski UTF-16LE/BOM kayıtları okunur; yeni yazımlar Go tüketicisi için BOM’suz
//! UTF-8 olur. Bilinmeyen biçimlerin üzerine yazılmaz.
use crate::backend::Secret;
use anyhow::{Result, ensure};
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

pub const LIVE_SERVICE: &str = "gemini";
pub const LIVE_USERNAME: &str = "antigravity-unified";
pub const LEGACY_LIVE_USERNAME: &str = "antigravity";
pub const VAULT_SERVICE: &str = "aio-antigravity";
const MAX_SECRET: usize = 128 * 1024;

/// Yalnızca doğrulanmış service/username eşleşmelerine erişen yerel kasa.
pub(crate) struct Credentials;
impl Credentials {
    pub(crate) fn read_live_for_slot(&self, prefer_unified: bool) -> Result<Option<Secret>> {
        let (first, second) = if prefer_unified {
            (LIVE_USERNAME, LEGACY_LIVE_USERNAME)
        } else {
            (LEGACY_LIVE_USERNAME, LIVE_USERNAME)
        };
        if let Some(secret) = read(LIVE_SERVICE, first)? {
            return Ok(Some(secret));
        }
        read(LIVE_SERVICE, second)
    }
    pub(crate) fn write_live(&self, secret: Option<&Secret>) -> Result<()> {
        match secret {
            Some(secret) => {
                let unified = is_unified_secret(secret);
                let (primary, stale) = if unified {
                    (LIVE_USERNAME, LEGACY_LIVE_USERNAME)
                } else {
                    (LEGACY_LIVE_USERNAME, LIVE_USERNAME)
                };
                write(LIVE_SERVICE, primary, Some(secret))?;
                if read(LIVE_SERVICE, stale)?.is_some() {
                    write(LIVE_SERVICE, stale, None)?;
                }
            }
            None => {
                write(LIVE_SERVICE, LIVE_USERNAME, None)?;
                write(LIVE_SERVICE, LEGACY_LIVE_USERNAME, None)?;
            }
        }
        Ok(())
    }
    pub(crate) fn read_vault(&self, name: &str) -> Result<Option<Secret>> {
        validate_profile(name)?;
        read(VAULT_SERVICE, name)
    }
    pub(crate) fn write_vault(&self, name: &str, secret: &Secret) -> Result<()> {
        validate_profile(name)?;
        write(VAULT_SERVICE, name, Some(secret))
    }
    pub(crate) fn delete_vault(&self, name: &str) -> Result<()> {
        validate_profile(name)?;
        write(VAULT_SERVICE, name, None)
    }
    pub(crate) fn available(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            super::command_on_path("secret-tool").is_some()
        }
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            true
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            false
        }
    }
}

/// Linux yardımcısının argümanları; parola yalnızca stdin üzerinden gönderilir.
pub fn secret_tool_arguments(
    operation: &str,
    service: &str,
    username: &str,
) -> Result<Vec<String>> {
    ensure!(
        ["lookup", "store", "clear"].contains(&operation),
        "Secret Service işlemi izinli değil."
    );
    windows_target(service, username)?;
    let mut args = vec![operation.to_owned()];
    if operation == "store" {
        args.extend(["--label".into(), "all-in-one OAuth".into()]);
    }
    args.extend([
        "service".into(),
        service.into(),
        "username".into(),
        username.into(),
    ]);
    Ok(args)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlobEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16LeBom,
}

pub fn windows_target(service: &str, username: &str) -> Result<String> {
    ensure!(
        !service.is_empty() && service.len() < 512 && !service.contains(['\0', ':']),
        "Credential service adı geçersiz."
    );
    ensure!(
        !username.is_empty()
            && username.len() <= 256
            && !username.contains(['\0', ':'])
            && !username.chars().any(char::is_control),
        "Credential kullanıcı adı geçersiz."
    );
    Ok(format!("{service}:{username}"))
}

pub(crate) fn validate_profile(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b)),
        "Profil kasa adı geçersiz."
    );
    Ok(())
}

pub(crate) struct SensitiveJson(pub Value);
impl std::ops::Deref for SensitiveJson {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.0
    }
}
impl std::ops::DerefMut for SensitiveJson {
    fn deref_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}
impl Drop for SensitiveJson {
    fn drop(&mut self) {
        wipe_json(&mut self.0);
    }
}
fn wipe_json(value: &mut Value) {
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => {
            for v in a {
                wipe_json(v);
            }
        }
        Value::Object(o) => {
            for v in o.values_mut() {
                wipe_json(v);
            }
        }
        _ => {}
    }
}

pub(crate) fn is_unified_secret(secret: &Secret) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(secret.expose()) else {
        return false;
    };
    let data = SensitiveJson(data);
    data.get("unified").and_then(Value::as_bool) == Some(true)
}

pub(crate) fn for_antigravity(secret: &Secret) -> Result<Secret> {
    validate_secret(secret.expose())?;
    let mut data = SensitiveJson(
        serde_json::from_str(secret.expose())
            .map_err(|_| anyhow::anyhow!("Antigravity kimlik kaydı geçerli JSON değil."))?,
    );
    if data.get("token").is_some_and(Value::is_object) {
        return Ok(secret.clone());
    }
    ensure!(
        data.get("token").is_none_or(Value::is_null),
        "Antigravity token alanı desteklenen nesne biçiminde değil."
    );
    let info = crate::util::TokenInfo::decode(secret.expose())?;
    let object = data
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Antigravity kimlik kaydı nesne değil."))?;
    let mut token = serde_json::Map::new();
    for field in [
        "access_token",
        "token_type",
        "refresh_token",
        "id_token",
        "expiry",
        "expires_in",
        "expiry_date",
        "scope",
    ] {
        if let Some(value) = object.remove(field) {
            token.insert(field.into(), value);
        }
    }
    if !token.contains_key("expiry")
        && let Some(expiry) = info.expiry
    {
        token.insert("expiry".into(), Value::String(expiry));
    }
    object.insert("token".into(), Value::Object(token));
    if !object.contains_key("id_token_email")
        && let Some(email) = info.email
    {
        object.insert("id_token_email".into(), Value::String(email));
    }
    let raw = Zeroizing::new(
        serde_json::to_string(&*data)
            .map_err(|_| anyhow::anyhow!("Antigravity kimlik kaydı oluşturulamadı."))?,
    );
    Ok(Secret::new(raw.as_str()))
}

pub(crate) fn validate_secret(text: &str) -> Result<()> {
    ensure!(
        !text.is_empty() && text.len() <= MAX_SECRET && !text.contains('\0'),
        "Credential kaydı boş, çok büyük veya NUL içeriyor."
    );
    let data = SensitiveJson(serde_json::from_str(text).map_err(|_| {
        anyhow::anyhow!(
            "Desteklenmeyen credential biçimi: geçerli UTF JSON token nesnesi bekleniyor."
        )
    })?);
    let token = data
        .get("token")
        .filter(|v| v.is_object())
        .unwrap_or(&data.0);
    ensure!(
        data.is_object()
            && token
                .get("access_token")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty()),
        "Desteklenmeyen credential biçimi: OAuth access_token yok; kayıt değiştirilmedi."
    );
    Ok(())
}

/// Başka hedef adını tahmin etmeden yalnız tanınan metin token biçimlerini çözer.
pub fn decode_windows_blob(blob: &[u8]) -> Result<(Secret, BlobEncoding)> {
    ensure!(
        !blob.is_empty() && blob.len() <= MAX_SECRET,
        "Credential blob boyutu desteklenmiyor."
    );
    ensure!(
        !blob.starts_with(&[0xfe, 0xff]),
        "UTF-16BE credential kaydı desteklenmiyor; kayıt değiştirilmedi."
    );
    let (text, encoding) = if blob.starts_with(&[0xff, 0xfe]) || blob.contains(&0) {
        let bom = blob.starts_with(&[0xff, 0xfe]);
        let data = if bom { &blob[2..] } else { blob };
        ensure!(
            data.len().is_multiple_of(2),
            "UTF-16LE credential blob uzunluğu geçersiz."
        );
        let units = Zeroizing::new(
            data.as_chunks::<2>()
                .0
                .iter()
                .map(|x| u16::from_le_bytes(*x))
                .collect::<Vec<_>>(),
        );
        let text = String::from_utf16(&units).map_err(|_| {
            anyhow::anyhow!("UTF-16LE credential blob bozuk; kayıt değiştirilmedi.")
        })?;
        (
            Zeroizing::new(text),
            if bom {
                BlobEncoding::Utf16LeBom
            } else {
                BlobEncoding::Utf16Le
            },
        )
    } else {
        let bom = blob.starts_with(&[0xef, 0xbb, 0xbf]);
        let data = if bom { &blob[3..] } else { blob };
        let text = std::str::from_utf8(data).map_err(|_| {
            anyhow::anyhow!(
                "Credential blob UTF-8 veya tanınan UTF-16LE JSON değil; kayıt değiştirilmedi."
            )
        })?;
        (
            Zeroizing::new(text.to_owned()),
            if bom {
                BlobEncoding::Utf8Bom
            } else {
                BlobEncoding::Utf8
            },
        )
    };
    validate_secret(&text)?;
    Ok((Secret::new(text.as_str()), encoding))
}

pub fn encode_windows_blob(secret: &Secret, encoding: BlobEncoding) -> Result<Zeroizing<Vec<u8>>> {
    validate_secret(secret.expose())?;
    let mut bytes = Zeroizing::new(Vec::new());
    match encoding {
        BlobEncoding::Utf8 | BlobEncoding::Utf8Bom => {
            if encoding == BlobEncoding::Utf8Bom {
                bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
            }
            bytes.extend_from_slice(secret.expose().as_bytes());
        }
        BlobEncoding::Utf16Le | BlobEncoding::Utf16LeBom => {
            if encoding == BlobEncoding::Utf16LeBom {
                bytes.extend_from_slice(&[0xff, 0xfe]);
            }
            for unit in secret.expose().encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
        }
    }
    // CredWriteW generic credential sınırı UTF-16 kod birimi değil bayttır.
    ensure!(
        bytes.len() <= 2560,
        "Windows generic credential 2560 bayt sınırı aşıldı; kayıt değiştirilmedi."
    );
    Ok(bytes)
}

#[cfg(test)]
#[path = "credentials_token_tests.rs"]
mod token_tests;

pub(crate) fn read(service: &str, username: &str) -> Result<Option<Secret>> {
    imp::read(service, username)
}
pub(crate) fn write(service: &str, username: &str, secret: Option<&Secret>) -> Result<()> {
    if let Some(secret) = secret {
        validate_secret(secret.expose())?;
    }
    imp::write(service, username, secret)
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use anyhow::{bail, ensure};
    use std::{
        mem::zeroed,
        ptr::{copy_nonoverlapping, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    struct Credential(*mut CREDENTIALW);
    impl Drop for Credential {
        fn drop(&mut self) {
            unsafe {
                CredFree(self.0.cast());
            }
        }
    }
    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn read_blob(service: &str, username: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let target = wide(&windows_target(service, username)?);
        unsafe {
            let mut raw = null_mut();
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) == 0 {
                let code = GetLastError();
                if code == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                bail!(
                    "Windows credential okunamadı (Windows {code}); erişim reddi veya kilitli oturum eksik kayıt sayılmaz."
                );
            }
            ensure!(!raw.is_null(), "Windows boş credential döndürdü.");
            let record = Credential(raw);
            let size = (*record.0).CredentialBlobSize as usize;
            ensure!(
                size > 0 && size <= MAX_SECRET && !(*record.0).CredentialBlob.is_null(),
                "Windows credential blob boyutu geçersiz."
            );
            let mut bytes = Zeroizing::new(vec![0u8; size]);
            copy_nonoverlapping((*record.0).CredentialBlob, bytes.as_mut_ptr(), size);
            Ok(Some(bytes))
        }
    }
    pub(super) fn read(service: &str, username: &str) -> Result<Option<Secret>> {
        read_blob(service, username)?
            .map(|b| decode_windows_blob(&b).map(|(s, _)| s))
            .transpose()
    }
    pub(super) fn write(service: &str, username: &str, secret: Option<&Secret>) -> Result<()> {
        // Bilinmeyen blob silinemez; başka istemciye ait kayıtlar korunmalıdır.
        let old = read_blob(service, username)?;
        if let Some(bytes) = old.as_deref() {
            decode_windows_blob(bytes)?;
        }
        let mut target = wide(&windows_target(service, username)?);
        if let Some(secret) = secret {
            let mut bytes = encode_windows_blob(secret, BlobEncoding::Utf8)?;
            let mut user = wide(username);
            unsafe {
                let mut credential: CREDENTIALW = zeroed();
                credential.Type = CRED_TYPE_GENERIC;
                credential.TargetName = target.as_mut_ptr();
                credential.UserName = user.as_mut_ptr();
                credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
                credential.CredentialBlobSize = bytes.len() as u32;
                credential.CredentialBlob = bytes.as_mut_ptr();
                ensure!(
                    CredWriteW(&credential, 0) != 0,
                    "Windows credential yazılamadı (Windows {}).",
                    GetLastError()
                );
            }
            let current = read_blob(service, username)?
                .ok_or_else(|| anyhow::anyhow!("Windows credential yazımı doğrulanamadı."))?;
            ensure!(
                current.as_slice() == bytes.as_slice(),
                "Windows credential yazımı doğrulanamadı."
            );
        } else if old.is_some() {
            unsafe {
                if CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 {
                    let code = GetLastError();
                    if code != ERROR_NOT_FOUND {
                        bail!("Windows credential silinemedi (Windows {code}).");
                    }
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const SERVICE: &str = "aio-antigravity-selftest";

        struct Fixture {
            username: String,
            target: Vec<u16>,
        }
        impl Fixture {
            fn new() -> Self {
                let username = format!(
                    "_aio-selftest-{}-{:016x}",
                    std::process::id(),
                    rand::random::<u64>()
                );
                assert!(read_blob(SERVICE, &username).unwrap().is_none());
                Self {
                    target: wide(&windows_target(SERVICE, &username).unwrap()),
                    username,
                }
            }
            fn seed(&mut self, bytes: &[u8]) {
                let mut bytes = Zeroizing::new(bytes.to_vec());
                let mut user = wide(&self.username);
                let mut credential: CREDENTIALW = unsafe { zeroed() };
                credential.Type = CRED_TYPE_GENERIC;
                credential.TargetName = self.target.as_mut_ptr();
                credential.UserName = user.as_mut_ptr();
                credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
                credential.CredentialBlobSize = bytes.len() as u32;
                credential.CredentialBlob = bytes.as_mut_ptr();
                assert_ne!(unsafe { CredWriteW(&credential, 0) }, 0);
            }
            fn bytes(&self) -> Zeroizing<Vec<u8>> {
                read_blob(SERVICE, &self.username).unwrap().unwrap()
            }
            fn finish(self) {
                assert_ne!(
                    unsafe { CredDeleteW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0) },
                    0
                );
                assert!(read_blob(SERVICE, &self.username).unwrap().is_none());
            }
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                unsafe {
                    CredDeleteW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0);
                }
            }
        }

        #[test]
        #[ignore = "Yalnız rastgele sentinel kaydıyla Windows kullanıcı kasasında açıkça çalıştırılır."]
        fn native_writes_normalize_legacy_blobs_for_the_go_json_consumer() {
            let before = Secret::new(
                r#"{"token":{"access_token":"fixture-old","refresh_token":"fixture-refresh"},"id_token_email":"old@example.test"}"#,
            );
            let target = Secret::new(
                " {\"token\":{\"access_token\":\"fixture-new\",\"refresh_token\":\"fixture-refresh\"},\"id_token_email\":\"deneme+ş@example.test\",\"extra\":17}\n",
            );
            let mut fixture = Fixture::new();
            for encoding in [
                BlobEncoding::Utf8,
                BlobEncoding::Utf8Bom,
                BlobEncoding::Utf16Le,
                BlobEncoding::Utf16LeBom,
            ] {
                let legacy = encode_windows_blob(&before, encoding).unwrap();
                fixture.seed(&legacy);
                assert_eq!(
                    read(SERVICE, &fixture.username).unwrap().unwrap().expose(),
                    before.expose()
                );
                write(SERVICE, &fixture.username, Some(&target)).unwrap();
                let bytes = fixture.bytes();
                assert_eq!(bytes.as_slice(), target.expose().as_bytes());
                let value: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(value["id_token_email"], "deneme+ş@example.test");
                assert_eq!(value["extra"], 17);
            }
            fixture.finish();
        }

        #[test]
        #[ignore = "Yalnız rastgele sentinel kaydıyla Windows kullanıcı kasasında açıkça çalıştırılır."]
        fn native_normalization_rejects_unknown_or_oversized_writes_without_overwrite() {
            let target = Secret::new(r#"{"token":{"access_token":"fixture-new"}}"#);
            let mut fixture = Fixture::new();
            for unknown in [
                b"not-json".as_slice(),
                b"{}".as_slice(),
                &[0xfe, 0xff, 0, b'{'],
            ] {
                fixture.seed(unknown);
                assert!(write(SERVICE, &fixture.username, Some(&target)).is_err());
                assert_eq!(fixture.bytes().as_slice(), unknown);
                assert!(write(SERVICE, &fixture.username, None).is_err());
                assert_eq!(fixture.bytes().as_slice(), unknown);
            }
            fixture.seed(target.expose().as_bytes());
            let oversized = Secret::new(
                serde_json::json!({"token":{"access_token":"x".repeat(2600)}}).to_string(),
            );
            assert!(write(SERVICE, &fixture.username, Some(&oversized)).is_err());
            assert_eq!(fixture.bytes().as_slice(), target.expose().as_bytes());
            fixture.finish();
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    pub(super) fn read(service: &str, username: &str) -> Result<Option<Secret>> {
        match get_generic_password(service, username) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                let text = std::str::from_utf8(&bytes).map_err(|_| {
                    anyhow::anyhow!("Keychain kaydı UTF-8 değil; kayıt değiştirilmedi.")
                })?;
                validate_secret(text)?;
                Ok(Some(Secret::new(text)))
            }
            Err(error) if error.code() == -25300 => Ok(None), // errSecItemNotFound only
            Err(error) => anyhow::bail!(
                "Keychain erişimi başarısız (OSStatus {}); kilitli veya reddedilmiş erişim eksik kayıt sayılmaz.",
                error.code()
            ),
        }
    }
    pub(super) fn write(service: &str, username: &str, secret: Option<&Secret>) -> Result<()> {
        // Mevcut kayıt doğrulanmadan değiştirilemez veya silinemez.
        let old = read(service, username)?;
        if let Some(secret) = secret {
            set_generic_password(service, username, secret.expose().as_bytes())
                .map_err(|e| anyhow::anyhow!("Keychain yazılamadı (OSStatus {}).", e.code()))?;
            let current = read(service, username)?;
            ensure!(
                current
                    .as_ref()
                    .is_some_and(|s| s.expose() == secret.expose()),
                "Keychain yazımı doğrulanamadı."
            );
        } else if old.is_some() {
            match delete_generic_password(service, username) {
                Ok(()) => {}
                Err(e) if e.code() == -25300 => {}
                Err(e) => anyhow::bail!("Keychain kaydı silinemedi (OSStatus {}).", e.code()),
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use crate::platform::processes::capture;
    use std::{process::Command, time::Duration};

    fn command(
        operation: &str,
        service: &str,
        username: &str,
        input: Option<&[u8]>,
    ) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let binary = crate::platform::command_on_path("secret-tool").ok_or_else(|| {
            anyhow::anyhow!("secret-tool bulunamadı; Secret Service kullanılamıyor.")
        })?;
        let mut cmd = Command::new(binary);
        cmd.args(secret_tool_arguments(operation, service, username)?);
        let output = capture(&mut cmd, input, MAX_SECRET, Duration::from_secs(20))?;
        if !output.status.success() {
            // lookup/clear eşleşme yoksa boş çıktıyla exit(1) döndürür.
            // D-Bus/erişim reddi dahil tüm tanı çıktıları hatadır; NoEntry sayılamaz.
            if operation != "store"
                && output.status.code() == Some(1)
                && output.stderr.is_empty()
                && output.stdout.is_empty()
            {
                return Ok(None);
            }
            anyhow::bail!(
                "Secret Service işlemi başarısız; kasayı ve kullanıcı D-Bus oturumunu kontrol edin. Credential çıktısı gizlendi."
            );
        }
        Ok(Some(output.stdout))
    }
    pub(super) fn read(service: &str, username: &str) -> Result<Option<Secret>> {
        let Some(mut bytes) = command("lookup", service, username, None)? else {
            return Ok(None);
        };
        if bytes.ends_with(b"\r\n") {
            let new_len = bytes.len() - 2;
            bytes.truncate(new_len);
        } else if bytes.ends_with(b"\n") {
            bytes.pop();
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| anyhow::anyhow!("Secret Service kaydı UTF-8 değil."))?;
        validate_secret(text)?;
        Ok(Some(Secret::new(text)))
    }
    pub(super) fn write(service: &str, username: &str, secret: Option<&Secret>) -> Result<()> {
        let old = read(service, username)?;
        if let Some(secret) = secret {
            // Parola baytları yalnız stdin'e verilir; argümana veya ortama yazılamaz.
            command("store", service, username, Some(secret.expose().as_bytes()))?;
            let current = read(service, username)?;
            ensure!(
                current
                    .as_ref()
                    .is_some_and(|s| s.expose() == secret.expose()),
                "Secret Service yazımı doğrulanamadı; kayıt otomatik silinmedi."
            );
        } else if old.is_some() {
            command("clear", service, username, None)?;
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod imp {
    use super::*;
    pub(super) fn read(_: &str, _: &str) -> Result<Option<Secret>> {
        anyhow::bail!("İşletim sistemi credential deposu desteklenmiyor.")
    }
    pub(super) fn write(_: &str, _: &str, _: Option<&Secret>) -> Result<()> {
        anyhow::bail!("İşletim sistemi credential deposu desteklenmiyor.")
    }
}
