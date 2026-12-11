use crate::app::{Modal, Model};
use aio_core::{
    AccountView, AppInfo, AuthStatus, LiveStatus, ProfileMeta, QuotaGroup, QuotaWindow, Snapshot,
    UserQuota,
};
use chrono::{Duration, Utc};

pub fn dashboard(s: &mut Model) {
    s.demo = true;
    s.overview = false;
    s.busy = false;
    s.modal = Modal::None;
    let accounts = vec![
        account("main", "Kişisel", "deniz@example.com", true, true, 0.72),
        account(
            "studio",
            "Stüdyo",
            "studio@example.com",
            false,
            false,
            0.135,
        ),
        account(
            "research",
            "Araştırma",
            "research@example.com",
            false,
            false,
            0.0,
        ),
    ];
    s.snapshot = Snapshot {
        app: AppInfo {
            installed: true,
            binary: Some("Antigravity".into()),
            ls_binary: Some("language_server".into()),
            version: "2.29.0".into(),
            running: true,
            pids: vec![],
            ..Default::default()
        },
        live: LiveStatus {
            available: true,
            email: Some("deniz@example.com".into()),
            known_profile: Some("main".into()),
            matches_active: true,
            has_refresh_token: true,
            expired: Some(false),
            auth: Some(AuthStatus {
                eligible: Some(true),
                has_valid_auth: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        accounts,
        active: Some("main".into()),
        primary: Some("main".into()),
        storage_root: "~/.all-in-one".into(),
        ..Default::default()
    };
    s.selected = Some("main".into());
    s.message = "Demo görünümü; gerçek hesaplara erişilmiyor.".into();
    s.error = false;
}
pub fn overview(s: &mut Model) {
    dashboard(s);
    s.overview = true;
}

pub fn empty(s: &mut Model) {
    dashboard(s);
    s.snapshot.accounts.clear();
    s.snapshot.active = None;
    s.snapshot.primary = None;
    s.snapshot.live = LiveStatus::default();
    s.snapshot.app.running = false;
    s.selected = None;
}
pub fn settings(s: &mut Model) {
    dashboard(s);
    s.open(Modal::Settings);
}
pub fn error(s: &mut Model) {
    dashboard(s);
    s.selected = Some("research".into());
    s.message =
        "Kota yenilenemedi. Son bilinen değerler gösteriliyor; ağ bağlantısını kontrol edin."
            .into();
    s.error = true;
    if let Some(a) = s.snapshot.accounts.last_mut() {
        a.quota_stale = true;
        if let Some(q) = &mut a.quota {
            q.ok = false;
            q.stale = true;
            q.error =
                Some("language_server yanıt vermedi. Antigravity kurulumunu denetleyin.".into());
        }
    }
}
fn account(
    name: &str,
    label: &str,
    email: &str,
    primary: bool,
    active: bool,
    fraction: f64,
) -> AccountView {
    let reset = (Utc::now() + Duration::minutes(142)).to_rfc3339();
    let weekly_reset = (Utc::now() + Duration::days(6) + Duration::hours(20)).to_rfc3339();
    let weekly_fraction = (fraction + 0.15).min(1.0);
    let windows = vec![
        QuotaWindow {
            id: "gemini-5h".into(),
            kind: "five_hour".into(),
            label: "Five Hour Limit Remaining".into(),
            window: "5h".into(),
            remaining: Some(fraction),
            remaining_percent: Some(fraction * 100.0),
            reset_at: Some(reset.clone()),
            reset_in_seconds: Some(8520),
            exhausted: fraction == 0.0,
            disabled: false,
            description: None,
        },
        QuotaWindow {
            id: "gemini-weekly".into(),
            kind: "weekly".into(),
            label: "Weekly Limit Remaining".into(),
            window: "weekly".into(),
            remaining: Some(weekly_fraction),
            remaining_percent: Some(weekly_fraction * 100.0),
            reset_at: Some(weekly_reset),
            reset_in_seconds: Some(6 * 86400 + 20 * 3600),
            exhausted: weekly_fraction == 0.0,
            disabled: false,
            description: None,
        },
    ];
    let defs = [
        (
            "gemini-pro-high",
            "Gemini Pro High",
            "gemini",
            Some(fraction),
        ),
        (
            "gemini-pro-medium",
            "Gemini Pro Medium",
            "gemini",
            Some(fraction),
        ),
        ("gemini-pro-low", "Gemini Pro Low", "gemini", Some(fraction)),
        ("gemini-flash", "Gemini Flash", "gemini", Some(0.99998707)),
        (
            "claude-sonnet",
            "Claude Sonnet",
            "claude",
            Some((fraction + 0.15).min(1.0)),
        ),
        ("gpt", "GPT", "gpt", None),
    ];
    let groups: Vec<_> = defs
        .into_iter()
        .map(|(id, label, family, value)| QuotaGroup {
            id: format!("model:{id}"),
            family: family.into(),
            name: label.into(),
            window: "bilinmiyor".into(),
            remaining: value,
            remaining_percent: value.map(|v| v * 100.0),
            reset_at: Some(reset.clone()),
            reset_in_seconds: Some(8520),
            exhausted: value == Some(0.0),
            models: vec![label.into()],
            model_id: Some(id.into()),
        })
        .collect();
    let raw_model_count = groups.len();
    let q = UserQuota {
        ok: true,
        email: Some(email.into()),
        plan_name: Some("Pro".into()),
        credits_prompt: Some(850),
        monthly_prompt: Some(1000),
        credits_flow: Some(42),
        monthly_flow: Some(100),
        groups,
        windows,
        worst_remaining: Some(fraction),
        raw_model_count,
        ..Default::default()
    };
    AccountView {
        profile: ProfileMeta {
            name: name.into(),
            label: label.into(),
            email: email.into(),
            primary,
            created_at: "2026-11-01T10:00:00Z".into(),
            ..Default::default()
        },
        active,
        quota: Some(q),
        quota_stale: false,
    }
}
