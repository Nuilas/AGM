use aio_core::{
    QuotaGroup, Secret, Settings, State, Storage, UserQuota,
    parser::{parse_quota_summary, parse_user_status},
    platform::{
        credentials::{self, BlobEncoding},
        paths::{self, HostPlatform, PathEnvironment},
        processes::{self, ProcessIdentity, ProcessKind},
        rpc::{LocalEndpoint, isolated_environment, verification_url},
    },
    util::{format_percent, safe_name},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn status(models: Vec<Value>) -> Value {
    json!({"userStatus":{"email":"account@example.test","planStatus":{"planInfo":{"planName":"Pro"}},"cascadeModelConfigData":{"clientModelConfigs":models}}})
}
#[test]
fn whitespace_oauth_client_is_rejected_before_listener_or_browser() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let path = storage.root().join("oauth-client.local.json");
    std::fs::write(
        &path,
        br#"{"client_id":"   ","client_secret":"TEST_SENTINEL_SECRET"}"#,
    )
    .unwrap();
    aio_core::platform::secure_path(&path, false).unwrap();
    let error = aio_core::platform::oauth::OAuthFlow::bind(
        storage.root(),
        std::time::Duration::from_millis(1),
    )
    .err()
    .expect("Geçersiz OAuth ayarı kabul edilmemeli.");
    assert!(!error.to_string().contains("TEST_SENTINEL_SECRET"));
}
#[test]
fn models_with_equal_quota_stay_independent() {
    let q=parse_user_status(&status((0..13).map(|i|json!({"modelId":format!("gemini-{i}"),"label":format!("Gemini {i}"),"quotaInfo":{"remainingFraction":0.99998707,"resetTime":"2099-01-01T00:00:00Z"}})).collect()));
    assert_eq!(q.groups.len(), 13);
    assert_eq!(q.worst_remaining, Some(0.99998707));
    assert!(
        q.groups
            .iter()
            .all(|g| g.window == "bilinmiyor" && !g.exhausted)
    );
}
#[test]
fn unknown_fractions_are_never_assumed_empty() {
    let invalid = vec![
        Value::Null,
        json!(true),
        json!(false),
        json!("NaN"),
        json!("Infinity"),
        json!(-0.1),
        json!(1.1),
        json!({}),
        json!([]),
    ];
    for value in invalid {
        let q = parse_user_status(&status(vec![
            json!({"modelId":"test","quotaInfo":{"remainingFraction":value,"resetTime":"2099-01-01T00:00:00Z"}}),
        ]));
        assert_eq!(q.groups[0].remaining, None);
        assert!(!q.groups[0].exhausted);
        assert!(q.groups[0].reset_at.is_some());
    }
}
#[test]
fn only_explicit_zero_is_exhausted() {
    let q = parse_user_status(&status(vec![
        json!({"modelId":"zero","quotaInfo":{"remainingFraction":0}}),
        json!({"modelId":"unknown"}),
    ]));
    assert!(
        q.groups
            .iter()
            .find(|g| g.model_id.as_deref() == Some("zero"))
            .unwrap()
            .exhausted
    );
    assert!(
        !q.groups
            .iter()
            .find(|g| g.model_id.as_deref() == Some("unknown"))
            .unwrap()
            .exhausted
    );
}
#[test]
fn model_identity_precedence_and_collisions_are_stable() {
    let q = parse_user_status(&status(vec![
        json!({"modelId":"a","modelOrAlias":{"model":"b"},"label":"c"}),
        json!({"modelId":"a"}),
        json!({"modelId":"a:record:2"}),
        json!({}),
    ]));
    assert_eq!(q.groups.len(), 4);
    let ids: BTreeSet<_> = q.groups.iter().map(|g| &g.id).collect();
    assert_eq!(ids.len(), 4);
    assert!(q.groups.iter().any(|g| g.model_id.as_deref() == Some("a")));
    assert!(!q.groups.iter().any(|g| g.model_id.as_deref() == Some("b")));
}
#[test]
fn malformed_status_returns_error() {
    for value in [
        json!(null),
        json!([]),
        json!({}),
        json!({"userStatus":null}),
    ] {
        assert!(!parse_user_status(&value).ok);
    }
}
#[test]
fn invalid_reset_does_not_remove_known_fraction() {
    let q = parse_user_status(&status(vec![
        json!({"modelId":"test","quotaInfo":{"remainingFraction":"0.125","resetTime":"invalid"}}),
    ]));
    assert_eq!(q.groups[0].remaining, Some(0.125));
    assert_eq!(q.groups[0].reset_at, None);
}
#[test]
fn percentages_never_round_partials_to_boundaries() {
    for (input, expected) in [
        (None, "—"),
        (Some(0.0), "0%"),
        (Some(100.0), "100%"),
        (Some(99.998707), "99.9987%"),
        (Some(99.9999999), ">99.9999%"),
        (Some(0.0000001), "<0.0001%"),
        (Some(42.5), "42.5%"),
    ] {
        assert_eq!(format_percent(input), expected);
    }
}
#[test]
fn portable_names_reject_paths_and_windows_devices() {
    for name in [
        "", ".", "..", "a/b", "a\\b", "a:", "NUL", "CON.txt", "LPT1", "COM9.log", "ends.", "é",
        "a\nb",
    ] {
        assert!(safe_name(name).is_err(), "{name:?}");
    }
    assert_eq!(safe_name("studio-2_ok").unwrap(), "studio-2_ok");
}
#[test]
fn settings_reject_nan_and_normalize_limits() {
    let mut s = Settings {
        warn_percent: f64::NAN,
        critical_percent: 95.0,
        poll_seconds: 0,
        all_poll_seconds: u64::MAX,
        theme: "invalid".into(),
        ..Default::default()
    };
    s.normalize();
    assert_eq!(s.warn_percent, 20.0);
    assert_eq!(s.critical_percent, 20.0);
    assert_eq!(s.poll_seconds, 30);
    assert_eq!(s.all_poll_seconds, 86400);
    assert_eq!(s.theme, "auto");
}
#[test]
fn corrupt_state_is_backed_up_and_never_reset() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let path = storage.state_path();
    std::fs::write(&path, b"{corrupt").unwrap();
    assert!(storage.load_state().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"{corrupt");
    assert!(
        std::fs::read_dir(storage.backups_dir())
            .unwrap()
            .next()
            .is_some()
    );
    assert!(storage.save_state(&State::default()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"{corrupt");
}
#[test]
fn python_state_v1_and_cache_v2_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    std::fs::write(storage.state_path(),serde_json::to_vec(&json!({"version":1,"active":"main","primary":"main","settings":{},"profiles":{"main":{"label":"Ana hesap","email":"account@example.test","created_at":"2026-01-01T00:00:00Z","primary":true}}})).unwrap()).unwrap();
    let state = storage.load_state().unwrap();
    assert_eq!(state.profiles["main"].name, "main");
    storage.save_state(&state).unwrap();
    let q = parse_user_status(&status(vec![
        json!({"modelId":"test","quotaInfo":{"remainingFraction":0.99998707}}),
        json!({"modelId":"unknown"}),
    ]));
    storage.save_quota_cache("main", &q).unwrap();
    let q = storage.load_quota_cache("main").unwrap().unwrap();
    assert_eq!(q.worst_remaining, Some(0.99998707));
    assert!(q.groups.iter().any(|g| g.remaining.is_none()));
    storage.clear_quota_cache("main").unwrap();
    assert!(storage.load_quota_cache("main").unwrap().is_none());
}
#[test]
fn repeated_corruption_observation_creates_only_one_backup() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    std::fs::write(storage.state_path(), b"{corrupt").unwrap();
    for _ in 0..4 {
        assert!(storage.load_state().is_err());
    }
    assert_eq!(std::fs::read_dir(storage.backups_dir()).unwrap().count(), 1);
}
#[test]
fn invalid_and_stale_cache_are_not_fresh() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let mut q = UserQuota {
        ok: true,
        email: Some("account@example.test".into()),
        fetched_at: "2000-01-01T00:00:00Z".into(),
        groups: vec![QuotaGroup {
            remaining: Some(0.5),
            ..Default::default()
        }],
        ..Default::default()
    };
    storage.save_quota_cache("main", &q).unwrap();
    assert!(storage.load_quota_cache("main").unwrap().unwrap().stale);
    q.stale = true;
    q.fetched_at = chrono::Utc::now().to_rfc3339();
    storage.save_quota_cache("main", &q).unwrap();
    assert!(storage.load_quota_cache("main").unwrap().unwrap().stale);
    std::fs::write(storage.quota_cache_path("main").unwrap(), b"{bad").unwrap();
    assert!(storage.load_quota_cache("main").unwrap().is_none());
}
#[test]
fn exact_credential_namespace_and_encoding() {
    assert_eq!(
        credentials::windows_target(credentials::LIVE_SERVICE, credentials::LIVE_USERNAME).unwrap(),
        "gemini:antigravity-unified"
    );
    assert_eq!(
        credentials::windows_target(
            credentials::LIVE_SERVICE,
            credentials::LEGACY_LIVE_USERNAME
        )
        .unwrap(),
        "gemini:antigravity"
    );
    assert_eq!(
        credentials::secret_tool_arguments(
            "lookup",
            credentials::LIVE_SERVICE,
            credentials::LIVE_USERNAME
        )
        .unwrap(),
        vec![
            "lookup",
            "service",
            "gemini",
            "username",
            "antigravity-unified"
        ]
    );
    let secret = Secret::new(
        json!({"token":{"access_token":"demo"},"id_token_email":"a@example.test"}).to_string(),
    );
    for encoding in [
        BlobEncoding::Utf8,
        BlobEncoding::Utf8Bom,
        BlobEncoding::Utf16Le,
        BlobEncoding::Utf16LeBom,
    ] {
        let bytes = credentials::encode_windows_blob(&secret, encoding).unwrap();
        let (decoded, format) = credentials::decode_windows_blob(&bytes).unwrap();
        assert_eq!(decoded.expose(), secret.expose());
        assert_eq!(format, encoding);
    }
    assert!(credentials::decode_windows_blob(b"not-json").is_err());
    assert!(credentials::decode_windows_blob(b"{}").is_err());
}
#[test]
fn local_tls_exception_is_numeric_loopback_only() {
    for url in [
        "http://127.0.0.1:1234",
        "https://127.0.0.1:1234",
        "https://[::1]:1234",
    ] {
        assert!(LocalEndpoint::parse(url).is_ok(), "{url}");
    }
    for url in [
        "https://example.com:1234",
        "http://localhost:1234",
        "http://127.1:1234",
        "http://2130706433:1234",
        "http://127.0.0.1:1234/path",
        "http://127.0.0.1:1234?x=1",
        "http://user@127.0.0.1:1234",
        "http://127.0.0.1:0",
    ] {
        assert!(LocalEndpoint::parse(url).is_err(), "{url}");
    }
}
#[test]
fn verification_links_never_carry_credentials_or_foreign_hosts() {
    assert!(verification_url("https://accounts.google.com/verify?state=x").is_some());
    for url in [
        "javascript:alert(1)",
        "http://accounts.google.com/verify",
        "https://accounts.google.com.evil.test/verify",
        "https://user@accounts.google.com/verify",
        "https://accounts.google.com/verify?access_token=secret",
        "https://accounts.google.com:444/verify",
    ] {
        assert!(verification_url(url).is_none());
    }
}
fn environment() -> PathEnvironment {
    PathEnvironment {
        home: PathBuf::from("/home/demo"),
        roaming: None,
        local: None,
        config: None,
        program_files: None,
        overrides: BTreeMap::new(),
    }
}
#[test]
fn installation_paths_are_platform_specific_not_aio_home() {
    let env = environment();
    let linux = paths::candidates(HostPlatform::Linux, &env);
    let mac = paths::candidates(HostPlatform::MacOs, &env);
    let win = paths::candidates(HostPlatform::Windows, &env);
    assert!(linux.user_data.ends_with(".config/Antigravity"));
    assert!(
        mac.user_data
            .ends_with("Library/Application Support/Antigravity")
    );
    assert!(win.user_data.ends_with("AppData/Roaming/Antigravity"));
    assert!(
        win.app
            .iter()
            .any(|p| p.ends_with("Programs/Antigravity/Antigravity.exe"))
    );
    assert_eq!(linux.gemini, env.home.join(".gemini"));
}
#[test]
fn helpers_cannot_see_real_user_directories() {
    let home = Path::new("/isolated/aio-probe-test");
    let env = isolated_environment(home);
    for name in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "TMP",
        "TEMP",
    ] {
        assert!(env[name].starts_with(home), "{name}");
    }
}
#[test]
fn unrelated_users_ides_and_isolated_helpers_are_not_app_targets() {
    let app = Path::new("/opt/Antigravity/antigravity");
    let ls = Path::new("/opt/Antigravity/resources/bin/language_server");
    let mut identity = ProcessIdentity {
        pid: std::process::id() + 1000,
        start_time: 1,
        exe: Some(app.into()),
        command: vec![],
        current_user: true,
        runtime_hint: processes::RuntimeHint::Unknown,
    };
    assert_eq!(
        processes::classify(&identity, Some(app), Some(ls)),
        Some(ProcessKind::App)
    );
    identity.current_user = false;
    assert_eq!(processes::classify(&identity, Some(app), Some(ls)), None);
    identity.current_user = true;
    identity.exe = Some(ls.into());
    identity.command = vec!["--gemini_dir".into(), "/tmp/aio-probe-test/.gemini".into()];
    assert_eq!(processes::classify(&identity, Some(app), Some(ls)), None);
    identity.command.clear();
    identity.exe = Some(PathBuf::from("/opt/other/language_server"));
    assert_eq!(processes::classify(&identity, Some(app), Some(ls)), None);
}

