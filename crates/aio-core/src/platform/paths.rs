//! Yerel kurulum keşfi. `home`, AIO veri kökü yerine kullanılamaz.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostPlatform {
    Linux,
    MacOs,
    Windows,
}

impl HostPlatform {
    pub fn current() -> Result<Self> {
        if cfg!(target_os = "windows") {
            Ok(Self::Windows)
        } else if cfg!(target_os = "macos") {
            Ok(Self::MacOs)
        } else if cfg!(target_os = "linux") {
            Ok(Self::Linux)
        } else {
            bail!("Bu işletim sistemi için yerel Antigravity desteği yok.")
        }
    }
}

#[derive(Clone, Debug)]
pub struct PathEnvironment {
    pub home: PathBuf,
    pub roaming: Option<PathBuf>,
    pub local: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub overrides: BTreeMap<String, PathBuf>,
}

#[derive(Clone, Debug)]
pub struct PathCandidates {
    pub app: Vec<PathBuf>,
    pub language_server: Vec<PathBuf>,
    pub user_data: PathBuf,
    pub gemini: PathBuf,
}

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub home: PathBuf,
    pub binary: Option<PathBuf>,
    pub language_server: Option<PathBuf>,
    pub user_data: PathBuf,
    pub gemini: PathBuf,
}

pub const UNIFIED_SESSION_FLAG: &str = "antigravity-unified-session";

const OVERRIDES: [&str; 4] = [
    "AIO_ANTIGRAVITY_BINARY",
    "AIO_LANGUAGE_SERVER_BINARY",
    "AIO_ANTIGRAVITY_USER_DATA",
    "AIO_GEMINI_DIR",
];

fn override_or(env: &PathEnvironment, key: &str, default: PathBuf) -> PathBuf {
    env.overrides.get(key).cloned().unwrap_or(default)
}

/// İşletim sistemi yollarını süreç başlatmadan hesaplar.
pub fn candidates(platform: HostPlatform, env: &PathEnvironment) -> PathCandidates {
    let mut app = Vec::new();
    let user_data = match platform {
        HostPlatform::Windows => {
            let local = env
                .local
                .clone()
                .unwrap_or_else(|| env.home.join("AppData/Local"));
            app.push(local.join("Programs/Antigravity/Antigravity.exe"));
            app.push(local.join("Programs/Antigravity/antigravity.exe"));
            if let Some(p) = &env.program_files {
                app.push(p.join("Antigravity/Antigravity.exe"));
            }
            env.roaming
                .clone()
                .unwrap_or_else(|| env.home.join("AppData/Roaming"))
                .join("Antigravity")
        }
        HostPlatform::MacOs => {
            app.push(PathBuf::from(
                "/Applications/Antigravity.app/Contents/MacOS/Antigravity",
            ));
            app.push(PathBuf::from(
                "/Applications/Antigravity.app/Contents/MacOS/Electron",
            ));
            app.push(
                env.home
                    .join("Applications/Antigravity.app/Contents/MacOS/Antigravity"),
            );
            app.push(
                env.home
                    .join("Applications/Antigravity.app/Contents/MacOS/Electron"),
            );
            env.home.join("Library/Application Support/Antigravity")
        }
        HostPlatform::Linux => {
            app.extend(
                [
                    "/opt/Antigravity/antigravity",
                    "/opt/antigravity/antigravity",
                    "/usr/share/antigravity/antigravity",
                    "/usr/bin/antigravity",
                    "/usr/local/bin/antigravity",
                ]
                .map(PathBuf::from),
            );
            app.push(env.home.join(".local/share/antigravity/antigravity"));
            env.config
                .clone()
                .unwrap_or_else(|| env.home.join(".config"))
                .join("Antigravity")
        }
    };
    if let Some(value) = env.overrides.get("AIO_ANTIGRAVITY_BINARY") {
        app = vec![value.clone()];
    }
    let mut language_server = Vec::new();
    for binary in &app {
        language_server.extend(ls_candidates(platform, binary));
    }
    if let Some(value) = env.overrides.get("AIO_LANGUAGE_SERVER_BINARY") {
        language_server = vec![value.clone()];
    }
    PathCandidates {
        app,
        language_server,
        user_data: override_or(env, "AIO_ANTIGRAVITY_USER_DATA", user_data),
        gemini: override_or(env, "AIO_GEMINI_DIR", env.home.join(".gemini")),
    }
}

