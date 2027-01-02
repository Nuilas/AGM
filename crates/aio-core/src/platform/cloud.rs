//! Antigravity kapatılmadan ve canlı işletim sistemi kasası değiştirilmeden
//! doğrudan Google Cloud Code HTTPS API üzerinden kota sorgulama.
use super::{
    credentials::{SensitiveJson, validate_secret},
    oauth_client::OAuthClient,
    rpc::{external_client, read_json},
};
use crate::{
    Secret,
    models::UserQuota,
    parser::parse_cloud_quota,
    util::{TokenInfo, parse_iso},
};
use anyhow::{Context, Result, bail};
use chrono::{Duration as ChronoDuration, Utc};
use reqwest::{
    blocking::Client,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT},
};
use serde_json::{Value, json};
use std::path::Path;
use url::Url;
use zeroize::Zeroizing;

const CLOUD_CODE_BASE: &str = "https://daily-cloudcode-pa.googleapis.com";
const AICODE_BASE: &str = "https://aicode.googleapis.com";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const LOAD_CODE_ASSIST: &str = "/v1internal:loadCodeAssist";
const FETCH_AVAILABLE_MODELS: &str = "/v1internal:fetchAvailableModels";
const RETRIEVE_QUOTA_SUMMARY: &str = "/v1internal:retrieveUserQuotaSummary";
const FETCH_QUOTA_STATUS: &str = "/v1alpha:fetchQuotaStatus";
const AICODE_USER_INFO: &str = "/v1alpha/userInfo";
const MAX_CLOUD_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_TOKEN_RESPONSE: usize = 65_536;

enum CloudError {
    Unauthorized,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for CloudError {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

fn cloud_platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => "WINDOWS_AMD64",
        ("macos", "aarch64") => "DARWIN_ARM64",
        ("macos", _) => "DARWIN_AMD64",
        ("linux", "aarch64") => "LINUX_ARM64",
        _ => "LINUX_AMD64",
    }
}

fn user_agent(version: &str) -> String {
    let clean: String = version
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(32)
        .collect();
    let ver = if clean.is_empty() {
        "0.0.0"
    } else {
        clean.as_str()
    };
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("antigravity/{ver} {os}/{arch}")
}

fn extract_tokens(secret: &Secret) -> Result<(Zeroizing<String>, Option<Zeroizing<String>>)> {
    validate_secret(secret.expose())?;
    let data = SensitiveJson(
        serde_json::from_str(secret.expose())
            .map_err(|_| anyhow::anyhow!("Kimlik kaydı geçerli JSON değil."))?,
    );
    let token = data
        .get("token")
        .filter(|value| value.is_object())
        .unwrap_or(&data.0);
    let access = token
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 16_384 && !s.chars().any(char::is_control))
        .map(|s| Zeroizing::new(s.to_owned()))
        .context("Kimlik kaydında geçerli access_token bulunamadı.")?;
    let refresh = token
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 16_384 && !s.chars().any(char::is_control))
        .map(|s| Zeroizing::new(s.to_owned()));
    Ok((access, refresh))
}

fn needs_proactive_refresh(info: &TokenInfo) -> bool {
    if info.expired() == Some(true) {
        return true;
    }
    info.expiry
        .as_deref()
        .and_then(parse_iso)
        .is_some_and(|expiry| expiry <= Utc::now() + ChronoDuration::seconds(60))
}

