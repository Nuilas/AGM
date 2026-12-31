use aio_core::{
    Backend, ExportResult, ImportResult, Secret, Service, Storage,
    models::*,
    transfer::{
        BUNDLE_CIPHER, BUNDLE_FORMAT, BUNDLE_KDF, BUNDLE_VERSION, BundleEnvelope, BundlePayload,
        ExportedAccount, MAX_BUNDLE_BYTES, PBKDF2_ITERATIONS, decrypt_bundle, encrypt_bundle,
        read_bundle_file, write_bundle_file,
    },
};
use anyhow::{Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use parking_lot::Mutex;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::Arc,
};

fn token(email: &str, access: &str, refresh: &str) -> Secret {
    Secret::new(
        json!({
            "token": {
                "access_token": access,
                "refresh_token": refresh,
                "expiry": "2099-01-01T00:00:00Z"
            },
            "id_token_email": email,
            "name": "Deneme Kullanıcı",
            "auth_method": "consumer"
        })
        .to_string(),
    )
}

#[derive(Default)]
struct FakeData {
    live: Option<Secret>,
    vault: BTreeMap<String, Secret>,
    write_vault_calls: usize,
    fail_write_vault_on: BTreeSet<usize>,
    read_live_calls: usize,
    write_live_calls: usize,
}

#[derive(Default)]
struct FakeBackend {
    data: Mutex<FakeData>,
}

impl FakeBackend {
    fn set_live(&self, secret: Option<Secret>) {
        self.data.lock().live = secret;
    }

    fn live_raw(&self) -> Option<String> {
        self.data
            .lock()
            .live
            .as_ref()
            .map(|s| s.expose().to_owned())
    }

    fn vault_raw(&self, name: &str) -> Option<String> {
        self.data
            .lock()
            .vault
            .get(name)
            .map(|s| s.expose().to_owned())
    }

    fn remove_vault(&self, name: &str) {
        self.data.lock().vault.remove(name);
    }

    fn fail_write_vault_on_call(&self, call_num: usize) {
        self.data.lock().fail_write_vault_on.insert(call_num);
    }

    fn reset_counters(&self) {
        let mut d = self.data.lock();
        d.write_vault_calls = 0;
        d.read_live_calls = 0;
        d.write_live_calls = 0;
    }

    fn live_io_counts(&self) -> (usize, usize) {
        let d = self.data.lock();
        (d.read_live_calls, d.write_live_calls)
    }
}

impl Backend for FakeBackend {
    fn read_live(&self) -> Result<Option<Secret>> {
        let mut d = self.data.lock();
        d.read_live_calls += 1;
        Ok(d.live.clone())
    }

    fn write_live(&self, secret: Option<&Secret>) -> Result<()> {
        let mut d = self.data.lock();
        d.write_live_calls += 1;
        d.live = secret.cloned();
        Ok(())
    }

    fn read_vault(&self, name: &str) -> Result<Option<Secret>> {
        Ok(self.data.lock().vault.get(name).cloned())
    }

    fn write_vault(&self, name: &str, secret: &Secret) -> Result<()> {
        let mut d = self.data.lock();
        d.write_vault_calls += 1;
        let call = d.write_vault_calls;
        if d.fail_write_vault_on.contains(&call) {
            bail!(
                "Sahte kasa yazma hatası ({name}): access_token=ya29.secret-leak refresh_token=1//secret-leak"
            );
        }
        d.vault.insert(name.into(), secret.clone());
        Ok(())
    }

    fn delete_vault(&self, name: &str) -> Result<()> {
        self.data.lock().vault.remove(name);
        Ok(())
    }

    fn app_info(&self) -> Result<AppInfo> {
        Ok(AppInfo {
            installed: true,
            version: "1.0.0".into(),
            ..Default::default()
        })
    }

    fn stop_app(&self, _force: bool) -> Result<StopResult> {
        Ok(StopResult::default())
    }

    fn start_app(&self) -> Result<()> {
        Ok(())
    }

    fn probe_quota(&self) -> Result<UserQuota> {
        Ok(UserQuota::default())
    }
}

fn make_service() -> (tempfile::TempDir, Storage, Arc<FakeBackend>, Service) {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path().join("aio-home")).unwrap();
    let backend = Arc::new(FakeBackend::default());
    let service = Service::new(storage.clone(), backend.clone()).unwrap();
    (dir, storage, backend, service)
}

