use crate::models::{ProfileMeta, State, UserQuota};
use crate::platform::secure_path;
use crate::util::{now_iso, parse_iso, safe_name, same_email};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use fs4::fs_std::FileExt;
use parking_lot::{Mutex, MutexGuard};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const STATE_VERSION: u32 = 1;
pub const CACHE_VERSION: u32 = 2;

// Farklı Service/Storage örnekleri de aynı süreç mutex'ini paylaşmalıdır.
// Kilit sırası: süreç mutex'i, keyring.lock, kısa gözlem kilitleri.
fn process_mutex() -> &'static Mutex<()> {
    static PROCESS_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();
    PROCESS_MUTEX.get_or_init(|| Mutex::new(()))
}

pub(crate) struct MutationGuard {
    _process: MutexGuard<'static, ()>,
    file: File,
}

impl Drop for MutationGuard {
    fn drop(&mut self) {
        // Descriptor kapanınca çekirdek kilidi de bırakılır; kilit açma hatası
        // sonraki işleme kilitsiz devam etme izni vermez.
        let _ = FileExt::unlock(&self.file);
    }
}

#[derive(Clone, Debug)]
pub struct Storage {
    root: PathBuf,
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
                    "Güvenli olmayan sembolik bağlantı/reparse yolu: {}",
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

fn secure_dir(path: &Path) -> Result<()> {
    reject_link(path)?;
    fs::create_dir_all(path)
        .with_context(|| format!("Veri dizini oluşturulamadı: {}", path.display()))?;
    reject_link(path)?;
    secure_path(path, true)
}

impl Storage {
    pub fn discover() -> Result<Self> {
        let root = match std::env::var_os("AIO_HOME").filter(|value| !value.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => dirs::home_dir()
                .context("Ev dizini bulunamadı; AIO_HOME ayarlayın.")?
                .join(".all-in-one"),
        };
        Self::new(root)
    }

