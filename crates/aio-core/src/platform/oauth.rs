//! Tek loopback dinleyicili, S256 PKCE korumalı Google authorization-code OAuth.
//! İptal sonrasında bağımsız callback thread'i kalmaz. Sağlayıcı yanıtları,
//! authorization code, callback sorguları ve sır içeren URL'ler raporlanmaz.
use super::{
    credentials::SensitiveJson,
    oauth_client::OAuthClient,
    rpc::{external_client, read_json},
};
use crate::Secret;
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{Duration as ChronoDuration, Utc};
use rand::RngCore;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
pub const CALLBACK_PATH: &str = "/auth/callback";
pub const MAX_CALLBACK: usize = 8192;
pub const SCOPES: &str = "openid email profile https://www.googleapis.com/auth/cloud-platform https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/userinfo.profile https://www.googleapis.com/auth/cclog https://www.googleapis.com/auth/experimentsandconfigs https://www.googleapis.com/auth/aicode";

pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}
fn random_token(bytes: usize) -> String {
    let mut value = Zeroizing::new(vec![0u8; bytes]);
    rand::rngs::OsRng.fill_bytes(&mut value);
    URL_SAFE_NO_PAD.encode(&*value)
}

pub fn constant_time_state(expected: &str, received: &str) -> bool {
    // Rastgele state sabit uzunluktadır; karşılaştırma eşleşen öneklere bağlı olamaz.
    // Büyük girdiler bu sabit iş döngüsünden önce reddedilmelidir.
    let mut difference = expected.len() ^ received.len();
    for (index, byte) in expected.as_bytes().iter().enumerate() {
        difference |= usize::from(*byte ^ received.as_bytes().get(index).copied().unwrap_or(0));
    }
    difference == 0
}

pub enum CallbackDecision {
    Ignore(u16),
    Authorized(Secret),
    Denied,
}

/// Yanlış state/Host ve ilgisiz istekler akışı sonlandıramaz.
/// Yalnız origin-form GET, tek kesin Host ve tek state/code çifti kabul edilir.
pub fn parse_callback(request: &str, port: u16, state: &str) -> CallbackDecision {
    if request.len() > MAX_CALLBACK || !request.ends_with("\r\n\r\n") || request.contains('\0') {
        return CallbackDecision::Ignore(400);
    }
    let mut lines = request.split("\r\n");
    let Some(line) = lines.next() else {
        return CallbackDecision::Ignore(400);
    };
    let parts: Vec<_> = line.split_ascii_whitespace().collect();
    if parts.len() != 3 || parts[0] != "GET" || !matches!(parts[2], "HTTP/1.1" | "HTTP/1.0") {
        return CallbackDecision::Ignore(405);
    }
    let mut host = None;
    for line in lines.take_while(|l| !l.is_empty()) {
        if line.starts_with([' ', '\t']) {
            return CallbackDecision::Ignore(400);
        }
        let Some((name, value)) = line.split_once(':') else {
            return CallbackDecision::Ignore(400);
        };
        if name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                return CallbackDecision::Ignore(400);
            }
            host = Some(value.trim());
        }
        if name.eq_ignore_ascii_case("transfer-encoding")
            || (name.eq_ignore_ascii_case("content-length") && value.trim() != "0")
        {
            return CallbackDecision::Ignore(400);
        }
    }
    if host != Some(format!("127.0.0.1:{port}").as_str()) {
        return CallbackDecision::Ignore(400);
    }
    let target = parts[1];
    if !target.starts_with('/')
        || target.starts_with("//")
        || target.contains('#')
        || target.contains('\\')
    {
        return CallbackDecision::Ignore(400);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path == "/favicon.ico" {
        return CallbackDecision::Ignore(204);
    }
    if path != CALLBACK_PATH {
        return CallbackDecision::Ignore(404);
    }
    let mut received_state = None;
    let mut code = None;
    let mut error = None;
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()).take(64) {
        let slot = match name.as_ref() {
            "state" => &mut received_state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if slot.is_some() {
            return CallbackDecision::Ignore(400);
        }
        *slot = Some(Zeroizing::new(value.into_owned()));
    }
    let Some(received_state) = received_state else {
        return CallbackDecision::Ignore(400);
    };
    if received_state.len() > 128 || !constant_time_state(state, &received_state) {
        return CallbackDecision::Ignore(400);
    }
    if error.is_some() {
        if code.is_some() {
            return CallbackDecision::Ignore(400);
        }
        return CallbackDecision::Denied;
    }
    let Some(code) = code else {
        return CallbackDecision::Ignore(400);
    };
    if code.is_empty() || code.len() > 4096 || code.chars().any(char::is_control) {
        return CallbackDecision::Ignore(400);
    }
    CallbackDecision::Authorized(Secret::new(code.as_str()))
}