#[test]
fn roundtrip_export_and_import_into_fresh_service() {
    let (_src_dir, src_storage, src_backend, src_service) = make_service();
    let (_dst_dir, dst_storage, dst_backend, dst_service) = make_service();
    let bundle_dir = tempfile::tempdir().unwrap();
    let bundle_path = bundle_dir.path().join("accounts.aio");
    let passphrase = "Correct-Horse-Battery-Staple!";

    // Seed two profiles on source, plus a live session, quota cache, and alerts.
    src_backend.set_live(Some(token(
        "alice@example.com",
        "ya29.alice-access",
        "1//alice-refresh",
    )));
    src_service
        .capture("alice", Some("Alice Work"), false, true)
        .unwrap();

    src_backend.set_live(Some(token(
        "bob@example.com",
        "ya29.bob-access",
        "1//bob-refresh",
    )));
    src_service
        .capture("bob", Some("Bob Personal"), false, false)
        .unwrap();

    // Put a different live session on source to ensure export doesn't touch or include it.
    let src_live = token("live-only@example.com", "ya29.live-only", "1//live-only");
    src_backend.set_live(Some(src_live.clone()));
    src_storage
        .save_quota_cache(
            "alice",
            &UserQuota {
                ok: true,
                email: Some("alice@example.com".into()),
                ..Default::default()
            },
        )
        .unwrap();
    src_backend.reset_counters();

    let export_res: ExportResult = src_service
        .export_accounts(&bundle_path, passphrase)
        .unwrap();
    assert_eq!(export_res.exported, 2);
    assert!(export_res.skipped.is_empty());
    assert_eq!(src_backend.live_io_counts(), (0, 0));
    assert_eq!(src_backend.live_raw().as_deref(), Some(src_live.expose()));

    // Verify envelope format & that plaintext secrets do not appear in file on disk.
    let raw_file = fs::read_to_string(&bundle_path).unwrap();
    assert!(!raw_file.contains("ya29.alice-access"));
    assert!(!raw_file.contains("ya29.bob-access"));
    assert!(!raw_file.contains("ya29.live-only"));
    assert!(!raw_file.contains("alice@example.com"));
    assert!(!raw_file.contains(passphrase));

    let envelope = read_bundle_file(&bundle_path).unwrap();
    assert_eq!(envelope.version, BUNDLE_VERSION);
    assert_eq!(envelope.format, BUNDLE_FORMAT);
    assert_eq!(envelope.kdf, BUNDLE_KDF);
    assert_eq!(envelope.iterations, PBKDF2_ITERATIONS);
    assert_eq!(envelope.cipher, BUNDLE_CIPHER);

    // Put an existing live session on destination to ensure import never touches live or state.active.
    let dst_live = token("dst-live@example.com", "ya29.dst-live", "1//dst-live");
    dst_backend.set_live(Some(dst_live.clone()));
    dst_backend.reset_counters();

    let import_res: ImportResult = dst_service
        .import_accounts(&bundle_path, passphrase, false)
        .unwrap();
    assert_eq!(import_res.imported, vec!["alice", "bob"]);
    assert!(import_res.updated.is_empty());
    assert!(import_res.skipped.is_empty());
    assert_eq!(import_res.primary.as_deref(), Some("alice"));
    assert_eq!(dst_backend.live_io_counts(), (0, 0));
    assert_eq!(dst_backend.live_raw().as_deref(), Some(dst_live.expose()));

    let dst_state = dst_storage.load_state().unwrap();
    assert_eq!(dst_state.active, None);
    assert_eq!(dst_state.primary.as_deref(), Some("alice"));
    assert_eq!(dst_state.profiles.len(), 2);
    assert_eq!(dst_state.profiles["alice"].label, "Alice Work");
    assert_eq!(dst_state.profiles["alice"].email, "alice@example.com");
    assert!(dst_state.profiles["alice"].primary);
    assert_eq!(dst_state.profiles["bob"].label, "Bob Personal");
    assert_eq!(dst_state.profiles["bob"].email, "bob@example.com");
    assert!(!dst_state.profiles["bob"].primary);

    assert_eq!(
        dst_backend.vault_raw("alice"),
        src_backend.vault_raw("alice")
    );
    assert_eq!(dst_backend.vault_raw("bob"), src_backend.vault_raw("bob"));

    // Snapshot reflects imported accounts.
    let snap = dst_service.snapshot().unwrap();
    assert_eq!(snap.accounts.len(), 2);
    assert_eq!(snap.primary.as_deref(), Some("alice"));
}