#[test]
fn gemini_4_models_classify_rank_and_preserve_disabled_null_quota() {
    let q = parse_user_status(&status(vec![
        json!({"modelId":"custom-model","label":"Custom","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"gpt-oss-120b-medium","label":"GPT-OSS 120B (Medium)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"claude-sonnet-4-6","label":"Claude Sonnet 4.6 (Thinking)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"gemini-3.8-flash-high","label":"Gemini 3.8 Flash (High)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"hydrogen-high","label":"Hydrogen (High)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"gemini-4-hydrogen-xhigh","label":"Gemini 4 Hydrogen (XHigh)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"neon-low","label":"Neon (Low)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"gemini-4-neon-xhigh","label":"Gemini 4 Neon (XHigh)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"carbon-medium","label":"Carbon (Medium)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"gemini-4-carbon-high","label":"Gemini 4 Carbon (High)","quotaInfo":{"remainingFraction":0.5}}),
        json!({"modelId":"gemini-4-argon-disabled","label":"Gemini 4 Argon"}),
    ]));
    assert!(q.ok);
    let by_id: BTreeMap<_, _> = q
        .groups
        .iter()
        .map(|g| (g.model_id.as_deref().unwrap(), g))
        .collect();
    assert_eq!(by_id["gemini-4-carbon-high"].family, "carbon");
    assert_eq!(by_id["carbon-medium"].family, "carbon");
    assert_eq!(by_id["gemini-4-neon-xhigh"].family, "neon");
    assert_eq!(by_id["neon-low"].family, "neon");
    assert_eq!(by_id["gemini-4-hydrogen-xhigh"].family, "hydrogen");
    assert_eq!(by_id["hydrogen-high"].family, "hydrogen");
    assert_eq!(by_id["gemini-4-argon-disabled"].family, "argon");
    assert_eq!(by_id["gemini-3.8-flash-high"].family, "gemini");
    assert_eq!(by_id["claude-sonnet-4-6"].family, "claude");
    assert_eq!(by_id["gpt-oss-120b-medium"].family, "gpt");
    assert_eq!(by_id["custom-model"].family, "other");

    assert_eq!(by_id["gemini-4-argon-disabled"].remaining, None);
    assert!(!by_id["gemini-4-argon-disabled"].exhausted);

    let known_families: Vec<_> = q
        .groups
        .iter()
        .filter(|g| g.remaining.is_some())
        .map(|g| g.family.as_str())
        .collect();
    assert_eq!(
        known_families,
        vec![
            "carbon", "carbon", "neon", "neon", "hydrogen", "hydrogen", "gemini", "claude", "gpt",
            "other"
        ]
    );
    assert_eq!(
        q.groups.last().unwrap().model_id.as_deref(),
        Some("gemini-4-argon-disabled")
    );
}

#[test]
fn parse_quota_summary_extracts_windows_deduplicates_and_roundtrips_cache() {
    let payload = json!({
        "response": {
            "buckets": [
                {
                    "bucketId": "gemini-5h",
                    "displayName": "Five Hour Limit Remaining",
                    "remainingFraction": 0.85,
                    "resetTime": "2099-01-01T05:00:00Z",
                    "description": "5h pencere"
                },
                {
                    "bucketId": "gemini-weekly",
                    "displayName": "Weekly Limit Remaining",
                    "remainingFraction": 0.60,
                    "resetTime": "2099-01-08T00:00:00Z"
                }
            ],
            "groups": [
                {
                    "displayName": "Gemini",
                    "buckets": [
                        {
                            "bucketId": "gemini-5h",
                            "displayName": "Five Hour Limit Remaining",
                            "remainingFraction": 0.85,
                            "resetTime": "2099-01-01T05:00:00Z"
                        },
                        {
                            "bucket_id": "3p-weekly",
                            "display_name": "3P Weekly",
                            "window": "7d",
                            "remaining_fraction": 0.40,
                            "reset_time": "2099-01-07T00:00:00Z",
                            "disabled": false
                        },
                        {
                            "bucketId": "disabled-bucket",
                            "displayName": "Disabled Weekly",
                            "window": "weekly",
                            "disabled": true
                        }
                    ]
                }
            ]
        }
    });
    let windows = parse_quota_summary(&payload);
    assert_eq!(windows.len(), 4);
    assert_eq!(windows[0].kind, "five_hour");
    assert_eq!(windows[0].description.as_deref(), Some("5h pencere"));
    assert_eq!(windows[1].kind, "weekly");
    assert_eq!(windows[2].id, "3p-weekly");
    assert_eq!(windows[2].kind, "weekly");
    assert_eq!(windows[2].remaining, Some(0.40));
    assert!(windows[3].disabled);

    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let mut quota = UserQuota {
        ok: true,
        email: Some("account@example.test".into()),
        windows,
        ..Default::default()
    };
    quota.recompute();
    assert_eq!(quota.worst_remaining, Some(0.40));
    storage.save_quota_cache("main", &quota).unwrap();
    let loaded = storage.load_quota_cache("main").unwrap().unwrap();
    assert_eq!(loaded.windows.len(), 4);
    assert_eq!(loaded.windows[0].id, "gemini-5h");
}
