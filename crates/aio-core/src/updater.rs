use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use url::Url;

pub const DEFAULT_UPDATE_REPO: &str = "Nuilas/AGM";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_CHECKSUM_BYTES: u64 = 128 * 1024;
const MAX_INSTALLER_BYTES: u64 = 150 * 1024 * 1024;
const ALLOWED_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub update_available: bool,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_download_url: Option<String>,
    pub asset_api_url: Option<String>,
    pub checksums_download_url: Option<String>,
    pub checksums_api_url: Option<String>,
    pub notes: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    url: String,
    browser_download_url: String,
}

pub fn configured_repo() -> Result<String> {
    let raw = std::env::var("AIO_UPDATE_REPO").unwrap_or_else(|_| DEFAULT_UPDATE_REPO.into());
    validate_repo(&raw)?;
    Ok(raw)
}

pub fn validate_repo(repo: &str) -> Result<()> {
    let Some((owner, name)) = repo.split_once('/') else {
        bail!("Geçersiz GitHub depo adı: {repo}");
    };
    let valid_part = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if !valid_part(owner) || !valid_part(name) || name.contains('/') {
        bail!("Geçersiz GitHub depo adı: {repo}");
    }
    Ok(())
}

pub fn parse_semver(version: &str) -> Option<(u64, u64, u64)> {
    let trimmed = version.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn validate_github_url(raw: &str) -> Result<Url> {
    let parsed = Url::parse(raw).context("Güncelleme URL’si geçersiz.")?;
    if parsed.scheme() != "https" {
        bail!("Yalnızca HTTPS güncelleme bağlantıları kabul edilir.");
    }
    let Some(host) = parsed.host_str() else {
        bail!("Güncelleme bağlantısında sunucu adı yok.");
    };
    if !ALLOWED_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        bail!("Güvenilmeyen güncelleme sunucusu reddedildi: {host}");
    }
    Ok(parsed)
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        if file.eq_ignore_ascii_case(asset_name)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn github_token() -> Option<String> {
    std::env::var("AIO_GITHUB_TOKEN")
        .ok()
        .or_else(|| std::env::var("GITHUB_TOKEN").ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn build_client(timeout: Duration) -> Result<Client> {
    Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(format!("antigravity-manager/{CURRENT_VERSION}"))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error(anyhow!("Çok fazla yönlendirme."));
            }
            if validate_github_url(attempt.url().as_str()).is_err() {
                return attempt.error(anyhow!("Güvenilmeyen yönlendirme hedefi reddedildi."));
            }
            attempt.follow()
        }))
        .build()
        .context("HTTP istemcisi başlatılamadı.")
}

pub fn check_update() -> Result<UpdateInfo> {
    let repo = configured_repo()?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    validate_github_url(&url)?;
    let client = build_client(Duration::from_secs(15))?;
    let mut req = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    let token = github_token();
    if let Some(tok) = &token {
        req = req.bearer_auth(tok);
    }
    let response = req
        .send()
        .context("GitHub güncelleme sunucusuna ulaşılamadı.")?;
    let status = response.status();
    if status.as_u16() == 404 {
        if token.is_none() {
            bail!(
                "Yayınlanmış sürüm bulunamadı veya depo özel (private). Özel depo için AIO_GITHUB_TOKEN ayarlayın."
            );
        }
        bail!("GitHub üzerinde yayınlanmış sürüm (Release) bulunamadı.");
    }
    if status.as_u16() == 401 || status.as_u16() == 403 {
        bail!("GitHub API erişimi reddedildi (HTTP {status}).");
    }
    if !status.is_success() {
        bail!("GitHub güncelleme kontrolü başarısız oldu (HTTP {status}).");
    }
    let release: GithubRelease = response
        .json()
        .context("GitHub sürüm yanıtı çözümlenemedi.")?;
    validate_github_url(&release.html_url)?;

    let latest_version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let update_available = is_newer_version(CURRENT_VERSION, &latest_version);

    let installer = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower == "antigravity-manager-setup-x64.exe" || lower.ends_with("-setup-x64.exe")
    });
    let checksums = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower == "sha256sums.txt" || lower == "checksums.txt"
    });

    if let Some(asset) = installer {
        validate_github_url(&asset.browser_download_url)?;
        validate_github_url(&asset.url)?;
    }
    if let Some(sums) = checksums {
        validate_github_url(&sums.browser_download_url)?;
        validate_github_url(&sums.url)?;
    }

    Ok(UpdateInfo {
        current_version: CURRENT_VERSION.into(),
        latest_version,
        tag_name: release.tag_name,
        update_available,
        release_url: release.html_url,
        asset_name: installer.map(|a| a.name.clone()),
        asset_download_url: installer.map(|a| a.browser_download_url.clone()),
        asset_api_url: installer.map(|a| a.url.clone()),
        checksums_download_url: checksums.map(|a| a.browser_download_url.clone()),
        checksums_api_url: checksums.map(|a| a.url.clone()),
        notes: release.body.lines().take(6).collect::<Vec<_>>().join("\n"),
    })
}

