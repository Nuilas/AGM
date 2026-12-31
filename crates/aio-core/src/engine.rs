use crate::alerts::{self, History};
use crate::backend::{Backend, Secret};
use crate::cancellation::{Cancellation, Cancelled};
use crate::models::*;
use crate::storage::Storage;
use crate::transfer::{self, BUNDLE_VERSION, BundlePayload, ExportedAccount};
use crate::util::{TokenInfo, format_percent, now_iso, parse_iso, redact, safe_name, same_email};
use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct RestoreFailure(String);

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct NeedsStop(String);

fn clean_error(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!(redact(&error.to_string()))
}

fn restoration(error: anyhow::Error, failures: Vec<String>) -> anyhow::Error {
    if failures.is_empty() {
        return error;
    }
    RestoreFailure(format!("{} Geri alma/oturum geri yükleme de başarısız: {}. Antigravity'yi açmadan önce canlı hesabı ve keyring izinlerini denetleyin.", redact(&error.to_string()), failures.join("; "))).into()
}

fn profile_by_email<'a>(state: &'a State, email: Option<&str>) -> Option<&'a ProfileMeta> {
    let email = email.filter(|email| !email.trim().is_empty())?;
    state
        .profiles
        .values()
        .find(|profile| same_email(&profile.email, email))
}

fn ordered_profiles(state: &State) -> Vec<ProfileMeta> {
    let mut profiles: Vec<_> = state.profiles.values().cloned().collect();
    profiles.sort_by(|left, right| {
        (state.active.as_ref() != Some(&left.name))
            .cmp(&(state.active.as_ref() != Some(&right.name)))
            .then_with(|| left.created_at.cmp(&right.created_at))
            .then_with(|| left.name.cmp(&right.name))
    });
    profiles
}

fn portable_available(state: &State, name: &str) -> bool {
    !state
        .profiles
        .keys()
        .any(|key| key.eq_ignore_ascii_case(name))
}

fn auth_context(app: &AppInfo, live: &LiveStatus) -> (Option<String>, Vec<u32>, bool) {
    let mut pids = app.pids.clone();
    pids.sort_unstable();
    pids.dedup();
    (
        live.email.as_ref().map(|email| email.to_ascii_lowercase()),
        pids,
        app.running,
    )
}

fn trusted_google_url(value: &str, _oauth: bool) -> bool {
    crate::platform::rpc::verification_url(value).is_some()
}

fn sanitize_auth(mut auth: AuthStatus) -> AuthStatus {
    // Kota, plan, token biçimi ve eksik auth yanıtı uygunluğu kanıtlayamaz.
    auth.eligible = if auth.ineligible {
        Some(false)
    } else if auth.has_valid_auth {
        Some(true)
    } else {
        None
    };
    auth.message = auth.message.as_deref().map(redact);
    if auth
        .verification_url
        .as_deref()
        .is_some_and(|url| !trusted_google_url(url, false))
    {
        auth.verification_url = None;
    }
    auth
}

struct Observation {
    app: AppInfo,
    live: LiveStatus,
    observed_at: Option<Instant>,
    attempted_at: Option<Instant>,
    auth_at: Option<Instant>,
    fetching: bool,
    generation: u64,
}

impl Default for Observation {
    fn default() -> Self {
        Self {
            app: Snapshot::default().app,
            live: LiveStatus::default(),
            observed_at: None,
            attempted_at: None,
            auth_at: None,
            fetching: false,
            generation: 0,
        }
    }
}

#[derive(Default)]
struct Progress {
    refresh: RefreshJob,
    login: LoginState,
    login_cancellation: Option<Cancellation>,
}

#[derive(Default)]
struct CaptureOptions<'a> {
    label: Option<&'a str>,
    overwrite: bool,
    primary: bool,
    activate: bool,
}

struct Inner {
    storage: Storage,
    backend: Arc<dyn Backend>,
    cancellation: Cancellation,
    observation: RwLock<Observation>,
    progress: Mutex<Progress>,
}

#[derive(Clone)]
pub struct Service {
    inner: Arc<Inner>,
}

impl Service {
    pub fn new(storage: Storage, backend: Arc<dyn Backend>) -> Result<Self> {
        Self::new_with_cancellation(storage, backend, Cancellation::default())
    }

