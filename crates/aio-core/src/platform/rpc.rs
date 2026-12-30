//! Self-signed TLS istisnası yalnız sayısal 127.0.0.1 / ::1 adresleri içindir.
//! Yerel istemcide proxy, yönlendirme ve keyfî DNS çözümlemesi yoktur;
//! süreler ve yanıt boyutları sınırlıdır. Google ayrı, katı TLS istemcisi kullanır.
use super::{
    paths::{AppPaths, read_tail},
    processes::{self, AppProcess, ProcessKind},
};
use crate::{backend::Secret, models::AuthStatus, util::redact};
use anyhow::{Context, Result, ensure};
use reqwest::{
    blocking::{Client, Response},
    header::{CONTENT_TYPE, HeaderMap, HeaderValue},
    redirect::Policy,
};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
    time::{Duration, Instant},
};
use url::{Host, Url};
use zeroize::Zeroizing;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const SERVICE: &str = "/exa.language_server_pb.LanguageServerService";
const USER_STATUS: &str = "/GetUserStatus";
const AUTH_STATUS: &str = "/GetAuthStatus";
const QUOTA_SUMMARY: &str = "/RetrieveUserQuotaSummary";

#[derive(Clone, Debug)]
pub struct LocalEndpoint {
    base: Url,
}
impl LocalEndpoint {
    pub fn parse(text: &str) -> Result<Self> {
        // URL ayrıştırıcıları 127.1, tamsayı IP ve sekizlik adresleri normalleştirir;
        // bu alternatif yazımlar doğrulanmış loopback kabul edilmez.
        let raw = text
            .strip_prefix("http://")
            .or_else(|| text.strip_prefix("https://"))
            .context("Yerel RPC şeması http veya https olmalı.")?;
        let authority = raw.split('/').next().unwrap_or_default();
        let valid_spelling = authority
            .strip_prefix("127.0.0.1:")
            .or_else(|| authority.strip_prefix("[::1]:"))
            .is_some_and(|port| {
                !port.is_empty()
                    && port.bytes().all(|b| b.is_ascii_digit())
                    && port.parse::<u16>().is_ok_and(|p| p != 0)
            });
        ensure!(
            valid_spelling,
            "Yerel RPC yalnızca sayısal 127.0.0.1 veya [::1] ve açık port kabul eder."
        );
        let base =
            Url::parse(text).map_err(|_| anyhow::anyhow!("Yerel RPC URL biçimi geçersiz."))?;
        ensure!(
            matches!(base.scheme(), "http" | "https")
                && base.username().is_empty()
                && base.password().is_none()
                && base.query().is_none()
                && base.fragment().is_none()
                && base.path() == "/"
                && base.port().is_some(),
            "Yerel RPC URL kökeni geçersiz."
        );
        ensure!(
            matches!(base.host(), Some(Host::Ipv4(ip)) if ip == Ipv4Addr::LOCALHOST)
                || matches!(base.host(), Some(Host::Ipv6(ip)) if ip == Ipv6Addr::LOCALHOST),
            "Yerel RPC adresi loopback değil."
        );
        Ok(Self { base })
    }
    pub fn new(tls: bool, ip: IpAddr, port: u16) -> Result<Self> {
        let host = match ip {
            IpAddr::V4(ip) if ip == Ipv4Addr::LOCALHOST => "127.0.0.1",
            IpAddr::V6(ip) if ip == Ipv6Addr::LOCALHOST => "[::1]",
            _ => anyhow::bail!("Yerel RPC adresi izinli değil."),
        };
        Self::parse(&format!(
            "{}://{host}:{port}",
            if tls { "https" } else { "http" }
        ))
    }
    pub fn base_url(&self) -> &str {
        self.base.as_str()
    }
}