struct OAuthProvider {
    http: reqwest::blocking::Client,
    token_url: Url,
    userinfo_url: Url,
}

impl OAuthProvider {
    fn google() -> Result<Self> {
        Ok(Self {
            http: external_client()?,
            token_url: Url::parse(TOKEN_URL).expect("constant Google token URL"),
            userinfo_url: Url::parse(USERINFO_URL).expect("constant Google userinfo URL"),
        })
    }
}

fn take_string(value: &mut Value, key: &str) -> Result<Zeroizing<String>> {
    match value.get_mut(key).map(Value::take) {
        Some(Value::String(value)) => Ok(Zeroizing::new(value)),
        _ => bail!("OAuth yanıtında/yapılandırmasında gerekli metin alanı yok."),
    }
}
fn erase_json(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Object(fields) => fields.values_mut().for_each(erase_json),
        Value::Array(values) => values.iter_mut().for_each(erase_json),
        _ => (),
    }
}

/// Dinleyici akışa aittir; ikinci bind ve port rezervasyonu yarışı olamaz.
pub struct OAuthFlow {
    listener: Option<TcpListener>,
    client: OAuthClient,
    provider: OAuthProvider,
    verifier: Secret,
    state: Secret,
    redirect_uri: String,
    auth_url: String,
    cancel: Arc<AtomicBool>,
    external_cancel: Option<crate::Cancellation>,
    deadline: Instant,
    consumed: bool,
}
impl OAuthFlow {
    pub fn bind(root: &Path, timeout: Duration) -> Result<Self> {
        let client = OAuthClient::read(root)?;
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .context("OAuth loopback dinleyicisi açılamadı.")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let verifier = Secret::new(random_token(64));
        let state = Secret::new(random_token(32));
        let mut auth = Url::parse(AUTH_URL).expect("constant Google authorization URL");
        auth.query_pairs_mut().extend_pairs([
            ("access_type", "offline"),
            ("client_id", &client.id),
            ("code_challenge", &pkce_challenge(verifier.expose())),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account consent"),
            ("redirect_uri", &redirect_uri),
            ("response_type", "code"),
            ("scope", SCOPES),
            ("state", state.expose()),
            ("include_granted_scopes", "true"),
        ]);
        Ok(Self {
            listener: Some(listener),
            client,
            provider: OAuthProvider::google()?,
            verifier,
            state,
            redirect_uri,
            auth_url: auth.into(),
            cancel: Arc::new(AtomicBool::new(false)),
            external_cancel: None,
            deadline: Instant::now() + timeout.min(Duration::from_secs(600)),
            consumed: false,
        })
    }
    pub fn authorization_url(&self) -> &str {
        &self.auth_url
    }
    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
    pub fn with_cancellation(mut self, cancellation: crate::Cancellation) -> Self {
        self.external_cancel = Some(cancellation);
        self
    }
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
            || self
                .external_cancel
                .as_ref()
                .is_some_and(crate::Cancellation::is_cancelled)
    }
    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.listener
            .as_ref()
            .context("OAuth akışı kapatıldı.")?
            .local_addr()
            .context("OAuth portu okunamadı.")
    }
    pub fn wait(&mut self) -> Result<Secret> {
        if self.consumed {
            bail!("OAuth callback daha önce kullanıldı.");
        }
        let port = self.local_addr()?.port();
        loop {
            if self.is_cancelled() {
                self.listener.take();
                return Err(crate::Cancelled.into());
            }
            if Instant::now() >= self.deadline {
                self.listener.take();
                bail!("OAuth girişi zaman aşımına uğradı.");
            }
            let accepted = self
                .listener
                .as_ref()
                .context("OAuth dinleyicisi kapalı.")?
                .accept();
            match accepted {
                Ok((mut stream, peer)) => {
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    let remaining = self
                        .deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_secs(2));
                    if remaining.is_zero() {
                        continue;
                    }
                    stream.set_read_timeout(Some(remaining))?;
                    stream.set_write_timeout(Some(remaining))?;
                    let request = read_request(&mut stream, Instant::now() + remaining, || {
                        self.is_cancelled()
                    });
                    let decision = request
                        .as_deref()
                        .map(|s| parse_callback(s, port, self.state.expose()))
                        .unwrap_or(CallbackDecision::Ignore(400));
                    match decision {
                        CallbackDecision::Ignore(status) => {
                            respond(&mut stream, status, "Bu istek OAuth girişini tamamlamaz.")
                        }
                        CallbackDecision::Denied => {
                            self.consumed = true;
                            self.listener.take();
                            respond(
                                &mut stream,
                                400,
                                "Giriş iptal edildi. Bu sekmeyi kapatabilirsiniz.",
                            );
                            return Err(crate::Cancelled.into());
                        }
                        CallbackDecision::Authorized(code) => {
                            self.consumed = true;
                            // Tek kullanımlık code takasından önce yeni bağlantılar kapanmalıdır.
                            self.listener.take();
                            let result = self.exchange(&code);
                            if result.is_ok() {
                                respond(
                                    &mut stream,
                                    200,
                                    "Giriş tamamlandı. Bu sekmeyi kapatabilirsiniz.",
                                );
                            } else {
                                respond(
                                    &mut stream,
                                    400,
                                    "Giriş tamamlanamadı. Uygulamadaki durumu kontrol edin.",
                                );
                            }
                            return result;
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(30))
                }
                Err(_) => {
                    self.listener.take();
                    bail!("OAuth callback bağlantısı kabul edilemedi.");
                }
            }
        }
    }
    fn exchange(&self, code: &Secret) -> Result<Secret> {
        if self.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        let client = &self.provider.http;
        let response = client
            .post(self.provider.token_url.clone())
            .form(&[
                ("client_id", self.client.id.as_str()),
                ("client_secret", self.client.secret.expose()),
                ("code", code.expose()),
                ("code_verifier", self.verifier.expose()),
                ("grant_type", "authorization_code"),
                ("redirect_uri", self.redirect_uri.as_str()),
            ])
            .send()
            .map_err(|_| {
                anyhow::anyhow!("Google token isteği başarısız; ağ/TLS bağlantısını kontrol edin.")
            })?;
        if !response.status().is_success() {
            bail!(
                "Google token HTTP {} döndürdü; sağlayıcı yanıtı gizlendi.",
                response.status().as_u16()
            );
        }
        let mut value = SensitiveJson(read_json(response, 65536, "Google")?);
        let access = take_string(&mut value, "access_token")?;
        let refresh = take_string(&mut value, "refresh_token")?;
        let expires = value.get("expires_in").and_then(Value::as_i64);
        let token_type = value
            .get("token_type")
            .and_then(Value::as_str)
            .unwrap_or("Bearer");
        let valid = !access.is_empty()
            && !refresh.is_empty()
            && access.len() <= 16384
            && refresh.len() <= 16384
            && !access.chars().any(char::is_control)
            && !refresh.chars().any(char::is_control)
            && token_type.eq_ignore_ascii_case("Bearer")
            && expires.is_some_and(|e| (1..=86400).contains(&e));
        erase_json(&mut value);
        if !valid {
            bail!("Google token yanıtının zorunlu alanları eksik veya desteklenmeyen biçimde.");
        }
        if self.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        // Access token sorguya konamaz; doğrulanmamış JWT claim'lerine güvenilemez.
        let response = client
            .get(self.provider.userinfo_url.clone())
            .bearer_auth(access.as_str())
            .send()
            .map_err(|_| anyhow::anyhow!("Google hesap kimliği TLS üzerinden okunamadı."))?;
        if !response.status().is_success() {
            bail!(
                "Google hesap kimliği HTTP {} döndürdü.",
                response.status().as_u16()
            );
        }
        let mut info = SensitiveJson(read_json(response, 65536, "Google")?);
        let verified = info.get("verified_email").and_then(Value::as_bool) == Some(true);
        let email = take_string(&mut info, "email")?;
        erase_json(&mut info);
        if !verified
            || email.is_empty()
            || email.len() > 320
            || !email.contains('@')
            || email.chars().any(char::is_control)
        {
            bail!("Google doğrulanmış hesap e-postası döndürmedi.");
        }
        if self.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        build_secret(&access, &refresh, expires.unwrap_or(0), &email)
    }
}
impl Drop for OAuthFlow {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.listener.take();
        self.auth_url.zeroize();
    }
}

