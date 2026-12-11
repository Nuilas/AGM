use crate::models::ProfileMeta;
use crate::platform::secure_path;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rand::{RngCore, rngs::OsRng};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::num::NonZeroU32;
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

pub const BUNDLE_VERSION: u32 = 1;
pub const BUNDLE_FORMAT: &str = "aio-accounts-v1";
pub const BUNDLE_KDF: &str = "pbkdf2-sha256";
pub const BUNDLE_CIPHER: &str = "aes-256-gcm";
pub const PBKDF2_ITERATIONS: u32 = 600_000;
pub const MIN_ALLOWED_ITERATIONS: u32 = 600_000;
pub const MAX_ALLOWED_ITERATIONS: u32 = 5_000_000;
pub const MIN_PASSPHRASE_LEN: usize = 8;
pub const MAX_BUNDLE_BYTES: u64 = 16 * 1024 * 1024;

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleEnvelope {
    pub version: u32,
    pub format: String,
    pub kdf: String,
    pub iterations: u32,
    pub cipher: String,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ExportedAccount {
    pub profile: ProfileMeta,
    pub secret: String,
}

impl Drop for ExportedAccount {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

impl std::fmt::Debug for ExportedAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportedAccount")
            .field("profile", &self.profile)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BundlePayload {
    pub version: u32,
    pub exported_at: String,
    pub primary: Option<String>,
    pub accounts: Vec<ExportedAccount>,
}

impl std::fmt::Debug for BundlePayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundlePayload")
            .field("version", &self.version)
            .field("exported_at", &self.exported_at)
            .field("primary", &self.primary)
            .field("accounts", &self.accounts)
            .finish()
    }
}

pub fn validate_passphrase(passphrase: &str) -> Result<()> {
    if passphrase.chars().count() < MIN_PASSPHRASE_LEN {
        bail!("Parola en az {MIN_PASSPHRASE_LEN} karakter olmalıdır.");
    }
    Ok(())
}

fn bundle_aad(format: &str, kdf: &str, iterations: u32) -> String {
    format!("{format}|{kdf}|{iterations}")
}

fn derive_key(passphrase: &str, salt: &[u8], iterations: u32) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    let iter = NonZeroU32::new(iterations).context("Geçersiz PBKDF2 yineleme sayısı.")?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iter,
        salt,
        passphrase.as_bytes(),
        key.as_mut(),
    );
    Ok(key)
}

pub fn encrypt_bundle(payload: &BundlePayload, passphrase: &str) -> Result<BundleEnvelope> {
    validate_passphrase(passphrase)?;
    ensure!(
        payload.version == BUNDLE_VERSION,
        "Desteklenmeyen paket sürümü: {}.",
        payload.version
    );

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);

    let key_bytes = derive_key(passphrase, &salt, PBKDF2_ITERATIONS)?;
    let unbound = UnboundKey::new(&aead::AES_256_GCM, key_bytes.as_ref())
        .map_err(|_| anyhow::anyhow!("Şifreleme anahtarı oluşturulamadı."))?;
    let key = LessSafeKey::new(unbound);

    let mut in_out = Zeroizing::new(
        serde_json::to_vec(payload)
            .map_err(|_| anyhow::anyhow!("Hesap paketi JSON olarak serileştirilemedi."))?,
    );

    let aad_str = bundle_aad(BUNDLE_FORMAT, BUNDLE_KDF, PBKDF2_ITERATIONS);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    key.seal_in_place_append_tag(nonce, Aad::from(aad_str.as_bytes()), &mut *in_out)
        .map_err(|_| anyhow::anyhow!("Hesap paketi şifrelenemedi."))?;

    Ok(BundleEnvelope {
        version: BUNDLE_VERSION,
        format: BUNDLE_FORMAT.into(),
        kdf: BUNDLE_KDF.into(),
        iterations: PBKDF2_ITERATIONS,
        cipher: BUNDLE_CIPHER.into(),
        salt: STANDARD.encode(salt),
        nonce: STANDARD.encode(nonce_bytes),
        ciphertext: STANDARD.encode(in_out.as_slice()),
    })
}

