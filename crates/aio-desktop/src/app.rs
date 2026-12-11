use aio_core::{Service, Settings, Snapshot, SwitchOptions};
use rune::{TextEdit, Tx, Waker};
use std::{
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Modal {
    None,
    Add,
    Login,
    Rename(String),
    Delete(String),
    Switch(String),
    Stop,
    Settings,
    Export,
    Import,
    Doctor,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoginPhase {
    Idle,
    Preparing,
    Waiting,
    Cancelling,
    Success,
    Cancelled,
    Failed,
    Demo,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Filter {
    #[default]
    All,
    Paid,
    Free,
    Attention,
    Available,
    Unknown,
    Active,
}
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Default,
    QuotaDown,
    QuotaUp,
    Name,
}
#[derive(Clone)]
pub enum Command {
    RefreshOne {
        name: String,
    },
    RefreshAll,
    Capture {
        name: String,
        label: String,
        overwrite: bool,
    },
    Switch {
        name: String,
        stop: bool,
    },
    Rename {
        old: String,
        new: String,
    },
    Delete(String),
    Login {
        cancellation: aio_core::Cancellation,
    },
    ResetLogin,
    Start,
    Stop,
    Settings(Settings),
    Export {
        path: PathBuf,
        passphrase: aio_core::Secret,
    },
    Import {
        path: PathBuf,
        passphrase: aio_core::Secret,
        overwrite: bool,
    },
    Doctor,
    CheckUpdate,
    InstallUpdate(aio_core::updater::UpdateInfo),
}
type ServiceFactory = Arc<dyn Fn(aio_core::Cancellation) -> anyhow::Result<Service> + Send + Sync>;

pub enum Event {
    Ready(Service),
    StartupFailed(String),
    Snapshot {
        sequence: u64,
        data: Box<Snapshot>,
        renamed: Option<(String, String)>,
    },
    Notice {
        sequence: u64,
        message: String,
    },
    Finished {
        message: String,
        error: bool,
    },
    LoginFinished {
        sequence: u64,
        message: String,
        error: bool,
        cancelled: bool,
    },
    Doctor(Vec<aio_core::Check>),
    UpdateChecked(Result<aio_core::updater::UpdateInfo, String>),
    UpdateLaunched(String),
}

pub struct Model {
    pub snapshot: Snapshot,
    pub selected: Option<String>,
    pub overview: bool,
    pub material: crate::material::Material,
    pub search: TextEdit,
    pub filter: Filter,
    pub sort: Sort,
    pub modal: Modal,
    pub name: TextEdit,
    pub label: TextEdit,
    pub warn: TextEdit,
    pub critical: TextEdit,
    pub poll_seconds: TextEdit,
    pub all_seconds: TextEdit,
    pub transfer_path: TextEdit,
    pub passphrase: TextEdit,
    pub passphrase_confirm: TextEdit,
    pub transfer_overwrite: bool,
    pub file_dialog_open: bool,
    picker_rx: Option<mpsc::Receiver<Option<PathBuf>>>,
    pub draft: Settings,
    pub busy: bool,
    pub message: String,
    pub error: bool,
    pub demo: bool,
    pub mask_names: bool,
    pub theme_open: bool,
    pub checks: Vec<aio_core::Check>,
    pub update_info: Option<aio_core::updater::UpdateInfo>,
    pub update_status: Option<String>,
    pub update_busy: bool,
    quit_requested: bool,
    pub expanded: std::collections::BTreeSet<String>,
    login_pending: bool,
    login_cancelling: bool,
    login_request: Option<aio_core::Cancellation>,
    login_outcome: Option<LoginPhase>,
    login_notice: Option<String>,
    // Bu kopya UI thread'inde yalnız bellek içi giriş iptali için kullanılır.
    control: Option<Service>,
    worker_ready: bool,
    startup_error: Option<String>,
    startup_retryable: bool,
    startup_wake: Option<Waker>,
    service_factory: ServiceFactory,
    resume_login: bool,
    jobs: Option<mpsc::SyncSender<Command>>,
    events: Option<mpsc::Receiver<Event>>,
    alive: Arc<AtomicBool>,
    cancellation: aio_core::Cancellation,
    worker: Option<thread::JoinHandle<()>>,
    last_snapshot: u64,
    window_visible: bool,
    pending_trim_at: Option<Instant>,
    observer_state: Arc<(Mutex<bool>, Condvar)>,
}
impl Drop for Model {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn init() -> Model {
    let demo = rune::is_headless()
        || std::env::var_os("AIO_DEMO").is_some()
        || std::env::args().any(|a| a == "--demo");
    let mut s = Model {
        snapshot: Snapshot::default(),
        selected: None,
        overview: true,
        material: crate::material::Material::default(),
        search: TextEdit::new(""),
        filter: Filter::All,
        sort: Sort::Default,
        modal: Modal::None,
        name: TextEdit::new(""),
        label: TextEdit::new(""),
        warn: TextEdit::new("20"),
        critical: TextEdit::new("5"),
        poll_seconds: TextEdit::new("300"),
        all_seconds: TextEdit::new("900"),
        transfer_path: TextEdit::new(""),
        passphrase: TextEdit::new("").secure(),
        passphrase_confirm: TextEdit::new("").secure(),
        transfer_overwrite: false,
        file_dialog_open: false,
        picker_rx: None,
        draft: Settings::default(),
        busy: false,
        message: if demo {
            "Demo görünümü; gerçek hesaplara erişilmiyor.".into()
        } else {
            "Hesaplar yükleniyor…".into()
        },
        error: false,
        demo,
        mask_names: true,
        theme_open: false,
        checks: vec![],
        update_info: None,
        update_status: None,
        update_busy: false,
        quit_requested: false,
        expanded: Default::default(),
        login_pending: false,
        login_cancelling: false,
        login_request: None,
        login_outcome: None,
        login_notice: None,
        control: None,
        worker_ready: false,
        startup_error: None,
        startup_retryable: false,
        startup_wake: None,
        service_factory: Arc::new(Service::native_with_cancellation),
        resume_login: false,
        jobs: None,
        events: None,
        alive: Arc::new(AtomicBool::new(true)),
        cancellation: aio_core::Cancellation::default(),
        worker: None,
        last_snapshot: 0,
        window_visible: !rune::is_headless(),
        pending_trim_at: None,
        observer_state: Arc::new((Mutex::new(!rune::is_headless()), Condvar::new())),
    };
    if demo {
        crate::demo::dashboard(&mut s);
    }
    s
}

pub fn setup(s: &mut Model, wake: Waker) {
    if s.demo || s.worker.is_some() {
        return;
    }
    s.startup_wake = Some(wake.clone());
    s.worker_ready = false;
    let factory = s.service_factory.clone();
    let (job_tx, job_rx) = mpsc::sync_channel(1);
    let (event_tx, event_rx) = mpsc::sync_channel(8);
    s.jobs = Some(job_tx);
    s.events = Some(event_rx);
    let alive = s.alive.clone();
    let cancellation = s.cancellation.clone();
    let observer_state = s.observer_state.clone();
    s.worker = Some(thread::spawn(move || {
        let service = match factory(cancellation) {
            Ok(v) => v,
            Err(error) => {
                send(&event_tx, &wake, Event::StartupFailed(safe_error(&error)));
                return;
            }
        };
        send(&event_tx, &wake, Event::Ready(service.clone()));
        if let Err(e) = service.bootstrap() {
            send(
                &event_tx,
                &wake,
                Event::Finished {
                    message: safe_error(&e),
                    error: true,
                },
            );
        }
        let sequence = Arc::new(AtomicU64::new(0));
        let observed_sequence = sequence.clone();
        let observe = service.clone();
        let observed_tx = event_tx.clone();
        let observed_wake = wake.clone();
        let observed_alive = alive.clone();
        let observed_state = observer_state;
        let observer = thread::spawn(move || {
            enum Observed {
                Empty,
                Snapshot(Box<Snapshot>),
                Error(String),
            }
            let mut previous = Observed::Empty;
            while observed_alive.load(Ordering::Acquire) {
                let seq = observed_sequence.fetch_add(1, Ordering::Relaxed) + 1;
                match observe.snapshot() {
                    Ok(snapshot) => {
                        let changed = match &previous {
                            Observed::Snapshot(prev) => !snapshot.same_content(prev),
                            _ => true,
                        };
                        if changed {
                            let stored = Box::new(snapshot.clone());
                            if observed_tx
                                .try_send(Event::Snapshot {
                                    sequence: seq,
                                    data: Box::new(snapshot),
                                    renamed: None,
                                })
                                .is_ok()
                            {
                                previous = Observed::Snapshot(stored);
                                observed_wake();
                            }
                        }
                    }
                    Err(error) => {
                        let message = safe_error(&error);
                        let changed = match &previous {
                            Observed::Error(prev) => prev != &message,
                            _ => true,
                        };
                        if changed
                            && observed_tx
                                .try_send(Event::Notice {
                                    sequence: seq,
                                    message: message.clone(),
                                })
                                .is_ok()
                        {
                            previous = Observed::Error(message);
                            observed_wake();
                        }
                    }
                }
                let (lock, cvar) = &*observed_state;
                if let Ok(guard) = lock.lock() {
                    if !observed_alive.load(Ordering::Acquire) {
                        break;
                    }
                    let wait = if *guard {
                        Duration::from_secs(1)
                    } else {
                        Duration::from_secs(15)
                    };
                    let _ = cvar.wait_timeout(guard, wait);
                }
            }
        });
        struct ScheduleHint {
            poll_seconds: u64,
            all_poll_seconds: u64,
            auto_refresh_all: bool,
            multi_account: bool,
        }
        impl ScheduleHint {
            fn from_snapshot(s: &Snapshot) -> Self {
                Self {
                    poll_seconds: s.settings.poll_seconds.max(5),
                    all_poll_seconds: s.settings.all_poll_seconds.max(5),
                    auto_refresh_all: s.settings.auto_refresh_all,
                    multi_account: s.accounts.len() > 1,
                }
            }
            fn next_timeout(
                &self,
                last_auth: Instant,
                last_active: Instant,
                last_all: Instant,
            ) -> Duration {
                let mut wait = Duration::from_secs(15)
                    .saturating_sub(last_auth.elapsed())
                    .min(
                        Duration::from_secs(self.poll_seconds)
                            .saturating_sub(last_active.elapsed()),
                    );
                if self.auto_refresh_all && self.multi_account {
                    wait = wait.min(
                        Duration::from_secs(self.all_poll_seconds)
                            .saturating_sub(last_all.elapsed()),
                    );
                }
                wait.max(Duration::from_millis(200))
            }
        }
        let mut hint = service
            .snapshot()
            .map(|s| ScheduleHint::from_snapshot(&s))
            .unwrap_or(ScheduleHint {
                poll_seconds: 300,
                all_poll_seconds: 900,
                auto_refresh_all: false,
                multi_account: false,
            });
        let _ = service.refresh_auth();
        let mut last_auth = Instant::now();
        let mut last_active = Instant::now();
        let mut last_all = Instant::now();
        while alive.load(Ordering::Acquire) {
            match job_rx.recv_timeout(hint.next_timeout(last_auth, last_active, last_all)) {
                Ok(command) => {
                    if service.is_cancelled() {
                        break;
                    }
                    if let Command::Doctor = command {
                        match service.doctor(false) {
                            Ok(checks) => send(&event_tx, &wake, Event::Doctor(checks)),
                            Err(e) => send(
                                &event_tx,
                                &wake,
                                Event::Finished {
                                    message: safe_error(&e),
                                    error: true,
                                },
                            ),
                        }
                    } else if let Command::CheckUpdate = command {
                        let result = aio_core::updater::check_update().map_err(|e| safe_error(&e));
                        send(&event_tx, &wake, Event::UpdateChecked(result));
                    } else if let Command::InstallUpdate(info) = command {
                        match aio_core::updater::download_and_launch_update(&info) {
                            Ok(_) => send(
                                &event_tx,
                                &wake,
                                Event::UpdateLaunched(format!(
                                    "v{} kurulumu başlatıldı; uygulama güncellenmek üzere kapanıyor…",
                                    info.latest_version
                                )),
                            ),
                            Err(e) => send(
                                &event_tx,
                                &wake,
                                Event::Finished {
                                    message: safe_error(&e),
                                    error: true,
                                },
                            ),
                        }
                    } else {
                        let login = matches!(&command, Command::Login { .. });
                        let renamed = match &command {
                            Command::Rename { old, new } => Some((old.clone(), new.clone())),
                            _ => None,
                        };
                        let result = execute(&service, command);
                        let seq = sequence.fetch_add(1, Ordering::Relaxed) + 1;
                        if let Ok(snapshot) = service.snapshot() {
                            hint = ScheduleHint::from_snapshot(&snapshot);
                            send(
                                &event_tx,
                                &wake,
                                Event::Snapshot {
                                    sequence: seq,
                                    data: Box::new(snapshot),
                                    renamed: if result.is_ok() { renamed } else { None },
                                },
                            );
                        }
                        let cancelled = result
                            .as_ref()
                            .is_err_and(|error| error.is::<aio_core::Cancelled>());
                        let (message, error) = match result {
                            Ok(m) => (m, false),
                            Err(e) => (safe_error(&e), true),
                        };
                        let event = if login {
                            Event::LoginFinished {
                                sequence: seq,
                                message,
                                error,
                                cancelled,
                            }
                        } else {
                            Event::Finished { message, error }
                        };
                        send(&event_tx, &wake, event);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let Ok(snapshot) = service.snapshot() else {
                        last_auth = Instant::now();
                        continue;
                    };
                    hint = ScheduleHint::from_snapshot(&snapshot);
                    if snapshot.login.running || snapshot.refresh.running {
                        last_auth = Instant::now();
                        continue;
                    }
                    if last_auth.elapsed().as_secs() >= 15 {
                        let _ = service.refresh_auth();
                        last_auth = Instant::now();
                    }
                    if last_active.elapsed().as_secs() >= snapshot.settings.poll_seconds {
                        let _ = service.refresh_active(false);
                        let _ = service.evaluate_alerts(true);
                        last_active = Instant::now();
                    }
                    if snapshot.settings.auto_refresh_all
                        && snapshot.accounts.len() > 1
                        && last_all.elapsed().as_secs() >= snapshot.settings.all_poll_seconds
                    {
                        let _ = service.refresh_all(false);
                        let _ = service.evaluate_alerts(true);
                        last_all = Instant::now();
                    }
                }
            }
        }
        let _ = observer.join();
    }));
}
fn send(tx: &mpsc::SyncSender<Event>, wake: &Waker, event: Event) {
    if tx.send(event).is_ok() {
        wake();
    }
}
fn public_login_text(message: &str) -> String {
    let redacted = aio_core::util::redact(message);
    redacted
        .split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if lower.contains("https://") || lower.contains("http://") {
                "[giriş bağlantısı gizlendi]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn safe_error(error: &anyhow::Error) -> String {
    aio_core::util::redact(&format!("{error:#}"))
}
fn require_stopped(result: &aio_core::StopResult, operation: &str) -> anyhow::Result<()> {
    if !result.remaining.is_empty() {
        let pids = result
            .remaining
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!(
            "Son kapatma denemesinde Antigravity süreçleri sonlanmadı (PID: {pids}); {operation}. Oturum güvenliği için işleme devam edilmedi."
        );
    }
    Ok(())
}

fn execute(svc: &Service, command: Command) -> anyhow::Result<String> {
    match command {
        Command::RefreshOne { name } => {
            let q = svc.refresh_one(&name, true)?;
            svc.evaluate_alerts(true)?;
            if !q.ok {
                anyhow::bail!("{}", q.error.as_deref().unwrap_or("Kota okunamadı."));
            }
            Ok("Model kotaları güncellendi.".into())
        }
        Command::RefreshAll => {
            let results = svc.refresh_all(true)?;
            svc.evaluate_alerts(true)?;
            let failed = results.iter().filter(|q| !q.ok).count();
            if failed > 0 {
                anyhow::bail!(
                    "Tarama tamamlandı; {failed} hesabın kotası okunamadı. Hesap ayrıntılarını kontrol edin."
                );
            }
            Ok("Tüm model kotaları güncellendi.".into())
        }
        Command::Capture {
            name,
            label,
            overwrite,
        } => Ok(svc
            .capture(
                &name,
                if label.is_empty() { None } else { Some(&label) },
                overwrite,
                false,
            )?
            .message),
        Command::Switch { name, stop } => {
            let r = svc.switch(
                &name,
                SwitchOptions {
                    stop,
                    ..Default::default()
                },
            )?;
            Ok(r.warning
                .unwrap_or_else(|| format!("Hesaba geçildi: {}", r.email)))
        }
        Command::Rename { old, new } => {
            svc.rename(&old, &new)?;
            Ok(format!("Profil yeniden adlandırıldı: {new}"))
        }
        Command::Delete(name) => {
            svc.delete(&name)?;
            Ok("Profil silindi.".into())
        }
        Command::Login { cancellation } => Ok(svc.login_with_cancellation(cancellation)?.message),
        Command::ResetLogin => {
            svc.reset_login()?;
            Ok("Giriş durumu temizlendi.".into())
        }
        Command::Start => {
            svc.start_app()?;
            Ok("Antigravity başlatıldı.".into())
        }
        Command::Stop => {
            let r = svc.stop_app(false)?;
            require_stopped(&r, "kapatma tamamlanmadı")?;
            Ok("Antigravity kapatıldı.".into())
        }
        Command::Settings(settings) => {
            svc.update_settings(settings)?;
            Ok("Ayarlar kaydedildi.".into())
        }
        Command::Export { path, passphrase } => {
            let r = svc.export_accounts(&path, passphrase.expose())?;
            if r.skipped.is_empty() {
                Ok(format!("{} hesap dışa aktarıldı: {}", r.exported, r.path))
            } else {
                Ok(format!(
                    "{} hesap dışa aktarıldı ({} atlandı): {}",
                    r.exported,
                    r.skipped.len(),
                    r.path
                ))
            }
        }
        Command::Import {
            path,
            passphrase,
            overwrite,
        } => {
            let r = svc.import_accounts(&path, passphrase.expose(), overwrite)?;
            Ok(format!(
                "{} eklendi, {} güncellendi, {} atlandı.",
                r.imported.len(),
                r.updated.len(),
                r.skipped.len()
            ))
        }
        Command::Doctor | Command::CheckUpdate | Command::InstallUpdate(_) => unreachable!(),
    }
}
pub fn poll(s: &mut Model, _time: f64, tx: &mut Tx) -> bool {
    let mut events = Vec::new();
    let mut disconnected = false;
    if let Some(receiver) = &s.events {
        loop {
            match receiver.try_recv() {
                Ok(event) => events.push(event),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
    }
    let mut changed = !events.is_empty();
    for event in events {
        s.apply_event(event);
    }
    if let Some(rx) = &s.picker_rx {
        match rx.try_recv() {
            Ok(picked) => {
                s.file_dialog_open = false;
                s.picker_rx = None;
                if let Some(path) = picked {
                    s.transfer_path = TextEdit::new(path.display().to_string());
                    s.error = false;
                }
                s.material.place_and_activate();
                changed = true;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                s.file_dialog_open = false;
                s.picker_rx = None;
                changed = true;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    if disconnected && s.startup_error.is_none() && !s.demo {
        s.fail_worker(
            "Arka plan hizmeti beklenmedik biçimde kapandı.".into(),
            false,
        );
        changed = true;
    }
    if let Some(trim_at) = s.pending_trim_at
        && !s.window_visible
        && Instant::now() >= trim_at
    {
        s.pending_trim_at = None;
        crate::material::trim_working_set();
    }
    if s.material.attached() {
        changed |= s.material.poll(&s.snapshot.settings.theme);
        tx.wake_after(Duration::from_secs(30));
    }
    if s.quit_requested {
        s.quit_requested = false;
        tx.quit();
        return true;
    }
    if changed {
        tx.instant();
    }
    changed
}
impl Model {
    pub fn on_window_attached(&mut self, window: rune::WindowHandle, tx: &mut Tx) {
        self.pending_trim_at = None;
        self.set_window_visible(true);
        let demo = self.demo;
        self.material
            .attach(window, &self.snapshot.settings.theme, demo);
        tx.instant();
    }

    pub fn on_window_closed(&mut self, tx: &mut Tx) {
        self.material.detach();
        self.set_window_visible(false);
        self.pending_trim_at = Some(Instant::now() + Duration::from_millis(400));
        tx.wake_after(Duration::from_millis(450));
    }

    fn set_window_visible(&mut self, visible: bool) {
        self.window_visible = visible;
        if let Ok(mut guard) = self.observer_state.0.lock() {
            *guard = visible;
            if visible {
                self.observer_state.1.notify_all();
            }
        }
    }

    pub fn shutdown(&mut self) {
        self.clear_passphrases();
        self.cancellation.cancel();
        self.alive.store(false, Ordering::Release);
        self.observer_state.1.notify_all();
        self.jobs.take();
        // İşçi dolu olay kuyruğunda beklerken join yapılamaz.
        self.events.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub fn worker_ready(&self) -> bool {
        self.startup_error.is_none() && (self.demo || self.worker_ready)
    }

    pub fn startup_error(&self) -> Option<&str> {
        self.startup_error.as_deref()
    }

    pub fn can_retry_startup(&self) -> bool {
        self.startup_error.is_some() && self.startup_retryable && self.startup_wake.is_some()
    }

    fn fail_worker(&mut self, message: String, retryable: bool) {
        let message = public_login_text(&message);
        self.worker_ready = false;
        self.startup_error = Some(message.clone());
        self.startup_retryable = retryable;
        self.resume_login = false;
        self.jobs.take();
        self.control.take();
        self.events.take();
        if let Some(request) = self.login_request.take() {
            request.cancel();
        }
        self.login_pending = false;
        self.login_cancelling = false;
        self.busy = false;
        self.snapshot.login.running = false;
        self.snapshot.login.auth_url = None;
        self.snapshot.login.status = "error".into();
        self.login_outcome = Some(LoginPhase::Failed);
        self.login_notice = Some(message.clone());
        self.message = message;
        self.error = true;
        if !retryable {
            self.alive.store(false, Ordering::Release);
            self.cancellation.cancel();
        }
    }

    pub fn retry_startup(&mut self) {
        if !self.can_retry_startup() {
            return;
        }
        let Some(wake) = self.startup_wake.clone() else {
            return;
        };
        let resume_login = self.modal == Modal::Login;
        self.jobs.take();
        self.events.take();
        self.control.take();
        self.alive.store(false, Ordering::Release);
        // Bu yol yalnız terminal native kurulum hatasından sonra kullanılabilir.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.alive = Arc::new(AtomicBool::new(true));
        self.cancellation = aio_core::Cancellation::default();
        self.worker_ready = false;
        self.startup_error = None;
        self.startup_retryable = false;
        self.resume_login = resume_login;
        self.login_outcome = None;
        self.login_notice = None;
        self.snapshot.login = Default::default();
        self.message = "Uygulama hizmeti yeniden başlatılıyor…".into();
        self.error = false;
        setup(self, wake);
    }

    pub fn apply_event(&mut self, event: Event) {
        match event {
            Event::Ready(service) => {
                self.control = Some(service);
                self.worker_ready = true;
                self.startup_error = None;
                self.startup_retryable = false;
                self.error = false;
                self.message = "Hesaplar yükleniyor…".into();
                if std::mem::take(&mut self.resume_login) && self.modal == Modal::Login {
                    self.begin_login();
                }
            }
            Event::StartupFailed(message) => self.fail_worker(message, true),
            Event::Snapshot {
                sequence,
                data,
                renamed,
            } => self.apply_snapshot(sequence, *data, renamed),
            Event::Notice { sequence, message } => {
                if sequence > self.last_snapshot {
                    self.last_snapshot = sequence;
                    self.message = message;
                    self.error = true;
                }
            }
            Event::Finished { message, error } => {
                self.busy = false;
                self.update_busy = false;
                self.message = message;
                self.error = error;
            }
            Event::LoginFinished {
                sequence,
                message,
                error,
                cancelled,
            } => {
                self.last_snapshot = self.last_snapshot.max(sequence);
                self.busy = false;
                self.login_pending = false;
                self.login_cancelling = false;
                self.login_request = None;
                self.snapshot.login.running = false;
                self.snapshot.login.auth_url = None;
                self.snapshot.login.status = if cancelled {
                    "cancelled"
                } else if error {
                    "error"
                } else {
                    "success"
                }
                .into();
                self.login_outcome = Some(if cancelled {
                    LoginPhase::Cancelled
                } else if error {
                    LoginPhase::Failed
                } else {
                    LoginPhase::Success
                });
                let message = public_login_text(&message);
                self.login_notice = Some(message.clone());
                self.message = message;
                self.error = error && !cancelled;
            }
            Event::Doctor(checks) => {
                self.checks = checks;
                self.busy = false;
                self.modal = Modal::Doctor;
            }
            Event::UpdateChecked(result) => {
                self.busy = false;
                self.update_busy = false;
                match result {
                    Ok(info) => {
                        let status = if info.update_available {
                            format!(
                                "Yeni sürüm hazır: v{} (mevcut: v{})",
                                info.latest_version, info.current_version
                            )
                        } else {
                            format!("Uygulama güncel (v{}).", info.current_version)
                        };
                        self.update_status = Some(status.clone());
                        self.update_info = Some(info);
                        self.message = status;
                        self.error = false;
                    }
                    Err(message) => {
                        self.update_status = Some(message.clone());
                        self.message = message;
                        self.error = true;
                    }
                }
            }
            Event::UpdateLaunched(message) => {
                self.busy = false;
                self.update_busy = false;
                self.update_status = Some(message.clone());
                self.message = message;
                self.error = false;
                self.quit_requested = true;
            }
        }
    }

    pub fn login_in_progress(&self) -> bool {
        self.startup_error.is_none()
            && (self.resume_login || self.login_pending || self.snapshot.login.running)
    }

    pub fn login_phase(&self) -> LoginPhase {
        if self.startup_error.is_some() {
            return LoginPhase::Failed;
        }
        if !self.worker_ready() {
            return if self.login_outcome == Some(LoginPhase::Cancelled) {
                LoginPhase::Cancelled
            } else {
                LoginPhase::Preparing
            };
        }
        if self.login_in_progress() {
            if self.login_cancelling || self.snapshot.login.status == "cancelling" {
                return LoginPhase::Cancelling;
            }
            return if self.snapshot.login.running && self.snapshot.login.status == "waiting" {
                LoginPhase::Waiting
            } else {
                LoginPhase::Preparing
            };
        }
        if let Some(outcome) = self.login_outcome {
            return outcome;
        }
        match self.snapshot.login.status.as_str() {
            "success" | "success_same" => LoginPhase::Success,
            "cancelled" => LoginPhase::Cancelled,
            "error" | "timeout" => LoginPhase::Failed,
            _ => LoginPhase::Idle,
        }
    }

    pub fn login_url(&self) -> Option<&str> {
        if self.login_phase() != LoginPhase::Waiting {
            return None;
        }
        self.snapshot
            .login
            .auth_url
            .as_deref()
            .filter(|url| aio_core::platform::rpc::verification_url(url).is_some())
    }

    pub fn login_message(&self) -> String {
        if let Some(error) = &self.startup_error {
            return public_login_text(error);
        }
        if !self.worker_ready() && self.login_outcome != Some(LoginPhase::Cancelled) {
            return "Uygulama hizmeti başlatılıyor; veri güvenliği denetleniyor…".into();
        }
        if self.error
            && let Some(notice) = self.login_notice.as_deref()
        {
            return public_login_text(notice);
        }
        let text = match self.login_phase() {
            LoginPhase::Preparing => {
                "Google giriş sayfası hazırlanıyor. Ek yapılandırma gerekmiyor."
            }
            LoginPhase::Waiting => {
                "Tarayıcıda Google hesabınızı seçip izni onaylayın. Mevcut canlı hesabınız değişmez."
            }
            LoginPhase::Cancelling => "Giriş iptal ediliyor; güvenli kapanış bekleniyor.",
            LoginPhase::Demo => {
                "Demo görünümü: gerçek tarayıcı girişi başlatılmadı ve hesaplara erişilmedi."
            }
            LoginPhase::Success | LoginPhase::Cancelled | LoginPhase::Failed => self
                .login_notice
                .as_deref()
                .or(self.snapshot.login.error.as_deref())
                .filter(|text| !text.is_empty())
                .unwrap_or(&self.snapshot.login.message),
            LoginPhase::Idle => "Google hesabınızı tarayıcı üzerinden ekleyebilirsiniz.",
        };
        public_login_text(text)
    }

    pub fn begin_login(&mut self) {
        if let Some(error) = self.startup_error.clone() {
            self.modal = Modal::Login;
            self.login_outcome = Some(LoginPhase::Failed);
            self.login_notice = Some(error);
            self.error = true;
            return;
        }
        if !self.worker_ready() {
            self.modal = Modal::Login;
            self.login_outcome = Some(LoginPhase::Preparing);
            self.login_notice = None;
            self.error = false;
            return;
        }
        if self.login_in_progress() {
            self.modal = Modal::Login;
            return;
        }
        if self.locked() {
            return;
        }
        self.modal = Modal::Login;
        self.login_notice = None;
        self.login_outcome = None;
        self.login_cancelling = false;
        self.error = false;
        if self.demo {
            self.login_outcome = Some(LoginPhase::Demo);
            return;
        }
        let cancellation = self.cancellation.child();
        let command = Command::Login {
            cancellation: cancellation.clone(),
        };
        let queued = match &self.jobs {
            Some(sender) => sender.try_send(command),
            None => Err(mpsc::TrySendError::Disconnected(command)),
        };
        match queued {
            Ok(()) => {
                self.login_request = Some(cancellation);
                self.login_pending = true;
                self.busy = true;
                self.message = "Google girişi hazırlanıyor…".into();
            }
            Err(mpsc::TrySendError::Full(_)) => {
                self.login_outcome = Some(LoginPhase::Failed);
                self.login_notice =
                    Some("Başka bir işlem kuyrukta; tamamlanınca yeniden deneyebilirsiniz.".into());
                self.error = true;
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.fail_worker(
                    "Arka plan hizmeti bağlantısı kapandı; yeni giriş başlatılmadı.".into(),
                    false,
                );
            }
        }
    }

    pub fn cancel_login(&mut self) {
        if self.resume_login && !self.worker_ready() {
            self.resume_login = false;
            self.login_outcome = Some(LoginPhase::Cancelled);
            self.login_notice = Some("Giriş isteği iptal edildi.".into());
            return;
        }
        if !self.login_in_progress() {
            return;
        }
        if let Some(request) = &self.login_request {
            request.cancel();
        }
        if let Some(service) = &self.control {
            service.cancel_login();
        }
        self.login_cancelling = true;
        self.error = false;
    }

    pub fn open_login_browser(&mut self) {
        let Some(url) = self.login_url().map(str::to_owned) else {
            return;
        };
        if self.demo {
            return;
        }
        match open::that_detached(url) {
            Ok(()) => {
                self.login_notice = None;
                self.error = false;
            }
            Err(_) => {
                self.login_notice = Some("Varsayılan tarayıcı açılamadı.".into());
                self.error = true;
            }
        }
    }

    pub fn clear_passphrases(&mut self) {
        self.passphrase = TextEdit::new("").secure();
        self.passphrase_confirm = TextEdit::new("").secure();
    }

    pub fn browse_transfer_path(&mut self, save: bool) {
        if self.file_dialog_open {
            return;
        }
        if self.demo {
            self.message = "Demo görünümünde dosya seçici açılmaz.".into();
            self.error = false;
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = self.startup_wake.clone();
        self.file_dialog_open = true;
        self.picker_rx = Some(rx);
        thread::spawn(move || {
            let picked = if save {
                crate::file_dialog::pick_save_backup("accounts-backup.aio.json")
            } else {
                crate::file_dialog::pick_open_backup()
            };
            let _ = tx.send(picked);
            if let Some(wake) = wake {
                wake();
            }
        });
    }

    pub fn close_modal(&mut self) {
        if self.file_dialog_open {
            return;
        }
        if self.modal == Modal::Login && self.login_in_progress() {
            self.cancel_login();
        } else {
            self.clear_passphrases();
            self.modal = Modal::None;
        }
    }

    pub fn apply_snapshot(
        &mut self,
        sequence: u64,
        data: Snapshot,
        renamed: Option<(String, String)>,
    ) {
        if sequence <= self.last_snapshot {
            return;
        }
        self.last_snapshot = sequence;
        if let Some((old, new)) = renamed
            && self.selected.as_deref() == Some(old.as_str())
        {
            self.selected = Some(new);
        }
        self.snapshot = data;
        if self.message == "Hesaplar yükleniyor…" {
            self.message = "Hesaplar güncel.".into();
        }
        if self.selected.as_ref().is_none_or(|name| {
            !self
                .snapshot
                .accounts
                .iter()
                .any(|a| &a.profile.name == name)
        }) {
            self.selected = self.snapshot.active.clone().or_else(|| {
                self.snapshot
                    .accounts
                    .first()
                    .map(|a| a.profile.name.clone())
            });
        }
    }
    pub fn locked(&self) -> bool {
        !self.worker_ready()
            || self.busy
            || self.file_dialog_open
            || self.login_pending
            || self.snapshot.refresh.running
            || self.snapshot.login.running
    }
    pub fn dispatch(&mut self, command: Command) {
        let is_transfer = matches!(command, Command::Export { .. } | Command::Import { .. });
        if is_transfer {
            self.clear_passphrases();
        }
        if let Some(error) = self.startup_error.clone() {
            self.message = error;
            self.error = true;
            return;
        }
        if !self.worker_ready() {
            self.message = "Uygulama hizmeti başlatılıyor…".into();
            return;
        }
        if self.locked() {
            return;
        }
        if self.demo {
            self.message = if is_transfer {
                "Demo görünümünde dışa/içe aktarma yapılmaz.".into()
            } else {
                "Demo görünümü: bu işlem gerçek hesapları değiştirmez.".into()
            };
            self.error = false;
            return;
        }
        let queued = match &self.jobs {
            Some(sender) => sender.try_send(command),
            None => Err(mpsc::TrySendError::Disconnected(command)),
        };
        match queued {
            Ok(()) => {
                self.busy = true;
                self.error = false;
                self.message = "İşlem sürüyor…".into();
            }
            Err(mpsc::TrySendError::Full(_)) => {
                self.error = true;
                self.message = "Başka bir işlem kuyrukta; tamamlanması bekleniyor.".into();
            }
            Err(mpsc::TrySendError::Disconnected(_)) => self.fail_worker(
                "Arka plan hizmeti bağlantısı kapandı; işlem başlatılmadı.".into(),
                false,
            ),
        }
    }
    pub fn open(&mut self, modal: Modal) {
        if self.locked() {
            return;
        }
        self.clear_passphrases();
        match &modal {
            Modal::Rename(name) => {
                self.name = TextEdit::new(name);
            }
            Modal::Add => {
                let name = self.snapshot.live.known_profile.as_deref().unwrap_or("");
                self.name = TextEdit::new(name);
                self.label = TextEdit::new("");
            }
            Modal::Settings => {
                self.draft = self.snapshot.settings.clone();
                self.warn = TextEdit::new(self.draft.warn_percent.to_string());
                self.critical = TextEdit::new(self.draft.critical_percent.to_string());
                self.poll_seconds = TextEdit::new(self.draft.poll_seconds.to_string());
                self.all_seconds = TextEdit::new(self.draft.all_poll_seconds.to_string());
            }
            Modal::Export | Modal::Import => {
                self.transfer_path = TextEdit::new("");
                self.transfer_overwrite = false;
                self.error = false;
            }
            _ => {}
        }
        self.modal = modal;
    }
    pub fn save_settings(&mut self) {
        let values = (
            self.warn.text.parse::<f64>(),
            self.critical.text.parse::<f64>(),
            self.poll_seconds.text.parse::<u64>(),
            self.all_seconds.text.parse::<u64>(),
        );
        match values {
            (Ok(warn), Ok(critical), Ok(poll), Ok(all))
                if warn.is_finite()
                    && critical.is_finite()
                    && (1.0..=95.0).contains(&warn)
                    && (0.0..=warn.min(90.0)).contains(&critical)
                    && (30..=86400).contains(&poll)
                    && (60..=86400).contains(&all) =>
            {
                self.draft.warn_percent = warn;
                self.draft.critical_percent = critical;
                self.draft.poll_seconds = poll;
                self.draft.all_poll_seconds = all;
                self.modal = Modal::None;
                self.dispatch(Command::Settings(self.draft.clone()));
            }
            _ => {
                self.message="Eşikleri ve aralıkları kontrol edin: uyarı %1–95, kritik ≤ uyarı; aralıklar 30/60–86400 saniye.".into();
                self.error = true;
            }
        }
    }
    pub fn accounts(&self) -> Vec<&aio_core::AccountView> {
        let query = self
            .search
            .text
            .replace('I', "ı")
            .replace('İ', "i")
            .to_lowercase();
        let mut rows: Vec<_> = self
            .snapshot
            .accounts
            .iter()
            .filter(|a| {
                let p = &a.profile;
                let q = a.quota.as_ref();
                let pct = q.and_then(|q| q.worst_remaining);
                let tier = crate::quota_display::account_plan_tier(a);
                let matches = format!(
                    "{} {} {} {} {}",
                    p.name,
                    p.label,
                    p.email,
                    p.account_name.as_deref().unwrap_or(""),
                    tier.map_or("", |t| t.label())
                )
                .replace('I', "ı")
                .replace('İ', "i")
                .to_lowercase()
                .contains(&query);
                matches
                    && match self.filter {
                        Filter::All => true,
                        Filter::Paid => tier.is_some_and(|t| t.is_paid()),
                        Filter::Free => tier == Some(crate::quota_display::PlanTier::Free),
                        Filter::Attention => {
                            p.needs_login
                                || (self
                                    .snapshot
                                    .live
                                    .email
                                    .as_deref()
                                    .is_some_and(|email| email.eq_ignore_ascii_case(&p.email))
                                    && self
                                        .snapshot
                                        .live
                                        .auth
                                        .as_ref()
                                        .is_some_and(|auth| auth.ineligible))
                                || a.quota_stale
                                || q.is_some_and(|q| !q.ok)
                                || pct.is_some_and(|v| {
                                    v * 100.0 <= self.snapshot.settings.warn_percent
                                })
                        }
                        Filter::Available => {
                            !p.needs_login
                                && q.is_some_and(|q| q.ok && !q.needs_login && !q.stale)
                                && pct.is_some_and(|v| v > 0.0)
                        }
                        Filter::Unknown => pct.is_none(),
                        Filter::Active => a.active,
                    }
            })
            .collect();
        rows.sort_by(|a, b| {
            let qa = a.quota.as_ref().and_then(|q| q.worst_remaining);
            let qb = b.quota.as_ref().and_then(|q| q.worst_remaining);
            match self.sort {
                Sort::Name => a
                    .profile
                    .label
                    .replace('I', "ı")
                    .replace('İ', "i")
                    .to_lowercase()
                    .cmp(
                        &b.profile
                            .label
                            .replace('I', "ı")
                            .replace('İ', "i")
                            .to_lowercase(),
                    ),
                Sort::QuotaDown | Sort::QuotaUp => match (qa, qb) {
                    (Some(a), Some(b)) => {
                        if self.sort == Sort::QuotaDown {
                            b.total_cmp(&a)
                        } else {
                            a.total_cmp(&b)
                        }
                    }
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    _ => std::cmp::Ordering::Equal,
                },
                Sort::Default => {
                    let live_a = self.snapshot.live.available
                        && self.snapshot.live.known_profile.as_deref()
                            == Some(a.profile.name.as_str());
                    let live_b = self.snapshot.live.available
                        && self.snapshot.live.known_profile.as_deref()
                            == Some(b.profile.name.as_str());
                    let ta = crate::quota_display::account_plan_tier(a)
                        .map_or(u8::MAX, |t| t.sort_rank());
                    let tb = crate::quota_display::account_plan_tier(b)
                        .map_or(u8::MAX, |t| t.sort_rank());
                    (live_b || b.active)
                        .cmp(&(live_a || a.active))
                        .then(ta.cmp(&tb))
                        .then(
                            a.profile
                                .label
                                .to_lowercase()
                                .cmp(&b.profile.label.to_lowercase()),
                        )
                }
            }
        });
        rows
    }
}

#[cfg(test)]
#[path = "app_startup_tests.rs"]
mod startup_tests;

#[cfg(test)]
#[path = "app_shutdown_tests.rs"]
mod shutdown_tests;

#[cfg(test)]
#[path = "app_process_tests.rs"]
mod process_tests;

#[cfg(test)]
#[path = "app_switch_tests.rs"]
mod switch_tests;
