use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

#[test]
fn nested_native_payload_preserves_every_raw_byte() {
    let secret = Secret::new(
        " {\"token\":{\"access_token\":\"fixture\",\"refresh_token\":\"fixture-refresh\"},\"id_token_email\":\"native@example.test\",\"writer_id\":\"native-writer\",\"custom\":17}\n",
    );
    let native = for_antigravity(&secret).unwrap();
    assert_eq!(native.expose(), secret.expose());
}

#[test]
fn flat_oauth_and_metadata_become_a_single_native_stored_token() {
    let secret = Secret::new(
        serde_json::json!({
            "access_token":"fixture-access", "refresh_token":"fixture-refresh",
            "token_type":"Bearer", "expiry":"2099-01-01T00:00:00Z",
            "id_token_email":"flat@example.test", "auth_method":"consumer",
            "writer_id":"preserved-writer", "user_tier":"free-tier", "custom":17
        })
        .to_string(),
    );
    let native = for_antigravity(&secret).unwrap();
    let value: Value = serde_json::from_str(native.expose()).unwrap();
    assert_eq!(value["token"]["access_token"], "fixture-access");
    assert_eq!(value["token"]["refresh_token"], "fixture-refresh");
    assert_eq!(value["token"]["expiry"], "2099-01-01T00:00:00Z");
    assert!(value.get("access_token").is_none());
    assert!(value.get("refresh_token").is_none());
    assert_eq!(value["id_token_email"], "flat@example.test");
    assert_eq!(value["auth_method"], "consumer");
    assert_eq!(value["writer_id"], "preserved-writer");
    assert_eq!(value["user_tier"], "free-tier");
    assert_eq!(value["custom"], 17);
    assert!(value.get("account_id").is_none());
}

#[test]
fn flat_id_token_metadata_and_millisecond_expiry_survive_normalization() {
    let jwt = format!(
        "e30.{}.unused",
        URL_SAFE_NO_PAD.encode(br#"{"email":"flat@example.test"}"#)
    );
    let secret = Secret::new(
        serde_json::json!({
            "access_token":"fixture-access", "refresh_token":"fixture-refresh",
            "id_token":jwt, "expiry_date":4070908800000_i64, "scope":"openid email"
        })
        .to_string(),
    );
    let native = for_antigravity(&secret).unwrap();
    let value: Value = serde_json::from_str(native.expose()).unwrap();
    assert_eq!(value["token"]["id_token"], jwt);
    assert_eq!(value["token"]["scope"], "openid email");
    assert_eq!(value["token"]["expiry_date"], 4070908800000_i64);
    assert_eq!(
        value["token"]["expiry"],
        chrono::DateTime::from_timestamp_millis(4070908800000)
            .unwrap()
            .to_rfc3339()
    );
    assert_eq!(value["id_token_email"], "flat@example.test");
    assert!(value.get("id_token").is_none());
}

#[test]
fn unknown_or_incomplete_payload_is_never_repaired_by_guessing() {
    for raw in [
        "not-json",
        r#"{"token":{}}"#,
        r#"{"token":"foreign-format","access_token":"fixture"}"#,
        r#"{"token":{},"access_token":"fixture"}"#,
    ] {
        assert!(for_antigravity(&Secret::new(raw)).is_err());
    }
}

#[test]
fn unified_flag_selects_unified_keyring_target() {
    let unified = Secret::new(r#"{"token":{"access_token":"a"},"unified":true}"#);
    let legacy = Secret::new(r#"{"token":{"access_token":"a"}}"#);
    let disabled = Secret::new(r#"{"token":{"access_token":"a"},"unified":false}"#);
    assert!(is_unified_secret(&unified));
    assert!(!is_unified_secret(&legacy));
    assert!(!is_unified_secret(&disabled));
}
