//! Resmi `agy` CLI (`agy -p /usage --output-format json`) üzerinden izole `HOME` ve
//! dosya tabanlı token deposu (`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`) ile kota penceresi okuma.
//! Canlı Antigravity oturumuna veya işletim sistemi kasasına dokunmaz, model turu harcamaz.
use super::{credentials::validate_secret, permissions::secure_path};
use crate::{
    Secret,
    models::QuotaWindow,
    util::{parse_iso, redact},
};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_STDOUT: usize = 1024 * 1024;
const MAX_STDERR: usize = 64 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const TOKEN_REL_DIR: &str = ".gemini/antigravity-cli";
const TOKEN_FILENAME: &str = "antigravity-oauth-token";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Sistemde kurulu resmi `agy` ikilisini bulur.
pub(crate) fn find_agy_binary() -> Option<PathBuf> {
    #[cfg(windows)]
    let exe = "agy.exe";
    #[cfg(not(windows))]
    let exe = "agy";

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join("agy").join("bin").join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(home) = dirs::home_dir() {
            let candidate = home.join(".local").join("bin").join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for dir in ["/usr/local/bin", "/opt/homebrew/bin"] {
            let candidate = Path::new(dir).join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// `agy -p /usage --output-format json` çıktısından `QuotaWindow` listesini ayrıştırır.
pub(crate) fn parse_agy_usage_output(stdout: &str) -> Result<Vec<QuotaWindow>> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        bail!("agy /usage boş çıktı döndürdü.");
    }
    let now = Utc::now();
    for line in std::iter::once(trimmed).chain(
        trimmed
            .lines()
            .rev()
            .map(str::trim)
            .filter(|l| l.starts_with('{')),
    ) {
        let Ok(envelope) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(status) = envelope.get("status").and_then(Value::as_str) else {
            continue;
        };
        if !status.trim().eq_ignore_ascii_case("success") {
            let status_clean = redact(status);
            if status_clean.eq_ignore_ascii_case("UNAUTHENTICATED") {
                bail!("agy oturumu geçersiz (UNAUTHENTICATED); yeniden giriş yapın.");
            }
            bail!("agy /usage başarısız durum döndürdü: {status_clean}");
        }
        let Some(groups) = envelope
            .pointer("/command/data/groups")
            .and_then(Value::as_array)
        else {
            continue;
        };
        let mut windows = Vec::new();
        for group in groups {
            let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
                continue;
            };
            for bucket in buckets {
                let id = bucket
                    .get("id")
                    .or_else(|| bucket.get("bucketId"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let label = bucket
                    .get("name")
                    .or_else(|| bucket.get("displayName"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id.as_str())
                    .to_string();
                let window = bucket
                    .get("window")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let description = bucket
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(redact);
                let disabled = bucket
                    .get("disabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let remaining = bucket
                    .get("remaining_fraction")
                    .or_else(|| bucket.get("remainingFraction"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.0, 1.0));
                let reset = bucket
                    .get("reset_time")
                    .or_else(|| bucket.get("resetTime"))
                    .and_then(Value::as_str)
                    .and_then(parse_iso)
                    .filter(|dt| dt.timestamp() > 0);
                let kind = classify_window_kind(&id, &label, &window, reset, now);
                windows.push(QuotaWindow {
                    id,
                    kind: kind.to_string(),
                    label,
                    window,
                    remaining,
                    remaining_percent: remaining.map(|v| v * 100.0),
                    reset_at: reset.map(|dt| dt.to_rfc3339()),
                    reset_in_seconds: reset.map(|dt| (dt - now).num_seconds().max(0)),
                    exhausted: !disabled && remaining == Some(0.0),
                    disabled,
                    description,
                });
            }
        }
        return Ok(windows);
    }
    bail!("agy /usage çıktısında geçerli kota verisi bulunamadı.");
}

fn classify_window_kind(
    id: &str,
    label: &str,
    window: &str,
    reset: Option<chrono::DateTime<Utc>>,
    now: chrono::DateTime<Utc>,
) -> &'static str {
    let haystack = format!("{id} {label} {window}").to_lowercase();
    if [
        "5h",
        "5-h",
        "5_h",
        "5 hour",
        "five hour",
        "five_hour",
        "5 saat",
        "300m",
    ]
    .iter()
    .any(|tok| haystack.contains(tok))
    {
        return "five_hour";
    }
    if ["week", "7d", "7-d", "7_d", "7 day", "10080"]
        .iter()
        .any(|tok| haystack.contains(tok))
    {
        return "weekly";
    }
    if let Some(reset) = reset {
        let secs = (reset - now).num_seconds();
        if secs > 0 {
            return if secs <= 21_600 {
                "five_hour"
            } else {
                "weekly"
            };
        }
    }
    "other"
}

fn wipe_file(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let len = meta.len().min(256 * 1024) as usize;
        if let Ok(mut f) = fs::OpenOptions::new().write(true).open(path) {
            let zeros = vec![0u8; len];
            let _ = f.write_all(&zeros);
            let _ = f.sync_all();
        }
    }
    let _ = fs::remove_file(path);
}

/// Kurulu `agy` CLI üzerinden, izole geçici `HOME` içinde tek bir hesabın kota pencerelerini okur.
/// `agy` kurulu değilse `Ok(None)` döner.
pub(crate) fn probe_windows_via_agy(secret: &Secret) -> Result<Option<Vec<QuotaWindow>>> {
    let Some(agy_bin) = find_agy_binary() else {
        return Ok(None);
    };
    validate_secret(secret.expose())?;

    let temp_home = tempfile::Builder::new()
        .prefix("aio-agy-")
        .tempdir()
        .context("İzole agy çalışma dizini oluşturulamadı.")?;
    let _ = secure_path(temp_home.path(), true);

    let token_dir = temp_home.path().join(TOKEN_REL_DIR);
    fs::create_dir_all(&token_dir).context("İzole agy token dizini oluşturulamadı.")?;
    let _ = secure_path(&token_dir, true);

    let token_path = token_dir.join(TOKEN_FILENAME);
    fs::write(&token_path, secret.expose().as_bytes())
        .context("İzole agy token dosyası yazılamadı.")?;
    let _ = secure_path(&token_path, false);
    // Taze güncelleme kontrolü zaman damgası oluştur; agy'nin arka planda --bg-updater / --version
    // alt süreçleri açıp Windows'ta anlık konsol penceresi göstermesini engeller.
    let _ = fs::write(token_dir.join("last_check.timestamp"), b"");

    let mut cmd = Command::new(&agy_bin);
    cmd.args(["-p", "/usage", "--output-format", "json"])
        .current_dir(temp_home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", temp_home.path())
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1");

    for var in [
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
    ] {
        cmd.env_remove(var);
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.env("USERPROFILE", temp_home.path())
            .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1")
            .env_remove("HOMEDRIVE")
            .env_remove("HOMEPATH")
            .creation_flags(CREATE_NO_WINDOW);
    }

    #[cfg(target_os = "linux")]
    {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", "disabled:");
    }

    #[cfg(target_os = "macos")]
    {
        cmd.env_remove("CFFIXED_USER_HOME");
    }

    let mut child = cmd.spawn().context("agy CLI başlatılamadı.")?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let auth_required = Arc::new(AtomicBool::new(false));
    let auth_flag = Arc::clone(&auth_required);

    let stdout_thread = thread::spawn(move || {
        let mut buf = Zeroizing::new(Vec::new());
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take(MAX_STDOUT as u64).read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let stderr_thread = thread::spawn(move || {
        let mut total = 0usize;
        if let Some(pipe) = stderr_pipe {
            let reader = BufReader::new(pipe);
            for line in reader.lines().map_while(Result::ok) {
                total += line.len();
                let lower = line.to_lowercase();
                if lower.contains("authentication required")
                    || lower.contains("please visit the url to log in")
                {
                    auth_flag.store(true, Ordering::SeqCst);
                    break;
                }
                if total >= MAX_STDERR {
                    break;
                }
            }
        }
    });

    let deadline = Instant::now() + PROBE_TIMEOUT;
    let mut timed_out = false;
    loop {
        if auth_required.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }

    let stdout = stdout_thread.join().unwrap_or_default();
    let _ = stderr_thread.join();

    // Geçici token dosyasını sıfırlayıp temizle.
    wipe_file(&token_path);
    drop(temp_home);

    if auth_required.load(Ordering::SeqCst) {
        bail!("agy oturumu geçersiz; yeniden giriş yapın.");
    }
    if timed_out {
        bail!("agy /usage zaman aşımına uğradı.");
    }

    let windows = parse_agy_usage_output(&stdout)?;
    Ok(Some(windows))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRO_SAMPLE: &str = r#"{"conversation_id":"","status":"SUCCESS","duration_seconds":0,"num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","description":"You have used some of your weekly limit.","window":"weekly","remaining_fraction":0.4876993,"reset_time":"2026-12-13T20:44:37Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.7124818,"reset_time":"2026-12-10T19:06:23Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"},{"id":"3p-5h","name":"Five Hour Limit Remaining","window":"5h","disabled":true,"remaining_fraction":1}]}]}}}"#;

    #[test]
    fn parses_pro_usage_windows_and_drops_epoch_zero_reset() {
        let windows = parse_agy_usage_output(PRO_SAMPLE).unwrap();
        assert_eq!(windows.len(), 4);
        assert_eq!(windows[0].id, "gemini-weekly");
        assert_eq!(windows[0].kind, "weekly");
        assert!((windows[0].remaining.unwrap() - 0.4876993).abs() < 1e-6);
        assert_eq!(
            windows[0].reset_at.as_deref(),
            Some("2026-12-13T20:44:37+00:00")
        );

        assert_eq!(windows[1].id, "gemini-5h");
        assert_eq!(windows[1].kind, "five_hour");
        assert!((windows[1].remaining.unwrap() - 0.7124818).abs() < 1e-6);

        assert_eq!(windows[2].id, "3p-weekly");
        assert_eq!(windows[2].reset_at, None);

        assert_eq!(windows[3].id, "3p-5h");
        assert!(windows[3].disabled);
    }

    #[test]
    fn rejects_error_or_unauthenticated_status() {
        let err = parse_agy_usage_output(r#"{"status":"UNAUTHENTICATED"}"#).unwrap_err();
        assert!(err.to_string().contains("yeniden giriş"));
        assert!(parse_agy_usage_output("").is_err());
    }
}