#[test]
fn export_skips_missing_vault_and_fails_when_none_exportable() {
    let (_dir, _storage, backend, service) = make_service();
    let out = tempfile::tempdir().unwrap().path().join("out.aio");

    // Empty service -> error.
    let err = service
        .export_accounts(&out, "strong-passphrase")
        .unwrap_err();
    assert!(err.to_string().contains("bulunamadı"));

    backend.set_live(Some(token(
        "one@example.com",
        "ya29.one-access",
        "1//one-refresh",
    )));
    service.capture("one", None, false, true).unwrap();
    backend.set_live(Some(token(
        "two@example.com",
        "ya29.two-access",
        "1//two-refresh",
    )));
    service.capture("two", None, false, false).unwrap();

    // Remove vault for "two" -> "two" is skipped, "one" is exported.
    backend.remove_vault("two");
    let res = service.export_accounts(&out, "strong-passphrase").unwrap();
    assert_eq!(res.exported, 1);
    assert_eq!(res.skipped, vec!["two"]);
}

#[test]
fn crypto_rejects_weak_passphrase_wrong_passphrase_and_tampering() {
    let payload = BundlePayload {
        version: BUNDLE_VERSION,
        exported_at: "2026-01-01T00:00:00Z".into(),
        primary: Some("main".into()),
        accounts: vec![ExportedAccount {
            profile: ProfileMeta {
                name: "main".into(),
                label: "Ana".into(),
                email: "user@example.com".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
                primary: true,
                ..Default::default()
            },
            secret: token("user@example.com", "ya29.super-secret", "1//refresh-secret")
                .expose()
                .to_owned(),
        }],
    };

    // Weak / empty passphrase rejected.
    let short_pass = "short7!";
    let err = encrypt_bundle(&payload, short_pass).unwrap_err();
    assert!(!err.to_string().contains(short_pass));
    assert!(encrypt_bundle(&payload, "").is_err());

    let passphrase = "Very-Strong-Passphrase-2026";
    let envelope = encrypt_bundle(&payload, passphrase).unwrap();

    // Wrong passphrase rejected without leaking passphrase or secret.
    let wrong_pass = "Wrong-Passphrase-2026";
    let err = decrypt_bundle(&envelope, wrong_pass).unwrap_err();
    let msg = err.to_string();
    assert!(!msg.contains(wrong_pass));
    assert!(!msg.contains("ya29.super-secret"));
    assert!(!msg.contains("1//refresh-secret"));

    // Tampered ciphertext rejected.
    let mut tampered_ct = envelope.clone();
    let mut raw_ct = STANDARD.decode(&tampered_ct.ciphertext).unwrap();
    raw_ct[0] ^= 0xFF;
    tampered_ct.ciphertext = STANDARD.encode(raw_ct);
    assert!(decrypt_bundle(&tampered_ct, passphrase).is_err());

    // Tampered AAD field (iterations within bounds, different from encrypted AAD) rejected.
    let mut tampered_aad = envelope.clone();
    tampered_aad.iterations = PBKDF2_ITERATIONS + 1;
    assert!(decrypt_bundle(&tampered_aad, passphrase).is_err());

    // Out-of-bounds iterations rejected.
    let mut low_iter = envelope.clone();
    low_iter.iterations = 1_000;
    assert!(decrypt_bundle(&low_iter, passphrase).is_err());

    // Tampered format / version / kdf / cipher rejected.
    let mut bad_format = envelope.clone();
    bad_format.format = "other-format".into();
    assert!(decrypt_bundle(&bad_format, passphrase).is_err());

    let mut bad_version = envelope.clone();
    bad_version.version = 2;
    assert!(decrypt_bundle(&bad_version, passphrase).is_err());

    let mut bad_kdf = envelope.clone();
    bad_kdf.kdf = "scrypt".into();
    assert!(decrypt_bundle(&bad_kdf, passphrase).is_err());

    let mut bad_cipher = envelope.clone();
    bad_cipher.cipher = "chacha20".into();
    assert!(decrypt_bundle(&bad_cipher, passphrase).is_err());

    // Debug output of BundlePayload & ExportedAccount must never leak secrets.
    let debug_str = format!("{payload:?}");
    assert!(!debug_str.contains("ya29.super-secret"));
    assert!(!debug_str.contains("1//refresh-secret"));
    assert!(debug_str.contains("[REDACTED]"));
}

