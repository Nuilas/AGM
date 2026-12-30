//! Yerel Antigravity entegrasyonu. Backend oluşturma/keşif işlemleri salt okunurdur.
//! Kasa değişikliği, uygulama yaşam döngüsü ve OAuth açık Backend çağrısı gerektirir.
mod agy_usage;
pub mod cloud;
pub mod credentials;
pub mod oauth;
mod oauth_client;
pub mod paths;
pub mod permissions;
pub mod processes;
pub mod rpc;

pub use permissions::secure_path;

use crate::{
    Backend, Secret,
    models::{AppInfo, AuthStatus, Check, StopResult, UserQuota},
};
use anyhow::{Context, Result, bail};
use credentials::Credentials;
use paths::AppPaths;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::{process::Command, time::Duration};

const MAX_APP_STORAGE: usize = 4 * 1024 * 1024;

pub struct NativeBackend {
    root: PathBuf,
    paths: AppPaths,
    credentials: Credentials,
}
impl NativeBackend {
    pub fn discover(root: PathBuf) -> Result<Self> {
        if !root.is_absolute() {
            bail!("Veri kökü mutlak bir yol olmalı.");
        }
        Ok(Self {
            root,
            paths: AppPaths::discover()?,
            credentials: Credentials,
        })
    }
    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    fn atomic_app_storage(&self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_APP_STORAGE {
            bail!("app_storage.json boyut sınırı aşıldı.");
        }
        let path = self.paths.app_storage();
        let parent = path.parent().context("Uygulama veri dizini bulunamadı.")?;
        if !parent.is_dir() {
            bail!("Antigravity kullanıcı veri dizini mevcut değil; oluşturulmadı.");
        }
        reject_link(&path)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)
            .context("Atomik uygulama verisi dosyası oluşturulamadı.")?;
        secure_path(temporary.path(), false)?;
        temporary
            .write_all(bytes)
            .context("Uygulama verisi yazılamadı.")?;
        temporary
            .as_file()
            .sync_all()
            .context("Uygulama verisi diske eşitlenemedi.")?;
        reject_link(&path)?;
        temporary
            .persist(&path)
            .map_err(|_| anyhow::anyhow!("Uygulama verisi atomik olarak değiştirilemedi."))?;
        secure_path(&path, false)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    }

    fn sync_unified_session_flag(&self, unified: bool) -> Result<()> {
        let path = self.paths.unified_session_flag();
        reject_link(&path)?;
        if unified {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).context("Gemini dizini oluşturulamadı.")?;
            }
            if !path.is_file() {
                let file = File::create(&path)
                    .context("antigravity-unified-session bayrak dosyası oluşturulamadı.")?;
                file.sync_all()?;
                secure_path(&path, false)?;
            }
        } else {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => bail!("antigravity-unified-session bayrak dosyası silinemedi."),
            }
        }
        Ok(())
    }
}

