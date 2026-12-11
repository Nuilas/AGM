use aio_core::{Backend, Secret, Service, Storage, models::*, util::TokenInfo};
use anyhow::{Result, bail};
use parking_lot::{Condvar, Mutex};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn token(email: &str, access: &str) -> Secret {
    Secret::new(json!({"token":{"access_token":access,"refresh_token":"test-refresh","expiry":"2099-01-01T00:00:00Z"},"id_token_email":email,"name":"Deneme","auth_method":"consumer"}).to_string())
}
fn quota(email: &str, remaining: f64) -> UserQuota {
    let mut quota = UserQuota {
        ok: true,
        email: Some(email.into()),
        plan_name: Some("Deneme planı".into()),
        groups: vec![QuotaGroup {
            id: "model:demo".into(),
            name: "Model".into(),
            remaining: Some(remaining),
            reset_at: Some("2099-01-01T00:00:00Z".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    quota.recompute();
    quota
}
#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}
impl Gate {
    fn enter(&self) {
        let mut state = self.state.lock();
        state.0 = true;
        self.changed.notify_all();
        while !state.1 {
            assert!(
                !self
                    .changed
                    .wait_for(&mut state, Duration::from_secs(10))
                    .timed_out(),
                "Sahte işlem serbest bırakılmadı."
            );
        }
    }
    fn wait(&self) {
        let mut state = self.state.lock();
        while !state.0 {
            assert!(
                !self
                    .changed
                    .wait_for(&mut state, Duration::from_secs(10))
                    .timed_out(),
                "Sahte işlem başlamadı."
            );
        }
    }
    fn release(&self) {
        self.state.lock().1 = true;
        self.changed.notify_all();
    }
}
struct Data {
    live: Option<Secret>,
    vault: BTreeMap<String, Secret>,
    app: AppInfo,
    app_storage: Option<Vec<u8>>,
    calls: BTreeMap<String, usize>,
    events: Vec<String>,
    failures: BTreeMap<String, BTreeSet<usize>>,
    probe_email: Option<String>,
    probe_error: Option<String>,
    probe_remaining: f64,
    direct_quota: bool,
    switch_auth_valid: bool,
    rotate: bool,
    race_on_probe: bool,
    race_app_call: Option<usize>,
    auth: Option<AuthStatus>,
    auth_email_change: Option<String>,
    auth_pid_change: bool,
    login_token: Option<Secret>,
    login_url: String,
}
impl Default for Data {
    fn default() -> Self {
        Self {
            live: None,
            vault: BTreeMap::new(),
            app: AppInfo {
                installed: true,
                version: "1.2.3".into(),
                ..Default::default()
            },
            app_storage: Some(b"{\"original\":true}".to_vec()),
            calls: BTreeMap::new(),
            events: Vec::new(),
            failures: BTreeMap::new(),
            probe_email: None,
            probe_error: None,
            probe_remaining: 0.7,
            direct_quota: false,
            switch_auth_valid: true,
            rotate: false,
            race_on_probe: false,
            race_app_call: None,
            auth: None,
            auth_email_change: None,
            auth_pid_change: false,
            login_token: None,
            login_url: "https://accounts.google.com/o/oauth2/auth?state=test&code_challenge=test"
                .into(),
        }
    }
}
#[derive(Default)]
struct Fake {
    data: Mutex<Data>,
    probe_gate: Mutex<Option<Arc<Gate>>>,
    login_gate: Mutex<Option<Arc<Gate>>>,
}
fn record(data: &mut Data, name: &str) -> Result<()> {
    data.events.push(name.into());
    let count = data.calls.entry(name.into()).or_default();
    *count += 1;
    if data
        .failures
        .get(name)
        .is_some_and(|calls| calls.contains(count))
    {
        bail!("Sahte hata: {name}; access_token=ya29.never-display refresh_token=1//never-display");
    }
    Ok(())
}
impl Fake {
    fn live(&self, email: &str, value: &str) {
        self.data.lock().live = Some(token(email, value));
    }
    fn raw(&self) -> Option<String> {
        self.data
            .lock()
            .live
            .as_ref()
            .map(|value| value.expose().to_owned())
    }
    fn vault(&self, name: &str) -> Option<String> {
        self.data
            .lock()
            .vault
            .get(name)
            .map(|value| value.expose().to_owned())
    }
    fn count(&self, name: &str) -> usize {
        self.data
            .lock()
            .calls
            .get(name)
            .copied()
            .unwrap_or_default()
    }
    fn fail_next(&self, name: &str) {
        let mut data = self.data.lock();
        let count = data.calls.get(name).copied().unwrap_or_default() + 1;
        data.failures.entry(name.into()).or_default().insert(count);
    }
    fn fail_in(&self, name: &str, offset: usize) {
        let mut data = self.data.lock();
        let count = data.calls.get(name).copied().unwrap_or_default() + offset;
        data.failures.entry(name.into()).or_default().insert(count);
    }
}
impl Backend for Fake {
    fn read_live(&self) -> Result<Option<Secret>> {
        let mut data = self.data.lock();
        record(&mut data, "read_live")?;
        Ok(data.live.clone())
    }
    fn write_live(&self, secret: Option<&Secret>) -> Result<()> {
        let mut data = self.data.lock();
        // Kısmi yazım hatası da geri alma yolunu çalıştırmalıdır.
        data.live = secret.cloned();
        record(&mut data, "write_live")
    }
    fn read_vault(&self, name: &str) -> Result<Option<Secret>> {
        let mut data = self.data.lock();
        record(&mut data, &format!("read_vault:{name}"))?;
        Ok(data.vault.get(name).cloned())
    }
    fn write_vault(&self, name: &str, secret: &Secret) -> Result<()> {
        let mut data = self.data.lock();
        data.vault.insert(name.into(), secret.clone());
        record(&mut data, &format!("write_vault:{name}"))
    }
    fn delete_vault(&self, name: &str) -> Result<()> {
        let mut data = self.data.lock();
        data.vault.remove(name);
        record(&mut data, &format!("delete_vault:{name}"))
    }
    fn app_info(&self) -> Result<AppInfo> {
        let mut data = self.data.lock();
        record(&mut data, "app_info")?;
        if data.race_app_call == data.calls.get("app_info").copied() {
            data.app.running = true;
            data.app.pids = vec![444];
        }
        Ok(data.app.clone())
    }
    fn stop_app(&self, force: bool) -> Result<StopResult> {
        let mut data = self.data.lock();
        record(&mut data, "stop_app")?;
        let stopped = data.app.pids.clone();
        data.app.running = false;
        data.app.pids.clear();
        Ok(StopResult {
            stopped,
            forced: force,
            ..Default::default()
        })
    }
    fn start_app(&self) -> Result<()> {
        let mut data = self.data.lock();
        record(&mut data, "start_app")?;
        data.app.running = true;
        data.app.pids = vec![333];
        Ok(())
    }
    fn app_storage(&self) -> Result<Option<Vec<u8>>> {
        let mut data = self.data.lock();
        record(&mut data, "app_storage")?;
        Ok(data.app_storage.clone())
    }
    fn update_last_login(&self, _email: &str) -> Result<()> {
        let mut data = self.data.lock();
        data.app_storage = Some(b"changed".to_vec());
        record(&mut data, "update_last_login")
    }
    fn restore_app_storage(&self, bytes: Option<&[u8]>) -> Result<()> {
        let mut data = self.data.lock();
        record(&mut data, "restore_app_storage")?;
        data.app_storage = bytes.map(<[u8]>::to_vec);
        Ok(())
    }
    fn probe_quota(&self) -> Result<UserQuota> {
        if let Some(gate) = self.probe_gate.lock().clone() {
            gate.enter();
        }
        let mut data = self.data.lock();
        record(&mut data, "probe_quota")?;
        if let Some(error) = &data.probe_error {
            bail!("{error}");
        }
        let email = data
            .probe_email
            .clone()
            .or_else(|| {
                data.live
                    .as_ref()
                    .and_then(|s| TokenInfo::decode(s.expose()).ok())
                    .and_then(|info| info.email)
            })
            .unwrap_or_default();
        if data.rotate {
            data.live = Some(token(&email, "rotated"));
        }
        if data.race_on_probe {
            data.app.running = true;
            data.app.pids = vec![555];
        }
        Ok(quota(&email, data.probe_remaining))
    }
    fn supports_direct_quota(&self) -> bool {
        self.data.lock().direct_quota
    }
    fn probe_quota_for_secret(
        &self,
        secret: &Secret,
    ) -> Result<Option<(UserQuota, Option<Secret>)>> {
        if !self.data.lock().direct_quota {
            return Ok(None);
        }
        if let Some(gate) = self.probe_gate.lock().clone() {
            gate.enter();
        }
        let mut data = self.data.lock();
        record(&mut data, "probe_quota_for_secret")?;
        if let Some(error) = &data.probe_error {
            bail!("{error}");
        }
        let email = data
            .probe_email
            .clone()
            .or_else(|| {
                TokenInfo::decode(secret.expose())
                    .ok()
                    .and_then(|info| info.email)
            })
            .unwrap_or_default();
        let rotated = data.rotate.then(|| token(&email, "rotated-direct"));
        Ok(Some((quota(&email, data.probe_remaining), rotated)))
    }
    fn prepare_switch(&self) -> Result<UserQuota> {
        {
            let mut data = self.data.lock();
            record(&mut data, "prepare_switch")?;
            if !data.switch_auth_valid {
                bail!(
                    "Kayıtlı hesabın Antigravity oturumu doğrulanmadı; yeni Google girişi başlatılmadı."
                );
            }
        }
        self.probe_quota()
    }
    fn auth_status(&self) -> Result<Option<AuthStatus>> {
        let mut data = self.data.lock();
        record(&mut data, "auth_status")?;
        if let Some(email) = data.auth_email_change.clone() {
            data.live = Some(token(&email, "other-auth"));
        }
        if data.auth_pid_change {
            data.app.pids = vec![999];
        }
        Ok(data.auth.clone())
    }
    fn login(&self, publish: &mut dyn FnMut(&str)) -> Result<Secret> {
        let (url, secret) = {
            let mut data = self.data.lock();
            record(&mut data, "login")?;
            (data.login_url.clone(), data.login_token.clone())
        };
        publish(&url);
        if let Some(gate) = self.login_gate.lock().clone() {
            gate.enter();
        }
        secret.ok_or_else(|| anyhow::anyhow!("Sahte OAuth yanıtı yok."))
    }
    fn notify(&self, _title: &str, _body: &str) -> Result<()> {
        record(&mut self.data.lock(), "notify")
    }
}
struct Fixture {
    _temp: tempfile::TempDir,
    storage: Storage,
    service: Service,
    fake: Arc<Fake>,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("aio")).unwrap();
        let fake = Arc::new(Fake::default());
        let service = Service::new(storage.clone(), fake.clone()).unwrap();
        Self {
            _temp: temp,
            storage,
            service,
            fake,
        }
    }
    fn accounts(&self) {
        self.fake.live("main@example.test", "first");
        self.service.bootstrap().unwrap();
        self.fake.live("second@example.test", "second");
        self.service
            .capture("second", Some("İkinci"), false, false)
            .unwrap();
    }
    fn switch(&self, name: &str, validate: bool) -> Result<SwitchResult> {
        self.service.switch(
            name,
            SwitchOptions {
                launch: Some(false),
                validate,
                ..Default::default()
            },
        )
    }
}

#[test]
fn cancelling_only_login_preserves_live_and_allows_an_immediate_retry() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().login_token = Some(token("third@example.test", "new-login"));
    let raw = f.fake.raw();
    let gate = Arc::new(Gate::default());
    *f.fake.login_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.login());
    gate.wait();
    assert!(f.service.cancel_login());
    assert!(!f.service.is_cancelled());
    gate.release();
    assert!(
        worker
            .join()
            .unwrap()
            .unwrap_err()
            .is::<aio_core::Cancelled>()
    );
    assert_eq!(f.fake.raw(), raw);
    assert!(f.fake.vault("third").is_none());
    assert!(!f.service.cancel_login());
    *f.fake.login_gate.lock() = None;
    let captured = f.service.login().unwrap();
    assert_eq!(captured.profile.email, "third@example.test");
    assert_eq!(f.fake.raw(), raw);
    assert_eq!(f.service.snapshot().unwrap().login.status, "success");
}