pub fn ls_candidates(platform: HostPlatform, binary: &Path) -> Vec<PathBuf> {
    let Some(parent) = binary.parent() else {
        return vec![];
    };
    let resources = if platform == HostPlatform::MacOs {
        parent.parent().unwrap_or(parent).join("Resources")
    } else {
        parent.join("resources")
    };
    let names: &[&str] = match platform {
        HostPlatform::Windows => &[
            "language_server.exe",
            "language_server_windows_x64.exe",
            "language_server_windows_arm64.exe",
        ],
        HostPlatform::MacOs => &[
            "language_server",
            "language_server_macos_arm",
            "language_server_macos_x64",
        ],
        HostPlatform::Linux => &[
            "language_server",
            "language_server_linux_x64",
            "language_server_linux_arm",
        ],
    };
    names
        .iter()
        .map(|n| resources.join("bin").join(n))
        .collect()
}

fn executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

impl AppPaths {
    pub fn discover() -> Result<Self> {
        let platform = HostPlatform::current()?;
        let home = dirs::home_dir().context("Kullanıcının ev dizini bulunamadı.")?;
        let mut environment = PathEnvironment {
            home: home.clone(),
            roaming: env::var_os("APPDATA").map(PathBuf::from),
            local: env::var_os("LOCALAPPDATA").map(PathBuf::from),
            config: env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            program_files: env::var_os("ProgramFiles").map(PathBuf::from),
            overrides: BTreeMap::new(),
        };
        for key in OVERRIDES {
            if let Some(value) = env::var_os(key) {
                let path = PathBuf::from(value);
                ensure!(path.is_absolute(), "{key} mutlak bir yol olmalı.");
                environment.overrides.insert(key.into(), path);
            }
        }
        let mut choices = candidates(platform, &environment);
        for (key, choices) in [
            ("AIO_ANTIGRAVITY_BINARY", &choices.app),
            ("AIO_LANGUAGE_SERVER_BINARY", &choices.language_server),
        ] {
            if environment.overrides.contains_key(key) {
                ensure!(
                    choices.first().is_some_and(|p| executable(p)),
                    "{key} çalıştırılabilir bir dosyayı göstermiyor."
                );
            }
        }
        let binary = choices
            .app
            .iter()
            .find(|p| executable(p))
            .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
        if !environment
            .overrides
            .contains_key("AIO_LANGUAGE_SERVER_BINARY")
            && let Some(app) = &binary
        {
            choices
                .language_server
                .splice(0..0, ls_candidates(platform, app));
        }
        let language_server = choices
            .language_server
            .iter()
            .find(|p| executable(p))
            .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
        ensure!(
            home.is_absolute() && choices.user_data.is_absolute() && choices.gemini.is_absolute(),
            "Uygulama yolları mutlak olmalı."
        );
        Ok(Self {
            home,
            binary,
            language_server,
            user_data: choices.user_data,
            gemini: choices.gemini,
        })
    }

    pub fn app_storage(&self) -> PathBuf {
        self.user_data.join("app_storage.json")
    }
    pub fn ls_log(&self) -> PathBuf {
        self.user_data.join("logs/language_server.log")
    }
    pub fn data_dir(&self) -> PathBuf {
        self.gemini.join("antigravity")
    }
    pub fn unified_session_flag(&self) -> PathBuf {
        self.gemini.join(UNIFIED_SESSION_FLAG)
    }

    pub fn version(&self) -> String {
        // Sürüm öğrenmek için uygulamanın kendisi başlatılamaz.
        if let Ok(text) = read_tail(&self.user_data.join("logs/main.log"), 128 * 1024)
            && let Some(last) = text
                .rsplit("Starting app (v")
                .next()
                .filter(|_| text.contains("Starting app (v"))
        {
            let value: String = last
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
                .take(64)
                .collect();
            if value.starts_with(|c: char| c.is_ascii_digit()) {
                return value;
            }
        }
        "Bilinmiyor".into()
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn read_bounded(path: &Path, maximum: usize) -> Result<Vec<u8>> {
    let file = fs::File::open(path).context("Dosya açılamadı.")?;
    ensure!(file.metadata()?.is_file(), "Normal dosya bekleniyordu.");
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .context("Dosya okunamadı.")?;
    ensure!(
        bytes.len() <= maximum,
        "Dosya boyutu güvenli sınırı aşıyor."
    );
    Ok(bytes)
}

pub(crate) fn read_tail(path: &Path, maximum: usize) -> Result<String> {
    let mut file = fs::File::open(path).context("Günlük açılamadı.")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Günlük normal dosya değil.");
    if metadata.len() > maximum as u64 {
        file.seek(SeekFrom::End(-(maximum as i64)))?;
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