#[test]
fn file_safety_rejects_invalid_json_oversized_and_links() {
    let dir = tempfile::tempdir().unwrap();

    // Invalid JSON rejected.
    let bad_json = dir.path().join("bad.aio");
    fs::write(&bad_json, b"{not valid json").unwrap();
    assert!(read_bundle_file(&bad_json).is_err());

    // Oversized file (> 16 MiB) rejected.
    let oversized = dir.path().join("huge.aio");
    {
        let file = fs::File::create(&oversized).unwrap();
        file.set_len(MAX_BUNDLE_BYTES + 1).unwrap();
    }
    let err = read_bundle_file(&oversized).unwrap_err();
    assert!(err.to_string().contains("16 MiB"));

    // Symlink / reparse point rejection.
    let real_dir = dir.path().join("real");
    fs::create_dir_all(&real_dir).unwrap();
    let real_file = real_dir.path_join_str("bundle.aio");
    fs::write(&real_file, b"{}").unwrap();

    #[cfg(unix)]
    {
        let link_file = dir.path().join("link.aio");
        std::os::unix::fs::symlink(&real_file, &link_file).unwrap();
        assert!(read_bundle_file(&link_file).is_err());
        let dummy = BundleEnvelope {
            version: BUNDLE_VERSION,
            format: BUNDLE_FORMAT.into(),
            kdf: BUNDLE_KDF.into(),
            iterations: PBKDF2_ITERATIONS,
            cipher: BUNDLE_CIPHER.into(),
            salt: "AA==".into(),
            nonce: "AA==".into(),
            ciphertext: "AA==".into(),
        };
        assert!(write_bundle_file(&link_file, &dummy).is_err());
    }

    #[cfg(windows)]
    {
        // NTFS directory junction works without admin privileges on Windows and sets FILE_ATTRIBUTE_REPARSE_POINT.
        let junction_dir = dir.path().join("junction");
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_dir.to_string_lossy(),
                &real_dir.to_string_lossy(),
            ])
            .output()
            .expect("mklink /J failed to spawn");
        assert!(status.status.success(), "mklink /J failed: {status:?}");
        let via_junction = junction_dir.join("bundle.aio");
        assert!(read_bundle_file(&via_junction).is_err());
        let dummy = BundleEnvelope {
            version: BUNDLE_VERSION,
            format: BUNDLE_FORMAT.into(),
            kdf: BUNDLE_KDF.into(),
            iterations: PBKDF2_ITERATIONS,
            cipher: BUNDLE_CIPHER.into(),
            salt: "AA==".into(),
            nonce: "AA==".into(),
            ciphertext: "AA==".into(),
        };
        assert!(write_bundle_file(&via_junction, &dummy).is_err());
    }
}

trait PathExt {
    fn path_join_str(&self, name: &str) -> std::path::PathBuf;
}
impl PathExt for std::path::Path {
    fn path_join_str(&self, name: &str) -> std::path::PathBuf {
        self.join(name)
    }
}

#[test]
fn overwrite_false_skips_conflicts_and_overwrite_true_updates_them() {
    let (_src_dir, _src_storage, src_backend, src_service) = make_service();
    let (_dst_dir, dst_storage, dst_backend, dst_service) = make_service();
    let bundle_path = tempfile::tempdir().unwrap().path().join("bundle.aio");
    let passphrase = "Conflict-Test-Passphrase";

    // Source has alice (new token) and charlie (brand new).
    src_backend.set_live(Some(token(
        "alice@example.com",
        "ya29.alice-new",
        "1//alice-new",
    )));
    src_service
        .capture("alice", Some("Alice Updated"), false, true)
        .unwrap();
    src_backend.set_live(Some(token(
        "charlie@example.com",
        "ya29.charlie",
        "1//charlie",
    )));
    src_service
        .capture("charlie", Some("Charlie"), false, false)
        .unwrap();
    src_service
        .export_accounts(&bundle_path, passphrase)
        .unwrap();

    // Destination already has "Alice" (case-insensitive name conflict + same email) with old token.
    dst_backend.set_live(Some(token(
        "alice@example.com",
        "ya29.alice-old",
        "1//alice-old",
    )));
    dst_service
        .capture("Alice", Some("Alice Old"), false, true)
        .unwrap();

    // overwrite = false -> skips "alice", imports "charlie", keeps existing primary "Alice".
    let res_skip = dst_service
        .import_accounts(&bundle_path, passphrase, false)
        .unwrap();
    assert_eq!(res_skip.imported, vec!["charlie"]);
    assert!(res_skip.updated.is_empty());
    assert_eq!(res_skip.skipped, vec!["alice"]);
    assert_eq!(res_skip.primary.as_deref(), Some("Alice"));
    assert!(
        dst_backend
            .vault_raw("Alice")
            .unwrap()
            .contains("ya29.alice-old")
    );

    // overwrite = true -> updates "Alice" and "charlie" in place.
    let res_overwrite = dst_service
        .import_accounts(&bundle_path, passphrase, true)
        .unwrap();
    assert!(res_overwrite.imported.is_empty());
    assert_eq!(res_overwrite.updated, vec!["Alice", "charlie"]);
    assert!(res_overwrite.skipped.is_empty());
    assert!(
        dst_backend
            .vault_raw("Alice")
            .unwrap()
            .contains("ya29.alice-new")
    );
    let state = dst_storage.load_state().unwrap();
    assert_eq!(state.profiles["Alice"].label, "Alice Updated");
    assert_eq!(state.primary.as_deref(), Some("Alice"));
}