#[test]
fn queued_login_cancelled_before_start_never_calls_backend_or_saves_token() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().login_token = Some(token("third@example.test", "new-login"));
    let state = fs::read(f.storage.state_path()).unwrap();
    let request = aio_core::Cancellation::default();
    request.cancel();
    assert!(
        f.service
            .login_with_cancellation(request)
            .unwrap_err()
            .is::<aio_core::Cancelled>()
    );
    assert_eq!(f.fake.count("login"), 0);
    assert!(f.fake.vault("third").is_none());
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
    assert_eq!(f.service.snapshot().unwrap().login.status, "cancelled");
    assert!(!f.service.is_cancelled());
}

#[test]
fn cancelled_refresh_restores_raw_session_without_poisoning_cache_or_state() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.33))
        .unwrap();
    let raw = f.fake.raw();
    let app_storage = f.fake.data.lock().app_storage.clone();
    let state = fs::read(f.storage.state_path()).unwrap();
    let path = f.storage.quota_cache_path("main").unwrap();
    let cache = fs::read(&path).unwrap();
    let vault = f.fake.vault("main");
    let gate = Arc::new(Gate::default());
    *f.fake.probe_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.refresh_one("main", true));
    gate.wait();
    assert_ne!(f.fake.raw(), raw);
    f.service.request_cancel();
    gate.release();
    let error = worker.join().unwrap().unwrap_err();
    assert!(error.is::<aio_core::Cancelled>());
    assert_eq!(f.fake.raw(), raw);
    assert_eq!(f.fake.data.lock().app_storage, app_storage);
    assert_eq!(f.fake.vault("main"), vault);
    assert_eq!(fs::read(path).unwrap(), cache);
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
}