pub(crate) struct LocalRpc {
    endpoint: LocalEndpoint,
    client: Client,
    csrf: Secret,
}
impl LocalRpc {
    pub(crate) fn new(endpoint: LocalEndpoint, csrf: Secret, timeout: Duration) -> Result<Self> {
        ensure!(
            !csrf.expose().is_empty()
                && csrf.expose().len() <= 1024
                && !csrf.expose().chars().any(char::is_control),
            "language_server CSRF değeri geçersiz."
        );
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_millis(500))
            .timeout(timeout.min(Duration::from_secs(15)))
            .danger_accept_invalid_certs(endpoint.base.scheme() == "https")
            .build()
            .context("Yerel RPC istemcisi oluşturulamadı.")?;
        Ok(Self {
            endpoint,
            client,
            csrf,
        })
    }
    fn post(&self, method: &str, data: &Value) -> Result<Value> {
        ensure!(
            [USER_STATUS, AUTH_STATUS, QUOTA_SUMMARY].contains(&method),
            "RPC yöntemi izinli değil."
        );
        // Sağlayıcının verdiği URL değil, doğrulanmış değişmez köken kullanılmalıdır.
        let mut url = self.endpoint.base.clone();
        url.set_path(&format!("{SERVICE}{method}"));
        let mut headers = HeaderMap::new();
        let mut csrf = HeaderValue::from_str(self.csrf.expose())
            .map_err(|_| anyhow::anyhow!("CSRF HTTP başlığı geçersiz."))?;
        csrf.set_sensitive(true);
        headers.insert("X-Codeium-Csrf-Token", csrf);
        headers.insert("Connect-Protocol-Version", HeaderValue::from_static("1"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let response = self
            .client
            .post(url)
            .headers(headers)
            .json(data)
            .send()
            .map_err(|_| {
                anyhow::anyhow!("language_server loopback bağlantısı başarısız veya zaman aşımı.")
            })?;
        read_json(response, MAX_RESPONSE, "language_server")
    }
    pub(crate) fn user_status(&self) -> Result<Value> {
        let data = self.post(USER_STATUS, &json!({"metadata":{"ideName":"antigravity", "extensionName":"antigravity", "locale":"en"}}))?;
        ensure!(
            data.get("userStatus").is_some_and(Value::is_object),
            "RPC yanıtında userStatus nesnesi yok."
        );
        Ok(data)
    }
    pub(crate) fn auth_status(&self) -> Result<Option<AuthStatus>> {
        Ok(summarize_auth(&self.post(AUTH_STATUS, &json!({}))?))
    }
    pub(crate) fn quota_summary(&self) -> Result<Value> {
        self.post(QUOTA_SUMMARY, &json!({"forceRefresh": true}))
    }
}

pub(crate) fn read_json(mut response: Response, maximum: usize, provider: &str) -> Result<Value> {
    let status = response.status();
    // Sağlayıcı yanıtı ve URL'si token/code içerebilir; hata durumunda da yazdırılamaz.
    ensure!(
        status.is_success(),
        "{provider} HTTP {} döndürdü; yanıt içeriği güvenlik nedeniyle gizlendi.",
        status.as_u16()
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|n| n <= maximum as u64),
        "{provider} yanıt boyutu güvenli sınırı aşıyor."
    );
    let mut bytes = Zeroizing::new(Vec::new());
    (&mut response)
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow::anyhow!("{provider} yanıtı okunamadı veya zaman aşımı."))?;
    ensure!(
        bytes.len() <= maximum,
        "{provider} yanıt boyutu güvenli sınırı aşıyor."
    );
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("{provider} geçerli JSON döndürmedi."))?;
    ensure!(value.is_object(), "{provider} JSON nesnesi döndürmedi.");
    Ok(value)
}

pub(crate) fn external_client() -> Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()
        .context("TLS doğrulamalı Google istemcisi oluşturulamadı.")
}

pub fn parse_log_ports(text: &str) -> Vec<(u16, bool)> {
    if text.len() > 256 * 1024 {
        return Vec::new();
    }
    static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)listening on (?:random|fixed) port at ([0-9]{1,5}) for (HTTPS?)\b")
            .expect("static regex")
    });
    let found: Vec<_> = PATTERN
        .captures_iter(text)
        .filter_map(|c| {
            let port = c.get(1)?.as_str().parse::<u16>().ok()?;
            (port != 0).then(|| {
                (
                    port,
                    c.get(2)
                        .is_some_and(|s| s.as_str().eq_ignore_ascii_case("HTTPS")),
                )
            })
        })
        .collect();
    let mut result = Vec::new();
    for entry in found.into_iter().rev() {
        if !result.contains(&entry) {
            result.push(entry);
        }
        if result.len() == 16 {
            break;
        }
    }
    result
}

fn csrf(command: &[std::ffi::OsString]) -> Option<Secret> {
    let mut result = None;
    for (i, arg) in command.iter().enumerate() {
        let Some(text) = arg.to_str() else {
            continue;
        };
        let value = if text == "--csrf_token" {
            command.get(i + 1)?.to_str()
        } else {
            text.strip_prefix("--csrf_token=")
        };
        if let Some(value) = value {
            if result.is_some()
                || value.is_empty()
                || value.len() > 1024
                || value.chars().any(char::is_control)
            {
                return None;
            }
            result = Some(Secret::new(value));
        }
    }
    result
}