pub fn decrypt_bundle(envelope: &BundleEnvelope, passphrase: &str) -> Result<BundlePayload> {
    validate_passphrase(passphrase)?;
    ensure!(
        envelope.version == BUNDLE_VERSION,
        "Desteklenmeyen hesap paketi sürümü: {}.",
        envelope.version
    );
    ensure!(
        envelope.format == BUNDLE_FORMAT,
        "Desteklenmeyen hesap paketi biçimi."
    );
    ensure!(
        envelope.kdf == BUNDLE_KDF,
        "Desteklenmeyen anahtar türetme algoritması."
    );
    ensure!(
        envelope.cipher == BUNDLE_CIPHER,
        "Desteklenmeyen şifreleme algoritması."
    );
    ensure!(
        (MIN_ALLOWED_ITERATIONS..=MAX_ALLOWED_ITERATIONS).contains(&envelope.iterations),
        "Geçersiz PBKDF2 yineleme sayısı."
    );

    let salt = STANDARD
        .decode(&envelope.salt)
        .map_err(|_| anyhow::anyhow!("Hesap paketindeki salt geçersiz base64."))?;
    ensure!(
        salt.len() == SALT_LEN,
        "Hesap paketindeki salt uzunluğu geçersiz."
    );

    let nonce_vec = STANDARD
        .decode(&envelope.nonce)
        .map_err(|_| anyhow::anyhow!("Hesap paketindeki nonce geçersiz base64."))?;
    let nonce_bytes: [u8; NONCE_LEN] = nonce_vec
        .try_into()
        .map_err(|_| anyhow::anyhow!("Hesap paketindeki nonce uzunluğu geçersiz."))?;

    let mut buffer = Zeroizing::new(
        STANDARD
            .decode(&envelope.ciphertext)
            .map_err(|_| anyhow::anyhow!("Hesap paketindeki şifreli veri geçersiz base64."))?,
    );
    ensure!(
        buffer.len() >= aead::AES_256_GCM.tag_len(),
        "Hesap paketindeki şifreli veri eksik veya bozuk."
    );

    let key_bytes = derive_key(passphrase, &salt, envelope.iterations)?;
    let unbound = UnboundKey::new(&aead::AES_256_GCM, key_bytes.as_ref())
        .map_err(|_| anyhow::anyhow!("Şifre çözme anahtarı oluşturulamadı."))?;
    let key = LessSafeKey::new(unbound);

    let aad_str = bundle_aad(&envelope.format, &envelope.kdf, envelope.iterations);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let plaintext = key
        .open_in_place(nonce, Aad::from(aad_str.as_bytes()), &mut buffer)
        .map_err(|_| {
            anyhow::anyhow!("Hesap paketi çözülemedi: parola yanlış veya dosya bozulmuş.")
        })?;

    let payload: BundlePayload = serde_json::from_slice(plaintext)
        .map_err(|_| anyhow::anyhow!("Çözülen hesap paketi geçerli JSON biçiminde değil."))?;
    ensure!(
        payload.version == BUNDLE_VERSION,
        "Çözülen hesap paketinin sürümü desteklenmiyor: {}.",
        payload.version
    );
    Ok(payload)
}

fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            #[cfg(windows)]
            let reparse = {
                use std::os::windows::fs::MetadataExt;
                metadata.file_attributes() & 0x400 != 0
            };
            #[cfg(not(windows))]
            let reparse = false;
            if metadata.file_type().is_symlink() || reparse {
                bail!(
                    "Güvenli olmayan sembolik bağlantı/reparse yolu reddedildi: {}",
                    path.display()
                );
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("Yol denetlenemedi: {}", path.display()));
        }
    }
    Ok(())
}

pub fn write_bundle_file(path: &Path, envelope: &BundleEnvelope) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("Hedef dosya yolu boş olamaz.");
    }
    reject_link(path)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.is_dir()
    {
        bail!("Hedef yol bir dizin olamaz: {}", path.display());
    }

    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    reject_link(parent)?;
    if !parent.exists() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Üst dizin oluşturulamadı: {}", parent.display()))?;
        reject_link(parent)?;
    }
    if !parent.is_dir() {
        bail!("Üst yol bir dizin değil: {}", parent.display());
    }

    let mut bytes = serde_json::to_vec_pretty(envelope)
        .map_err(|_| anyhow::anyhow!("Hesap paketi zarfı serileştirilemedi."))?;
    bytes.push(b'\n');

    let mut temporary = tempfile::Builder::new()
        .prefix(".aio-export-")
        .tempfile_in(parent)
        .context("Dışa aktarma için geçici dosya oluşturulamadı.")?;
    secure_path(temporary.path(), false)?;
    temporary
        .write_all(&bytes)
        .context("Hesap paketi geçici dosyaya yazılamadı.")?;
    temporary
        .flush()
        .context("Hesap paketi geçici dosyası boşaltılamadı.")?;
    temporary
        .as_file()
        .sync_all()
        .context("Hesap paketi diske eşitlenemedi.")?;
    reject_link(path)?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("Hesap paketi atomik olarak yazılamadı: {}", path.display()))?;
    secure_path(path, false)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

pub fn read_bundle_file(path: &Path) -> Result<BundleEnvelope> {
    if path.as_os_str().is_empty() {
        bail!("Kaynak dosya yolu boş olamaz.");
    }
    reject_link(path)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        reject_link(parent)?;
    }

    let file = File::open(path)
        .with_context(|| format!("Hesap paketi dosyası açılamadı: {}", path.display()))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("Dosya bilgisi okunamadı: {}", path.display()))?;
    if !metadata.is_file() {
        bail!(
            "Hesap paketi yolu normal bir dosya değil: {}",
            path.display()
        );
    }
    if metadata.len() > MAX_BUNDLE_BYTES {
        bail!("Hesap paketi dosyası 16 MiB sınırını aşıyor.");
    }

    let mut bytes = Vec::new();
    file.take(MAX_BUNDLE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("Hesap paketi okunamadı: {}", path.display()))?;
    if bytes.len() as u64 > MAX_BUNDLE_BYTES {
        bail!("Hesap paketi dosyası okuma sırasında 16 MiB sınırını aştı.");
    }

    serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("Hesap paketi geçerli bir JSON zarfı değil."))
}