#[test]
fn cancelled_scan_never_probes_the_next_account() {
    let f = Fixture::new();
    f.accounts();
    let raw = f.fake.raw();
    let gate = Arc::new(Gate::default());
    *f.fake.probe_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.refresh_all(true));
    gate.wait();
    f.service.request_cancel();
    gate.release();
    assert!(
        worker
            .join()
            .unwrap()
            .unwrap_err()
            .is::<aio_core::Cancelled>()
    );
    assert_eq!(f.fake.count("probe_quota"), 1);
    assert_eq!(f.fake.raw(), raw);
    let snapshot = f.service.snapshot().unwrap();
    assert!(!snapshot.refresh.running);
    assert_eq!(snapshot.refresh.done, 1);
    assert_eq!(snapshot.refresh.total, 2);
    assert!(snapshot.refresh.error.unwrap().contains("iptal"));
}

#[test]
fn cancelled_switch_rolls_back_before_commit_and_does_not_launch_app() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.33))
        .unwrap();
    let state = fs::read(f.storage.state_path()).unwrap();
    let path = f.storage.quota_cache_path("main").unwrap();
    let cache = fs::read(&path).unwrap();
    let vault = f.fake.vault("main");
    let raw = f.fake.raw();
    let app_storage = f.fake.data.lock().app_storage.clone();
    let gate = Arc::new(Gate::default());
    *f.fake.probe_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || {
        service.switch(
            "main",
            SwitchOptions {
                launch: Some(true),
                ..Default::default()
            },
        )
    });
    gate.wait();
    f.service.request_cancel();
    gate.release();
    assert!(
        worker
            .join()
            .unwrap()
            .unwrap_err()
            .is::<aio_core::Cancelled>()
    );
    assert_eq!(f.fake.raw(), raw);
    assert_eq!(f.fake.vault("main"), vault);
    assert_eq!(f.fake.data.lock().app_storage, app_storage);
    assert_eq!(fs::read(path).unwrap(), cache);
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
    assert_eq!(f.fake.count("start_app"), 0);
}

#[test]
fn cancelled_oauth_result_is_never_saved_as_a_profile() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().login_token = Some(token("third@example.test", "oauth-result"));
    let raw = f.fake.raw();
    let state = fs::read(f.storage.state_path()).unwrap();
    let gate = Arc::new(Gate::default());
    *f.fake.login_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.login());
    gate.wait();
    f.service.request_cancel();
    gate.release();
    assert!(
        worker
            .join()
            .unwrap()
            .unwrap_err()
            .is::<aio_core::Cancelled>()
    );
    assert_eq!(f.fake.raw(), raw);
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
    assert!(f.fake.vault("third").is_none());
    let snapshot = f.service.snapshot().unwrap();
    assert!(!snapshot.login.running);
    assert_eq!(snapshot.login.status, "cancelled");
    assert!(snapshot.login.auth_url.is_none());
}