    pub fn new(root: PathBuf) -> Result<Self> {
        if root.as_os_str().is_empty() {
            bail!("Veri dizini boş olamaz.");
        }
        let root = if root == Path::new("~") {
            dirs::home_dir().context("Ev dizini bulunamadı.")?
        } else if let Ok(suffix) = root.strip_prefix("~") {
            dirs::home_dir()
                .context("Ev dizini bulunamadı.")?
                .join(suffix)
        } else {
            root
        };
        let root = if root.is_absolute() {
            root
        } else {
            std::env::current_dir()?.join(root)
        };
        let process = process_mutex().lock();
        // İlk dosya kilidinden önce kök ve kilit dosyası var olmalıdır;
        // bu hazırlık sırasında state, cache, işaret veya kasa değiştirilemez.
        secure_dir(&root)?;
        let root = root.canonicalize().context("Veri dizini çözümlenemedi.")?;
        let storage = Self { root };
        let file = storage.open_lock()?;
        FileExt::lock_exclusive(&file)
            .context("keyring.lock kilitlenemedi; veri dizini dosya kilitlerini desteklemeli.")?;
        let _guard = MutationGuard {
            _process: process,
            file,
        };
        storage.ensure_dirs_locked()?;
        Ok(storage)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn state_path(&self) -> PathBuf {
        self.root.join("state.antigravity.json")
    }
    pub fn alerts_path(&self) -> PathBuf {
        self.root.join("alerts.antigravity.json")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn quota_cache_path(&self, name: &str) -> Result<PathBuf> {
        Ok(self
            .root
            .join("quota_cache")
            .join("antigravity")
            .join(format!("{}.json", safe_name(name)?)))
    }

    pub fn profile_dir(&self, name: &str) -> Result<PathBuf> {
        Ok(self
            .root
            .join("profiles")
            .join("antigravity")
            .join(safe_name(name)?))
    }

    fn ensure_dirs_locked(&self) -> Result<()> {
        for suffix in [
            "profiles",
            "profiles/antigravity",
            "quota_cache",
            "quota_cache/antigravity",
            "backups",
        ] {
            secure_dir(&self.root.join(suffix))?;
        }
        Ok(())
    }

    fn checked_path(&self, path: &Path) -> Result<()> {
        let relative = path
            .strip_prefix(&self.root)
            .context("Yol veri dizini dışında.")?;
        let mut current = self.root.clone();
        reject_link(&current)?;
        for component in relative.components() {
            if !matches!(component, std::path::Component::Normal(_)) {
                bail!("Veri dizini dışında yol bileşeni reddedildi.");
            }
            current.push(component);
            reject_link(&current)?;
        }
        Ok(())
    }

    fn open_lock(&self) -> Result<File> {
        let path = self.root.join("keyring.lock");
        self.checked_path(&path)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .context("keyring.lock açılamadı.")?;
        secure_path(&path, false)?;
        Ok(file)
    }

    pub(crate) fn lock(&self) -> Result<MutationGuard> {
        let process = process_mutex().lock();
        let file = self.open_lock()?;
        FileExt::lock_exclusive(&file).context("Süreçler arası keyring kilidi alınamadı.")?;
        Ok(MutationGuard {
            _process: process,
            file,
        })
    }

    pub(crate) fn try_lock(&self) -> Result<Option<MutationGuard>> {
        let Some(process) = process_mutex().try_lock() else {
            return Ok(None);
        };
        let file = self.open_lock()?;
        if !FileExt::try_lock_exclusive(&file)
            .context("Süreçler arası keyring kilidi sınanamadı.")?
        {
            return Ok(None);
        }
        Ok(Some(MutationGuard {
            _process: process,
            file,
        }))
    }

    pub fn load_state(&self) -> Result<State> {
        let _guard = self.lock()?;
        self.load_state_locked()
    }

    pub fn save_state(&self, state: &State) -> Result<()> {
        let _guard = self.lock()?;
        // Bozuk yetkili state, çağıranın varsayılan verisiyle değiştirilemez.
        self.load_state_locked()?;
        self.save_state_locked(state)
    }

    fn read_bytes(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        self.checked_path(path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("Dosya okunamadı: {}", path.display()));
            }
        };
        const MAX_FILE: u64 = 8 * 1024 * 1024;
        if !file.metadata()?.is_file() || file.metadata()?.len() > MAX_FILE {
            bail!(
                "Veri dosyası normal dosya değil veya 8 MiB sınırını aşıyor; özgün dosya değiştirilmedi."
            );
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE {
            bail!("Veri dosyası okuma sırasında 8 MiB sınırını aştı; özgün dosya değiştirilmedi.");
        }
        Ok(Some(bytes))
    }

    fn parse_state(raw: &[u8]) -> Result<State> {
        let value: Value =
            serde_json::from_slice(raw).context("State geçerli UTF-8 JSON değil.")?;
        if !value.is_object() || value["version"].as_u64() != Some(u64::from(STATE_VERSION)) {
            bail!("State sürümü desteklenmiyor; yalnızca version=1 okunabilir.");
        }
        if value
            .get("profiles")
            .is_some_and(|profiles| !profiles.is_object())
        {
            bail!("State profiles alanı bir JSON nesnesi olmalı.");
        }
        let mut state: State =
            serde_json::from_value(value).context("State alanlarının türleri geçersiz.")?;
        Self::normalize_state(&mut state)?;
        Ok(state)
    }

    fn normalize_state(state: &mut State) -> Result<()> {
        state.version = STATE_VERSION;
        state.settings.normalize();
        let mut names = BTreeSet::new();
        for (name, profile) in &mut state.profiles {
            if safe_name(name)? != *name || !names.insert(name.to_ascii_lowercase()) {
                bail!(
                    "State içinde geçersiz veya büyük/küçük harfle çakışan profil adı var; hesaplar korunmuştur."
                );
            }
            // Python v1'de yetkili ad map anahtarıdır; eski işaretlerde name eksik olabilir.
            profile.name.clone_from(name);
            if profile.label.trim().is_empty() {
                profile.label.clone_from(name);
            }
            if profile.created_at.is_empty() {
                profile.created_at = now_iso();
            }
        }
        if state
            .active
            .as_ref()
            .is_some_and(|name| !state.profiles.contains_key(name))
        {
            state.active = None;
        }
        if state
            .primary
            .as_ref()
            .is_none_or(|name| !state.profiles.contains_key(name))
        {
            state.primary = state
                .profiles
                .iter()
                .find(|(_, profile)| profile.primary)
                .map(|(name, _)| name.clone())
                .or_else(|| state.active.clone())
                .or_else(|| state.profiles.keys().next().cloned());
        }
        for (name, profile) in &mut state.profiles {
            profile.primary = state.primary.as_ref() == Some(name);
        }
        Ok(())
    }

    pub(crate) fn load_state_locked(&self) -> Result<State> {
        let Some(raw) = self.read_bytes(&self.state_path())? else {
            return Ok(State::default());
        };
        match Self::parse_state(&raw) {
            Ok(state) => Ok(state),
            Err(error) => {
                let backup = self.backup_locked("state-bad", &raw);
                match backup {
                    Ok(path) => bail!(
                        "State okunamadı: {error}. Hesaplar silinmedi. Yedek: {}. State dosyasını bu yedekten düzeltin/geri yükleyin; otomatik sıfırlama yapılmadı.",
                        path.display()
                    ),
                    Err(backup_error) => bail!(
                        "State okunamadı: {error}. Özgün state korunuyor; yedek de yazılamadı: {backup_error}. Veri dizini izinlerini kontrol edip state dosyasını elle yedekleyin."
                    ),
                }
            }
        }
    }

    /// Snapshot atomik dosyaları probe/keyring kilidini beklemeden okur.
    pub(crate) fn snapshot_state(&self) -> Result<State> {
        let Some(raw) = self.read_bytes(&self.state_path())? else {
            return Ok(State::default());
        };
        match Self::parse_state(&raw) {
            Ok(state) => Ok(state),
            Err(error) => {
                if let Some(_guard) = self.try_lock()? {
                    // Haricî atomik yazıcı dosyayı düzeltmiş olabilir;
                    // yedekten önce kilit altında yeniden okunmalıdır.
                    return self.load_state_locked();
                }
                bail!(
                    "State okunamadı: {error}. Özgün dosya korunuyor; işlem bitince yeniden deneyip yedek oluşturun. State otomatik sıfırlanmadı."
                )
            }
        }
    }

    pub(crate) fn save_state_locked(&self, state: &State) -> Result<()> {
        self.ensure_dirs_locked()?;
        let mut state = state.clone();
        Self::normalize_state(&mut state)?;
        // İşaretler bilgilendiricidir. İşaret yazımı başarısızsa kısmi hesap
        // değişikliği kalmaması için yetkili state en son yazılmalıdır.
        for profile in state.profiles.values() {
            self.write_marker_locked(profile)?;
        }
        self.atomic_json_locked(&self.state_path(), &state)
    }

    pub(crate) fn write_marker_locked(&self, profile: &ProfileMeta) -> Result<()> {
        let directory = self.profile_dir(&profile.name)?;
        self.checked_path(&directory)?;
        secure_dir(&directory)?;
        self.atomic_json_locked(
            &directory.join("profile.json"),
            &json!({
                "name": profile.name, "label": profile.label, "email": profile.email,
                "created_at": profile.created_at, "primary": profile.primary,
            }),
        )
    }

    pub(crate) fn atomic_json_locked<T: Serialize>(&self, path: &Path, value: &T) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(value).context("JSON serileştirilemedi.")?;
        bytes.push(b'\n');
        self.atomic_bytes_locked(path, &bytes)
    }

