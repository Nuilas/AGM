use super::*;
use aio_core::{Backend, Secret, Storage};
use std::sync::atomic::AtomicUsize;

struct EmptyBackend;
impl Backend for EmptyBackend {
    fn read_live(&self) -> anyhow::Result<Option<Secret>> {
        Ok(None)
    }
    fn write_live(&self, _: Option<&Secret>) -> anyhow::Result<()> {
        anyhow::bail!("Başlangıç testi canlı kayda yazamaz.")
    }
    fn read_vault(&self, _: &str) -> anyhow::Result<Option<Secret>> {
        Ok(None)
    }
    fn write_vault(&self, _: &str, _: &Secret) -> anyhow::Result<()> {
        anyhow::bail!("Başlangıç testi kasaya yazamaz.")
    }
    fn delete_vault(&self, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("Başlangıç testi kasa silemez.")
    }
    fn app_info(&self) -> anyhow::Result<aio_core::AppInfo> {
        Ok(Default::default())
    }
    fn stop_app(&self, _: bool) -> anyhow::Result<aio_core::StopResult> {
        anyhow::bail!("Başlangıç testi süreç durduramaz.")
    }
    fn start_app(&self) -> anyhow::Result<()> {
        anyhow::bail!("Başlangıç testi süreç başlatamaz.")
    }
    fn probe_quota(&self) -> anyhow::Result<aio_core::UserQuota> {
        anyhow::bail!("Başlangıç testi kota sorgulayamaz.")
    }
}

fn drain_until(model: &mut Model, condition: impl Fn(&Model) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let events: Vec<_> = model
            .events
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            model.apply_event(event);
        }
        if condition(model) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Başlangıç durumu zamanında değişmedi."
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn native_startup_failure_terminates_a_pending_login_without_losing_the_cause() {
    let mut model = init();
    model.demo = false;
    let request = model.cancellation.child();
    model.login_request = Some(request.clone());
    model.login_pending = true;
    model.busy = true;
    model.modal = Modal::Login;
    let (tx, _rx) = mpsc::sync_channel(1);
    model.jobs = Some(tx);
    model.apply_event(Event::StartupFailed(
        "Örnek veri klasörü sahibi hatalı: C:\\fixture\\aio".into(),
    ));
    assert!(request.is_cancelled());
    assert!(!model.cancellation.is_cancelled());
    assert!(!model.busy);
    assert!(!model.login_in_progress());
    assert_eq!(model.login_phase(), LoginPhase::Failed);
    assert!(model.login_message().contains("veri klasörü sahibi"));
    assert!(model.message.contains("veri klasörü sahibi"));
    assert!(model.jobs.is_none());
    model.begin_login();
    assert!(model.login_message().contains("veri klasörü sahibi"));
    model.dispatch(Command::Start);
    assert!(model.message.contains("veri klasörü sahibi"));
}

#[test]
fn login_waits_for_worker_readiness_and_does_not_use_an_unready_queue() {
    let mut model = init();
    model.demo = false;
    let (tx, rx) = mpsc::sync_channel(1);
    model.jobs = Some(tx);
    model.begin_login();
    assert_eq!(model.login_phase(), LoginPhase::Preparing);
    assert!(model.locked());
    assert!(rx.try_recv().is_err());
    assert!(!model.busy);
    assert!(model.login_message().contains("hizmeti başlatılıyor"));
}

#[test]
fn full_and_disconnected_queues_are_not_reported_as_the_same_failure() {
    let mut model = init();
    model.demo = false;
    model.worker_ready = true;
    let (tx, rx) = mpsc::sync_channel(1);
    tx.send(Command::Doctor).unwrap();
    model.jobs = Some(tx);
    model.begin_login();
    assert!(model.login_message().contains("kuyrukta"));
    assert!(model.worker_ready());
    assert!(model.startup_error().is_none());
    drop(rx);
    model.begin_login();
    assert!(!model.worker_ready());
    assert!(
        model
            .startup_error()
            .unwrap()
            .contains("bağlantısı kapandı")
    );
    assert!(!model.can_retry_startup());
    assert!(!model.login_in_progress());
}

#[test]
fn startup_retry_creates_one_new_worker_and_recovers_to_ready() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let mut model = init();
    model.demo = false;
    model.service_factory = Arc::new(move |cancellation| {
        if count.fetch_add(1, Ordering::AcqRel) == 0 {
            anyhow::bail!("fixture-owner-failure");
        }
        Service::new_with_cancellation(storage.clone(), Arc::new(EmptyBackend), cancellation)
    });
    setup(&mut model, Arc::new(|| {}));
    setup(&mut model, Arc::new(|| {}));
    drain_until(&mut model, |m| m.startup_error().is_some());
    assert_eq!(attempts.load(Ordering::Acquire), 1);
    assert!(model.can_retry_startup());
    model.retry_startup();
    model.retry_startup();
    drain_until(&mut model, Model::worker_ready);
    assert_eq!(attempts.load(Ordering::Acquire), 2);
    assert!(model.startup_error().is_none());
    assert!(!model.cancellation.is_cancelled());
}

#[test]
fn rendered_retry_button_restarts_worker_and_restores_account_actions() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let mut model = init();
    model.demo = false;
    model.service_factory = Arc::new(move |cancellation| {
        if count.fetch_add(1, Ordering::AcqRel) == 0 {
            anyhow::bail!("rendered-startup-fixture-failure");
        }
        Service::new_with_cancellation(storage.clone(), Arc::new(EmptyBackend), cancellation)
    });
    setup(&mut model, Arc::new(|| {}));
    drain_until(&mut model, |m| m.startup_error().is_some());
    let mut runtime = rune::Runtime::new(
        model,
        crate::views::view,
        (1240.0, 820.0),
        rune::Env::new(true, 1.0),
    );
    runtime.frame(0.0);
    runtime.frame(1.0 / 60.0);
    let (x, y) = runtime
        .find("retry-service")
        .expect("Başlangıç yeniden deneme düğmesi görünmeli.");
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    for _ in 0..3 {
        runtime.frame(1.0 / 60.0);
    }
    assert!(
        runtime.state.startup_error().is_none(),
        "Yeniden deneme tıklaması işlenmedi; düğme {:?}, nokta ({x}, {y})",
        runtime.presented("retry-service")
    );
    drain_until(&mut runtime.state, Model::worker_ready);
    runtime.update(|_, tx| tx.instant());
    runtime.frame(0.0);
    assert!(runtime.find("startup-error").is_none());
    assert_eq!(attempts.load(Ordering::Acquire), 2);
    let (x, y) = runtime
        .find("add-account")
        .expect("Hazır hizmette hesap ekleme açılmalı.");
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    runtime.frame(1.0 / 60.0);
    assert_eq!(runtime.state.modal, Modal::Add);
}

#[test]
fn startup_retry_failure_is_visible_again_and_never_spins_automatically() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let mut model = init();
    model.demo = false;
    model.service_factory = Arc::new(move |_| {
        count.fetch_add(1, Ordering::AcqRel);
        anyhow::bail!("persistent-fixture-owner-failure")
    });
    setup(&mut model, Arc::new(|| {}));
    drain_until(&mut model, |m| m.startup_error().is_some());
    model.retry_startup();
    drain_until(&mut model, |m| m.startup_error().is_some());
    assert_eq!(attempts.load(Ordering::Acquire), 2);
    assert!(
        model
            .login_message()
            .contains("persistent-fixture-owner-failure")
    );
    assert!(!model.worker_ready());
}