#[test]
fn restoration_failure_takes_precedence_over_cancellation() {
    let f = Fixture::new();
    f.accounts();
    let gate = Arc::new(Gate::default());
    *f.fake.probe_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.refresh_one("main", true));
    gate.wait();
    f.fake.fail_next("write_live");
    f.service.request_cancel();
    gate.release();
    let error = worker.join().unwrap().unwrap_err();
    assert!(!error.is::<aio_core::Cancelled>());
    assert!(
        error
            .to_string()
            .contains("Geri alma/oturum geri yükleme de başarısız")
    );
    assert_eq!(f.fake.count("restore_app_storage"), 1);
    assert!(!f.storage.quota_cache_path("main").unwrap().exists());
}

#[test]
fn cancelled_lock_wait_stops_without_waiting_for_another_operation() {
    let f = Fixture::new();
    f.accounts();
    let waiting = Service::new(f.storage.clone(), f.fake.clone()).unwrap();
    let cancel = waiting.clone();
    let gate = Arc::new(Gate::default());
    *f.fake.probe_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let probe = thread::spawn(move || service.refresh_one("main", true));
    gate.wait();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || tx.send(waiting.start_app()).unwrap());
    cancel.request_cancel();
    let result = rx.recv_timeout(Duration::from_secs(2));
    gate.release();
    probe.join().unwrap().unwrap();
    worker.join().unwrap();
    assert!(result.unwrap().unwrap_err().is::<aio_core::Cancelled>());
    assert_eq!(f.fake.count("start_app"), 0);
}