impl Backend for NativeBackend {
    fn read_live(&self) -> Result<Option<Secret>> {
        self.credentials
            .read_live_for_slot(self.paths.unified_session_flag().is_file())
    }
    fn write_live(&self, secret: Option<&Secret>) -> Result<()> {
        self.credentials.write_live(secret)?;
        let unified = secret.is_some_and(credentials::is_unified_secret);
        self.sync_unified_session_flag(unified)
    }
    fn read_vault(&self, name: &str) -> Result<Option<Secret>> {
        self.credentials.read_vault(name)
    }
    fn write_vault(&self, name: &str, secret: &Secret) -> Result<()> {
        self.credentials.write_vault(name, secret)
    }
    fn delete_vault(&self, name: &str) -> Result<()> {
        self.credentials.delete_vault(name)
    }
    fn app_info(&self) -> Result<AppInfo> {
        let discovery = processes::scan(&self.paths)?;
        let mut pids: Vec<_> = discovery.iter().map(|p| p.identity.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        Ok(AppInfo {
            installed: self.paths.binary.is_some() && self.paths.language_server.is_some(),
            binary: self
                .paths
                .binary
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            ls_binary: self
                .paths
                .language_server
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            version: self.paths.version(),
            running: !pids.is_empty(),
            pids,
            user_data_dir: self.paths.user_data.to_string_lossy().into_owned(),
            data_dir: self.paths.data_dir().to_string_lossy().into_owned(),
        })
    }
    fn stop_app(&self, force: bool) -> Result<StopResult> {
        processes::stop(&self.paths, force)
    }
    fn start_app(&self) -> Result<()> {
        processes::start(&self.paths)
    }
    fn app_storage(&self) -> Result<Option<Vec<u8>>> {
        let path = self.paths.app_storage();
        reject_link(&path)?;
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => bail!("Antigravity app_storage.json okunamadı; erişim hatası yok sayılmadı."),
        };
        if file.metadata()?.len() > MAX_APP_STORAGE as u64 {
            bail!("app_storage.json boyut sınırı aşıldı.");
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_APP_STORAGE as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_APP_STORAGE {
            bail!("app_storage.json boyut sınırı aşıldı.");
        }
        Ok(Some(bytes))
    }
    fn update_last_login(&self, email: &str) -> Result<()> {
        if email.is_empty() || email.len() > 320 || email.chars().any(char::is_control) {
            bail!("Son giriş e-postası geçersiz.");
        }
        let Some(bytes) = self.app_storage()? else {
            return Ok(());
        };
        let mut value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("app_storage.json geçerli JSON değil; değiştirilmedi."))?;
        let object = value
            .as_object_mut()
            .context("app_storage.json nesne değil; değiştirilmedi.")?;
        object.insert(
            "agy.onboarding.lastLoginUsername".into(),
            Value::String(email.to_owned()),
        );
        if object.contains_key("jetski.onboarding.lastLoginUsername") {
            object.insert(
                "jetski.onboarding.lastLoginUsername".into(),
                Value::String(email.to_owned()),
            );
        }
        let output = serde_json::to_vec(&value)?;
        self.atomic_app_storage(&output)
    }
    fn restore_app_storage(&self, bytes: Option<&[u8]>) -> Result<()> {
        if let Some(bytes) = bytes {
            return self.atomic_app_storage(bytes);
        }
        let path = self.paths.app_storage();
        reject_link(&path)?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => bail!("Önceden bulunmayan uygulama verisine geri dönülemedi."),
        }
    }
    fn probe_quota(&self) -> Result<UserQuota> {
        rpc::quota(&self.paths, &self.credentials)
    }
    fn supports_direct_quota(&self) -> bool {
        true
    }
    fn probe_quota_for_secret(
        &self,
        secret: &Secret,
    ) -> Result<Option<(UserQuota, Option<Secret>)>> {
        cloud::probe_quota_for_secret(&self.root, &self.paths.version(), secret).map(Some)
    }
    fn prepare_switch(&self) -> Result<UserQuota> {
        rpc::prepare_switch(&self.paths, &self.credentials)
    }
    fn auth_status(&self) -> Result<Option<AuthStatus>> {
        rpc::auth_status(&self.paths)
    }
    fn login(&self, publish_url: &mut dyn FnMut(&str)) -> Result<Secret> {
        oauth::login(&self.root, publish_url, &crate::Cancellation::default())
    }
    fn login_cancellable(
        &self,
        publish_url: &mut dyn FnMut(&str),
        cancellation: &crate::Cancellation,
    ) -> Result<Secret> {
        oauth::login(&self.root, publish_url, cancellation)
    }
    fn notify(&self, title: &str, body: &str) -> Result<()> {
        notify(title, body)
    }
    fn diagnostics(&self) -> Vec<Check> {
        let mut checks = vec![
            Check { name: "antigravity_binary".into(), ok: self.paths.binary.is_some(),
                detail: self.paths.binary.as_ref().map(|p| crate::util::redact(&p.to_string_lossy())).unwrap_or_else(|| "Çalıştırılabilir dosya bulunamadı.".into()),
                hint: self.paths.binary.is_none().then(|| "AIO_ANTIGRAVITY_BINARY mutlak yolunu ayarlayın.".into()) },
            Check { name: "language_server_binary".into(), ok: self.paths.language_server.is_some(),
                detail: self.paths.language_server.as_ref().map(|p| crate::util::redact(&p.to_string_lossy())).unwrap_or_else(|| "language_server bulunamadı.".into()),
                hint: self.paths.language_server.is_none().then(|| "AIO_LANGUAGE_SERVER_BINARY mutlak yolunu ayarlayın.".into()) },
            Check { name: "credential_backend".into(), ok: self.credentials.available(),
                detail: if cfg!(target_os = "windows") { "WinCred; gemini:antigravity-unified (eski: gemini:antigravity); Go UTF-8 blob. Erişim/kilit durumu test edilmedi." }
                    else if cfg!(target_os = "macos") { "Native Keychain generic_password; service=gemini/account=antigravity-unified (eski: antigravity). Erişim test edilmedi." }
                    else { "Secret Service: service=gemini username=antigravity-unified (eski: antigravity); kasa içeriği okunmadı." }.into(),
                hint: (!self.credentials.available()).then(|| "secret-tool ve açık bir kullanıcı Secret Service oturumu gerekiyor.".into()) },
        ];
        match oauth_client::OAuthClient::description(&self.root) {
            Ok(detail) => checks.push(Check {
                name: "oauth_client".into(),
                ok: true,
                detail: detail.into(),
                hint: None,
            }),
            Err(error) => checks.push(Check {
                name: "oauth_client".into(),
                ok: false,
                detail: crate::util::redact(&error.to_string()),
                hint: Some(
                    "Özel OAuth ayarı geçersiz; varsayılan giriş ayrıca yapılandırma gerektirmez."
                        .into(),
                ),
            }),
        }
        match processes::scan(&self.paths) {
            Ok(found) => checks.push(Check { name: "process_discovery".into(), ok: true,
                detail: format!("Yalnızca geçerli kullanıcı: {} uygulama, {} language_server; izole yardımcılar hariç.", found.iter().filter(|p| p.kind == processes::ProcessKind::App).count(), found.iter().filter(|p| p.kind == processes::ProcessKind::LanguageServer).count()), hint: None }),
            Err(_) => checks.push(Check { name: "process_discovery".into(), ok: false,
                detail: "Geçerli kullanıcı/süreç kimliği doğrulanamadı; güvenli keşif kapalı.".into(), hint: None }),
        }
        checks.push(Check { name: "desktop_notifications".into(), ok: notification_available(),
            detail: if cfg!(windows) { "WinRT toast kullanılabilir; taşınabilir sürüm Windows PowerShell uygulama kimliğini kullanır. Bu tanıda bildirim gönderilmedi." }
                else { "Yerel bildirim yardımcısı aranır; bu tanıda bildirim gönderilmedi." }.into(), hint: None });
        checks
    }
}

fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() || meta.file_type().is_symlink() {
                bail!("Uygulama depolaması normal dosya değil; işlem reddedildi.");
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes()
                    & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                    != 0
                {
                    bail!("Reparse point uygulama depolaması reddedildi.");
                }
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => bail!("Uygulama depolama yolu doğrulanamadı."),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn command_on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(name))
            .find(|p| {
                let Ok(meta) = p.metadata() else {
                    return false;
                };
                if !meta.is_file() {
                    return false;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if meta.permissions().mode() & 0o111 == 0 {
                        return false;
                    }
                }
                true
            })
    })
}

fn notification_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        command_on_path("notify-send").is_some()
    }
    #[cfg(target_os = "macos")]
    {
        Path::new("/usr/bin/osascript").is_file()
    }
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

fn notify(title: &str, body: &str) -> Result<()> {
    let title = crate::util::redact(
        &title
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>(),
    );
    let body = crate::util::redact(
        &body
            .chars()
            .filter(|c| !c.is_control())
            .take(2000)
            .collect::<String>(),
    );
    #[cfg(target_os = "linux")]
    {
        let binary = command_on_path("notify-send")
            .context("notify-send bulunamadı; bildirim gönderilemedi.")?;
        let output = processes::capture(
            Command::new(binary).args(["--app-name=all-in-one", "--", &title, &body]),
            None,
            4096,
            Duration::from_secs(5),
        )?;
        if !output.status.success() {
            bail!("Yerel Linux bildirimi başarısız.");
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        // Kullanıcı metni AppleScript kaynağına değil, ayrı argv girdilerine aktarılmalıdır.
        let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
        let output = processes::capture(
            Command::new("/usr/bin/osascript").args(["-e", script, "--", &title, &body]),
            None,
            4096,
            Duration::from_secs(5),
        )?;
        if !output.status.success() {
            bail!("Yerel macOS bildirimi başarısız.");
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        winrt_notification::Toast::new(winrt_notification::Toast::POWERSHELL_APP_ID)
            .title(&title)
            .text1(&body)
            .duration(winrt_notification::Duration::Short)
            .show()
            .map_err(|_| {
                anyhow::anyhow!(
                    "Windows bildirimi gönderilemedi; sistem bildirim izinlerini kontrol edin."
                )
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = (title, body);
        bail!("Bu platformda yerel bildirim desteklenmiyor.")
    }
}

/// Terminal yankısını (echo) kapatarak parola okur; çıkışta terminal modunu geri yükler.
pub fn read_secret_tty_line(prompt: &str) -> Result<Secret> {
    let mut stderr = std::io::stderr();
    stderr.write_all(prompt.as_bytes())?;
    stderr.flush()?;

    #[cfg(windows)]
    let _echo_guard = {
        use windows_sys::Win32::System::Console::{
            ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
        };
        struct ConsoleEchoGuard {
            handle: windows_sys::Win32::Foundation::HANDLE,
            original: u32,
        }
        impl Drop for ConsoleEchoGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = SetConsoleMode(self.handle, self.original);
                }
            }
        }
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        let mut mode: u32 = 0;
        let has_console = !handle.is_null()
            && handle != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE
            && unsafe { GetConsoleMode(handle, &mut mode) != 0 };
        if has_console {
            unsafe {
                let _ = SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT);
            }
            Some(ConsoleEchoGuard {
                handle,
                original: mode,
            })
        } else {
            None
        }
    };

    #[cfg(unix)]
    let _echo_guard = {
        struct TermiosEchoGuard {
            original: libc::termios,
        }
        impl Drop for TermiosEchoGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.original);
                }
            }
        }
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut orig) == 0 } {
            let mut hidden = orig;
            hidden.c_lflag &= !libc::ECHO;
            unsafe {
                let _ = libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &hidden);
            }
            Some(TermiosEchoGuard { original: orig })
        } else {
            None
        }
    };

    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    #[cfg(any(windows, unix))]
    if _echo_guard.is_some() {
        let _ = stderr.write_all(b"\n");
        let _ = stderr.flush();
    }
    while line.ends_with(['\r', '\n']) {
        line.pop();
    }
    Ok(Secret::new(line))
}