fn extract_project(load_code_assist: &Value) -> Option<&str> {
    let field = load_code_assist.get("cloudaicompanionProject")?;
    field
        .as_str()
        .or_else(|| field.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn refresh_access_token(
    client: &Client,
    token_url: &Url,
    root: &Path,
    secret: &Secret,
) -> Result<(Zeroizing<String>, Secret)> {
    let oauth_client = OAuthClient::for_secret(root, secret)?;
    let (_, existing_refresh) = extract_tokens(secret)?;
    let existing_refresh = existing_refresh
        .context("Oturum yenilemek için refresh_token bulunamadı; yeniden giriş yapın.")?;

    let response = client
        .post(token_url.clone())
        .form(&[
            ("client_id", oauth_client.id.as_str()),
            ("client_secret", oauth_client.secret.expose()),
            ("refresh_token", existing_refresh.as_str()),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .map_err(|_| {
            anyhow::anyhow!(
                "Google token yenileme isteği başarısız; ağ/TLS bağlantısını kontrol edin."
            )
        })?;

    let status = response.status();
    if status.as_u16() == 400 || status.as_u16() == 401 {
        bail!(
            "Google OAuth token yenileme reddedildi (HTTP {}); oturum geçersiz, yeniden giriş yapın.",
            status.as_u16()
        );
    }
    if !status.is_success() {
        bail!(
            "Google OAuth token yenileme HTTP {} döndürdü; yanıt içeriği güvenlik nedeniyle gizlendi.",
            status.as_u16()
        );
    }

    let payload = SensitiveJson(read_json(response, MAX_TOKEN_RESPONSE, "Google OAuth")?);
    let new_access = payload
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 16_384 && !s.chars().any(char::is_control))
        .map(|s| Zeroizing::new(s.to_owned()))
        .context("Google OAuth yenileme yanıtında geçerli access_token yok.")?;
    let token_type = payload
        .get("token_type")
        .and_then(Value::as_str)
        .unwrap_or("Bearer");
    if !token_type.eq_ignore_ascii_case("Bearer") {
        bail!("Google OAuth yenileme yanıtı desteklenmeyen token_type döndürdü.");
    }
    let expires_in = payload
        .get("expires_in")
        .and_then(Value::as_i64)
        .filter(|seconds| (1..=86_400).contains(seconds))
        .unwrap_or(3600);
    let new_refresh = payload
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 16_384 && !s.chars().any(char::is_control))
        .map(|s| Zeroizing::new(s.to_owned()))
        .unwrap_or(existing_refresh);

    let expiry = (Utc::now() + ChronoDuration::seconds(expires_in)).to_rfc3339();
    let mut updated = SensitiveJson(
        serde_json::from_str(secret.expose())
            .map_err(|_| anyhow::anyhow!("Kimlik kaydı geçerli JSON değil."))?,
    );
    let target_obj = if updated.get("token").is_some_and(Value::is_object) {
        updated
            .get_mut("token")
            .and_then(Value::as_object_mut)
            .context("Kimlik kaydı token nesnesi güncellenemedi.")?
    } else {
        updated
            .as_object_mut()
            .context("Kimlik kaydı JSON nesnesi değil.")?
    };
    target_obj.insert(
        "access_token".into(),
        Value::String(new_access.as_str().to_owned()),
    );
    target_obj.insert("token_type".into(), Value::String("Bearer".into()));
    target_obj.insert(
        "refresh_token".into(),
        Value::String(new_refresh.as_str().to_owned()),
    );
    target_obj.insert("expiry".into(), Value::String(expiry));
    target_obj.insert("expires_in".into(), Value::Number(expires_in.into()));
    target_obj.remove("expiry_date");

    let serialized = Zeroizing::new(
        serde_json::to_string(&*updated)
            .map_err(|_| anyhow::anyhow!("Yenilenmiş kimlik kaydı oluşturulamadı."))?,
    );
    let new_secret = Secret::new(serialized.as_str());
    validate_secret(new_secret.expose())?;
    Ok((new_access, new_secret))
}

fn get_cloud(
    client: &Client,
    base: &Url,
    path: &str,
    access_token: &Zeroizing<String>,
    ua: &str,
) -> std::result::Result<Value, CloudError> {
    let mut url = base.clone();
    url.set_path(path);

    let mut headers = HeaderMap::new();
    let bearer = Zeroizing::new(format!("Bearer {}", access_token.as_str()));
    let mut auth = HeaderValue::from_str(bearer.as_str())
        .map_err(|_| anyhow::anyhow!("Authorization HTTP başlığı geçersiz."))?;
    auth.set_sensitive(true);
    headers.insert(AUTHORIZATION, auth);
    let ua_header = HeaderValue::from_str(ua)
        .map_err(|_| anyhow::anyhow!("User-Agent HTTP başlığı geçersiz."))?;
    headers.insert(USER_AGENT, ua_header);

    let response = client.get(url).headers(headers).send().map_err(|_| {
        anyhow::anyhow!("Google AI Code API bağlantısı başarısız veya zaman aşımına uğradı.")
    })?;

    match response.status().as_u16() {
        401 => Err(CloudError::Unauthorized),
        403 => Err(CloudError::Other(anyhow::anyhow!(
            "Google AI Code API erişimi reddetti (HTTP 403); oturum yetkisiz."
        ))),
        _ => read_json(response, MAX_CLOUD_RESPONSE, "AI Code").map_err(CloudError::Other),
    }
}

fn post_cloud(
    client: &Client,
    cloud_base: &Url,
    path: &str,
    access_token: &Zeroizing<String>,
    ua: &str,
    body: &Value,
) -> std::result::Result<Value, CloudError> {
    let mut url = cloud_base.clone();
    url.set_path(path);

    let mut headers = HeaderMap::new();
    let bearer = Zeroizing::new(format!("Bearer {}", access_token.as_str()));
    let mut auth = HeaderValue::from_str(bearer.as_str())
        .map_err(|_| anyhow::anyhow!("Authorization HTTP başlığı geçersiz."))?;
    auth.set_sensitive(true);
    headers.insert(AUTHORIZATION, auth);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let ua_header = HeaderValue::from_str(ua)
        .map_err(|_| anyhow::anyhow!("User-Agent HTTP başlığı geçersiz."))?;
    headers.insert(USER_AGENT, ua_header);

    let response = client
        .post(url)
        .headers(headers)
        .json(body)
        .send()
        .map_err(|_| {
            anyhow::anyhow!("Google Cloud Code API bağlantısı başarısız veya zaman aşımına uğradı.")
        })?;

    match response.status().as_u16() {
        401 => Err(CloudError::Unauthorized),
        403 => Err(CloudError::Other(anyhow::anyhow!(
            "Google Cloud Code API erişimi reddetti (HTTP 403); oturum yetkisiz."
        ))),
        _ => read_json(response, MAX_CLOUD_RESPONSE, "Cloud Code").map_err(CloudError::Other),
    }
}

fn probe_with_endpoints(
    client: &Client,
    cloud_base: &Url,
    aicode_base: Option<&Url>,
    token_url: &Url,
    root: &Path,
    version: &str,
    secret: &Secret,
) -> Result<(UserQuota, Option<Secret>)> {
    let info = TokenInfo::decode(secret.expose())?;
    let (mut access_token, refresh_token) = extract_tokens(secret)?;
    let mut rotated_secret: Option<Secret> = None;
    let mut refreshed = false;

    if needs_proactive_refresh(&info) && refresh_token.is_some() {
        let (new_access, new_secret) = refresh_access_token(client, token_url, root, secret)?;
        access_token = new_access;
        rotated_secret = Some(new_secret);
        refreshed = true;
    }

    let ua = user_agent(version);
    let load_body = json!({
        "metadata": {
            "ideType": "ANTIGRAVITY",
            "platform": cloud_platform(),
            "pluginType": "GEMINI",
            "ideName": "antigravity",
        }
    });

    let load_code_assist = match post_cloud(
        client,
        cloud_base,
        LOAD_CODE_ASSIST,
        &access_token,
        &ua,
        &load_body,
    ) {
        Ok(data) => data,
        Err(CloudError::Unauthorized) => {
            if !refreshed && refresh_token.is_some() {
                let (new_access, new_secret) =
                    refresh_access_token(client, token_url, root, secret)?;
                access_token = new_access;
                rotated_secret = Some(new_secret);
                match post_cloud(
                    client,
                    cloud_base,
                    LOAD_CODE_ASSIST,
                    &access_token,
                    &ua,
                    &load_body,
                ) {
                    Ok(data) => data,
                    Err(CloudError::Unauthorized) => {
                        bail!(
                            "Google Cloud Code API oturumu reddetti (HTTP 401); yeniden giriş yapın."
                        )
                    }
                    Err(CloudError::Other(err)) => return Err(err),
                }
            } else {
                bail!("Google Cloud Code API oturumu reddetti (HTTP 401); yeniden giriş yapın.")
            }
        }
        Err(CloudError::Other(err)) => return Err(err),
    };

    let project_body = match extract_project(&load_code_assist) {
        Some(project) => json!({ "project": project }),
        None => json!({}),
    };

    let available_models = match post_cloud(
        client,
        cloud_base,
        FETCH_AVAILABLE_MODELS,
        &access_token,
        &ua,
        &project_body,
    ) {
        Ok(data) => data,
        Err(CloudError::Unauthorized) => {
            bail!("Google Cloud Code API oturumu reddetti (HTTP 401); yeniden giriş yapın.")
        }
        Err(CloudError::Other(err)) => return Err(err),
    };

    let aicode_quota = aicode_base
        .and_then(|base| get_cloud(client, base, FETCH_QUOTA_STATUS, &access_token, &ua).ok())
        .filter(|value| !crate::parser::parse_quota_summary(value).is_empty());

    let quota_summary = aicode_quota.or_else(|| {
        post_cloud(
            client,
            cloud_base,
            RETRIEVE_QUOTA_SUMMARY,
            &access_token,
            &ua,
            &project_body,
        )
        .ok()
    });

    let mut quota = parse_cloud_quota(
        info.email.as_deref(),
        &load_code_assist,
        &available_models,
        quota_summary.as_ref(),
    );
    if quota.plan_id.is_none()
        && quota.plan_name.is_none()
        && let Some(base) = aicode_base
        && let Ok(user_info) = get_cloud(client, base, AICODE_USER_INFO, &access_token, &ua)
        && let Some(legacy_id) = user_info
            .pointer("/legacyTier/id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let is_consumer = load_code_assist
            .get("isWorkspaceUser")
            .and_then(Value::as_bool)
            == Some(false);
        let has_five_hour = quota.windows.iter().any(|w| {
            !w.disabled && w.kind == "five_hour" && !w.id.to_ascii_lowercase().starts_with("3p")
        });
        if legacy_id.eq_ignore_ascii_case("standard-tier") && is_consumer && has_five_hour {
            quota.plan_id = Some("g1-pro-tier".into());
            quota.plan_name = Some("Google AI Pro".into());
        } else {
            quota.plan_id = Some(legacy_id.to_owned());
        }
    }
    Ok((quota, rotated_secret))
}

pub(crate) fn probe_quota_for_secret(
    root: &Path,
    version: &str,
    secret: &Secret,
) -> Result<(UserQuota, Option<Secret>)> {
    let client = external_client()?;
    let cloud_base = Url::parse(CLOUD_CODE_BASE).expect("constant Cloud Code base URL");
    let aicode_base = Url::parse(AICODE_BASE).expect("constant AI Code base URL");
    let token_url = Url::parse(TOKEN_URL).expect("constant Google token URL");
    let (mut quota, rotated) = probe_with_endpoints(
        &client,
        &cloud_base,
        Some(&aicode_base),
        &token_url,
        root,
        version,
        secret,
    )?;
    if quota.windows.is_empty() {
        let effective_secret = rotated.as_ref().unwrap_or(secret);
        if let Ok(Some(agy_windows)) = super::agy_usage::probe_windows_via_agy(effective_secret) {
            // Doğrudan API pencere döndürmezse resmi agy CLI çıktısına düş.
            quota.windows = agy_windows;
            quota.recompute();
        }
    }
    Ok((quota, rotated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        io::{Read, Write},
        net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
        thread,
        time::{Duration, Instant},
    };

    fn test_client() -> Client {
        Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }

    fn accept(listener: &TcpListener) -> TcpStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    return stream;
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                _ => panic!("Sahte Cloud Code sunucusu bağlantı almadı."),
            }
        }
    }

    type RecordedRequest = (String, BTreeMap<String, String>, String);

    fn receive(stream: &mut TcpStream) -> RecordedRequest {
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut byte = [0];
        while !bytes.ends_with(b"\r\n\r\n") && bytes.len() <= 16_384 {
            stream.read_exact(&mut byte).unwrap();
            bytes.push(byte[0]);
        }
        let header = String::from_utf8(bytes).unwrap();
        let lines: Vec<_> = header.split("\r\n").collect();
        let headers: BTreeMap<_, _> = lines
            .iter()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        let size: usize = headers
            .get("content-length")
            .map(|s| s.parse().unwrap())
            .unwrap_or(0);
        assert!(size <= 65_536);
        let mut body = vec![0; size];
        stream.read_exact(&mut body).unwrap();
        (lines[0].into(), headers, String::from_utf8(body).unwrap())
    }

    fn reply(stream: &mut TcpStream, status: u16, value: &Value) {
        let body = value.to_string();
        write!(
            stream,
            "HTTP/1.1 {status} Reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    fn spawn_script(
        steps: Vec<(u16, Value)>,
    ) -> (SocketAddr, thread::JoinHandle<Vec<RecordedRequest>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let mut recorded = Vec::new();
            for (status, payload) in steps {
                let mut stream = accept(&listener);
                let req = receive(&mut stream);
                reply(&mut stream, status, &payload);
                recorded.push(req);
            }
            recorded
        });
        (addr, handle)
    }

    fn secret_with_expiry(access: &str, refresh: Option<&str>, expiry: &str) -> Secret {
        let mut token = serde_json::Map::new();
        token.insert("access_token".into(), json!(access));
        token.insert("token_type".into(), json!("Bearer"));
        token.insert("expiry".into(), json!(expiry));
        if let Some(refresh) = refresh {
            token.insert("refresh_token".into(), json!(refresh));
        }
        Secret::new(
            json!({
                "token": token,
                "auth_method": "consumer",
                "id_token_email": "alice@example.test",
                "custom_keep": "preserved"
            })
            .to_string(),
        )
    }

    #[test]
    fn parse_cloud_quota_extracts_tiers_models_windows_and_skips_internal() {
        let load = json!({
            "cloudaicompanionProject": "proj-1",
            "paidTier": { "id": "g1-pro-tier", "name": "Google AI Pro" }
        });
        let models = json!({
            "models": {
                "internal-debug": {
                    "displayName": "Internal Only",
                    "isInternal": true,
                    "quotaInfo": { "remainingFraction": 0.01 }
                },
                "gemini-2.5-pro": {
                    "displayName": "Gemini 2.5 Pro",
                    "quotaInfo": { "remainingFraction": 0.75, "resetTime": "2099-01-01T00:00:00Z" }
                },
                "claude-sonnet-4": {
                    "quotaInfo": { "remainingFraction": 0.25, "resetTime": "2099-01-01T00:00:00Z" }
                }
            }
        });
        let summary = json!({
            "buckets": [
                {
                    "bucketId": "5h_window",
                    "displayName": "5 saatlik pencere",
                    "remainingFraction": 0.6,
                    "resetTime": "2099-01-01T05:00:00Z"
                }
            ]
        });

        let quota = parse_cloud_quota(Some("alice@example.test"), &load, &models, Some(&summary));
        assert!(quota.ok);
        assert_eq!(quota.email.as_deref(), Some("alice@example.test"));
        assert_eq!(quota.source, "direct");
        assert_eq!(quota.plan_name.as_deref(), Some("Google AI Pro"));
        assert_eq!(quota.plan_id.as_deref(), Some("g1-pro-tier"));
        assert_eq!(quota.raw_model_count, 2);
        assert_eq!(quota.groups.len(), 2);
        assert_eq!(quota.groups[0].name, "claude-sonnet-4");
        assert_eq!(quota.groups[0].family, "claude");
        assert_eq!(quota.groups[0].remaining, Some(0.25));
        assert_eq!(quota.groups[1].name, "Gemini 2.5 Pro");
        assert_eq!(quota.groups[1].family, "gemini");
        assert_eq!(quota.worst_remaining, Some(0.25));
        assert_eq!(quota.windows.len(), 1);
        assert_eq!(quota.windows[0].kind, "five_hour");

        let no_email = parse_cloud_quota(None, &load, &models, None);
        assert!(!no_email.ok);
        assert!(no_email.error.is_some());
    }

    #[test]
    fn direct_probe_fetches_models_and_summary_with_object_project() {
        let root = tempfile::tempdir().unwrap();
        let (addr, server) = spawn_script(vec![
            (
                200,
                json!({
                    "cloudaicompanionProject": { "id": "proj-obj-42" },
                    "currentTier": { "id": "free-tier", "name": "Free" }
                }),
            ),
            (
                200,
                json!({
                    "models": {
                        "gemini-2.5-flash": {
                            "displayName": "Gemini 2.5 Flash",
                            "quotaInfo": { "remainingFraction": 0.9, "resetTime": "2099-01-01T00:00:00Z" }
                        }
                    }
                }),
            ),
            (
                200,
                json!({
                    "buckets": [
                        { "bucketId": "weekly", "displayName": "Haftalık", "remainingFraction": 0.8 }
                    ]
                }),
            ),
        ]);

        let cloud_base = Url::parse(&format!("http://{addr}")).unwrap();
        let token_url = Url::parse(&format!("http://{addr}/token")).unwrap();
        let secret = secret_with_expiry(
            "ya29.valid-token",
            Some("1//keep-me"),
            "2099-01-01T00:00:00Z",
        );

        let (quota, rotated) = probe_with_endpoints(
            &test_client(),
            &cloud_base,
            None,
            &token_url,
            root.path(),
            "2.36.0",
            &secret,
        )
        .unwrap();

        assert!(rotated.is_none());
        assert!(quota.ok);
        assert_eq!(quota.source, "direct");
        assert_eq!(quota.plan_name.as_deref(), Some("Free"));
        assert_eq!(quota.groups.len(), 1);
        assert_eq!(quota.windows.len(), 1);

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(
            requests[0]
                .0
                .starts_with("POST /v1internal:loadCodeAssist ")
        );
        assert_eq!(
            requests[0].1.get("authorization").map(String::as_str),
            Some("Bearer ya29.valid-token")
        );
        assert!(
            requests[0]
                .1
                .get("user-agent")
                .is_some_and(|ua| ua.starts_with("antigravity/2.36.0 "))
        );
        assert!(
            requests[1]
                .0
                .starts_with("POST /v1internal:fetchAvailableModels ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&requests[1].2).unwrap(),
            json!({ "project": "proj-obj-42" })
        );
        assert!(
            requests[2]
                .0
                .starts_with("POST /v1internal:retrieveUserQuotaSummary ")
        );
    }

    #[test]
    fn direct_probe_refreshes_on_401_and_preserves_refresh_token_and_metadata() {
        let root = tempfile::tempdir().unwrap();
        let (addr, server) = spawn_script(vec![
            (401, json!({ "error": "secret-token-ya29.never-leak" })),
            (
                200,
                json!({
                    "access_token": "ya29.refreshed-token",
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }),
            ),
            (
                200,
                json!({
                    "cloudaicompanionProject": "proj-99",
                    "currentTier": { "id": "pro", "name": "Pro" }
                }),
            ),
            (
                200,
                json!({
                    "models": {
                        "claude-opus": {
                            "displayName": "Claude Opus",
                            "quotaInfo": { "remainingFraction": 0.5 }
                        }
                    }
                }),
            ),
            // retrieveUserQuotaSummary fails (best-effort) -> should still succeed
            (500, json!({ "error": "summary unavailable" })),
        ]);

        let cloud_base = Url::parse(&format!("http://{addr}")).unwrap();
        let token_url = Url::parse(&format!("http://{addr}/token")).unwrap();
        let secret = secret_with_expiry(
            "ya29.stale-token",
            Some("1//original-refresh"),
            "2099-01-01T00:00:00Z",
        );

        let (quota, rotated) = probe_with_endpoints(
            &test_client(),
            &cloud_base,
            None,
            &token_url,
            root.path(),
            "2.36.0",
            &secret,
        )
        .unwrap();

        assert!(quota.ok);
        assert_eq!(quota.groups.len(), 1);
        assert!(quota.windows.is_empty());

        let rotated = rotated.expect("rotated secret expected");
        let rotated_json: Value = serde_json::from_str(rotated.expose()).unwrap();
        assert_eq!(
            rotated_json["token"]["access_token"],
            "ya29.refreshed-token"
        );
        assert_eq!(
            rotated_json["token"]["refresh_token"],
            "1//original-refresh"
        );
        assert_eq!(rotated_json["id_token_email"], "alice@example.test");
        assert_eq!(rotated_json["custom_keep"], "preserved");

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 5);
        assert!(requests[1].0.starts_with("POST /token "));
        assert!(requests[1].2.contains("grant_type=refresh_token"));
        assert_eq!(
            requests[2].1.get("authorization").map(String::as_str),
            Some("Bearer ya29.refreshed-token")
        );
    }

    #[test]
    fn direct_probe_proactively_refreshes_expired_token() {
        let root = tempfile::tempdir().unwrap();
        let (addr, server) = spawn_script(vec![
            (
                200,
                json!({
                    "access_token": "ya29.fresh-proactive",
                    "refresh_token": "1//rotated-refresh",
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }),
            ),
            (200, json!({ "cloudaicompanionProject": "" })),
            (200, json!({ "models": {} })),
            (200, json!({ "buckets": [] })),
        ]);

        let cloud_base = Url::parse(&format!("http://{addr}")).unwrap();
        let token_url = Url::parse(&format!("http://{addr}/token")).unwrap();
        let secret = secret_with_expiry(
            "ya29.expired",
            Some("1//old-refresh"),
            "2020-01-01T00:00:00Z",
        );

        let (quota, rotated) = probe_with_endpoints(
            &test_client(),
            &cloud_base,
            None,
            &token_url,
            root.path(),
            "2.36.0",
            &secret,
        )
        .unwrap();

        assert!(quota.ok);
        let rotated = rotated.expect("proactive refresh should return rotated secret");
        let rotated_json: Value = serde_json::from_str(rotated.expose()).unwrap();
        assert_eq!(
            rotated_json["token"]["access_token"],
            "ya29.fresh-proactive"
        );
        assert_eq!(rotated_json["token"]["refresh_token"], "1//rotated-refresh");

        let requests = server.join().unwrap();
        assert!(requests[0].0.starts_with("POST /token "));
        assert!(
            requests[1]
                .0
                .starts_with("POST /v1internal:loadCodeAssist ")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&requests[2].2).unwrap(),
            json!({})
        );
    }

    #[test]
    fn revoked_refresh_or_401_returns_redacted_login_error() {
        let root = tempfile::tempdir().unwrap();
        let (addr, server) = spawn_script(vec![
            (401, json!({ "error": "LEAK_BODY_1" })),
            (
                400,
                json!({ "error": "invalid_grant", "detail": "LEAK_BODY_2" }),
            ),
        ]);

        let cloud_base = Url::parse(&format!("http://{addr}")).unwrap();
        let token_url = Url::parse(&format!("http://{addr}/token")).unwrap();
        let secret = secret_with_expiry("ya29.bad", Some("1//revoked"), "2099-01-01T00:00:00Z");

        let err = probe_with_endpoints(
            &test_client(),
            &cloud_base,
            None,
            &token_url,
            root.path(),
            "2.36.0",
            &secret,
        )
        .unwrap_err()
        .to_string();

        assert!(err.contains("oturum"));
        assert!(!err.contains("LEAK_BODY_1"));
        assert!(!err.contains("LEAK_BODY_2"));
        assert!(!err.contains("ya29.bad"));
        assert!(!err.contains("1//revoked"));
        server.join().unwrap();
    }

    #[test]
    fn direct_probe_reads_aicode_fetch_quota_status_windows_and_uses_unified_client() {
        let root = tempfile::tempdir().unwrap();
        let (addr, server) = spawn_script(vec![
            (
                200,
                json!({
                    "access_token": "ya29.unified-fresh",
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }),
            ),
            (
                200,
                json!({
                    "cloudaicompanionProject": "aicode-consumers",
                    "paidTier": { "id": "g1-pro-tier", "name": "Google AI Pro" }
                }),
            ),
            (200, json!({ "models": {} })),
            (
                200,
                json!({
                    "quotaSummary": {
                        "groups": [
                            {
                                "displayName": "Gemini Models",
                                "buckets": [
                                    {
                                        "bucketId": "gemini-weekly",
                                        "displayName": "Weekly Limit Remaining",
                                        "refreshWindowLabel": "weekly",
                                        "remainingFraction": 0.82,
                                        "resetTime": "2099-01-07T00:00:00Z"
                                    },
                                    {
                                        "bucketId": "gemini-5h",
                                        "displayName": "Five Hour Limit Remaining",
                                        "refreshWindowLabel": "5h",
                                        "remainingFraction": 0.65,
                                        "resetTime": "2099-01-01T05:00:00Z"
                                    }
                                ]
                            }
                        ]
                    }
                }),
            ),
        ]);

        let base = Url::parse(&format!("http://{addr}")).unwrap();
        let token_url = Url::parse(&format!("http://{addr}/token")).unwrap();
        let secret = Secret::new(
            json!({
                "token": {
                    "access_token": "ya29.expired",
                    "refresh_token": "1//unified-refresh",
                    "expiry": "2020-01-01T00:00:00Z"
                },
                "auth_method": "consumer",
                "unified": true,
                "id_token_email": "unified@example.test"
            })
            .to_string(),
        );

        let (quota, rotated) = probe_with_endpoints(
            &test_client(),
            &base,
            Some(&base),
            &token_url,
            root.path(),
            "2.43.1",
            &secret,
        )
        .unwrap();

        assert!(rotated.is_some());
        assert_eq!(quota.windows.len(), 2);
        assert_eq!(quota.windows[0].id, "gemini-weekly");
        assert_eq!(quota.windows[0].kind, "weekly");
        assert_eq!(quota.windows[0].window, "weekly");
        assert_eq!(quota.windows[1].id, "gemini-5h");
        assert_eq!(quota.windows[1].kind, "five_hour");
        assert_eq!(quota.windows[1].window, "5h");

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(
            requests[0]
                .2
                .contains("884354919052-36trc1jjb3tguiac32ov6cod268c5blh")
        );
        assert!(requests[3].0.starts_with("GET /v1alpha:fetchQuotaStatus "));
    }

    #[test]
    fn parse_cloud_quota_infers_consumer_pro_from_unified_allowed_tiers_and_5h_window() {
        let load = json!({
            "allowedTiers": [
                { "id": "standard-tier", "name": "Antigravity", "isDefault": true }
            ],
            "isWorkspaceUser": false
        });
        let models = json!({ "models": {} });
        let summary = json!({
            "quotaSummary": {
                "groups": [
                    {
                        "displayName": "Gemini Models",
                        "buckets": [
                            { "bucketId": "gemini-5h", "refreshWindowLabel": "5h", "remainingFraction": 1.0 },
                            { "bucketId": "gemini-weekly", "refreshWindowLabel": "weekly", "remainingFraction": 1.0 }
                        ]
                    }
                ]
            }
        });
        let quota = parse_cloud_quota(Some("unified@example.test"), &load, &models, Some(&summary));
        assert_eq!(quota.plan_id.as_deref(), Some("g1-pro-tier"));
        assert_eq!(quota.plan_name.as_deref(), Some("Google AI Pro"));
    }
}
