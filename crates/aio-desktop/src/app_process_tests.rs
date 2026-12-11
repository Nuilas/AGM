use super::*;
use aio_core::{AppInfo, Backend, Secret, StopResult, Storage, UserQuota};
use std::sync::atomic::AtomicUsize;

struct RemainingBackend {
    remaining: Vec<u32>,
    stops: AtomicUsize,
    live_reads: AtomicUsize,
    probes: AtomicUsize,
}

impl Backend for RemainingBackend {
    fn read_live(&self) -> anyhow::Result<Option<Secret>> {
        self.live_reads.fetch_add(1, Ordering::Relaxed);
        anyhow::bail!("Test canlı kimlik kaydına erişemez.")
    }
    fn write_live(&self, _: Option<&Secret>) -> anyhow::Result<()> {
        anyhow::bail!("Test canlı kimlik kaydını değiştiremez.")
    }
    fn read_vault(&self, _: &str) -> anyhow::Result<Option<Secret>> {
        anyhow::bail!("Test profil kasasına erişemez.")
    }
    fn write_vault(&self, _: &str, _: &Secret) -> anyhow::Result<()> {
        anyhow::bail!("Test profil kasasını değiştiremez.")
    }
    fn delete_vault(&self, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("Test profil kaydı silemez.")
    }
    fn app_info(&self) -> anyhow::Result<AppInfo> {
        Ok(AppInfo::default())
    }
    fn stop_app(&self, force: bool) -> anyhow::Result<StopResult> {
        assert!(!force, "UI otomatik zorla sonlandırma istememeli.");
        self.stops.fetch_add(1, Ordering::Relaxed);
        Ok(StopResult {
            remaining: self.remaining.clone(),
            ..Default::default()
        })
    }
    fn start_app(&self) -> anyhow::Result<()> {
        anyhow::bail!("Test uygulama başlatamaz.")
    }
    fn probe_quota(&self) -> anyhow::Result<UserQuota> {
        self.probes.fetch_add(1, Ordering::Relaxed);
        anyhow::bail!("Test kota sunucusuna erişemez.")
    }
}

#[test]
fn incomplete_stop_reports_pids_and_never_reads_credentials_or_quota() {
    let temporary = tempfile::tempdir().unwrap();
    let storage = Storage::new(temporary.path().join("aio")).unwrap();
    let backend = Arc::new(RemainingBackend {
        remaining: vec![101, 202],
        stops: AtomicUsize::new(0),
        live_reads: AtomicUsize::new(0),
        probes: AtomicUsize::new(0),
    });
    let service = Service::new(storage, backend.clone()).unwrap();
    let message = execute(&service, Command::Stop).unwrap_err().to_string();
    assert!(message.contains("Son kapatma denemesinde"));
    assert!(message.contains("PID: 101, 202"));
    assert!(message.contains("kapatma tamamlanmadı"));
    assert!(message.contains("Oturum güvenliği"));
    assert_eq!(backend.stops.load(Ordering::Relaxed), 1);
    assert_eq!(backend.live_reads.load(Ordering::Relaxed), 0);
    assert_eq!(backend.probes.load(Ordering::Relaxed), 0);
}

#[test]
fn already_closed_application_passes_the_stop_guard() {
    assert!(require_stopped(&StopResult::default(), "kota okunmadı").is_ok());
    assert!(
        require_stopped(
            &StopResult {
                stopped: vec![101],
                remaining: vec![],
                forced: false,
            },
            "tarama yapılmadı"
        )
        .is_ok()
    );
}

#[test]
fn stop_failure_is_readable_in_the_rendered_status() {
    let message = require_stopped(
        &StopResult {
            remaining: vec![101, 202],
            ..Default::default()
        },
        "kota okunmadı",
    )
    .unwrap_err()
    .to_string();
    for width in [1240.0, 640.0] {
        let mut model = init();
        crate::demo::dashboard(&mut model);
        model.apply_event(Event::Finished {
            message: message.clone(),
            error: true,
        });
        let mut runtime = rune::Runtime::new(
            model,
            crate::views::view,
            (width, 820.0),
            rune::Env::new(true, 1.0),
        );
        runtime.frame(0.0);
        runtime.frame(1.0 / 60.0);
        assert!(runtime.elements().iter().any(|element| {
            !element.exiting
                && element.text.as_deref().is_some_and(|text| {
                    text.contains("PID: 101, 202") && text.contains("Son kapatma denemesinde")
                })
        }));
    }
}