pub(crate) fn find_running(
    paths: &AppPaths,
    processes: &[AppProcess],
) -> Result<Option<(LocalRpc, Value)>> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut fallback = None;
    for process in processes
        .iter()
        .filter(|p| p.kind == ProcessKind::LanguageServer)
        .take(8)
    {
        let Some(csrf) = csrf(&process.identity.command) else {
            continue;
        };
        let ports = processes::listening_ports(process.identity.pid).unwrap_or_default();
        let mut candidates: Vec<_> = ports
            .into_iter()
            .take(16)
            .flat_map(|port| [(port, false), (port, true)])
            .collect();
        if candidates.is_empty() {
            let from_log = fallback.get_or_insert_with(|| ports_from_log(&paths.ls_log()));
            candidates.extend(from_log.iter().copied());
        }
        for (port, tls) in candidates {
            for ip in [
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(Ipv6Addr::LOCALHOST),
            ] {
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                let endpoint = LocalEndpoint::new(tls, ip, port)?;
                let rpc = LocalRpc::new(endpoint, csrf.clone(), Duration::from_millis(1200))?;
                if let Ok(data) = rpc.user_status() {
                    return Ok(Some((rpc, data)));
                }
            }
        }
    }
    Ok(None)
}
fn ports_from_log(path: &Path) -> Vec<(u16, bool)> {
    read_tail(path, 256 * 1024)
        .map(|text| parse_log_ports(&text))
        .unwrap_or_default()
}

/// Yardımcı LS yalnızca geçici kullanıcı dizinlerini görür; AIO_HOME gerçek ev değildir.
pub fn isolated_environment(home: &Path) -> std::collections::BTreeMap<String, std::path::PathBuf> {
    [
        ("HOME", home.to_path_buf()),
        ("USERPROFILE", home.to_path_buf()),
        ("APPDATA", home.join("AppData/Roaming")),
        ("LOCALAPPDATA", home.join("AppData/Local")),
        ("XDG_CONFIG_HOME", home.join(".config")),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_DATA_HOME", home.join(".local/share")),
        ("XDG_STATE_HOME", home.join(".local/state")),
        ("XDG_RUNTIME_DIR", home.join(".runtime")),
        ("TMPDIR", home.join("tmp")),
        ("TMP", home.join("tmp")),
        ("TEMP", home.join("tmp")),
    ]
    .into_iter()
    .map(|(key, value)| (key.into(), value))
    .collect()
}