    fn atomic_bytes_locked(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.checked_path(path)?;
        let parent = path.parent().context("Dosyanın üst dizini yok.")?;
        self.checked_path(parent)?;
        secure_dir(parent)?;
        let mut temporary = tempfile::Builder::new()
            .prefix(".aio-")
            .tempfile_in(parent)
            .context("Atomik yazım için geçici dosya oluşturulamadı.")?;
        secure_path(temporary.path(), false)?;
        temporary.write_all(bytes)?;
        temporary.flush()?;
        temporary.as_file().sync_all()?;
        self.checked_path(path)?;
        temporary
            .persist(path)
            .map_err(|error| error.error)
            .with_context(|| format!("Atomik dosya değişimi başarısız: {}", path.display()))?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    }

    fn backup_locked(&self, tag: &str, bytes: &[u8]) -> Result<PathBuf> {
        secure_dir(&self.backups_dir())?;
        let filename = if tag.ends_with("-bad") {
            format!("{tag}-{:x}.json", Sha256::digest(bytes))
        } else {
            format!(
                "{tag}-{}-{:016x}.json",
                Utc::now().format("%Y%m%d-%H%M%S-%f"),
                rand::random::<u64>()
            )
        };
        let path = self.backups_dir().join(filename);
        if self.read_bytes(&path)?.as_deref() == Some(bytes) {
            return Ok(path);
        }
        self.atomic_bytes_locked(&path, bytes)?;
        Ok(path)
    }