fn download_asset_bytes(
    client: &Client,
    browser_url: &str,
    api_url: Option<&str>,
    token: Option<&str>,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    let (target_url, use_octet_accept) = match (token, api_url) {
        (Some(_), Some(api)) => (api, true),
        _ => (browser_url, false),
    };
    validate_github_url(target_url)?;
    let mut req = client.get(target_url);
    if use_octet_accept {
        req = req.header("Accept", "application/octet-stream");
    }
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().context("Güncelleme dosyası indirilemedi.")?;
    if !resp.status().is_success() {
        bail!("İndirme başarısız oldu (HTTP {}).", resp.status());
    }
    let mut buf = Vec::new();
    let mut limited = resp.take(max_bytes + 1);
    limited
        .read_to_end(&mut buf)
        .context("İndirme akışı okunamadı.")?;
    if buf.len() as u64 > max_bytes {
        bail!("İndirilen dosya izin verilen boyut sınırını aştı.");
    }
    Ok(buf)
}

fn download_verified_installer(info: &UpdateInfo) -> Result<PathBuf> {
    let asset_name = info
        .asset_name
        .as_deref()
        .context("Bu sürümde Windows kurulum dosyası (setup-x64.exe) bulunamadı.")?;
    let browser_url = info
        .asset_download_url
        .as_deref()
        .context("Kurulum dosyası indirme bağlantısı eksik.")?;
    let sums_url = info.checksums_download_url.as_deref().context(
        "Bu sürümde SHA256SUMS.txt doğrulama dosyası bulunamadı; güvenlik için indirme durduruldu.",
    )?;

    let token = github_token();
    let client = build_client(Duration::from_secs(180))?;

    let sums_bytes = download_asset_bytes(
        &client,
        sums_url,
        info.checksums_api_url.as_deref(),
        token.as_deref(),
        MAX_CHECKSUM_BYTES,
    )
    .context("SHA256SUMS.txt indirilemedi.")?;
    let sums_text = String::from_utf8(sums_bytes).context("SHA256SUMS.txt UTF-8 değil.")?;
    let expected_hash = parse_sha256_for_asset(&sums_text, asset_name)
        .with_context(|| format!("SHA256SUMS.txt içinde {asset_name} özeti bulunamadı."))?;

    let (target_url, use_octet_accept) = match (token.as_deref(), info.asset_api_url.as_deref()) {
        (Some(_), Some(api)) => (api, true),
        _ => (browser_url, false),
    };
    validate_github_url(target_url)?;
    let mut req = client.get(target_url);
    if use_octet_accept {
        req = req.header("Accept", "application/octet-stream");
    }
    if let Some(tok) = token.as_deref() {
        req = req.bearer_auth(tok);
    }
    let mut resp = req.send().context("Kurulum dosyası indirilemedi.")?;
    if !resp.status().is_success() {
        bail!("Kurulum dosyası indirilemedi (HTTP {}).", resp.status());
    }

    let update_dir = std::env::temp_dir().join("antigravity-manager-update");
    fs::create_dir_all(&update_dir).context("Geçici güncelleme klasörü oluşturulamadı.")?;
    let safe_version: String = info
        .latest_version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .collect();
    let target_path = update_dir.join(format!("Antigravity-Manager-Setup-{safe_version}.exe"));
    let temp_path = update_dir.join(format!(
        "Antigravity-Manager-Setup-{safe_version}-{}.part",
        std::process::id()
    ));

    let write_result = (|| -> Result<String> {
        let mut file = File::create(&temp_path).context("Geçici kurulum dosyası açılamadı.")?;
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let n = resp.read(&mut chunk).context("İndirme akışı kesildi.")?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > MAX_INSTALLER_BYTES {
                bail!("Kurulum dosyası izin verilen maksimum boyutu (150 MB) aştı.");
            }
            hasher.update(&chunk[..n]);
            file.write_all(&chunk[..n])
                .context("Kurulum dosyası diske yazılamadı.")?;
        }
        file.flush()?;
        Ok(hex_lower(&hasher.finalize()))
    })();

    let actual_hash = match write_result {
        Ok(h) => h,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }
    };

    if actual_hash != expected_hash {
        let _ = fs::remove_file(&temp_path);
        bail!(
            "SHA-256 doğrulaması başarısız oldu (beklenen: {expected_hash}, hesaplanan: {actual_hash})."
        );
    }

    if target_path.exists() {
        let _ = fs::remove_file(&target_path);
    }
    fs::rename(&temp_path, &target_path).context("Doğrulanmış kurulum dosyası hazırlanamadı.")?;
    Ok(target_path)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn download_and_launch_update(info: &UpdateInfo) -> Result<PathBuf> {
    if !cfg!(target_os = "windows") {
        bail!("Otomatik kurulum paketi şu an yalnızca Windows üzerinde desteklenir.");
    }
    let installer = download_verified_installer(info)?;
    launch_windows_installer(&installer)?;
    Ok(installer)
}