fn probe_command(paths: &AppPaths, home: &Path, csrf: &Secret) -> Result<std::process::Command> {
    let binary = paths
        .language_server
        .as_ref()
        .context("Antigravity language_server çalıştırılabilir dosyası bulunamadı.")?;
    let mut command = std::process::Command::new(binary);
    command
        .args([
            "--standalone",
            "--override_ide_name",
            "antigravity",
            "--subclient_type",
            "hub",
            "--override_user_agent_name",
            "antigravity",
            "--http_server_port",
            "0",
            "--https_server_port",
            "0",
            "--csrf_token",
            csrf.expose(),
            "--app_data_dir",
            "antigravity",
            "--gemini_dir",
        ])
        .arg(home.join(".gemini"))
        .args([
            "--api_server_url",
            "https://generativelanguage.googleapis.com",
            "--cloud_code_endpoint",
            "https://daily-cloudcode-pa.googleapis.com",
            "--disable_telemetry",
        ]);
    let version = paths.version();
    if version.starts_with(|ch: char| ch.is_ascii_digit()) {
        command.args(["--override_ide_version", &version]);
    }
    for (key, value) in isolated_environment(home) {
        command.env(key, value);
    }
    // Eski ev/kota dizini override'ları yardımcı sürece aktarılmaz.
    command
        .env_remove("AIO_GEMINI_DIR")
        .env_remove("AIO_ANTIGRAVITY_USER_DATA")
        .env_remove("AIO_HOME")
        .env_remove("HOMEDRIVE")
        .env_remove("HOMEPATH")
        .current_dir(home)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    Ok(command)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbePurpose {
    Quota,
    Switch,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
struct SwitchAuthentication {
    message: String,
    terminal: bool,
}

fn probe_status(rpc: &LocalRpc, purpose: ProbePurpose) -> Result<Value> {
    if purpose == ProbePurpose::Switch {
        let auth = rpc.auth_status()?;
        if !auth
            .as_ref()
            .is_some_and(|status| status.has_valid_auth && !status.ineligible)
        {
            let detail = auth.as_ref().and_then(|status| status.message.as_deref());
            return Err(SwitchAuthentication {
                message: format!(
                    "Kayıtlı hesabın Antigravity oturumu doğrulanmadı; yeni Google girişi başlatılmadı.{}",
                    detail.map_or_else(String::new, |message| format!(" {message}"))
                ),
                terminal: auth.as_ref().is_some_and(|status| status.ineligible),
            }
            .into());
        }
    }
    rpc.user_status()
}

fn isolated_quota(
    paths: &AppPaths,
    purpose: ProbePurpose,
    unified: bool,
) -> Result<crate::models::UserQuota> {
    use base64::Engine as _;
    use rand::RngCore as _;
    let temporary = tempfile::Builder::new()
        .prefix("aio-probe-")
        .tempdir()
        .context("İzole kota dizini oluşturulamadı.")?;
    super::secure_path(temporary.path(), true)?;
    let mut directories: Vec<_> = isolated_environment(temporary.path())
        .into_values()
        .collect();
    directories.push(temporary.path().join(".gemini/antigravity"));
    directories.sort_by_key(|path| path.components().count());
    for path in directories {
        std::fs::create_dir_all(&path).context("İzole kota alt dizini oluşturulamadı.")?;
        super::secure_path(&path, true)?;
    }
    if unified {
        let flag = temporary
            .path()
            .join(".gemini")
            .join(super::paths::UNIFIED_SESSION_FLAG);
        std::fs::File::create(&flag).context("İzole unified oturum bayrağı oluşturulamadı.")?;
        super::secure_path(&flag, false)?;
    }
    let mut random = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(random.as_mut());
    let csrf = Secret::new(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(*random));
    let mut command = probe_command(paths, temporary.path(), &csrf)?;
    ensure!(
        processes::scan(paths)?.is_empty(),
        "Antigravity kota yardımcısı hazırlanırken açıldı; tarama yapılmadı."
    );
    // Guard, tempdir'den sonra oluşturulur; Drop önce tüm Job/süreç grubunu kapatır.
    let mut guard = processes::ChildGuard::spawn(&mut command)?;
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut auth_failure = None;
    let mut confirmed_endpoint: Option<(u16, bool, IpAddr)> = None;
    loop {
        ensure!(
            guard.child.try_wait()?.is_none(),
            "İzole language_server kota yanıtından önce kapandı; oturumu ve kurulumunu denetleyin. Yardımcı çıktısı kaydedilmedi."
        );
        if Instant::now() >= deadline {
            if let Some(error) = auth_failure {
                return Err(error);
            }
            anyhow::bail!(
                "İzole language_server okuması zaman aşımına uğradı; yardımcı süreç ağacı kapatıldı."
            );
        }
        ensure!(
            processes::scan(paths)?.is_empty(),
            "Antigravity kota taraması sırasında açıldı; geçici oturum doğrulanmadı."
        );
        let candidates: Vec<(u16, bool, IpAddr)> = if let Some(endpoint) = confirmed_endpoint {
            vec![endpoint]
        } else {
            processes::listening_ports(guard.child.id())?
                .into_iter()
                .take(16)
                .flat_map(|port| {
                    [
                        (port, false, IpAddr::V4(Ipv4Addr::LOCALHOST)),
                        (port, true, IpAddr::V4(Ipv4Addr::LOCALHOST)),
                        (port, false, IpAddr::V6(Ipv6Addr::LOCALHOST)),
                        (port, true, IpAddr::V6(Ipv6Addr::LOCALHOST)),
                    ]
                })
                .collect()
        };
        for (port, tls, ip) in candidates {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let timeout = match purpose {
                ProbePurpose::Quota => remaining.min(Duration::from_millis(1200)),
                ProbePurpose::Switch => remaining.min(Duration::from_secs(5)),
            };
            let rpc = LocalRpc::new(LocalEndpoint::new(tls, ip, port)?, csrf.clone(), timeout)?;
            match probe_status(&rpc, purpose) {
                Ok(data) => {
                    let mut quota = crate::parser::parse_user_status(&data);
                    if let Ok(summary) = rpc.quota_summary() {
                        quota.windows = crate::parser::parse_quota_summary(&summary);
                        quota.recompute();
                    }
                    quota.source = "probe".into();
                    return Ok(quota);
                }
                Err(error) => {
                    if let Some(failure) = error.downcast_ref::<SwitchAuthentication>() {
                        if failure.terminal {
                            return Err(error);
                        }
                        confirmed_endpoint = Some((port, tls, ip));
                        auth_failure = Some(error);
                        break;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub(crate) fn quota(
    paths: &AppPaths,
    credentials: &super::credentials::Credentials,
) -> Result<crate::models::UserQuota> {
    probe_live(paths, credentials, ProbePurpose::Quota)
}

pub(crate) fn prepare_switch(
    paths: &AppPaths,
    credentials: &super::credentials::Credentials,
) -> Result<crate::models::UserQuota> {
    probe_live(paths, credentials, ProbePurpose::Switch)
}

fn probe_live(
    paths: &AppPaths,
    credentials: &super::credentials::Credentials,
    purpose: ProbePurpose,
) -> Result<crate::models::UserQuota> {
    let live = credentials
        .read_live_for_slot(paths.unified_session_flag().is_file())?
        .context("Canlı keyring oturumu yok; önce Antigravity'de giriş yapın.")?;
    let unified = super::credentials::is_unified_secret(&live);
    let info = crate::util::TokenInfo::decode(live.expose())?;
    let email = info
        .email
        .context("Canlı oturumun hesap kimliği bilinmiyor; kota hesabı doğrulanamaz.")?;
    let found = processes::scan(paths)?;
    let quota = if found.is_empty() {
        isolated_quota(paths, purpose, unified)?
    } else {
        ensure!(
            purpose == ProbePurpose::Quota,
            "Antigravity geçiş doğrulaması sırasında açıldı; başka oturum hazırlanmadı."
        );
        let (rpc, data) = find_running(paths, &found)?.context("Antigravity açık ancak doğrulanmış language_server kota yanıtı vermedi; başka yardımcı başlatılmadı.")?;
        let mut quota = crate::parser::parse_user_status(&data);
        if let Ok(summary) = rpc.quota_summary() {
            quota.windows = crate::parser::parse_quota_summary(&summary);
            quota.recompute();
        }
        quota
    };
    ensure!(
        quota
            .email
            .as_deref()
            .is_some_and(|actual| crate::util::same_email(actual, &email)),
        "Kota RPC hesabı canlı keyring ile uyuşmuyor; yanıt kullanılmadı."
    );
    Ok(quota)
}

pub(crate) fn auth_status(paths: &AppPaths) -> Result<Option<AuthStatus>> {
    let found = processes::scan(paths)?;
    let Some((rpc, _)) = find_running(paths, &found)? else {
        return Ok(None);
    };
    rpc.auth_status()
}

pub fn verification_url(value: &str) -> Option<String> {
    if value.len() > 8192 {
        return None;
    }
    let parsed = Url::parse(value).ok()?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("accounts.google.com")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port_or_known_default() != Some(443)
        || parsed.fragment().is_some()
        || parsed.query_pairs().any(|(key, _)| {
            [
                "access_token",
                "refresh_token",
                "id_token",
                "code",
                "client_secret",
            ]
            .contains(&key.to_ascii_lowercase().as_str())
        })
    {
        return None;
    }
    Some(parsed.into())
}
pub fn summarize_auth(data: &Value) -> Option<AuthStatus> {
    let result = data.get("authResult")?.as_object()?;
    let ineligible = result.get("ineligible").filter(|v| v.is_object());
    let valid = result.get("hasValidAuth").and_then(Value::as_bool) == Some(true);
    let message = result
        .get("uiMessage")
        .or_else(|| ineligible.and_then(|v| v.get("uiMessage")))
        .and_then(Value::as_str)
        .map(|s| {
            redact(
                &s.chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect::<String>(),
            )
        });
    Some(AuthStatus {
        eligible: if ineligible.is_some() {
            Some(false)
        } else if valid {
            Some(true)
        } else {
            None
        },
        ineligible: ineligible.is_some(),
        has_valid_auth: valid,
        message,
        verification_url: ineligible
            .and_then(|v| v.get("verificationUrl"))
            .and_then(Value::as_str)
            .and_then(verification_url),
    })
}

#[cfg(test)]
#[path = "rpc_switch_tests.rs"]
mod switch_tests;