    pub fn load_quota_cache(&self, name: &str) -> Result<Option<UserQuota>> {
        self.load_quota_cache_for(name, None)
    }

    pub(crate) fn load_quota_cache_for(
        &self,
        name: &str,
        email: Option<&str>,
    ) -> Result<Option<UserQuota>> {
        let Some(raw) = self.read_bytes(&self.quota_cache_path(name)?)? else {
            return Ok(None);
        };
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            return Ok(None);
        };
        if value["version"].as_u64() != Some(u64::from(CACHE_VERSION)) {
            return Ok(None);
        }
        let Some(payload) = value.get("quota").filter(|quota| quota.is_object()) else {
            return Ok(None);
        };
        let Ok(mut quota) = serde_json::from_value::<UserQuota>(payload.clone()) else {
            return Ok(None);
        };
        if email.is_some_and(|email| {
            quota
                .email
                .as_deref()
                .is_none_or(|cached| !same_email(cached, email))
                || value["email"]
                    .as_str()
                    .is_some_and(|cached| !same_email(cached, email))
        }) {
            return Ok(None);
        }
        quota.recompute();
        let ttl = if quota.ok { 300 } else { 60 };
        quota.stale |= quota
            .fetched_at
            .as_str()
            .pipe_parse_age()
            .is_none_or(|age| age < -30 || age > ttl);
        quota.error = quota.error.as_deref().map(crate::util::redact);
        Ok(Some(quota))
    }

    pub fn save_quota_cache(&self, name: &str, quota: &UserQuota) -> Result<()> {
        let _guard = self.lock()?;
        self.save_quota_cache_locked(name, quota)
    }

    pub(crate) fn save_quota_cache_locked(&self, name: &str, quota: &UserQuota) -> Result<()> {
        let mut quota = quota.clone();
        quota.recompute();
        quota.error = quota.error.as_deref().map(crate::util::redact);
        self.atomic_json_locked(&self.quota_cache_path(name)?, &json!({
            "version": CACHE_VERSION, "email": quota.email, "saved_at": now_iso(), "quota": quota,
        }))
    }

    pub fn clear_quota_cache(&self, name: &str) -> Result<()> {
        let _guard = self.lock()?;
        self.clear_quota_cache_locked(name)
    }

    pub(crate) fn quota_cache_bytes_locked(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.read_bytes(&self.quota_cache_path(name)?)
    }

    pub(crate) fn restore_quota_cache_locked(
        &self,
        name: &str,
        bytes: Option<&[u8]>,
    ) -> Result<()> {
        match bytes {
            Some(bytes) => self.atomic_bytes_locked(&self.quota_cache_path(name)?, bytes),
            None => self.clear_quota_cache_locked(name),
        }
    }

    pub(crate) fn clear_quota_cache_locked(&self, name: &str) -> Result<()> {
        let path = self.quota_cache_path(name)?;
        self.checked_path(&path)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("Kota önbelleği temizlenemedi."),
        }
    }

    pub(crate) fn remove_profile_dir_locked(&self, name: &str) -> Result<()> {
        let path = self.profile_dir(name)?;
        self.checked_path(&path)?;
        // Profilin keyfî içeriği veya bağlantıları özyinelemeli dolaşılamaz;
        // bu dizindeki çekirdeğe ait tek dosya Python uyumlu işarettir.
        let marker = path.join("profile.json");
        self.checked_path(&marker)?;
        match fs::remove_file(&marker) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Profil işareti silinemedi."),
        }
        match fs::remove_dir(&path) {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(error).context("Profil dizini temizlenemedi."),
        }
    }

    pub(crate) fn load_alerts_locked<T: serde::de::DeserializeOwned + Default>(&self) -> Result<T> {
        let Some(raw) = self.read_bytes(&self.alerts_path())? else {
            return Ok(T::default());
        };
        match serde_json::from_slice(&raw) {
            Ok(value) => Ok(value),
            Err(_) => {
                self.backup_locked("alerts-bad", &raw)?;
                Ok(T::default())
            }
        }
    }
}

trait ParseAge {
    fn pipe_parse_age(&self) -> Option<i64>;
}
impl ParseAge for str {
    fn pipe_parse_age(&self) -> Option<i64> {
        parse_iso(self).map(|date| (Utc::now() - date).num_seconds())
    }
}