fn launch_windows_installer(installer: &Path) -> Result<()> {
    Command::new(installer)
        .args([
            "/SILENT",
            "/CLOSEAPPLICATIONS",
            "/RESTARTAPPLICATIONS",
            "/NORESTART",
        ])
        .spawn()
        .with_context(|| format!("Kurulum paketi başlatılamadı: {}", installer.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(parse_semver("v0.5.10"), Some((0, 5, 10)));
        assert_eq!(parse_semver("1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("invalid"), None);
        assert!(is_newer_version("0.5.10", "v0.5.11"));
        assert!(is_newer_version("0.5.10", "0.6.0"));
        assert!(!is_newer_version("0.5.10", "0.5.10"));
        assert!(!is_newer_version("0.5.10", "0.5.9"));
    }

    #[test]
    fn sha256sums_parser_extracts_matching_asset_hash() {
        let sample = "\
# release checksums
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *Antigravity-Manager-Setup-x64.exe
";
        assert_eq!(
            parse_sha256_for_asset(sample, "Antigravity-Manager-Setup-x64.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256_for_asset(sample, "missing.exe"), None);
    }

    #[test]
    fn url_validator_blocks_non_https_and_untrusted_hosts() {
        assert!(
            validate_github_url("https://api.github.com/repos/Nuilas/AGM/releases/latest").is_ok()
        );
        assert!(
            validate_github_url(
                "https://objects.githubusercontent.com/github-production-release-asset/1"
            )
            .is_ok()
        );
        assert!(validate_github_url("http://github.com/Nuilas/AGM").is_err());
        assert!(
            validate_github_url("https://evil.example/Antigravity-Manager-Setup-x64.exe").is_err()
        );
    }

    #[test]
    fn repo_validator_rejects_traversal_and_query_injection() {
        assert!(validate_repo("Nuilas/AGM").is_ok());
        assert!(validate_repo("Nuilas/AGM?foo=bar").is_err());
        assert!(validate_repo("../etc/passwd").is_err());
        assert!(validate_repo("onlyowner").is_err());
    }
}
