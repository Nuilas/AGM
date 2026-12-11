use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn now() -> String {
    Utc::now().to_rfc3339()
}
fn default_label() -> String {
    "Bilinmiyor".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub warn_percent: f64,
    pub critical_percent: f64,
    pub poll_seconds: u64,
    pub desktop_notifications: bool,
    pub launch_after_switch: bool,
    pub auto_refresh_all: bool,
    pub all_poll_seconds: u64,
    pub theme: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            warn_percent: 20.0,
            critical_percent: 5.0,
            poll_seconds: 300,
            desktop_notifications: true,
            launch_after_switch: true,
            auto_refresh_all: false,
            all_poll_seconds: 900,
            theme: "auto".into(),
        }
    }
}
impl Settings {
    pub fn normalize(&mut self) {
        self.warn_percent = if self.warn_percent.is_finite() {
            self.warn_percent.clamp(1.0, 95.0)
        } else {
            20.0
        };
        self.critical_percent = if self.critical_percent.is_finite() {
            self.critical_percent
                .clamp(0.0, 90.0)
                .min(self.warn_percent)
        } else {
            5.0_f64.min(self.warn_percent)
        };
        self.poll_seconds = self.poll_seconds.clamp(30, 86400);
        self.all_poll_seconds = self.all_poll_seconds.clamp(60, 86400);
        if !["auto", "light", "dark"].contains(&self.theme.as_str()) {
            self.theme = "auto".into();
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProfileMeta {
    pub name: String,
    pub label: String,
    pub email: String,
    pub created_at: String,
    pub last_used: Option<String>,
    pub primary: bool,
    pub account_name: Option<String>,
    pub plan_name: Option<String>,
    pub needs_login: bool,
    pub note: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub active: Option<String>,
    pub primary: Option<String>,
    pub settings: Settings,
    pub profiles: BTreeMap<String, ProfileMeta>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            active: None,
            primary: None,
            settings: Settings::default(),
            profiles: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QuotaGroup {
    pub id: String,
    pub family: String,
    pub name: String,
    pub window: String,
    pub remaining: Option<f64>,
    pub remaining_percent: Option<f64>,
    pub reset_at: Option<String>,
    pub reset_in_seconds: Option<i64>,
    pub exhausted: bool,
    pub models: Vec<String>,
    pub model_id: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QuotaWindow {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub window: String,
    pub remaining: Option<f64>,
    pub remaining_percent: Option<f64>,
    pub reset_at: Option<String>,
    pub reset_in_seconds: Option<i64>,
    pub exhausted: bool,
    pub disabled: bool,
    pub description: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UserQuota {
    pub ok: bool,
    pub email: Option<String>,
    pub account_name: Option<String>,
    pub plan_name: Option<String>,
    pub plan_id: Option<String>,
    pub teams_tier: Option<String>,
    pub credits_prompt: Option<i64>,
    pub credits_flow: Option<i64>,
    pub monthly_prompt: Option<i64>,
    pub monthly_flow: Option<i64>,
    pub groups: Vec<QuotaGroup>,
    pub windows: Vec<QuotaWindow>,
    pub worst_remaining: Option<f64>,
    pub fetched_at: String,
    pub error: Option<String>,
    pub needs_login: bool,
    pub stale: bool,
    pub source: String,
    pub raw_model_count: usize,
}
impl Default for UserQuota {
    fn default() -> Self {
        Self {
            ok: false,
            email: None,
            account_name: None,
            plan_name: None,
            plan_id: None,
            teams_tier: None,
            credits_prompt: None,
            credits_flow: None,
            monthly_prompt: None,
            monthly_flow: None,
            groups: vec![],
            windows: vec![],
            worst_remaining: None,
            fetched_at: now(),
            error: None,
            needs_login: false,
            stale: false,
            source: "live".into(),
            raw_model_count: 0,
        }
    }
}
impl UserQuota {
    pub fn recompute(&mut self) {
        let now = Utc::now();
        for g in &mut self.groups {
            g.remaining = g
                .remaining
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));
            g.remaining_percent = g.remaining.map(|v| v * 100.0);
            g.exhausted = g.remaining == Some(0.0);
            g.reset_in_seconds = g
                .reset_at
                .as_deref()
                .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
                .map(|d| (d.with_timezone(&Utc) - now).num_seconds().max(0));
        }
        for w in &mut self.windows {
            w.remaining = w
                .remaining
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));
            w.remaining_percent = w.remaining.map(|v| v * 100.0);
            w.exhausted = w.remaining == Some(0.0);
            w.reset_in_seconds = w
                .reset_at
                .as_deref()
                .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
                .map(|d| (d.with_timezone(&Utc) - now).num_seconds().max(0));
        }
        self.worst_remaining = self
            .groups
            .iter()
            .filter_map(|g| g.remaining)
            .reduce(f64::min)
            .or_else(|| {
                self.windows
                    .iter()
                    .filter(|w| !w.disabled)
                    .filter_map(|w| w.remaining)
                    .reduce(f64::min)
            });
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AuthStatus {
    pub eligible: Option<bool>,
    pub ineligible: bool,
    pub has_valid_auth: bool,
    pub message: Option<String>,
    pub verification_url: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppInfo {
    pub installed: bool,
    pub binary: Option<String>,
    pub ls_binary: Option<String>,
    pub version: String,
    pub running: bool,
    pub pids: Vec<u32>,
    pub user_data_dir: String,
    pub data_dir: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StopResult {
    pub stopped: Vec<u32>,
    pub remaining: Vec<u32>,
    pub forced: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LiveStatus {
    pub available: bool,
    pub email: Option<String>,
    pub account_name: Option<String>,
    pub expiry: Option<String>,
    pub expired: Option<bool>,
    pub known_profile: Option<String>,
    pub matches_active: bool,
    pub error: Option<String>,
    pub has_refresh_token: bool,
    pub auth_method: Option<String>,
    pub cached: bool,
    pub auth: Option<AuthStatus>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RefreshJob {
    pub running: bool,
    pub total: usize,
    pub done: usize,
    pub current: Option<String>,
    pub errors: Vec<String>,
    pub error: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LoginState {
    pub running: bool,
    pub status: String,
    pub message: String,
    pub before_email: Option<String>,
    pub before_profile: Option<String>,
    pub captured_profile: Option<String>,
    pub captured_email: Option<String>,
    pub auth_url: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Alert {
    pub level: String,
    pub account: String,
    pub label: String,
    pub group_id: String,
    pub group_name: String,
    pub remaining: f64,
    pub reset_at: Option<String>,
    pub message: String,
    pub notified: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub hint: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AccountView {
    #[serde(flatten)]
    pub profile: ProfileMeta,
    pub active: bool,
    pub quota: Option<UserQuota>,
    pub quota_stale: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Snapshot {
    pub version: String,
    pub platform: String,
    pub generated_at: String,
    pub app: AppInfo,
    pub live: LiveStatus,
    pub active: Option<String>,
    pub primary: Option<String>,
    pub settings: Settings,
    pub accounts: Vec<AccountView>,
    pub alerts: Vec<Alert>,
    pub refresh: RefreshJob,
    pub login: LoginState,
    pub warnings: Vec<String>,
    pub storage_root: String,
}
impl Snapshot {
    pub fn same_content(&self, other: &Self) -> bool {
        self.version == other.version
            && self.platform == other.platform
            && self.app == other.app
            && self.live == other.live
            && self.active == other.active
            && self.primary == other.primary
            && self.settings == other.settings
            && self.accounts == other.accounts
            && self.alerts == other.alerts
            && self.refresh == other.refresh
            && self.login == other.login
            && self.warnings == other.warnings
            && self.storage_root == other.storage_root
    }
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").into(),
            platform: std::env::consts::OS.into(),
            generated_at: now(),
            app: AppInfo {
                version: default_label(),
                ..Default::default()
            },
            live: LiveStatus::default(),
            active: None,
            primary: None,
            settings: Settings::default(),
            accounts: vec![],
            alerts: vec![],
            refresh: RefreshJob::default(),
            login: LoginState {
                status: "idle".into(),
                ..Default::default()
            },
            warnings: vec![],
            storage_root: String::new(),
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CaptureResult {
    pub profile: ProfileMeta,
    pub already: bool,
    pub message: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SwitchResult {
    pub profile: String,
    pub email: String,
    pub stopped: bool,
    pub launched: bool,
    pub warning: Option<String>,
}
#[derive(Clone, Copy, Debug)]
pub struct SwitchOptions {
    pub stop: bool,
    pub launch: Option<bool>,
    pub validate: bool,
    pub force: bool,
}
impl Default for SwitchOptions {
    fn default() -> Self {
        Self {
            stop: false,
            launch: None,
            validate: true,
            force: false,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExportResult {
    pub path: String,
    pub exported: usize,
    pub skipped: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportResult {
    pub imported: Vec<String>,
    pub updated: Vec<String>,
    pub skipped: Vec<String>,
    pub primary: Option<String>,
}