    pub fn new_with_cancellation(
        storage: Storage,
        backend: Arc<dyn Backend>,
        cancellation: Cancellation,
    ) -> Result<Self> {
        cancellation.check()?;
        // Bozuk state varken backend'e yazılamaz; önce güvenli yedek gerekir.
        storage.load_state()?;
        cancellation.check()?;
        Ok(Self {
            inner: Arc::new(Inner {
                storage,
                backend,
                cancellation,
                observation: RwLock::new(Observation::default()),
                progress: Mutex::new(Progress {
                    login: LoginState {
                        status: "idle".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
            }),
        })
    }

    pub fn native() -> Result<Self> {
        Self::native_with_cancellation(Cancellation::default())
    }

    pub fn native_with_cancellation(cancellation: Cancellation) -> Result<Self> {
        cancellation.check()?;
        let storage = Storage::discover()?;
        let backend = crate::platform::NativeBackend::discover(storage.root().to_path_buf())?;
        Self::new_with_cancellation(storage, Arc::new(backend), cancellation)
    }

    pub fn request_cancel(&self) {
        self.inner.cancellation.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancellation.is_cancelled()
    }

    pub fn check_cancelled(&self) -> Result<()> {
        self.inner.cancellation.check()
    }

    fn storage(&self) -> &Storage {
        &self.inner.storage
    }
    fn backend(&self) -> &dyn Backend {
        self.inner.backend.as_ref()
    }

    fn lock(&self) -> Result<crate::storage::MutationGuard> {
        self.lock_with_cancellation(&self.inner.cancellation)
    }

    fn lock_with_cancellation(
        &self,
        cancellation: &Cancellation,
    ) -> Result<crate::storage::MutationGuard> {
        loop {
            self.check_cancelled()?;
            cancellation.check()?;
            if let Some(guard) = self.storage().try_lock()? {
                self.check_cancelled()?;
                cancellation.check()?;
                return Ok(guard);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn ensure_idle_app(&self) -> Result<()> {
        if self.backend().app_info().map_err(clean_error)?.running {
            return Err(NeedsStop("Antigravity işlem sırasında açıldı; canlı oturum değiştirilmedi. Uygulamayı kapatıp yeniden deneyin.".into()).into());
        }
        Ok(())
    }

    fn ensure_live_unchanged(&self, expected: Option<&Secret>) -> Result<()> {
        let current = self.backend().read_live().map_err(clean_error)?;
        if current.as_ref().map(Secret::expose) != expected.map(Secret::expose) {
            bail!(
                "Canlı oturum işlem hazırlanırken değişti; yeni kimlik kaydının üzerine yazılmadı."
            );
        }
        Ok(())
    }

    fn restore_session(&self, before: Option<&Secret>, app_storage: Option<&[u8]>) -> Vec<String> {
        // Dış uygulama dosya kilidimize uymaz. Yeni bir IDE oturumu üzerine geri yazma.
        if let Err(error) = self.ensure_idle_app() {
            return vec![format!(
                "canlı keyring/app_storage güvenli geri yüklenemedi: {}",
                redact(&error.to_string())
            )];
        }
        let mut failures = Vec::new();
        if let Err(error) = self.backend().write_live(before) {
            failures.push(format!("canlı keyring: {}", redact(&error.to_string())));
        }
        if let Err(error) = self.backend().restore_app_storage(app_storage) {
            failures.push(format!("app_storage: {}", redact(&error.to_string())));
        }
        failures
    }

    fn restore_vault_locked(&self, name: &str, before: Option<&Secret>) -> Result<()> {
        match before {
            Some(secret) => self.backend().write_vault(name, secret),
            None => self.backend().delete_vault(name),
        }
        .map_err(clean_error)
    }

    fn commit_state_locked(&self, before: &State, after: &State) -> Result<()> {
        if let Err(error) = self.storage().save_state_locked(after) {
            let failures = self
                .storage()
                .save_state_locked(before)
                .err()
                .map(|error| format!("state: {}", redact(&error.to_string())))
                .into_iter()
                .collect();
            return Err(restoration(clean_error(error), failures));
        }
        Ok(())
    }

    fn live_summary(state: &State, secret: Option<&Secret>) -> LiveStatus {
        let Some(secret) = secret else {
            return LiveStatus::default();
        };
        match TokenInfo::decode(secret.expose()) {
            Ok(info) => {
                let matched = profile_by_email(state, info.email.as_deref());
                LiveStatus {
                    available: true,
                    email: info.email.clone(),
                    account_name: info.account_name.clone(),
                    expiry: info.expiry.clone(),
                    expired: info.expired(),
                    known_profile: matched.map(|profile| profile.name.clone()),
                    matches_active: matched
                        .is_some_and(|profile| state.active.as_ref() == Some(&profile.name)),
                    has_refresh_token: info.has_refresh_token,
                    auth_method: info.auth_method.clone(),
                    ..Default::default()
                }
            }
            Err(error) => LiveStatus {
                error: Some(redact(&error.to_string())),
                ..Default::default()
            },
        }
    }

    fn remember(&self, app: AppInfo, mut live: LiveStatus) {
        let mut observation = self.inner.observation.write();
        if auth_context(&app, &live) == auth_context(&observation.app, &observation.live) {
            live.auth.clone_from(&observation.live.auth);
        } else {
            observation.auth_at = None;
        }
        live.cached = false;
        observation.app = app;
        observation.live = live;
        observation.observed_at = Some(Instant::now());
        observation.attempted_at = Some(Instant::now());
        observation.generation = observation.generation.wrapping_add(1);
    }

    fn invalidate_observation(&self) {
        let mut observation = self.inner.observation.write();
        observation.observed_at = None;
        observation.attempted_at = None;
        observation.generation = observation.generation.wrapping_add(1);
    }

    pub fn bootstrap(&self) -> Result<State> {
        let _guard = self.lock()?;
        self.bootstrap_locked()
    }

    fn bootstrap_locked(&self) -> Result<State> {
        let mut state = self.storage().load_state_locked()?;
        let before = state.clone();
        let app = self
            .backend()
            .app_info()
            .unwrap_or_else(|_| self.inner.observation.read().app.clone());
        let live = self.backend().read_live().map_err(clean_error);
        self.check_cancelled()?;
        match live {
            Ok(live) => {
                if let Some(secret) = live.as_ref()
                    && let Ok(info) = TokenInfo::decode(secret.expose())
                    && let Some(email) = info.email.as_deref()
                {
                    if state.profiles.is_empty() {
                        self.capture_secret_locked(
                            &mut state,
                            "main",
                            secret,
                            &info,
                            CaptureOptions {
                                label: Some("Ana hesap"),
                                primary: true,
                                activate: true,
                                ..Default::default()
                            },
                        )?;
                    } else if let Some(profile) = profile_by_email(&state, Some(email)).cloned() {
                        let old = self
                            .backend()
                            .read_vault(&profile.name)
                            .map_err(clean_error)?;
                        let changed = old
                            .as_ref()
                            .is_none_or(|old| old.expose() != secret.expose());
                        if changed {
                            self.backend()
                                .write_vault(&profile.name, secret)
                                .map_err(clean_error)?;
                        }
                        state.active = Some(profile.name.clone());
                        if state.primary.is_none() {
                            state.primary = Some(profile.name.clone());
                        }
                        if (state.active != before.active || state.primary != before.primary)
                            && let Err(error) = self.commit_state_locked(&before, &state)
                        {
                            let failures = if changed {
                                self.restore_vault_locked(&profile.name, old.as_ref())
                                    .err()
                                    .map(|error| format!("profil kasası: {error}"))
                                    .into_iter()
                                    .collect()
                            } else {
                                vec![]
                            };
                            return Err(restoration(error, failures));
                        }
                    }
                }
                if !self.storage().state_path().is_file() {
                    self.storage().save_state_locked(&state)?;
                }
                self.remember(app, Self::live_summary(&state, live.as_ref()));
            }
            Err(error) => {
                if !self.storage().state_path().is_file() {
                    self.storage().save_state_locked(&state)?;
                }
                self.remember(
                    app,
                    LiveStatus {
                        error: Some(redact(&error.to_string())),
                        ..Default::default()
                    },
                );
            }
        }
        Ok(state)
    }

    fn capture_secret_locked(
        &self,
        state: &mut State,
        name: &str,
        secret: &Secret,
        info: &TokenInfo,
        options: CaptureOptions<'_>,
    ) -> Result<CaptureResult> {
        self.check_cancelled()?;
        let CaptureOptions {
            label,
            overwrite,
            primary,
            activate,
        } = options;
        let email = info
            .email
            .as_deref()
            .filter(|email| !email.trim().is_empty())
            .context(
                "Oturumda e-posta bulunamadı. Antigravity'de yeniden giriş yapıp yakalayın.",
            )?;
        if let Some(existing) = profile_by_email(state, Some(email))
            && existing.name != name
        {
            bail!(
                "Bu hesap zaten '{}' olarak kayıtlı ({}).",
                existing.name,
                email
            );
        }
        let old_profile = state.profiles.get(name).cloned();
        if old_profile.is_none() && !portable_available(state, name) {
            bail!("Profil adı büyük/küçük harf farkıyla mevcut bir adla çakışıyor.");
        }
        if old_profile.is_some() && !overwrite {
            bail!("'{name}' zaten kayıtlı. Yenilemek için --overwrite kullanın.");
        }
        let same = old_profile
            .as_ref()
            .is_some_and(|profile| same_email(&profile.email, email));
        let before = state.clone();
        let default_label = name;
        let label = label
            .or_else(|| old_profile.as_ref().map(|profile| profile.label.as_str()))
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(default_label);
        if label.chars().count() > 256 {
            bail!("Profil etiketi en fazla 256 karakter olabilir.");
        }
        let profile = ProfileMeta {
            name: name.into(),
            label: label.into(),
            email: email.trim().into(),
            created_at: old_profile
                .as_ref()
                .map(|profile| profile.created_at.clone())
                .unwrap_or_else(now_iso),
            last_used: old_profile
                .as_ref()
                .and_then(|profile| profile.last_used.clone())
                .or_else(|| Some(now_iso())),
            primary: primary || state.primary.as_deref() == Some(name) || state.primary.is_none(),
            account_name: info.account_name.clone().or_else(|| {
                old_profile
                    .as_ref()
                    .filter(|_| same)
                    .and_then(|profile| profile.account_name.clone())
            }),
            plan_name: old_profile
                .as_ref()
                .filter(|_| same)
                .and_then(|profile| profile.plan_name.clone()),
            needs_login: false,
            note: old_profile
                .as_ref()
                .filter(|_| same)
                .map(|profile| profile.note.clone())
                .unwrap_or_default(),
        };
        let previous_secret = self.backend().read_vault(name).map_err(clean_error)?;
        if old_profile.is_none() && previous_secret.is_some() {
            bail!(
                "'{name}' adıyla sahipsiz bir kasa kaydı var; başka bir ad seçin. Özgün kayıt korunmuştur."
            );
        }
        let previous_cache = self.storage().quota_cache_bytes_locked(name)?;
        self.storage().clear_quota_cache_locked(name)?;
        state.profiles.insert(name.into(), profile);
        if primary || state.primary.is_none() {
            state.primary = Some(name.into());
        }
        if activate {
            state.active = Some(name.into());
        }
        for (key, profile) in &mut state.profiles {
            profile.primary = state.primary.as_ref() == Some(key);
        }
        let operation = (|| -> Result<()> {
            self.backend()
                .write_vault(name, secret)
                .map_err(clean_error)?;
            self.check_cancelled()?;
            self.commit_state_locked(&before, state)
        })();
        if let Err(error) = operation {
            *state = before;
            let mut failures: Vec<_> = self
                .restore_vault_locked(name, previous_secret.as_ref())
                .err()
                .map(|error| format!("profil kasası: {error}"))
                .into_iter()
                .collect();
            if let Err(error) = self
                .storage()
                .restore_quota_cache_locked(name, previous_cache.as_deref())
            {
                failures.push(format!("kota önbelleği: {}", redact(&error.to_string())));
            }
            return Err(restoration(error, failures));
        }
        let profile = state.profiles[name].clone();
        Ok(CaptureResult {
            message: format!(
                "'{name}' {} ({}).",
                if same { "güncellendi" } else { "kaydedildi" },
                profile.email
            ),
            profile,
            already: same,
        })
    }

    pub fn capture(
        &self,
        name: &str,
        label: Option<&str>,
        overwrite: bool,
        primary: bool,
    ) -> Result<CaptureResult> {
        let name = safe_name(name)?;
        let _guard = self.lock()?;
        let mut state = self.storage().load_state_locked()?;
        let secret = self
            .backend()
            .read_live()
            .map_err(clean_error)?
            .context("Canlı Antigravity oturumu yok. Önce Antigravity'de giriş yapın.")?;
        let info = TokenInfo::decode(secret.expose())?;
        let result = self.capture_secret_locked(
            &mut state,
            &name,
            &secret,
            &info,
            CaptureOptions {
                label,
                overwrite,
                primary,
                activate: true,
            },
        )?;
        let app = self
            .backend()
            .app_info()
            .unwrap_or_else(|_| self.inner.observation.read().app.clone());
        self.remember(app, Self::live_summary(&state, Some(&secret)));
        Ok(result)
    }

    pub fn switch(&self, name: &str, options: SwitchOptions) -> Result<SwitchResult> {
        let name = safe_name(name)?;
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let profile = state
            .profiles
            .get(&name)
            .cloned()
            .with_context(|| format!("'{name}' profili bulunamadı."))?;
        let target = self
            .backend()
            .read_vault(&name)
            .map_err(clean_error)?
            .with_context(|| format!("'{name}' için kayıtlı token yok; yeniden yakalayın."))?;
        let info = TokenInfo::decode(target.expose())?;
        if info
            .email
            .as_deref()
            .is_none_or(|email| !same_email(email, &profile.email))
        {
            bail!(
                "Profil kasasındaki kimlik '{}' profiliyle uyuşmuyor; geçiş yapılmadı.",
                name
            );
        }
        let mut app = self.backend().app_info().map_err(clean_error)?;
        self.check_cancelled()?;
        let mut stopped = false;
        if app.running {
            if !options.stop {
                return Err(NeedsStop(
                    "Antigravity açık. Önce kapatın veya kapat ve geç seçeneğini kullanın.".into(),
                )
                .into());
            }
            let result = self
                .backend()
                .stop_app(options.force)
                .map_err(clean_error)?;
            if !result.remaining.is_empty() {
                bail!(
                    "Antigravity tamamen kapanmadı (PID: {:?}); uygulamayı elle kapatın.",
                    result.remaining
                );
            }
            app = self.backend().app_info().map_err(clean_error)?;
            if app.running {
                bail!("Antigravity yeniden açıldı; geçiş yapılmadı.");
            }
            stopped = true;
        }
        // Okuma hatası, canlı kaydın bulunmamasıyla eşdeğer sayılamaz.
        let before = self.backend().read_live().map_err(clean_error)?;
        let app_storage = self.backend().app_storage().map_err(clean_error)?;
        if let Some(secret) = before.as_ref() {
            let before_info = TokenInfo::decode(secret.expose()).ok();
            if let Some(known) = profile_by_email(
                &state,
                before_info.as_ref().and_then(|info| info.email.as_deref()),
            ) {
                // Canlı hesap hedefle aynıysa yenilenmiş token tercih edilmelidir.
                self.backend()
                    .write_vault(&known.name, secret)
                    .map_err(clean_error)?;
            } else {
                let backup_name = format!(
                    "_live-{}-{:08x}",
                    Utc::now().format("%Y%m%d-%H%M%S"),
                    rand::random::<u32>()
                );
                self.backend()
                    .write_vault(&backup_name, secret)
                    .map_err(clean_error)?;
            }
        }
        let target = if before.as_ref().is_some_and(|secret| {
            TokenInfo::decode(secret.expose())
                .ok()
                .and_then(|info| info.email)
                .is_some_and(|email| same_email(&email, &profile.email))
        }) {
            before.as_ref().expect("checked live presence").clone()
        } else {
            target
        };
        let target = crate::platform::credentials::for_antigravity(&target)?;
        let target_vault_before = self.backend().read_vault(&name).map_err(clean_error)?;
        let previous_cache = self.storage().quota_cache_bytes_locked(&name)?;
        self.ensure_idle_app()?;
        self.ensure_live_unchanged(before.as_ref())?;
        let mut warning = None;
        self.check_cancelled()?;
        let operation = (|| -> Result<State> {
            self.backend()
                .write_live(Some(&target))
                .map_err(clean_error)?;
            self.check_cancelled()?;
            if let Err(error) = self.backend().update_last_login(&profile.email) {
                warning = Some(format!(
                    "app_storage.json güncellenemedi: {}. Keyring hesabı kullanılır.",
                    redact(&error.to_string())
                ));
            }
            let mut next = state.clone();
            if options.validate {
                let result = self.backend().prepare_switch().map_err(clean_error);
                self.check_cancelled()?;
                let mut quota = result?;
                Self::validate_quota(&quota, &profile.email)?;
                quota.recompute();
                quota.stale = false;
                quota.source = "live".into();
                let after = self.backend().read_live().map_err(clean_error)?.context(
                    "Doğrulama sonrası canlı keyring kaydı kayboldu; geçiş geri alınıyor.",
                )?;
                let after_info = TokenInfo::decode(after.expose())?;
                if after_info
                    .email
                    .as_deref()
                    .is_none_or(|email| !same_email(email, &profile.email))
                {
                    bail!(
                        "Doğrulama sonrası canlı keyring beklenenden farklı; geçiş geri alınıyor."
                    );
                }
                self.backend()
                    .write_vault(&name, &after)
                    .map_err(clean_error)?;
                self.storage().save_quota_cache_locked(&name, &quota)?;
                Self::apply_quota_meta(&mut next, &name, &quota);
            }
            self.ensure_idle_app()?;
            let written = self
                .backend()
                .read_live()
                .map_err(clean_error)?
                .context("Geçişte canlı keyring yazımı doğrulanamadı.")?;
            let written_info = TokenInfo::decode(written.expose())?;
            if written_info
                .email
                .as_deref()
                .is_none_or(|email| !same_email(email, &profile.email))
            {
                bail!("Geçişte canlı kimlik hedef profille uyuşmuyor; işlem geri alınıyor.");
            }
            next.active = Some(name.clone());
            if let Some(meta) = next.profiles.get_mut(&name) {
                meta.last_used = Some(now_iso());
                meta.needs_login = false;
            }
            self.check_cancelled()?;
            self.commit_state_locked(&state, &next)?;
            Ok(next)
        })();
        let next = match operation {
            Ok(next) => next,
            Err(error) => {
                let mut failures = self.restore_session(before.as_ref(), app_storage.as_deref());
                if let Err(error) = self.restore_vault_locked(&name, target_vault_before.as_ref()) {
                    failures.push(format!("profil kasası: {error}"));
                }
                if let Err(error) = self
                    .storage()
                    .restore_quota_cache_locked(&name, previous_cache.as_deref())
                {
                    failures.push(format!("kota önbelleği: {}", redact(&error.to_string())));
                }
                self.invalidate_observation();
                return Err(restoration(error, failures));
            }
        };
        let mut launched = false;
        if !self.is_cancelled() && options.launch.unwrap_or(next.settings.launch_after_switch) {
            match self.backend().start_app() {
                Ok(()) => launched = true,
                Err(error) => {
                    let message = format!(
                        "Geçiş yapıldı ancak Antigravity başlatılamadı: {}",
                        redact(&error.to_string())
                    );
                    warning = Some(
                        warning.map_or(message.clone(), |previous| format!("{previous} {message}")),
                    );
                }
            }
        }
        app = self.backend().app_info().unwrap_or(app);
        let live = match self.backend().read_live() {
            Ok(secret) => Self::live_summary(&next, secret.as_ref()),
            Err(error) => LiveStatus {
                error: Some(redact(&error.to_string())),
                ..Default::default()
            },
        };
        self.remember(app, live);
        Ok(SwitchResult {
            profile: name,
            email: profile.email,
            stopped,
            launched,
            warning,
        })
    }

    pub fn rename(&self, old: &str, new: &str) -> Result<ProfileMeta> {
        let old = safe_name(old)?;
        let new = safe_name(new)?;
        if old.eq_ignore_ascii_case(&new) {
            bail!("Eski ve yeni ad aynı veya dosya sisteminde çakışıyor.");
        }
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let mut profile = state
            .profiles
            .get(&old)
            .cloned()
            .with_context(|| format!("'{old}' profili bulunamadı."))?;
        if !portable_available(&state, &new) {
            bail!("'{new}' zaten var.");
        }
        let secret = self
            .backend()
            .read_vault(&old)
            .map_err(clean_error)?
            .with_context(|| format!("'{old}' token'ı kasada bulunamadı."))?;
        let previous_new = self.backend().read_vault(&new).map_err(clean_error)?;
        if previous_new.is_some() {
            bail!(
                "'{new}' adı için kasada sahipsiz bir kayıt var; farklı ad seçin. Kayıt korunmuştur."
            );
        }
        let old_cache = self.storage().quota_cache_bytes_locked(&old)?;
        let new_cache = self.storage().quota_cache_bytes_locked(&new)?;
        let mut next = state.clone();
        next.profiles.remove(&old);
        if profile.label == old {
            profile.label.clone_from(&new);
        }
        profile.name.clone_from(&new);
        next.profiles.insert(new.clone(), profile);
        if next.active.as_ref() == Some(&old) {
            next.active = Some(new.clone());
        }
        if next.primary.as_ref() == Some(&old) {
            next.primary = Some(new.clone());
        }
        let operation = (|| -> Result<()> {
            self.storage().clear_quota_cache_locked(&old)?;
            self.storage().clear_quota_cache_locked(&new)?;
            self.backend()
                .write_vault(&new, &secret)
                .map_err(clean_error)?;
            self.backend().delete_vault(&old).map_err(clean_error)?;
            self.storage().remove_profile_dir_locked(&old)?;
            self.commit_state_locked(&state, &next)
        })();
        if let Err(error) = operation {
            let mut failures = Vec::new();
            if let Err(error) = self.restore_vault_locked(&old, Some(&secret)) {
                failures.push(format!("eski kasa: {error}"));
            }
            if let Err(error) = self.restore_vault_locked(&new, previous_new.as_ref()) {
                failures.push(format!("yeni kasa: {error}"));
            }
            for (name, cache) in [(&old, old_cache.as_deref()), (&new, new_cache.as_deref())] {
                if let Err(error) = self.storage().restore_quota_cache_locked(name, cache) {
                    failures.push(format!("kota önbelleği: {}", redact(&error.to_string())));
                }
            }
            if let Err(error) = self.storage().save_state_locked(&state) {
                failures.push(format!("profil metadatası: {}", redact(&error.to_string())));
            }
            return Err(restoration(error, failures));
        }
        self.invalidate_observation();
        Ok(next.profiles[&new].clone())
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        let name = safe_name(name)?;
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let profile = state
            .profiles
            .get(&name)
            .with_context(|| format!("'{name}' profili bulunamadı."))?;
        if state.active.as_deref() == Some(&name) {
            bail!("'{name}' aktif profil; silmeden önce başka bir hesaba geçin.");
        }
        let live = self.backend().read_live().map_err(clean_error)?;
        let live_info = live
            .as_ref()
            .map(|secret| TokenInfo::decode(secret.expose()))
            .transpose()?;
        if live_info.as_ref().is_some_and(|info| info.email.is_none()) {
            bail!(
                "Canlı oturumun kimliği bilinmiyor; aktif hesabın silinmemesi için önce yeniden giriş yapın."
            );
        }
        if live_info
            .as_ref()
            .and_then(|info| info.email.as_deref())
            .is_some_and(|email| same_email(email, &profile.email))
        {
            bail!("'{name}' canlı Antigravity hesabı; silmeden önce başka bir hesaba geçin.");
        }
        let previous = self.backend().read_vault(&name).map_err(clean_error)?;
        let previous_cache = self.storage().quota_cache_bytes_locked(&name)?;
        let mut next = state.clone();
        next.profiles.remove(&name);
        if next.primary.as_deref() == Some(&name) {
            next.primary = None;
        }
        next.active = profile_by_email(
            &next,
            live_info.as_ref().and_then(|info| info.email.as_deref()),
        )
        .map(|profile| profile.name.clone());
        let operation = (|| -> Result<()> {
            self.backend().delete_vault(&name).map_err(clean_error)?;
            self.storage().clear_quota_cache_locked(&name)?;
            self.storage().remove_profile_dir_locked(&name)?;
            self.commit_state_locked(&state, &next)
        })();
        if let Err(error) = operation {
            let mut failures: Vec<_> = self
                .restore_vault_locked(&name, previous.as_ref())
                .err()
                .map(|error| format!("profil kasası: {error}"))
                .into_iter()
                .collect();
            if let Err(error) = self
                .storage()
                .restore_quota_cache_locked(&name, previous_cache.as_deref())
            {
                failures.push(format!("kota önbelleği: {}", redact(&error.to_string())));
            }
            if let Err(error) = self.storage().save_state_locked(&state) {
                failures.push(format!("profil metadatası: {}", redact(&error.to_string())));
            }
            return Err(restoration(error, failures));
        }
        self.invalidate_observation();
        Ok(())
    }

    pub fn set_primary(&self, name: &str) -> Result<ProfileMeta> {
        let name = safe_name(name)?;
        let _guard = self.lock()?;
        let before = self.storage().load_state_locked()?;
        if !before.profiles.contains_key(&name) {
            bail!("'{name}' profili bulunamadı.");
        }
        let mut next = before.clone();
        next.primary = Some(name.clone());
        for (key, profile) in &mut next.profiles {
            profile.primary = key == &name;
        }
        self.commit_state_locked(&before, &next)?;
        Ok(next.profiles[&name].clone())
    }

    pub fn update_settings(&self, mut settings: Settings) -> Result<Settings> {
        let _guard = self.lock()?;
        let before = self.storage().load_state_locked()?;
        settings.normalize();
        let mut next = before.clone();
        next.settings = settings.clone();
        self.commit_state_locked(&before, &next)?;
        Ok(settings)
    }

    pub fn export_accounts(&self, path: &Path, passphrase: &str) -> Result<ExportResult> {
        transfer::validate_passphrase(passphrase)?;
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let mut accounts = Vec::new();
        let mut skipped = Vec::new();
        let mut exported_names = BTreeSet::new();
        for profile in state.profiles.values() {
            self.check_cancelled()?;
            match self
                .backend()
                .read_vault(&profile.name)
                .map_err(clean_error)?
            {
                Some(secret) => {
                    exported_names.insert(profile.name.clone());
                    accounts.push(ExportedAccount {
                        profile: profile.clone(),
                        secret: secret.expose().to_owned(),
                    });
                }
                None => {
                    skipped.push(profile.name.clone());
                }
            }
        }
        if accounts.is_empty() {
            bail!("Dışa aktarılacak kasalı hesap bulunamadı.");
        }
        let primary = state
            .primary
            .as_ref()
            .filter(|name| exported_names.contains(*name))
            .cloned();
        let exported = accounts.len();
        let payload = BundlePayload {
            version: BUNDLE_VERSION,
            exported_at: now_iso(),
            primary,
            accounts,
        };
        let envelope = transfer::encrypt_bundle(&payload, passphrase)?;
        transfer::write_bundle_file(path, &envelope)?;
        Ok(ExportResult {
            path: path.display().to_string(),
            exported,
            skipped,
        })
    }

    pub fn import_accounts(
        &self,
        path: &Path,
        passphrase: &str,
        overwrite: bool,
    ) -> Result<ImportResult> {
        transfer::validate_passphrase(passphrase)?;
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let envelope = transfer::read_bundle_file(path)?;
        let payload = transfer::decrypt_bundle(&envelope, passphrase)?;
        if payload.accounts.is_empty() {
            bail!("Hesap paketi boş; içe aktarılacak hesap yok.");
        }

        struct ValidatedEntry {
            name: String,
            profile: ProfileMeta,
            secret: Secret,
        }

        let mut seen_names = BTreeSet::new();
        let mut seen_emails = BTreeSet::new();
        let mut validated = Vec::with_capacity(payload.accounts.len());
        for account in &payload.accounts {
            self.check_cancelled()?;
            let name = safe_name(&account.profile.name)?;
            if !seen_names.insert(name.to_ascii_lowercase()) {
                bail!("Hesap paketinde yinelenen profil adı var: '{name}'.");
            }
            crate::platform::credentials::validate_secret(&account.secret)?;
            let info = TokenInfo::decode(&account.secret)?;
            let token_email = info
                .email
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .with_context(|| {
                    format!("'{name}' profilinin token kaydında e-posta bulunamadı.")
                })?;
            let profile_email = account.profile.email.trim();
            if !profile_email.is_empty() && !same_email(token_email, profile_email) {
                bail!("'{name}' profilinin e-postası token kaydıyla uyuşmuyor.");
            }
            if !seen_emails.insert(token_email.to_ascii_lowercase()) {
                bail!("Hesap paketinde aynı e-postaya sahip birden fazla profil var.");
            }
            let label = account.profile.label.trim();
            if label.chars().count() > 256 {
                bail!("Profil etiketi en fazla 256 karakter olabilir.");
            }
            let profile = ProfileMeta {
                name: name.clone(),
                label: if label.is_empty() {
                    name.clone()
                } else {
                    label.to_owned()
                },
                email: token_email.to_owned(),
                created_at: if account.profile.created_at.trim().is_empty() {
                    now_iso()
                } else {
                    account.profile.created_at.clone()
                },
                last_used: account.profile.last_used.clone(),
                primary: false,
                account_name: info
                    .account_name
                    .or_else(|| account.profile.account_name.clone()),
                plan_name: account.profile.plan_name.clone(),
                needs_login: false,
                note: account.profile.note.clone(),
            };
            validated.push(ValidatedEntry {
                name,
                profile,
                secret: Secret::new(account.secret.as_str()),
            });
        }

        struct PlannedWrite {
            target_name: String,
            profile: ProfileMeta,
            secret: Secret,
            is_update: bool,
            previous_secret: Option<Secret>,
            previous_cache: Option<Vec<u8>>,
        }

        let mut planned = Vec::new();
        let mut planned_targets = std::collections::BTreeSet::new();
        let mut imported = Vec::new();
        let mut updated = Vec::new();
        let mut skipped = Vec::new();

        // Önce mevcut profillerle e-posta üzerinden eşleşenleri (veya aynı ad+e-posta
        // olanları) planla; başka bir e-postaya ait "main" gibi yerel ad çakışmaları
        // farklı hesabı ezmeden veya hata vermeden yeni bir ad alır.
        let mut matched_entries = Vec::new();
        let mut new_entries = Vec::new();
        for entry in validated {
            if let Some(existing_name) =
                profile_by_email(&state, Some(&entry.profile.email)).map(|p| p.name.clone())
            {
                matched_entries.push((existing_name, entry));
            } else {
                new_entries.push(entry);
            }
        }

        for (target_name, mut entry) in matched_entries {
            if !overwrite {
                skipped.push(entry.name);
                continue;
            }
            if !planned_targets.insert(target_name.to_ascii_lowercase()) {
                bail!(
                    "Yedek dosyasında aynı hedef profile ('{target_name}') eşlenen birden fazla kayıt var."
                );
            }
            entry.profile.name.clone_from(&target_name);
            let previous_secret = self
                .backend()
                .read_vault(&target_name)
                .map_err(clean_error)?;
            let previous_cache = self.storage().quota_cache_bytes_locked(&target_name)?;
            updated.push(target_name.clone());
            planned.push(PlannedWrite {
                target_name,
                profile: entry.profile,
                secret: entry.secret,
                is_update: true,
                previous_secret,
                previous_cache,
            });
        }

        for mut entry in new_entries {
            let name_taken = !portable_available(&state, &entry.name)
                || planned_targets.contains(&entry.name.to_ascii_lowercase());
            let target_name = if name_taken {
                let mut candidate = Self::automatic_name(&state, &entry.profile.email);
                if planned_targets.contains(&candidate.to_ascii_lowercase()) {
                    let base = candidate.clone();
                    let mut suffix = 2;
                    while !portable_available(&state, &candidate)
                        || planned_targets.contains(&candidate.to_ascii_lowercase())
                    {
                        candidate = format!("{base}-{suffix}");
                        suffix += 1;
                    }
                }
                candidate
            } else {
                entry.name.clone()
            };
            if !planned_targets.insert(target_name.to_ascii_lowercase()) {
                bail!(
                    "Yedek dosyasında aynı hedef profile ('{target_name}') eşlenen birden fazla kayıt var."
                );
            }
            entry.profile.name.clone_from(&target_name);
            let previous_secret = self
                .backend()
                .read_vault(&target_name)
                .map_err(clean_error)?;
            if !overwrite && previous_secret.is_some() {
                bail!(
                    "'{target_name}' için kasada beklenmeyen kayıt var; --overwrite olmadan üzerine yazılmadı."
                );
            }
            let previous_cache = self.storage().quota_cache_bytes_locked(&target_name)?;
            imported.push(target_name.clone());
            planned.push(PlannedWrite {
                target_name,
                profile: entry.profile,
                secret: entry.secret,
                is_update: false,
                previous_secret,
                previous_cache,
            });
        }

        if planned.is_empty() {
            return Ok(ImportResult {
                imported,
                updated,
                skipped,
                primary: state.primary,
            });
        }

        let mut next = state.clone();
        for item in &planned {
            next.profiles
                .insert(item.target_name.clone(), item.profile.clone());
        }
        if next.primary.is_none() {
            next.primary = payload
                .primary
                .as_ref()
                .and_then(|primary_name| {
                    next.profiles
                        .keys()
                        .find(|key| key.eq_ignore_ascii_case(primary_name))
                        .cloned()
                })
                .or_else(|| imported.first().cloned())
                .or_else(|| next.profiles.keys().next().cloned());
        }
        for (key, profile) in &mut next.profiles {
            profile.primary = next.primary.as_ref() == Some(key);
        }

        let mut written_vaults: Vec<(String, Option<Secret>)> = Vec::new();
        let mut cleared_caches: Vec<(String, Option<Vec<u8>>)> = Vec::new();
        let mut added_profiles: Vec<String> = Vec::new();

        let operation = (|| -> Result<()> {
            for item in &planned {
                self.check_cancelled()?;
                self.storage().clear_quota_cache_locked(&item.target_name)?;
                cleared_caches.push((item.target_name.clone(), item.previous_cache.clone()));
                self.backend()
                    .write_vault(&item.target_name, &item.secret)
                    .map_err(clean_error)?;
                written_vaults.push((item.target_name.clone(), item.previous_secret.clone()));
                if !item.is_update {
                    added_profiles.push(item.target_name.clone());
                }
            }
            self.check_cancelled()?;
            self.commit_state_locked(&state, &next)
        })();

        if let Err(error) = operation {
            let mut failures = Vec::new();
            for (name, previous) in written_vaults.into_iter().rev() {
                if let Err(restore_err) = self.restore_vault_locked(&name, previous.as_ref()) {
                    failures.push(format!("profil kasası ({name}): {restore_err}"));
                }
            }
            for (name, previous) in cleared_caches.into_iter().rev() {
                if let Err(restore_err) = self
                    .storage()
                    .restore_quota_cache_locked(&name, previous.as_deref())
                {
                    failures.push(format!(
                        "kota önbelleği ({name}): {}",
                        redact(&restore_err.to_string())
                    ));
                }
            }
            for name in added_profiles {
                let _ = self.storage().remove_profile_dir_locked(&name);
            }
            return Err(restoration(error, failures));
        }

        self.invalidate_observation();
        Ok(ImportResult {
            imported,
            updated,
            skipped,
            primary: next.primary,
        })
    }

    fn validate_quota(quota: &UserQuota, email: &str) -> Result<()> {
        if !quota.ok {
            bail!(
                "{}",
                redact(quota.error.as_deref().unwrap_or("Kota okunamadı."))
            );
        }
        if quota
            .email
            .as_deref()
            .is_none_or(|actual| !same_email(actual, email))
        {
            bail!("Kota yanıtındaki hesap beklenenden farklı; önbelleğe yazılmadı.");
        }
        Ok(())
    }

    fn apply_quota_meta(state: &mut State, name: &str, quota: &UserQuota) {
        if let Some(profile) = state.profiles.get_mut(name) {
            if quota
                .account_name
                .as_ref()
                .is_some_and(|value| !value.is_empty())
            {
                profile.account_name.clone_from(&quota.account_name);
            }
            if quota.ok {
                profile.plan_name = quota
                    .plan_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned);
            } else if quota
                .plan_name
                .as_ref()
                .is_some_and(|value| !value.is_empty())
            {
                profile.plan_name.clone_from(&quota.plan_name);
            }
            profile.needs_login = quota.needs_login;
        }
    }

    fn error_quota(
        &self,
        name: &str,
        email: &str,
        error: &str,
        needs_login: bool,
    ) -> Result<UserQuota> {
        let previous = self.storage().load_quota_cache_for(name, Some(email))?;
        if let Some(mut quota) = previous.filter(|quota| !quota.groups.is_empty()) {
            quota.ok = false;
            quota.error = Some(redact(error));
            quota.needs_login |= needs_login;
            quota.stale = true;
            quota.source = "cache".into();
            return Ok(quota);
        }
        Ok(UserQuota {
            email: Some(email.into()),
            error: Some(redact(error)),
            needs_login,
            source: "error".into(),
            ..Default::default()
        })
    }

    fn probe_profile_locked(
        &self,
        name: &str,
        profile: &ProfileMeta,
        target: &Secret,
    ) -> Result<UserQuota> {
        let info = TokenInfo::decode(target.expose())?;
        if info
            .email
            .as_deref()
            .is_none_or(|email| !same_email(email, &profile.email))
        {
            bail!("Profil token'ının kimliği kayıtlı e-posta ile uyuşmuyor; yeniden yakalayın.");
        }
        self.check_cancelled()?;
        if let Some((quota, rotated)) = self
            .backend()
            .probe_quota_for_secret(target)
            .map_err(clean_error)?
        {
            self.check_cancelled()?;
            Self::validate_quota(&quota, &profile.email)?;
            if let Some(new_secret) = rotated {
                let new_info = TokenInfo::decode(new_secret.expose())?;
                if new_info
                    .email
                    .as_deref()
                    .is_some_and(|email| same_email(email, &profile.email))
                {
                    self.check_cancelled()?;
                    self.backend()
                        .write_vault(name, &new_secret)
                        .map_err(clean_error)?;
                }
            }
            return Ok(quota);
        }
        let before = self.backend().read_live().map_err(clean_error)?;
        let live_info = before
            .as_ref()
            .and_then(|secret| TokenInfo::decode(secret.expose()).ok());
        let live_matches = live_info
            .as_ref()
            .and_then(|info| info.email.as_deref())
            .is_some_and(|email| same_email(email, &profile.email));
        let app = self.backend().app_info().map_err(clean_error)?;
        if !live_matches && app.running {
            return Err(NeedsStop("Antigravity açıkken yalnızca canlı hesabın kotası okunabilir. Diğer hesaplar için Antigravity'yi kapatın.".into()).into());
        }
        let probe = || -> Result<UserQuota> {
            self.check_cancelled()?;
            let result = self.backend().probe_quota().map_err(clean_error);
            self.check_cancelled()?;
            let quota = result?;
            Self::validate_quota(&quota, &profile.email)?;
            let after = self.backend().read_live().map_err(clean_error)?.context(
                "Kota okuması sırasında canlı keyring kaydı kayboldu; sonuç kullanılmadı.",
            )?;
            let after_info = TokenInfo::decode(after.expose())?;
            if after_info
                .email
                .as_deref()
                .is_none_or(|email| !same_email(email, &profile.email))
            {
                bail!("Kota okuması sırasında canlı hesap değişti; sonuç kullanılmadı.");
            }
            self.check_cancelled()?;
            self.backend()
                .write_vault(name, &after)
                .map_err(clean_error)?;
            Ok(quota)
        };
        if live_matches {
            return probe();
        }
        let app_storage = self.backend().app_storage().map_err(clean_error)?;
        if self.backend().app_info().map_err(clean_error)?.running {
            return Err(NeedsStop(
                "Antigravity tarama sırasında açıldı; keyring değiştirilmedi.".into(),
            )
            .into());
        }
        self.ensure_live_unchanged(before.as_ref())?;
        let target = crate::platform::credentials::for_antigravity(target)?;
        self.check_cancelled()?;
        let result = self
            .backend()
            .write_live(Some(&target))
            .map_err(clean_error)
            .and_then(|()| probe());
        // İptal işareti geri alma yolunu kesemez; kısmi yazım da geri alınmalıdır.
        let failures = self.restore_session(before.as_ref(), app_storage.as_deref());
        if !failures.is_empty() {
            return Err(restoration(
                result.err().unwrap_or_else(|| {
                    anyhow!("Kota okundu ancak geçici oturum geri yüklenemedi.")
                }),
                failures,
            ));
        }
        self.check_cancelled()?;
        result
    }

    fn ensure_not_login(&self) -> Result<()> {
        if self.inner.progress.lock().login.running {
            bail!("Hesap girişi sürüyor; bitmesini bekleyin.");
        }
        Ok(())
    }

    pub fn refresh_one(&self, name: &str, force: bool) -> Result<UserQuota> {
        let name = safe_name(name)?;
        self.ensure_not_login()?;
        let _guard = self.lock()?;
        self.refresh_one_locked(&name, force)
    }

    fn refresh_one_locked(&self, name: &str, force: bool) -> Result<UserQuota> {
        let state = self.storage().load_state_locked()?;
        let profile = state
            .profiles
            .get(name)
            .cloned()
            .with_context(|| format!("'{name}' profili bulunamadı."))?;
        if !force
            && let Some(cached) = self
                .storage()
                .load_quota_cache_for(name, Some(&profile.email))?
            && cached.ok
            && !cached.stale
        {
            return Ok(cached);
        }
        let result = (|| -> Result<UserQuota> {
            let secret = self
                .backend()
                .read_vault(name)
                .map_err(clean_error)?
                .context("Kayıtlı token bulunamadı; yeniden giriş yapıp yakalayın.")?;
            self.probe_profile_locked(name, &profile, &secret)
        })();
        let mut quota = match result {
            Ok(mut quota) => {
                quota.recompute();
                quota.stale = false;
                quota.source = "live".into();
                quota.error = None;
                quota.needs_login = false;
                quota
            }
            Err(error) if error.is::<RestoreFailure>() || error.is::<Cancelled>() => {
                self.invalidate_observation();
                return Err(error);
            }
            Err(error) => {
                let text = redact(&error.to_string());
                let lower = text.to_lowercase();
                let needs_login = !error.is::<NeedsStop>()
                    && [
                        "login",
                        "giriş",
                        "oturum",
                        "unauth",
                        "401",
                        "invalid_grant",
                        "revoked",
                    ]
                    .iter()
                    .any(|term| lower.contains(term));
                let quota = self.error_quota(name, &profile.email, &text, needs_login)?;
                if error.is::<NeedsStop>() {
                    self.storage().save_quota_cache_locked(name, &quota)?;
                    return Err(error);
                }
                quota
            }
        };
        self.check_cancelled()?;
        quota.error = quota.error.as_deref().map(redact);
        self.storage().save_quota_cache_locked(name, &quota)?;
        let mut next = state.clone();
        Self::apply_quota_meta(&mut next, name, &quota);
        if next.profiles != state.profiles {
            self.commit_state_locked(&state, &next)?;
        }
        self.invalidate_observation();
        // Bildirim politikası yenilemeye değil, evaluate_alerts(notify) çağrısına aittir.
        Ok(quota)
    }

    pub fn refresh_active(&self, force: bool) -> Result<Option<UserQuota>> {
        self.ensure_not_login()?;
        let _guard = self.lock()?;
        let state = self.bootstrap_locked()?;
        let email = self.inner.observation.read().live.email.clone();
        let target = profile_by_email(&state, email.as_deref()).map(|profile| profile.name.clone());
        target
            .map(|name| self.refresh_one_locked(&name, force))
            .transpose()
    }

    pub fn refresh_all(&self, force: bool) -> Result<Vec<UserQuota>> {
        {
            let mut progress = self.inner.progress.lock();
            if progress.login.running {
                bail!("Hesap girişi sürüyor; önce bitmesini bekleyin.");
            }
            if progress.refresh.running {
                bail!("Toplu kota taraması zaten sürüyor.");
            }
            progress.refresh = RefreshJob {
                running: true,
                started_at: Some(now_iso()),
                ..Default::default()
            };
        }
        let result = (|| -> Result<Vec<UserQuota>> {
            let profiles = {
                let _guard = self.lock()?;
                let state = self.storage().load_state_locked()?;
                let profiles = ordered_profiles(&state);
                self.inner.progress.lock().refresh.total = profiles.len();
                if !self.backend().supports_direct_quota()
                    && profiles.len() > 1
                    && self.backend().app_info().map_err(clean_error)?.running
                {
                    return Err(NeedsStop(
                        "Tüm hesapların kotasını okumak için Antigravity'yi kapatın.".into(),
                    )
                    .into());
                }
                profiles
            };
            let mut results = Vec::new();
            for (index, profile) in profiles.iter().enumerate() {
                self.inner.progress.lock().refresh.current = Some(profile.name.clone());
                let result = self.refresh_one(&profile.name, force);
                let mut progress = self.inner.progress.lock();
                progress.refresh.done = index + 1;
                match result {
                    Ok(quota) => {
                        if !quota.ok {
                            progress.refresh.errors.push(format!(
                                "{}: {}",
                                profile.name,
                                redact(quota.error.as_deref().unwrap_or("Kota okunamadı."))
                            ));
                        }
                        results.push(quota);
                    }
                    Err(error) => {
                        progress.refresh.errors.push(format!(
                            "{}: {}",
                            profile.name,
                            redact(&error.to_string())
                        ));
                        if error.is::<RestoreFailure>()
                            || error.is::<NeedsStop>()
                            || error.is::<Cancelled>()
                        {
                            return Err(error);
                        }
                        results.push(UserQuota {
                            email: Some(profile.email.clone()),
                            error: Some(redact(&error.to_string())),
                            source: "error".into(),
                            ..Default::default()
                        });
                    }
                }
            }
            Ok(results)
        })();
        let mut progress = self.inner.progress.lock();
        progress.refresh.running = false;
        progress.refresh.current = None;
        progress.refresh.finished_at = Some(now_iso());
        progress.refresh.error = result
            .as_ref()
            .err()
            .map(|error| redact(&error.to_string()));
        result
    }

    fn automatic_name(state: &State, email: &str) -> String {
        let local = email
            .split('@')
            .next()
            .unwrap_or("hesap")
            .to_ascii_lowercase();
        let base: String = local
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || "._-".contains(ch) {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let base: String = base
            .trim_matches(['-', '.', '_'])
            .chars()
            .take(48)
            .collect();
        let base = if safe_name(&base).is_ok() {
            base
        } else {
            "hesap".into()
        };
        let mut name = base.clone();
        let mut suffix = 2;
        while !portable_available(state, &name) {
            name = format!("{base}-{suffix}");
            suffix += 1;
        }
        name
    }

    pub fn login(&self) -> Result<CaptureResult> {
        self.login_with_cancellation(Cancellation::default())
    }

    pub fn cancel_login(&self) -> bool {
        let mut progress = self.inner.progress.lock();
        let Some(cancellation) = progress.login_cancellation.as_ref() else {
            return false;
        };
        cancellation.cancel();
        progress.login.status = "cancelling".into();
        progress.login.message = "Giriş iptal ediliyor.".into();
        progress.login.auth_url = None;
        true
    }

    pub fn login_with_cancellation(&self, request: Cancellation) -> Result<CaptureResult> {
        let cancellation = self.inner.cancellation.linked(&request);
        {
            let mut progress = self.inner.progress.lock();
            if progress.login.running {
                bail!("Hesap girişi zaten sürüyor.");
            }
            if progress.refresh.running {
                bail!("Kota taraması sürüyor; önce bitmesini bekleyin.");
            }
            progress.login = LoginState {
                running: true,
                status: "starting".into(),
                message: "Google girişi hazırlanıyor.".into(),
                started_at: Some(now_iso()),
                ..Default::default()
            };
            progress.login_cancellation = Some(cancellation.clone());
        }
        let result = (|| -> Result<CaptureResult> {
            cancellation.check()?;
            {
                let _guard = self.lock_with_cancellation(&cancellation)?;
                let state = self.bootstrap_locked()?;
                let live = self.inner.observation.read().live.clone();
                let mut progress = self.inner.progress.lock();
                progress.login.before_email = live.email.clone();
                progress.login.before_profile = profile_by_email(&state, live.email.as_deref())
                    .map(|profile| profile.name.clone());
            }
            cancellation.check()?;
            let mut invalid_url = false;
            let mut publish = |url: &str| {
                let mut progress = self.inner.progress.lock();
                if cancellation.is_cancelled() {
                    return;
                }
                if trusted_google_url(url, true) {
                    progress.login.status = "waiting".into();
                    progress.login.message =
                        "Tarayıcıda Google hesabınızı seçip giriş iznini onaylayın.".into();
                    progress.login.auth_url = Some(url.into());
                } else {
                    invalid_url = true;
                    progress.login.error =
                        Some("Backend güvenli olmayan bir OAuth adresi döndürdü.".into());
                }
            };
            // OAuth canlı kayıttan yalıtılmıştır; tarayıcı/callback/ağ beklerken
            // mutasyon kilidi tutulamaz.
            let result = self
                .backend()
                .login_cancellable(&mut publish, &cancellation)
                .map_err(|error| {
                    if error.is::<Cancelled>() {
                        error
                    } else {
                        clean_error(error)
                    }
                });
            cancellation.check()?;
            let secret = result?;
            if invalid_url {
                bail!("Backend güvenli olmayan bir OAuth adresi döndürdü; token kaydedilmedi.");
            }
            let info = TokenInfo::decode(secret.expose())?;
            let email = info
                .email
                .as_deref()
                .context("OAuth hesabında e-posta yok; token kaydedilmedi.")?;
            let _guard = self.lock_with_cancellation(&cancellation)?;
            let mut state = self.storage().load_state_locked()?;
            let existing =
                profile_by_email(&state, Some(email)).map(|profile| profile.name.clone());
            let name = existing
                .clone()
                .unwrap_or_else(|| Self::automatic_name(&state, email));
            let activate = state.active.is_none() && state.profiles.is_empty();
            cancellation.check()?;
            self.capture_secret_locked(
                &mut state,
                &name,
                &secret,
                &info,
                CaptureOptions {
                    overwrite: existing.is_some(),
                    activate,
                    ..Default::default()
                },
            )
        })();
        {
            let mut progress = self.inner.progress.lock();
            progress.login_cancellation = None;
            progress.login.running = false;
            progress.login.auth_url = None;
            progress.login.finished_at = Some(now_iso());
            match &result {
                Ok(capture) => {
                    let same = progress
                        .login
                        .before_email
                        .as_deref()
                        .is_some_and(|email| same_email(email, &capture.profile.email));
                    progress.login.status = if same { "success_same" } else { "success" }.into();
                    progress.login.message = format!(
                        "Hesap {}: {}. Canlı oturum değişmedi.",
                        if capture.already {
                            "güncellendi"
                        } else {
                            "eklendi"
                        },
                        capture.profile.email
                    );
                    progress.login.captured_profile = Some(capture.profile.name.clone());
                    progress.login.captured_email = Some(capture.profile.email.clone());
                    progress.login.error = None;
                }
                Err(error) => {
                    progress.login.status = if error.is::<Cancelled>() {
                        "cancelled"
                    } else if error.to_string().to_lowercase().contains("zaman aşımı") {
                        "timeout"
                    } else {
                        "error"
                    }
                    .into();
                    progress.login.message = if error.is::<Cancelled>() {
                        "Giriş iptal edildi. Canlı hesabınız değişmedi."
                    } else {
                        "Giriş tamamlanamadı."
                    }
                    .into();
                    progress.login.error = Some(redact(&error.to_string()));
                }
            }
        }
        self.invalidate_observation();
        result
    }

    pub fn reset_login(&self) -> Result<()> {
        let mut progress = self.inner.progress.lock();
        if progress.login.running {
            bail!("Giriş akışı sürüyor; bitmesini bekleyin.");
        }
        progress.login = LoginState {
            status: "idle".into(),
            ..Default::default()
        };
        Ok(())
    }

    pub fn start_app(&self) -> Result<()> {
        let _guard = self.lock()?;
        self.backend().start_app().map_err(clean_error)?;
        self.invalidate_observation();
        Ok(())
    }

    pub fn stop_app(&self, force: bool) -> Result<StopResult> {
        let _guard = self.lock()?;
        let result = self.backend().stop_app(force).map_err(clean_error)?;
        self.invalidate_observation();
        Ok(result)
    }

    fn cached_pairs(&self, state: &State) -> Result<Vec<(String, String, UserQuota)>> {
        let mut pairs = Vec::new();
        for profile in ordered_profiles(state) {
            if let Some(quota) = self
                .storage()
                .load_quota_cache_for(&profile.name, Some(&profile.email))?
            {
                pairs.push((profile.name, profile.label, quota));
            }
        }
        Ok(pairs)
    }

    pub fn evaluate_alerts(&self, notify: bool) -> Result<Vec<Alert>> {
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let pairs = self.cached_pairs(&state)?;
        let mut history: History = self.storage().load_alerts_locked()?;
        let (mut current, pending) = history.evaluate(&pairs, &state.settings);
        // Bekleyen döngü gönderimden önce, başarı kaydı ise yalnız gönderimden sonra yazılabilir.
        self.storage()
            .atomic_json_locked(&self.storage().alerts_path(), &history)?;
        if notify && state.settings.desktop_notifications {
            let mut accounts = BTreeMap::<String, Vec<usize>>::new();
            for index in pending {
                accounts
                    .entry(current[index].account.clone())
                    .or_default()
                    .push(index);
            }
            for indices in accounts.values() {
                let first = &current[indices[0]];
                let title = format!("Antigravity kotası: {}", first.label);
                let body = indices
                    .iter()
                    .map(|&index| current[index].message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if self.backend().notify(&title, &body).is_ok() {
                    for &index in indices {
                        current[index].notified = true;
                        history.mark_notified(&current[index]);
                    }
                    self.storage()
                        .atomic_json_locked(&self.storage().alerts_path(), &history)?;
                }
            }
        }
        Ok(current)
    }

    /// Kota/keyring işçisini beklemez; yerel gözlem ve aktif profil eşitlemesi ayrı thread'dedir.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let state = self.storage().snapshot_state()?;
        self.schedule_observation();
        let (app, mut live) = {
            let observation = self.inner.observation.read();
            let mut live = observation.live.clone();
            live.cached = observation.fetching
                || observation
                    .observed_at
                    .is_none_or(|instant| instant.elapsed() >= Duration::from_secs(2));
            if observation
                .auth_at
                .is_none_or(|instant| instant.elapsed() >= Duration::from_secs(15))
            {
                live.auth = None;
            }
            (observation.app.clone(), live)
        };
        let matched = profile_by_email(&state, live.email.as_deref());
        live.known_profile = matched.map(|profile| profile.name.clone());
        live.matches_active =
            matched.is_some_and(|profile| state.active.as_ref() == Some(&profile.name));
        live.expired = live
            .expiry
            .as_deref()
            .and_then(parse_iso)
            .map(|expiry| expiry <= Utc::now());
        if !app.running {
            live.auth = None;
        }
        let mut accounts = Vec::new();
        let mut pairs = Vec::new();
        for profile in ordered_profiles(&state) {
            let quota = self
                .storage()
                .load_quota_cache_for(&profile.name, Some(&profile.email))?;
            if let Some(quota) = &quota {
                pairs.push((profile.name.clone(), profile.label.clone(), quota.clone()));
            }
            accounts.push(AccountView {
                active: state.active.as_ref() == Some(&profile.name),
                quota_stale: quota.as_ref().is_none_or(|quota| quota.stale),
                profile,
                quota,
            });
        }
        let mut warnings = Vec::new();
        if live.email.is_some() && live.known_profile.is_none() {
            warnings.push(
                "Canlı Antigravity hesabı henüz kayıtlı değil; canlı hesabı yakalayın.".into(),
            );
        }
        if live.known_profile.is_some() && !live.matches_active {
            warnings
                .push("Canlı oturum ile aktif profil farklı; durum yeniden gözlemleniyor.".into());
        }
        if !self.backend().supports_direct_quota() && app.running && accounts.len() > 1 {
            warnings.push("Antigravity açıkken yalnızca canlı hesabın kotası okunabilir.".into());
        }
        let progress = self.inner.progress.lock();
        Ok(Snapshot {
            generated_at: now_iso(),
            app,
            live,
            active: state.active,
            primary: state.primary,
            settings: state.settings.clone(),
            accounts,
            alerts: alerts::current_alerts(&pairs, &state.settings),
            refresh: progress.refresh.clone(),
            login: progress.login.clone(),
            warnings,
            storage_root: self.storage().root().display().to_string(),
            ..Default::default()
        })
    }

    fn schedule_observation(&self) {
        if self.is_cancelled() {
            return;
        }
        let generation = {
            let mut observation = self.inner.observation.write();
            if observation.fetching
                || observation
                    .attempted_at
                    .is_some_and(|instant| instant.elapsed() < Duration::from_secs(2))
            {
                return;
            }
            observation.fetching = true;
            observation.attempted_at = Some(Instant::now());
            observation.generation
        };
        let service = self.clone();
        let spawn = std::thread::Builder::new()
            .name("aio-observe".into())
            .spawn(move || {
                let result = service.observe(generation);
                let mut observation = service.inner.observation.write();
                observation.fetching = false;
                if observation.generation == generation
                    && let Err(error) = result
                {
                    observation.live.error = Some(redact(&error.to_string()));
                    observation.live.cached = true;
                }
            });
        if let Err(error) = spawn {
            let mut observation = self.inner.observation.write();
            observation.fetching = false;
            observation.live.error = Some(redact(&error.to_string()));
        }
    }

    fn observe(&self, generation: u64) -> Result<()> {
        let Some(_guard) = self.storage().try_lock()? else {
            return Ok(());
        };
        let state = self.storage().load_state_locked()?;
        self.observe_local_locked(&state, generation)
    }

    fn observe_local_locked(&self, state: &State, generation: u64) -> Result<()> {
        let app = self.backend().app_info().map_err(clean_error)?;
        let secret = self.backend().read_live().map_err(clean_error)?;
        self.check_cancelled()?;
        let mut live = Self::live_summary(state, secret.as_ref());
        if self.inner.observation.read().generation != generation {
            return Ok(());
        }
        if let Some(name) = &live.known_profile
            && state.active.as_ref() != Some(name)
        {
            let mut next = state.clone();
            next.active = Some(name.clone());
            self.commit_state_locked(state, &next)?;
            live.matches_active = true;
        }
        let mut observation = self.inner.observation.write();
        if observation.generation != generation {
            return Ok(());
        }
        if auth_context(&app, &live) == auth_context(&observation.app, &observation.live)
            && observation
                .auth_at
                .is_some_and(|instant| instant.elapsed() < Duration::from_secs(15))
        {
            live.auth.clone_from(&observation.live.auth);
        } else {
            observation.auth_at = None;
        }
        observation.app = app;
        observation.live = live;
        observation.observed_at = Some(Instant::now());
        observation.attempted_at = observation.observed_at;
        Ok(())
    }

    /// Tek-atımlık CLI çıktısı: OS/keyring okur, bilinen aktif profil metadatasını eşitler; RPC/ağ çağrısı yok.
    /// Kilit bekleyebilir; UI'nin düzenli çiziminde snapshot() kullanılmalıdır.
    pub fn snapshot_fresh(&self) -> Result<Snapshot> {
        {
            let _guard = self.lock()?;
            let state = self.storage().load_state_locked()?;
            let generation = self.inner.observation.read().generation;
            self.observe_local_locked(&state, generation)?;
        }
        self.snapshot()
    }

    /// Auth RPC yalnızca açık istekle çalışır; snapshot hiçbir ağ işi başlatmaz.
    pub fn refresh_auth(&self) -> Result<Option<AuthStatus>> {
        let _guard = self.lock()?;
        let state = self.storage().load_state_locked()?;
        let mut app = self.backend().app_info().map_err(clean_error)?;
        let secret = self.backend().read_live().map_err(clean_error)?;
        let mut live = Self::live_summary(&state, secret.as_ref());
        let context = auth_context(&app, &live);
        let mut auth = if app.running && live.email.is_some() {
            self.backend()
                .auth_status()
                .map_err(clean_error)?
                .map(sanitize_auth)
        } else {
            None
        };
        let latest_app = self.backend().app_info().map_err(clean_error)?;
        let latest_secret = self.backend().read_live().map_err(clean_error)?;
        let latest_live = Self::live_summary(&state, latest_secret.as_ref());
        if context != auth_context(&latest_app, &latest_live) {
            app = latest_app;
            live = latest_live;
            auth = None;
        }
        live.auth = auth.clone();
        let mut observation = self.inner.observation.write();
        observation.app = app;
        observation.live = live;
        observation.auth_at = auth.as_ref().map(|_| Instant::now());
        observation.observed_at = Some(Instant::now());
        observation.attempted_at = observation.observed_at;
        observation.generation = observation.generation.wrapping_add(1);
        Ok(auth)
    }

    pub fn doctor(&self, probe: bool) -> Result<Vec<Check>> {
        let mut checks = {
            let _guard = self.lock()?;
            let state = self.storage().load_state_locked()?;
            let mut checks = self.backend().diagnostics();
            for check in &mut checks {
                check.detail = redact(&check.detail);
                check.hint = check.hint.as_deref().map(redact);
            }
            checks.push(Check {
                name: "Veri dizini".into(),
                ok: true,
                detail: self.storage().root().display().to_string(),
                hint: None,
            });
            checks.push(Check {
                name: "State v1".into(),
                ok: true,
                detail: format!(
                    "{} profil; ana: {}; aktif: {}",
                    state.profiles.len(),
                    state.primary.as_deref().unwrap_or("yok"),
                    state.active.as_deref().unwrap_or("yok")
                ),
                hint: None,
            });
            match self.backend().read_live() {
                Ok(secret) => {
                    let live = Self::live_summary(&state, secret.as_ref());
                    checks.push(Check {
                        name: "Canlı keyring".into(),
                        ok: live.available && live.email.is_some(),
                        detail: live
                            .email
                            .or(live.error)
                            .unwrap_or_else(|| "Oturum yok.".into()),
                        hint: (!live.available).then(|| "Antigravity'de giriş yapın.".into()),
                    });
                }
                Err(error) => checks.push(Check {
                    name: "Canlı keyring".into(),
                    ok: false,
                    detail: redact(&error.to_string()),
                    hint: Some("OS kasasını açıp erişim izinlerini denetleyin.".into()),
                }),
            }
            checks
        };
        if probe {
            match self.refresh_active(true) {
                Ok(Some(quota)) => checks.push(Check {
                    name: "Kota RPC".into(),
                    ok: quota.ok,
                    detail: format!(
                        "{} — {} — {} model",
                        quota.email.as_deref().unwrap_or("?"),
                        format_percent(quota.worst_remaining.map(|remaining| remaining * 100.0)),
                        quota.groups.len()
                    ),
                    hint: quota.error,
                }),
                Ok(None) => checks.push(Check {
                    name: "Kota RPC".into(),
                    ok: false,
                    detail: "Canlı/kayıtlı hesap yok.".into(),
                    hint: Some("Canlı hesabı yakalayın.".into()),
                }),
                Err(error) => checks.push(Check {
                    name: "Kota RPC".into(),
                    ok: false,
                    detail: redact(&error.to_string()),
                    hint: None,
                }),
            }
        }
        Ok(checks)
    }
}