#[test]
fn import_validates_all_accounts_before_mutating_and_fills_missing_profile_email() {
    let (_dst_dir, dst_storage, dst_backend, dst_service) = make_service();
    let dir = tempfile::tempdir().unwrap();
    let passphrase = "Validation-Passphrase-99";

    // Bundle with 1 valid account + 1 mismatched-email account -> must fail with zero mutations.
    let bad_payload = BundlePayload {
        version: BUNDLE_VERSION,
        exported_at: "2026-01-01T00:00:00Z".into(),
        primary: Some("good".into()),
        accounts: vec![
            ExportedAccount {
                profile: ProfileMeta {
                    name: "good".into(),
                    label: "Good".into(),
                    email: "good@example.com".into(),
                    ..Default::default()
                },
                secret: token("good@example.com", "ya29.good", "1//good")
                    .expose()
                    .to_owned(),
            },
            ExportedAccount {
                profile: ProfileMeta {
                    name: "mismatch".into(),
                    label: "Mismatch".into(),
                    email: "wrong@example.com".into(),
                    ..Default::default()
                },
                secret: token("actual@example.com", "ya29.mismatch", "1//mismatch")
                    .expose()
                    .to_owned(),
            },
        ],
    };
    let bad_path = dir.path().join("bad-mismatch.aio");
    write_bundle_file(
        &bad_path,
        &encrypt_bundle(&bad_payload, passphrase).unwrap(),
    )
    .unwrap();
    assert!(
        dst_service
            .import_accounts(&bad_path, passphrase, false)
            .is_err()
    );
    assert!(dst_storage.load_state().unwrap().profiles.is_empty());
    assert!(dst_backend.vault_raw("good").is_none());

    // Bundle with empty profile.email -> filled from TokenInfo::decode(&secret).
    let fill_payload = BundlePayload {
        version: BUNDLE_VERSION,
        exported_at: "2026-01-01T00:00:00Z".into(),
        primary: None,
        accounts: vec![ExportedAccount {
            profile: ProfileMeta {
                name: "filled".into(),
                label: "".into(),
                email: "".into(),
                ..Default::default()
            },
            secret: token("from-token@example.com", "ya29.filled", "1//filled")
                .expose()
                .to_owned(),
        }],
    };
    let fill_path = dir.path().join("fill-email.aio");
    write_bundle_file(
        &fill_path,
        &encrypt_bundle(&fill_payload, passphrase).unwrap(),
    )
    .unwrap();
    let res = dst_service
        .import_accounts(&fill_path, passphrase, false)
        .unwrap();
    assert_eq!(res.imported, vec!["filled"]);
    assert_eq!(res.primary.as_deref(), Some("filled"));
    let state = dst_storage.load_state().unwrap();
    assert_eq!(state.profiles["filled"].email, "from-token@example.com");
    assert_eq!(state.profiles["filled"].label, "filled");
}