pub fn build_secret(access: &str, refresh: &str, expires: i64, email: &str) -> Result<Secret> {
    if access.is_empty()
        || refresh.is_empty()
        || !(1..=86400).contains(&expires)
        || email.is_empty()
    {
        bail!("OAuth kaydı için zorunlu alanlar geçersiz.");
    }
    let mut value = json!({
        "token": {"access_token": access, "token_type":"Bearer", "refresh_token": refresh,
            "expiry": (Utc::now() + ChronoDuration::seconds(expires)).to_rfc3339(), "expires_in": expires},
        "auth_method":"consumer", "id_token_email":email,
    });
    let raw = Zeroizing::new(
        serde_json::to_string(&value)
            .map_err(|_| anyhow::anyhow!("OAuth kaydı oluşturulamadı."))?,
    );
    erase_json(&mut value);
    Ok(Secret::new(raw.as_str()))
}

fn read_request(
    stream: &mut TcpStream,
    deadline: Instant,
    is_cancelled: impl Fn() -> bool,
) -> Option<Zeroizing<String>> {
    let mut bytes = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0u8; 512]);
    while bytes.len() <= MAX_CALLBACK {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if is_cancelled() || remaining.is_zero() {
            return None;
        }
        // Bayt damlatan yerel istemci callback süresini uzatamaz.
        stream
            .set_read_timeout(Some(remaining.min(Duration::from_millis(100))))
            .ok()?;
        let count = match stream.read(&mut *chunk) {
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return None,
        };
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..count]);
        chunk.zeroize();
        if bytes.ends_with(b"\r\n\r\n") {
            if bytes.len() > MAX_CALLBACK {
                return None;
            }
            return String::from_utf8(bytes.to_vec()).ok().map(Zeroizing::new);
        }
    }
    None
}
fn respond(stream: &mut TcpStream, status: u16, message: &str) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Bad Request",
    };
    let body = if status == 204 { "" } else { message };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}

