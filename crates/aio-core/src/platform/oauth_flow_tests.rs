use super::*;
use std::{collections::BTreeMap, sync::mpsc};

fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5))
            }
            _ => panic!("Sahte OAuth sağlayıcısı bağlantı almadı."),
        }
    }
}

fn response(stream: &mut TcpStream, status: u16, value: &Value) {
    let body = value.to_string();
    write!(stream, "HTTP/1.1 {status} Reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

fn receive(stream: &mut TcpStream) -> (String, BTreeMap<String, String>, String) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut byte = [0];
    while !bytes.ends_with(b"\r\n\r\n") && bytes.len() <= 8192 {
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
    assert!(size <= 16384);
    let mut body = vec![0; size];
    stream.read_exact(&mut body).unwrap();
    (lines[0].into(), headers, String::from_utf8(body).unwrap())
}

fn callback_request(address: SocketAddr, target: &str) -> String {
    let mut browser = TcpStream::connect(address).unwrap();
    browser
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        browser,
        "GET {target} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut reply = String::new();
    browser.read_to_string(&mut reply).unwrap();
    reply
}

fn provider(address: SocketAddr) -> OAuthProvider {
    OAuthProvider {
        http: reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap(),
        token_url: Url::parse(&format!("http://{address}/token")).unwrap(),
        userinfo_url: Url::parse(&format!("http://{address}/userinfo")).unwrap(),
    }
}

struct LoginBackend {
    original: Secret,
    vault: parking_lot::Mutex<BTreeMap<String, Secret>>,
    root: std::path::PathBuf,
    provider: SocketAddr,
    authorization: mpsc::Sender<String>,
}

impl crate::Backend for LoginBackend {
    fn read_live(&self) -> Result<Option<Secret>> {
        Ok(Some(self.original.clone()))
    }
    fn write_live(&self, _: Option<&Secret>) -> Result<()> {
        bail!("Hesap ekleme canlı kayda yazamaz.")
    }
    fn read_vault(&self, name: &str) -> Result<Option<Secret>> {
        Ok(self.vault.lock().get(name).cloned())
    }
    fn write_vault(&self, name: &str, secret: &Secret) -> Result<()> {
        self.vault.lock().insert(name.into(), secret.clone());
        Ok(())
    }
    fn delete_vault(&self, name: &str) -> Result<()> {
        self.vault.lock().remove(name);
        Ok(())
    }
    fn app_info(&self) -> Result<crate::AppInfo> {
        Ok(crate::AppInfo {
            installed: true,
            running: true,
            ..Default::default()
        })
    }
    fn stop_app(&self, _: bool) -> Result<crate::StopResult> {
        bail!("Giriş uygulamayı kapatamaz.")
    }
    fn start_app(&self) -> Result<()> {
        bail!("Giriş uygulamayı yeniden başlatamaz.")
    }
    fn probe_quota(&self) -> Result<crate::UserQuota> {
        bail!("Giriş testi kota sorgulamaz.")
    }
    fn login_cancellable(
        &self,
        publish: &mut dyn FnMut(&str),
        cancellation: &crate::Cancellation,
    ) -> Result<Secret> {
        let mut flow = OAuthFlow::bind(&self.root, Duration::from_secs(10))?
            .with_cancellation(cancellation.clone());
        flow.provider = provider(self.provider);
        publish(flow.authorization_url());
        self.authorization
            .send(flow.authorization_url().into())
            .unwrap();
        flow.wait()
    }
}

#[test]
fn complete_http_oauth_login_creates_profile_and_never_changes_the_live_session() {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    let backend = Arc::new(LoginBackend {
        original: build_secret(
            "ORIGINAL_ACCESS",
            "ORIGINAL_REFRESH",
            3600,
            "old@example.test",
        )
        .unwrap(),
        vault: Default::default(),
        root: root.path().to_path_buf(),
        provider: address,
        authorization: tx,
    });
    let original = backend.original.expose().to_owned();
    let storage = crate::Storage::new(root.path().join("aio")).unwrap();
    let service = crate::Service::new(storage.clone(), backend.clone()).unwrap();
    service.bootstrap().unwrap();
    let google = thread::spawn(move || {
        let mut stream = accept(&listener);
        let (line, _, _) = receive(&mut stream);
        assert_eq!(line, "POST /token HTTP/1.1");
        response(
            &mut stream,
            200,
            &json!({"access_token":"FLOW_ACCESS","refresh_token":"FLOW_REFRESH","expires_in":3600,"token_type":"Bearer"}),
        );
        let mut stream = accept(&listener);
        receive(&mut stream);
        response(
            &mut stream,
            200,
            &json!({"email":"new@example.test","verified_email":true}),
        );
    });
    let login = service.clone();
    let worker = thread::spawn(move || login.login());
    let authorization = Url::parse(&rx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
    let query: BTreeMap<String, String> = authorization
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let redirect = Url::parse(&query["redirect_uri"]).unwrap();
    let callback_address: SocketAddr = format!("127.0.0.1:{}", redirect.port().unwrap())
        .parse()
        .unwrap();
    let reply = callback_request(
        callback_address,
        &format!("/auth/callback?state={}&code=flow-code", query["state"]),
    );
    assert!(reply.starts_with("HTTP/1.1 200"));
    let captured = worker.join().unwrap().unwrap();
    google.join().unwrap();
    assert_eq!(captured.profile.email, "new@example.test");
    assert_eq!(backend.original.expose(), original);
    let state = storage.load_state().unwrap();
    assert_eq!(state.active.as_deref(), Some("main"));
    assert_eq!(state.profiles.len(), 2);
    assert!(backend.vault.lock().contains_key(&captured.profile.name));
    let saved = serde_json::to_string(&state).unwrap();
    assert!(!saved.contains("FLOW_ACCESS"));
    assert!(!saved.contains("FLOW_REFRESH"));
    let status = service.snapshot().unwrap().login;
    assert_eq!(status.status, "success");
    assert!(!status.running);
    assert!(status.auth_url.is_none());
    assert!(!root.path().join("oauth-client.local.json").exists());
}

#[test]
fn complete_browser_callback_pkce_exchange_and_verified_identity_without_configuration() {
    let root = tempfile::tempdir().unwrap();
    let mut flow = OAuthFlow::bind(root.path(), Duration::from_secs(10)).unwrap();
    let address = flow.local_addr().unwrap();
    let auth = Url::parse(flow.authorization_url()).unwrap();
    let query: BTreeMap<String, String> = auth
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(auth.host_str(), Some("accounts.google.com"));
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["access_type"], "offline");
    assert_eq!(
        query["redirect_uri"],
        format!("http://{address}{CALLBACK_PATH}")
    );
    assert!(!root.path().join("oauth-client.local.json").exists());
    let challenge = query["code_challenge"].clone();
    let state = query["state"].clone();
    let id = query["client_id"].clone();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    flow.provider = provider(listener.local_addr().unwrap());
    let fake_google = thread::spawn(move || {
        let mut stream = accept(&listener);
        let (line, _, body) = receive(&mut stream);
        assert_eq!(line, "POST /token HTTP/1.1");
        let form: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(form["code"], "test-authorized-code");
        assert_eq!(form["client_id"], id);
        assert!(!form["client_secret"].is_empty());
        assert_eq!(form["grant_type"], "authorization_code");
        assert_eq!(pkce_challenge(&form["code_verifier"]), challenge);
        assert_eq!(
            form["redirect_uri"],
            format!("http://{address}{CALLBACK_PATH}")
        );
        response(
            &mut stream,
            200,
            &json!({"access_token":"TEST_ACCESS","refresh_token":"TEST_REFRESH","expires_in":3600,"token_type":"Bearer"}),
        );
        let mut stream = accept(&listener);
        let (line, headers, _) = receive(&mut stream);
        assert_eq!(line, "GET /userinfo HTTP/1.1");
        assert_eq!(headers["authorization"], "Bearer TEST_ACCESS");
        assert!(!line.contains("TEST_ACCESS"));
        response(
            &mut stream,
            200,
            &json!({"email":"new@example.test","verified_email":true}),
        );
    });
    let worker = thread::spawn(move || flow.wait());
    let wrong = callback_request(
        address,
        "/auth/callback?state=wrong&code=test-authorized-code",
    );
    assert!(wrong.starts_with("HTTP/1.1 400"));
    let reply = callback_request(
        address,
        &format!("/auth/callback?state={state}&code=test-authorized-code"),
    );
    let secret = worker.join().unwrap().unwrap();
    fake_google.join().unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"));
    assert!(!reply.contains("TEST_ACCESS"));
    assert!(!reply.contains("TEST_REFRESH"));
    let info = crate::util::TokenInfo::decode(secret.expose()).unwrap();
    assert_eq!(info.email.as_deref(), Some("new@example.test"));
    assert!(info.has_refresh_token);
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_err());
}

#[test]
fn unverified_google_identity_is_rejected_after_code_exchange() {
    let root = tempfile::tempdir().unwrap();
    let mut flow = OAuthFlow::bind(root.path(), Duration::from_secs(10)).unwrap();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    flow.provider = provider(listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut stream = accept(&listener);
        receive(&mut stream);
        response(
            &mut stream,
            200,
            &json!({"access_token":"TEST_ACCESS","refresh_token":"TEST_REFRESH","expires_in":3600}),
        );
        let mut stream = accept(&listener);
        receive(&mut stream);
        response(
            &mut stream,
            200,
            &json!({"email":"new@example.test","verified_email":false}),
        );
    });
    let error = flow.exchange(&Secret::new("test-code")).unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("doğrulanmış"));
    assert!(!error.to_string().contains("TEST_ACCESS"));
}

#[test]
fn google_user_denial_is_a_cancelled_login_not_an_authentication_failure() {
    let root = tempfile::tempdir().unwrap();
    let mut flow = OAuthFlow::bind(root.path(), Duration::from_secs(5)).unwrap();
    let address = flow.local_addr().unwrap();
    let query: BTreeMap<String, String> = Url::parse(flow.authorization_url())
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let state = query["state"].clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || tx.send(flow.wait()).unwrap());
    let reply = callback_request(
        address,
        &format!("/auth/callback?state={state}&error=access_denied"),
    );
    assert!(reply.starts_with("HTTP/1.1 400"));
    assert!(
        rx.recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap_err()
            .is::<crate::Cancelled>()
    );
    worker.join().unwrap();
}