#[test]
fn rollback_restores_previous_vault_and_state_on_mid_import_failure() {
    let (_src_dir, _src_storage, src_backend, src_service) = make_service();
    let (_dst_dir, dst_storage, dst_backend, dst_service) = make_service();
    let bundle_path = tempfile::tempdir().unwrap().path().join("rollback.aio");
    let passphrase = "Rollback-Passphrase-2026";

    // Source exports two accounts: "alpha" (will update existing) and "beta" (brand new).
    src_backend.set_live(Some(token(
        "alpha@example.com",
        "ya29.alpha-new",
        "1//alpha-new",
    )));
    src_service
        .capture("alpha", Some("Alpha New"), false, true)
        .unwrap();
    src_backend.set_live(Some(token(
        "beta@example.com",
        "ya29.beta-new",
        "1//beta-new",
    )));
    src_service
        .capture("beta", Some("Beta New"), false, false)
        .unwrap();
    src_service
        .export_accounts(&bundle_path, passphrase)
        .unwrap();

    // Destination already has "alpha" with old secret and quota cache.
    let old_alpha = token("alpha@example.com", "ya29.alpha-old", "1//alpha-old");
    dst_backend.set_live(Some(old_alpha.clone()));
    dst_service
        .capture("alpha", Some("Alpha Old"), false, true)
        .unwrap();
    dst_storage
        .save_quota_cache(
            "alpha",
            &UserQuota {
                ok: true,
                email: Some("alpha@example.com".into()),
                ..Default::default()
            },
        )
        .unwrap();

    // Reset write counter and inject failure on the 2nd write_vault call (which is "beta").
    dst_backend.reset_counters();
    dst_backend.fail_write_vault_on_call(2);

    let err = dst_service
        .import_accounts(&bundle_path, passphrase, true)
        .unwrap_err();
    let err_msg = err.to_string();
    // Error must be redacted: no raw token or passphrase leaked.
    assert!(!err_msg.contains("ya29.secret-leak"));
    assert!(!err_msg.contains("1//secret-leak"));
    assert!(!err_msg.contains(passphrase));

    // Verify rollback restored "alpha" vault, quota cache, and state, and "beta" is absent.
    assert_eq!(
        dst_backend.vault_raw("alpha").as_deref(),
        Some(old_alpha.expose())
    );
    assert!(dst_backend.vault_raw("beta").is_none());
    let state = dst_storage.load_state().unwrap();
    assert_eq!(state.profiles.len(), 1);
    assert_eq!(state.profiles["alpha"].label, "Alpha Old");
    assert!(dst_storage.load_quota_cache("alpha").unwrap().is_some());
}

#[test]
fn import_renames_new_account_when_local_main_belongs_to_different_email() {
    let (_src_dir, _src_storage, src_backend, src_service) = make_service();
    let (_dst_dir, dst_storage, dst_backend, dst_service) = make_service();
    let bundle_path = tempfile::tempdir().unwrap().path().join("cross-pc.aio");
    let passphrase = "Cross-Machine-Passphrase-2026";

    // Source PC: "main" is free@example.com, "proacc" is pro@example.com.
    src_backend.set_live(Some(token(
        "free@example.com",
        "ya29.free-src",
        "1//free-src",
    )));
    src_service
        .capture("main", Some("Free Home"), false, true)
        .unwrap();
    src_backend.set_live(Some(token("pro@example.com", "ya29.pro-src", "1//pro-src")));
    src_service
        .capture("proacc", Some("Pro Home"), false, false)
        .unwrap();
    src_service
        .export_accounts(&bundle_path, passphrase)
        .unwrap();

    // Destination PC: "main" is pro@example.com!
    dst_backend.set_live(Some(token("pro@example.com", "ya29.pro-old", "1//pro-old")));
    dst_service
        .capture("main", Some("Ana hesap"), false, true)
        .unwrap();

    // Importing with overwrite = true must update "main" (pro@example.com) and
    // import free@example.com under an automatic non-colliding name ("free").
    let res = dst_service
        .import_accounts(&bundle_path, passphrase, true)
        .unwrap();
    assert_eq!(res.updated, vec!["main"]);
    assert_eq!(res.imported, vec!["free"]);
    assert!(res.skipped.is_empty());

    let state = dst_storage.load_state().unwrap();
    assert_eq!(state.profiles.len(), 2);
    assert_eq!(state.profiles["main"].email, "pro@example.com");
    assert_eq!(state.profiles["free"].email, "free@example.com");
    assert!(
        dst_backend
            .vault_raw("main")
            .unwrap()
            .contains("ya29.pro-src")
    );
    assert!(
        dst_backend
            .vault_raw("free")
            .unwrap()
            .contains("ya29.free-src")
    );
}