pub(crate) fn login(
    root: &Path,
    publish: &mut dyn FnMut(&str),
    cancellation: &crate::Cancellation,
) -> Result<Secret> {
    cancellation.check()?;
    let mut flow =
        OAuthFlow::bind(root, Duration::from_secs(300))?.with_cancellation(cancellation.clone());
    cancellation.check()?;
    publish(flow.authorization_url());
    // URL token değil PKCE state içerir; shell yorumlaması olmadan tek argümandır.
    // Tarayıcı başlatılamadığında adres elle açılabilir.
    let _ = open::that(flow.authorization_url());
    flow.wait()
}

#[cfg(test)]
#[path = "oauth_flow_tests.rs"]
mod flow_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn local_flow() -> OAuthFlow {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        OAuthFlow {
            listener: Some(listener),
            client: OAuthClient::builtin(),
            provider: OAuthProvider::google().unwrap(),
            verifier: Secret::new("test"),
            state: Secret::new("test"),
            redirect_uri: String::new(),
            auth_url: AUTH_URL.into(),
            cancel: Arc::new(AtomicBool::new(false)),
            external_cancel: None,
            deadline: Instant::now() + Duration::from_secs(5),
            consumed: false,
        }
    }

    #[test]
    fn flow_drop_never_cancels_the_external_service() {
        let cancellation = crate::Cancellation::default();
        let flow = local_flow().with_cancellation(cancellation.clone());
        let own = flow.cancellation();
        drop(flow);
        assert!(own.load(Ordering::Acquire));
        assert!(!cancellation.is_cancelled());
    }

    #[test]
    fn external_cancellation_closes_callback_listener() {
        let cancellation = crate::Cancellation::default();
        let mut flow = local_flow().with_cancellation(cancellation.clone());
        let address = flow.local_addr().unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            started_tx.send(()).unwrap();
            let error = flow.wait().unwrap_err();
            assert!(flow.listener.is_none());
            error
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancellation.cancel();
        let error = worker.join().unwrap();
        assert!(error.to_string().contains("iptal"));
        assert!(TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_err());
    }

    #[test]
    fn slow_callback_cannot_extend_absolute_request_deadline() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let writer = thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            for _ in 0..30 {
                if stream.write_all(b"G").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        let (mut stream, _) = listener.accept().unwrap();
        let started = Instant::now();
        assert!(
            read_request(&mut stream, started + Duration::from_millis(150), || false).is_none()
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(stream);
        writer.join().unwrap();
    }

    #[test]
    fn rfc7636_s256_vector() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
    fn callback(target: &str, host: &str) -> String {
        format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n")
    }
    #[test]
    fn callback_path_host_and_state_are_exact() {
        let good = callback("/auth/callback?state=expected&code=good", "127.0.0.1:2345");
        assert!(matches!(
            parse_callback(&good, 2345, "expected"),
            CallbackDecision::Authorized(_)
        ));
        for target in [
            "/favicon.ico",
            "/wrong?state=expected&code=good",
            "/auth/callback?state=wrong&code=good",
            "/auth/callback?state=expected&state=expected&code=good",
            "/auth/callback?state=expected&code=one&code=two",
            "/auth/callback?state=expected&code=good&error=bad",
            "http://evil.test/auth/callback?state=expected&code=good",
        ] {
            assert!(matches!(
                parse_callback(&callback(target, "127.0.0.1:2345"), 2345, "expected"),
                CallbackDecision::Ignore(_)
            ));
        }
        assert!(matches!(
            parse_callback(
                &callback("/auth/callback?state=expected&code=good", "localhost:2345"),
                2345,
                "expected"
            ),
            CallbackDecision::Ignore(_)
        ));
        assert!(matches!(
            parse_callback(
                &callback(
                    "/auth/callback?state=expected&error=access_denied",
                    "127.0.0.1:2345"
                ),
                2345,
                "expected"
            ),
            CallbackDecision::Denied
        ));
    }
    #[test]
    fn callback_bound_and_duplicate_host() {
        let request = callback(
            &format!("/auth/callback?state=s&code={}", "x".repeat(MAX_CALLBACK)),
            "127.0.0.1:2345",
        );
        assert!(matches!(
            parse_callback(&request, 2345, "s"),
            CallbackDecision::Ignore(400)
        ));
        let request = "GET /auth/callback?state=s&code=a HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nHost: evil.test\r\n\r\n";
        assert!(matches!(
            parse_callback(request, 2345, "s"),
            CallbackDecision::Ignore(400)
        ));
    }
    #[test]
    fn state_compare_and_secret_shape() {
        assert!(constant_time_state("abcd", "abcd"));
        for bad in ["", "abc", "abcde", "abce", "xbcdf"] {
            assert!(!constant_time_state("abcd", bad));
        }
        let secret = build_secret("access", "refresh", 3600, "a@example.test").unwrap();
        assert_eq!(
            crate::util::TokenInfo::decode(secret.expose())
                .unwrap()
                .email
                .as_deref(),
            Some("a@example.test")
        );
        let value: Value = serde_json::from_str(secret.expose()).unwrap();
        assert_eq!(value["token"]["access_token"], "access");
        assert_eq!(value["token"]["refresh_token"], "refresh");
        assert!(value.get("access_token").is_none());
        assert!(value.get("writer_id").is_none());
        assert!(build_secret("", "refresh", 3600, "a@example.test").is_err());
    }
}
