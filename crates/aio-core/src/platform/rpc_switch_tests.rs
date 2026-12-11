use super::*;
use std::{
    collections::BTreeMap,
    io::Write,
    net::{TcpListener, TcpStream},
    thread,
};

fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            _ => panic!("Sahte language_server bağlantı almadı."),
        }
    }
}

fn receive(stream: &mut TcpStream) -> (String, Value) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut byte = [0];
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 8192);
        stream.read_exact(&mut byte).unwrap();
        bytes.push(byte[0]);
    }
    let header = String::from_utf8(bytes).unwrap();
    let lines: Vec<_> = header.split("\r\n").collect();
    let headers: BTreeMap<_, _> = lines
        .iter()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    assert_eq!(headers["x-codeium-csrf-token"], "fixture-csrf");
    assert_eq!(headers["connect-protocol-version"], "1");
    let size: usize = headers["content-length"].parse().unwrap();
    assert!(size <= 16384);
    let mut body = vec![0; size];
    stream.read_exact(&mut body).unwrap();
    (lines[0].into(), serde_json::from_slice(&body).unwrap())
}

fn server(replies: Vec<(&'static str, Value)>) -> (LocalRpc, thread::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        for (method, value) in replies {
            let mut stream = accept(&listener);
            let (line, body) = receive(&mut stream);
            assert_eq!(line, format!("POST {SERVICE}{method} HTTP/1.1"));
            if method == AUTH_STATUS {
                assert_eq!(body, json!({}));
            } else if method == QUOTA_SUMMARY {
                assert_eq!(body, json!({"forceRefresh": true}));
            } else {
                assert_eq!(body["metadata"]["ideName"], "antigravity");
            }
            let body = value.to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (
        LocalRpc::new(
            LocalEndpoint::parse(&format!("http://{address}")).unwrap(),
            Secret::new("fixture-csrf"),
            Duration::from_secs(3),
        )
        .unwrap(),
        worker,
    )
}

fn status() -> Value {
    json!({"userStatus":{"email":"target@example.test","name":"Deneme"}})
}

#[test]
fn switch_validates_native_auth_before_reading_the_target_identity() {
    let (rpc, worker) = server(vec![
        (AUTH_STATUS, json!({"authResult":{"hasValidAuth":true}})),
        (USER_STATUS, status()),
    ]);
    let value = probe_status(&rpc, ProbePurpose::Switch).unwrap();
    worker.join().unwrap();
    assert_eq!(value["userStatus"]["email"], "target@example.test");
}

#[test]
fn quota_success_cannot_replace_a_missing_invalid_or_ineligible_session() {
    for (value, terminal) in [
        (json!({}), false),
        (json!({"authResult":{}}), false),
        (json!({"authResult":{"hasValidAuth":false}}), false),
        (
            json!({"authResult":{"hasValidAuth":true,"ineligible":{"uiMessage":"Hesap uygun değil."}}}),
            true,
        ),
    ] {
        let (rpc, worker) = server(vec![(AUTH_STATUS, value)]);
        let error = probe_status(&rpc, ProbePurpose::Switch).unwrap_err();
        worker.join().unwrap();
        let failure = error.downcast_ref::<SwitchAuthentication>().unwrap();
        assert_eq!(failure.terminal, terminal);
        assert!(failure.message.contains("yeni Google girişi başlatılmadı"));
    }
}

#[test]
fn restoring_session_can_be_retried_without_login_or_token_import_rpc() {
    let (rpc, worker) = server(vec![
        (AUTH_STATUS, json!({"authResult":{"hasValidAuth":false}})),
        (AUTH_STATUS, json!({"authResult":{"hasValidAuth":true}})),
        (USER_STATUS, status()),
    ]);
    assert!(probe_status(&rpc, ProbePurpose::Switch).is_err());
    assert!(probe_status(&rpc, ProbePurpose::Switch).is_ok());
    worker.join().unwrap();
}

#[test]
fn ordinary_quota_read_does_not_change_authentication_policy() {
    let (rpc, worker) = server(vec![(USER_STATUS, status())]);
    assert!(probe_status(&rpc, ProbePurpose::Quota).is_ok());
    worker.join().unwrap();
}

#[test]
fn provider_failure_details_are_redacted_without_triggering_login() {
    let (rpc, worker) = server(vec![(
        AUTH_STATUS,
        json!({"authResult":{"hasValidAuth":false,"ineligible":{"uiMessage":"access_token=ya29.fixture-private refresh_token=1//fixture-private"}}}),
    )]);
    let error = probe_status(&rpc, ProbePurpose::Switch).unwrap_err();
    worker.join().unwrap();
    let failure = error.downcast_ref::<SwitchAuthentication>().unwrap();
    assert!(failure.terminal);
    assert!(!failure.message.contains("fixture-private"));
}

#[test]
fn quota_summary_calls_retrieve_user_quota_summary_with_force_refresh() {
    let (rpc, worker) = server(vec![(
        QUOTA_SUMMARY,
        json!({
            "response": {
                "buckets": [
                    {
                        "bucketId": "gemini-5h",
                        "displayName": "Five Hour Limit Remaining",
                        "remainingFraction": 0.75,
                        "resetTime": "2099-01-01T05:00:00Z"
                    }
                ]
            }
        }),
    )]);
    let summary = rpc.quota_summary().unwrap();
    worker.join().unwrap();
    let windows = crate::parser::parse_quota_summary(&summary);
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].kind, "five_hour");
    assert_eq!(windows[0].remaining, Some(0.75));
}