#[test]
fn manual_live_switch_synchronizes_active_metadata_without_token_writes() {
    let f = Fixture::new();
    f.accounts();
    f.fake.live("main@example.test", "manual");
    let writes = f.fake.count("write_live");
    let snapshot = f.service.snapshot_fresh().unwrap();
    assert_eq!(snapshot.active.as_deref(), Some("main"));
    assert!(snapshot.live.matches_active);
    assert_eq!(
        f.storage.load_state().unwrap().active.as_deref(),
        Some("main")
    );
    assert_eq!(f.fake.count("write_live"), writes);
}
#[test]
fn service_is_clone_send_sync() {
    fn check<T: Clone + Send + Sync>() {}
    check::<Service>();
}
#[test]
fn bootstrap_captures_and_syncs_rotated_token_without_rewriting_unchanged_vault() {
    let f = Fixture::new();
    f.fake.live("main@example.test", "original");
    let first = f.service.bootstrap().unwrap();
    assert_eq!(first.active.as_deref(), Some("main"));
    assert_eq!(first.primary, first.active);
    f.service.bootstrap().unwrap();
    assert_eq!(f.fake.count("write_vault:main"), 1);
    f.fake.live("MAIN@example.test", "rotated");
    f.service.bootstrap().unwrap();
    assert_eq!(f.fake.count("write_vault:main"), 2);
    assert_eq!(f.fake.vault("main"), f.fake.raw());
}
#[test]
fn capture_conflicts_and_unknown_orphan_vault_are_preserved() {
    let f = Fixture::new();
    f.accounts();
    assert!(f.service.capture("another", None, false, false).is_err());
    assert!(f.service.capture("SECOND", None, true, false).is_err());
    f.fake.live("third@example.test", "third");
    assert!(f.service.capture("main", None, false, false).is_err());
    f.fake
        .data
        .lock()
        .vault
        .insert("orphan".into(), token("old@example.test", "old"));
    let before = f.fake.vault("orphan");
    assert!(f.service.capture("orphan", None, false, false).is_err());
    assert_eq!(f.fake.vault("orphan"), before);
    assert!(f.service.capture("../outside", None, false, false).is_err());
}
#[test]
fn capture_partial_write_rolls_back_vault_and_cache() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.vault("second");
    f.storage
        .save_quota_cache("second", &quota("second@example.test", 0.61))
        .unwrap();
    let cache = fs::read(f.storage.quota_cache_path("second").unwrap()).unwrap();
    f.fake.live("second@example.test", "new");
    f.fake.fail_next("write_vault:second");
    assert!(f.service.capture("second", None, true, false).is_err());
    assert_eq!(f.fake.vault("second"), before);
    assert_eq!(
        fs::read(f.storage.quota_cache_path("second").unwrap()).unwrap(),
        cache
    );
}
#[test]
fn identity_overwrite_invalidates_quota_cache() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("second", &quota("second@example.test", 0.2))
        .unwrap();
    f.fake.live("new@example.test", "new");
    let result = f.service.capture("second", None, true, false).unwrap();
    assert!(!result.already);
    assert_eq!(result.profile.email, "new@example.test");
    assert!(f.storage.load_quota_cache("second").unwrap().is_none());
}
#[test]
fn switch_requires_explicit_stop_and_force_is_forwarded() {
    let f = Fixture::new();
    f.accounts();
    {
        let mut data = f.fake.data.lock();
        data.app.running = true;
        data.app.pids = vec![1, 2];
    }
    assert!(f.switch("main", false).is_err());
    assert_eq!(f.fake.count("write_live"), 0);
    let result = f
        .service
        .switch(
            "main",
            SwitchOptions {
                stop: true,
                force: true,
                launch: Some(false),
                validate: false,
            },
        )
        .unwrap();
    assert!(result.stopped);
    assert_eq!(f.fake.count("stop_app"), 1);
    assert_eq!(
        f.storage.load_state().unwrap().active.as_deref(),
        Some("main")
    );
}
#[test]
fn switch_identity_is_required_and_exact_not_substring() {
    let f = Fixture::new();
    f.accounts();
    for secret in [
        Secret::new(r#"{"token":{"access_token":"test"}}"#),
        token("main@example.test.evil", "bad"),
    ] {
        f.fake.data.lock().vault.insert("main".into(), secret);
        assert!(f.switch("main", false).is_err());
    }
    assert_eq!(f.fake.count("write_live"), 0);
}
#[test]
fn switch_prepares_native_session_and_identity_before_launch_without_oauth() {
    let f = Fixture::new();
    f.accounts();
    {
        let mut data = f.fake.data.lock();
        data.rotate = true;
        data.events.clear();
    }
    let result = f
        .service
        .switch(
            "main",
            SwitchOptions {
                launch: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(result.launched);
    assert_eq!(f.fake.count("login"), 0);
    assert_eq!(f.fake.count("prepare_switch"), 1);
    assert_eq!(f.fake.count("probe_quota"), 1);
    assert_eq!(f.fake.vault("main"), f.fake.raw());
    let data = f.fake.data.lock();
    let position = |name| data.events.iter().position(|event| event == name).unwrap();
    assert!(position("write_live") < position("prepare_switch"));
    assert!(position("prepare_switch") < position("probe_quota"));
    assert!(position("probe_quota") < position("start_app"));
}

#[test]
fn auth_rejection_restores_previous_session_and_never_launches_or_logs_in() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().switch_auth_valid = false;
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.33))
        .unwrap();
    let live = f.fake.raw();
    let vault = f.fake.vault("main");
    let app_storage = f.fake.data.lock().app_storage.clone();
    let state = fs::read(f.storage.state_path()).unwrap();
    let cache_path = f.storage.quota_cache_path("main").unwrap();
    let cache = fs::read(&cache_path).unwrap();
    let error = f
        .service
        .switch(
            "main",
            SwitchOptions {
                launch: Some(true),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("oturumu doğrulanmadı"));
    assert_eq!(f.fake.count("prepare_switch"), 1);
    assert_eq!(f.fake.count("probe_quota"), 0);
    assert_eq!(f.fake.count("start_app"), 0);
    assert_eq!(f.fake.count("login"), 0);
    assert_eq!(f.fake.raw(), live);
    assert_eq!(f.fake.vault("main"), vault);
    assert_eq!(f.fake.data.lock().app_storage, app_storage);
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
    assert_eq!(fs::read(cache_path).unwrap(), cache);
}

#[test]
fn flat_profile_is_normalized_for_handoff_but_preserved_on_rollback() {
    let f = Fixture::new();
    f.accounts();
    let target = Secret::new(
        serde_json::json!({"access_token":"fixture-flat","refresh_token":"fixture-refresh","id_token_email":"main@example.test","auth_method":"consumer","custom":17}).to_string(),
    );
    {
        let mut data = f.fake.data.lock();
        data.vault.insert("main".into(), target.clone());
        data.switch_auth_valid = false;
    }
    let original = f.fake.raw();
    assert!(f.switch("main", true).is_err());
    assert_eq!(f.fake.raw(), original);
    assert_eq!(f.fake.vault("main").as_deref(), Some(target.expose()));
    f.fake.data.lock().switch_auth_valid = true;
    f.switch("main", true).unwrap();
    let native: serde_json::Value = serde_json::from_str(&f.fake.raw().unwrap()).unwrap();
    assert_eq!(native["token"]["access_token"], "fixture-flat");
    assert_eq!(native["id_token_email"], "main@example.test");
    assert_eq!(native["custom"], 17);
    assert!(native.get("access_token").is_none());
    assert_eq!(f.fake.vault("main"), f.fake.raw());
    assert_eq!(f.fake.count("login"), 0);
}

#[test]
fn switch_success_refreshes_target_and_preserves_original_live_rotation() {
    let f = Fixture::new();
    f.accounts();
    f.fake.live("second@example.test", "second-live-rotated");
    let before = f.fake.raw();
    f.fake.data.lock().rotate = true;
    let result = f.switch("main", true).unwrap();
    assert!(!result.launched);
    assert_eq!(f.fake.count("login"), 0);
    assert_eq!(f.fake.vault("second"), before);
    assert_eq!(f.fake.vault("main"), f.fake.raw());
    assert_eq!(
        f.storage
            .load_quota_cache("main")
            .unwrap()
            .unwrap()
            .email
            .as_deref(),
        Some("main@example.test")
    );
}
#[test]
fn failed_switch_restores_exact_raw_live_app_storage_state_vault_and_cache() {
    let f = Fixture::new();
    f.accounts();
    let original = Secret::new(
        " {\"token\":{\"access_token\":\"original\"},\"id_token_email\":\"second@example.test\",\"extra\":17}\n",
    );
    f.fake.data.lock().live = Some(original.clone());
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.33))
        .unwrap();
    let state = fs::read(f.storage.state_path()).unwrap();
    let cache = fs::read(f.storage.quota_cache_path("main").unwrap()).unwrap();
    let vault = f.fake.vault("main");
    let app_storage = f.fake.data.lock().app_storage.clone();
    f.fake.data.lock().probe_email = Some("main@example.test.evil".into());
    assert!(f.switch("main", true).is_err());
    assert_eq!(f.fake.raw().as_deref(), Some(original.expose()));
    assert_eq!(f.fake.vault("main"), vault);
    assert_eq!(f.fake.data.lock().app_storage, app_storage);
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
    assert_eq!(
        fs::read(f.storage.quota_cache_path("main").unwrap()).unwrap(),
        cache
    );
}
#[test]
fn partial_live_write_is_rolled_back_and_no_secret_leaks() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.raw();
    f.fake.fail_next("write_live");
    let error = f.switch("main", false).unwrap_err().to_string();
    assert_eq!(f.fake.raw(), before);
    assert!(!error.contains("never-display"));
    assert!(error.contains("redacted"));
}
#[test]
fn restoration_failure_is_reported_and_both_restorations_attempted() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().probe_error = Some("Doğrulama başarısız".into());
    f.fake.fail_in("write_live", 2);
    f.fake.fail_next("restore_app_storage");
    let error = f.switch("main", true).unwrap_err().to_string();
    assert!(error.contains("geri yükleme de başarısız"));
    assert_eq!(f.fake.count("restore_app_storage"), 1);
    assert!(!error.contains("never-display"));
}
#[test]
fn switch_saves_unknown_live_in_vault_never_a_token_file() {
    let f = Fixture::new();
    f.accounts();
    f.fake.live("unknown@example.test", "unregistered");
    let before = f.fake.raw();
    f.switch("main", false).unwrap();
    let data = f.fake.data.lock();
    let backups: Vec<_> = data
        .vault
        .iter()
        .filter(|(name, _)| name.starts_with("_live-"))
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0].1.expose(), before.as_deref().unwrap());
    assert!(
        fs::read_dir(f.storage.backups_dir())
            .unwrap()
            .next()
            .is_none()
    );
}
#[test]
fn application_start_race_before_swap_does_not_change_live() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.raw();
    let at = f.fake.count("app_info") + 2;
    f.fake.data.lock().race_app_call = Some(at);
    assert!(f.switch("main", false).is_err());
    assert_eq!(f.fake.raw(), before);
    assert_eq!(f.fake.count("write_live"), 0);
}
#[test]
fn application_race_during_probe_stops_unsafe_restoration_and_reports_it() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().race_on_probe = true;
    let error = f.switch("main", true).unwrap_err().to_string();
    assert!(error.contains("geri yükleme de başarısız"));
    assert_eq!(f.fake.count("write_live"), 1);
    assert_eq!(
        f.storage.load_state().unwrap().active.as_deref(),
        Some("second")
    );
}
#[test]
fn live_read_failure_is_never_treated_as_absent() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.raw();
    f.fake.fail_next("read_live");
    assert!(f.switch("main", false).is_err());
    assert_eq!(f.fake.raw(), before);
    assert_eq!(f.fake.count("write_live"), 0);
}
#[test]
fn rename_and_delete_guard_active_and_live_identity() {
    let f = Fixture::new();
    f.accounts();
    // second aktif ve canlı olduğu için silinemez.
    assert!(f.service.delete("second").is_err());
    let renamed = f.service.rename("main", "ana").unwrap();
    assert_eq!(renamed.name, "ana");
    assert!(f.fake.vault("main").is_none());
    assert!(f.fake.vault("ana").is_some());
    // Aktif olmayan profil silinebilir.
    f.service.delete("ana").unwrap();
    assert!(!f.storage.load_state().unwrap().profiles.contains_key("ana"));
    assert!(f.fake.vault("ana").is_none());
}
#[test]
fn rename_partial_delete_failure_restores_both_vault_records_and_state() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.vault("second");
    f.fake.fail_next("delete_vault:second");
    assert!(f.service.rename("second", "new").is_err());
    assert_eq!(f.fake.vault("second"), before);
    assert!(f.fake.vault("new").is_none());
    assert!(
        f.storage
            .load_state()
            .unwrap()
            .profiles
            .contains_key("second")
    );
}
#[test]
fn rename_state_save_failure_restores_source_vault_and_authoritative_state() {
    let f = Fixture::new();
    f.accounts();
    let state = fs::read(f.storage.state_path()).unwrap();
    let before = f.fake.vault("second");
    f.storage
        .save_quota_cache("second", &quota("second@example.test", 0.33))
        .unwrap();
    let cache = fs::read(f.storage.quota_cache_path("second").unwrap()).unwrap();
    fs::create_dir_all(f.storage.profile_dir("new").unwrap().join("profile.json")).unwrap();
    assert!(f.service.rename("second", "new").is_err());
    assert_eq!(f.fake.vault("second"), before);
    assert!(f.fake.vault("new").is_none());
    assert_eq!(fs::read(f.storage.state_path()).unwrap(), state);
    assert_eq!(
        fs::read(f.storage.quota_cache_path("second").unwrap()).unwrap(),
        cache
    );
}
#[test]
fn refresh_swaps_restores_exact_raw_and_synchronizes_rotated_target() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.raw();
    let app = f.fake.data.lock().app_storage.clone();
    f.fake.data.lock().rotate = true;
    let result = f.service.refresh_one("main", true).unwrap();
    assert!(result.ok);
    assert_eq!(f.fake.raw(), before);
    assert_eq!(f.fake.data.lock().app_storage, app);
    assert!(f.fake.vault("main").unwrap().contains("rotated"));
    assert_eq!(f.fake.count("notify"), 0);
}
#[test]
fn refresh_with_absent_live_restores_absence() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().live = None;
    assert!(f.service.refresh_one("main", true).unwrap().ok);
    assert!(f.fake.raw().is_none());
}
#[test]
fn refresh_of_live_account_does_not_swap_even_when_application_running() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().app.running = true;
    assert!(f.service.refresh_one("second", true).unwrap().ok);
    assert_eq!(f.fake.count("write_live"), 0);
    assert!(f.service.refresh_one("main", true).is_err());
    assert_eq!(f.fake.count("write_live"), 0);
}
#[test]
fn failed_refresh_keeps_last_good_rows_stale_without_identity_reuse() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.99998707))
        .unwrap();
    f.fake.data.lock().probe_error = Some("401 login gerekli".into());
    let result = f.service.refresh_one("main", true).unwrap();
    assert!(!result.ok && result.stale && result.needs_login);
    assert_eq!(result.groups[0].remaining, Some(0.99998707));
    assert!(f.storage.load_state().unwrap().profiles["main"].needs_login);
    f.storage
        .save_quota_cache("main", &quota("wrong@example.test", 0.1))
        .unwrap();
    assert!(
        f.service
            .refresh_one("main", true)
            .unwrap()
            .groups
            .is_empty()
    );
}
#[test]
fn refresh_restoration_failure_is_an_error_not_a_cached_success() {
    let f = Fixture::new();
    f.accounts();
    f.fake.fail_in("write_live", 2);
    let error = f.service.refresh_one("main", true).unwrap_err().to_string();
    assert!(error.contains("geri yükleme de başarısız"));
    assert!(f.storage.load_quota_cache("main").unwrap().is_none());
}
#[test]
fn refresh_cache_respects_external_replacement_deletion_and_force() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.9))
        .unwrap();
    assert_eq!(
        f.service
            .refresh_one("main", false)
            .unwrap()
            .worst_remaining,
        Some(0.9)
    );
    assert_eq!(f.fake.count("probe_quota"), 0);
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.4))
        .unwrap();
    assert_eq!(
        f.service
            .snapshot()
            .unwrap()
            .accounts
            .iter()
            .find(|a| a.profile.name == "main")
            .unwrap()
            .quota
            .as_ref()
            .unwrap()
            .worst_remaining,
        Some(0.4)
    );
    f.storage.clear_quota_cache("main").unwrap();
    assert!(
        f.service
            .snapshot()
            .unwrap()
            .accounts
            .iter()
            .find(|a| a.profile.name == "main")
            .unwrap()
            .quota
            .is_none()
    );
    f.service.refresh_one("main", false).unwrap();
    assert_eq!(f.fake.count("probe_quota"), 1);
    f.service.refresh_one("main", true).unwrap();
    assert_eq!(f.fake.count("probe_quota"), 2);
}
#[test]
fn refresh_all_progress_and_running_app_protection() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().app.running = true;
    assert!(f.service.refresh_all(true).is_err());
    assert!(!f.service.snapshot().unwrap().refresh.running);
    f.fake.data.lock().app.running = false;
    assert_eq!(f.service.refresh_all(true).unwrap().len(), 2);
    let progress = f.service.snapshot().unwrap().refresh;
    assert_eq!(progress.done, 2);
    assert_eq!(progress.total, 2);
    assert!(!progress.running);
    assert!(progress.error.is_none());
    assert_eq!(f.fake.count("notify"), 0);
}
#[test]
fn warm_snapshot_never_waits_for_probe_keyring_lock_or_starts_network() {
    let f = Fixture::new();
    f.accounts();
    let gate = Arc::new(Gate::default());
    *f.fake.probe_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.refresh_one("main", true));
    gate.wait();
    let now = Instant::now();
    let snapshot = f.service.snapshot().unwrap();
    let elapsed = now.elapsed();
    gate.release();
    worker.join().unwrap().unwrap();
    assert!(elapsed < Duration::from_millis(250));
    assert_eq!(snapshot.accounts.len(), 2);
    assert_eq!(f.fake.count("auth_status"), 0);
}
#[test]
fn initial_fresh_snapshot_and_doctor_observe_installed_running_app_without_rpc() {
    let f = Fixture::new();
    f.fake.live("initial@example.test", "token");
    {
        let mut data = f.fake.data.lock();
        data.app.running = true;
        data.app.pids = vec![10];
    }
    let snapshot = f.service.snapshot_fresh().unwrap();
    assert!(snapshot.app.installed && snapshot.app.running && snapshot.live.available);
    assert_eq!(snapshot.live.email.as_deref(), Some("initial@example.test"));
    assert!(
        f.service
            .doctor(false)
            .unwrap()
            .iter()
            .any(|c| c.name == "Canlı keyring" && c.ok)
    );
    assert_eq!(f.fake.count("auth_status"), 0);
    assert_eq!(f.fake.count("probe_quota"), 0);
}
#[test]
fn auth_is_bound_to_email_pids_and_strict_google_verification_url() {
    let f = Fixture::new();
    f.accounts();
    {
        let mut data = f.fake.data.lock();
        data.app.running = true;
        data.app.pids = vec![10];
        data.auth = Some(AuthStatus {
            ineligible: true,
            has_valid_auth: true,
            verification_url: Some("https://accounts.google.com/verify?access_token=secret".into()),
            ..Default::default()
        });
    }
    let auth = f.service.refresh_auth().unwrap().unwrap();
    assert_eq!(auth.eligible, Some(false));
    assert!(auth.verification_url.is_none());
    assert!(f.service.snapshot_fresh().unwrap().live.auth.is_some());
    f.fake.data.lock().app.pids = vec![11];
    assert!(f.service.snapshot_fresh().unwrap().live.auth.is_none());
    f.fake.data.lock().auth_email_change = Some("different@example.test".into());
    assert!(f.service.refresh_auth().unwrap().is_none());
    f.fake.data.lock().auth_email_change = None;
    f.fake.data.lock().auth_pid_change = true;
    assert!(f.service.refresh_auth().unwrap().is_none());
}
#[test]
fn explicit_alert_evaluation_deduplicates_and_defers_escalation_and_reset() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.15))
        .unwrap();
    assert!(f.service.evaluate_alerts(true).unwrap()[0].notified);
    assert!(!f.service.evaluate_alerts(true).unwrap()[0].notified);
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.03))
        .unwrap();
    assert!(!f.service.evaluate_alerts(false).unwrap()[0].notified);
    assert!(f.service.evaluate_alerts(true).unwrap()[0].notified);
    let mut next = quota("main@example.test", 0.03);
    next.groups[0].reset_at = Some("2099-02-01T00:00:00Z".into());
    f.storage.save_quota_cache("main", &next).unwrap();
    f.service.evaluate_alerts(false).unwrap();
    assert!(f.service.evaluate_alerts(true).unwrap()[0].notified);
    assert_eq!(f.fake.count("notify"), 3);
}
#[test]
fn failed_notifier_and_disabled_notifications_do_not_consume_pending_alert() {
    let f = Fixture::new();
    f.accounts();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.01))
        .unwrap();
    f.fake.fail_next("notify");
    assert!(!f.service.evaluate_alerts(true).unwrap()[0].notified);
    assert!(f.service.evaluate_alerts(true).unwrap()[0].notified);
    let mut settings = f.storage.load_state().unwrap().settings;
    settings.desktop_notifications = false;
    f.service.update_settings(settings.clone()).unwrap();
    f.storage
        .save_quota_cache("main", &quota("main@example.test", 0.0))
        .unwrap();
    f.service.evaluate_alerts(true).unwrap();
    settings.desktop_notifications = true;
    f.service.update_settings(settings).unwrap();
    assert!(f.service.evaluate_alerts(true).unwrap()[0].notified);
}
#[test]
fn oauth_login_adds_account_without_mutating_original_live_and_rejects_unsafe_url() {
    let f = Fixture::new();
    f.accounts();
    let before = f.fake.raw();
    f.fake.data.lock().login_token = Some(token("third@example.test", "new"));
    let result = f.service.login().unwrap();
    assert_eq!(result.profile.email, "third@example.test");
    assert_eq!(f.fake.raw(), before);
    assert_eq!(
        f.storage.load_state().unwrap().active.as_deref(),
        Some("second")
    );
    f.fake.data.lock().login_url = "https://accounts.google.com.evil.test/auth".into();
    f.fake.data.lock().login_token = Some(token("fourth@example.test", "new"));
    assert!(f.service.login().is_err());
    let snapshot = f.service.snapshot().unwrap();
    assert!(snapshot.login.auth_url.is_none() && !snapshot.login.running);
    assert_eq!(snapshot.accounts.len(), 3);
}
#[test]
fn oauth_wait_releases_crossprocess_mutation_lock_and_exposes_only_safe_progress() {
    let f = Fixture::new();
    f.accounts();
    f.fake.data.lock().login_token = Some(token("third@example.test", "new"));
    let gate = Arc::new(Gate::default());
    *f.fake.login_gate.lock() = Some(gate.clone());
    let service = f.service.clone();
    let worker = thread::spawn(move || service.login());
    gate.wait();
    let snapshot = f.service.snapshot().unwrap();
    assert!(snapshot.login.running);
    assert!(
        snapshot
            .login
            .auth_url
            .as_deref()
            .unwrap()
            .starts_with("https://accounts.google.com/")
    );
    assert!(f.service.reset_login().is_err());
    assert!(f.service.refresh_all(true).is_err());
    f.service.set_primary("second").unwrap();
    gate.release();
    worker.join().unwrap().unwrap();
    f.service.reset_login().unwrap();
    assert_eq!(f.service.snapshot().unwrap().login.status, "idle");
}
#[test]
fn snapshot_and_storage_never_serialize_token_fields_or_debug_secret() {
    let f = Fixture::new();
    f.fake
        .live("main@example.test", "ya29.TEST_SENTINEL_ACCESS");
    f.service.bootstrap().unwrap();
    let encoded = serde_json::to_string(&f.service.snapshot_fresh().unwrap()).unwrap();
    let state = fs::read_to_string(f.storage.state_path()).unwrap();
    for text in [
        encoded,
        state,
        format!("{:?}", token("a@example.test", "TEST_SENTINEL_ACCESS")),
    ] {
        assert!(!text.contains("TEST_SENTINEL_ACCESS"));
        assert!(!text.contains("test-refresh"));
    }
}
#[test]
fn direct_quota_refreshes_other_and_all_while_running_without_swapping_live() {
    let f = Fixture::new();
    f.accounts();
    let live_before = f.fake.raw();
    {
        let mut data = f.fake.data.lock();
        data.app.running = true;
        data.direct_quota = true;
        data.rotate = true;
    }

    let snapshot = f.service.snapshot_fresh().unwrap();
    assert!(
        !snapshot
            .warnings
            .iter()
            .any(|w| w.contains("yalnızca canlı hesabın kotası"))
    );

    let one = f.service.refresh_one("main", true).unwrap();
    assert!(one.ok);
    assert_eq!(one.email.as_deref(), Some("main@example.test"));
    assert_eq!(f.fake.count("write_live"), 0);
    assert_eq!(f.fake.count("probe_quota"), 0);
    assert_eq!(f.fake.count("probe_quota_for_secret"), 1);
    assert_eq!(f.fake.raw(), live_before);
    assert!(f.fake.vault("main").unwrap().contains("rotated-direct"));

    let all = f.service.refresh_all(true).unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|q| q.ok));
    assert_eq!(f.fake.count("write_live"), 0);
    assert_eq!(f.fake.count("probe_quota"), 0);
    assert_eq!(f.fake.count("probe_quota_for_secret"), 3);
    assert_eq!(f.fake.raw(), live_before);
    assert!(f.fake.vault("second").unwrap().contains("rotated-direct"));
}
