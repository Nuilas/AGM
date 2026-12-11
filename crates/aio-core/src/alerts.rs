use crate::models::{Alert, QuotaGroup, Settings, UserQuota};
use crate::util::{format_percent, human_duration, now_iso, parse_iso};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn group_level(remaining_percent: Option<f64>, warn: f64, critical: f64) -> &'static str {
    match remaining_percent.filter(|value| value.is_finite()) {
        Some(value) if value <= 0.0 => "empty",
        Some(value) if value <= critical => "critical",
        Some(value) if value <= warn => "warn",
        _ => "ok",
    }
}

fn rank(level: &str) -> u8 {
    match level {
        "empty" => 3,
        "critical" => 2,
        "warn" => 1,
        _ => 0,
    }
}

fn reset_text(group: &QuotaGroup) -> String {
    let seconds = group
        .reset_at
        .as_deref()
        .and_then(parse_iso)
        .map(|reset| (reset - Utc::now()).num_seconds().max(0))
        .or(group.reset_in_seconds);
    match seconds {
        Some(seconds) => format!("sıfırlanma {} sonra", human_duration(Some(seconds))),
        None => "sıfırlanma bilinmiyor".into(),
    }
}

fn build(account: &str, label: &str, group: &QuotaGroup, level: &str) -> Alert {
    let remaining = group
        .remaining
        .map(|value| value * 100.0)
        .unwrap_or_default();
    Alert {
        level: level.into(),
        account: account.into(),
        label: label.into(),
        group_id: group.id.clone(),
        group_name: group.name.clone(),
        remaining,
        reset_at: group.reset_at.clone(),
        message: format!(
            "{label} ({account}) — {}: {} kaldı, {}.",
            group.name,
            format_percent(Some(remaining)),
            reset_text(group)
        ),
        notified: false,
    }
}

fn sort(alerts: &mut [Alert]) {
    alerts.sort_by(|left, right| {
        rank(&right.level)
            .cmp(&rank(&left.level))
            .then_with(|| left.remaining.total_cmp(&right.remaining))
            .then_with(|| left.account.cmp(&right.account))
            .then_with(|| left.group_id.cmp(&right.group_id))
    });
}

/// Snapshot hesaplaması bildirim gönderemez veya uyarı geçmişini değiştiremez.
pub fn current_alerts(accounts: &[(String, String, UserQuota)], settings: &Settings) -> Vec<Alert> {
    let mut result = Vec::new();
    for (account, label, quota) in accounts {
        if !quota.ok {
            continue;
        }
        for group in &quota.groups {
            let percent = group
                .remaining
                .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                .map(|value| value * 100.0);
            let level = group_level(percent, settings.warn_percent, settings.critical_percent);
            if level != "ok" {
                result.push(build(account, label, group, level));
            }
        }
    }
    sort(&mut result);
    result
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Seen {
    level: String,
    rank: u8,
    remaining: Option<f64>,
    reset_at: Option<String>,
    notified_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct History {
    version: u32,
    updated_at: String,
    entries: BTreeMap<String, Seen>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            version: 1,
            updated_at: now_iso(),
            entries: BTreeMap::new(),
        }
    }
}

impl History {
    /// Başarısız bildirim başarılı işaretlenemez; sonraki değerlendirme yeniden dener.
    pub(crate) fn evaluate(
        &mut self,
        accounts: &[(String, String, UserQuota)],
        settings: &Settings,
    ) -> (Vec<Alert>, Vec<usize>) {
        let current = current_alerts(accounts, settings);
        let profile_names: BTreeSet<_> =
            accounts.iter().map(|(name, _, _)| name.as_str()).collect();
        self.entries.retain(|key, _| {
            key.split_once('|')
                .is_some_and(|(account, _)| profile_names.contains(account))
        });
        // Geçici kota hatası aynı hesabın bildirim geçmişini silemez;
        // yalnız normale dönen kota bildirim döngüsünü sıfırlar.
        for (account, _, quota) in accounts {
            if !quota.ok {
                continue;
            }
            let source_keys: BTreeSet<_> = quota
                .groups
                .iter()
                .map(|group| format!("{account}|{}", group.id))
                .collect();
            self.entries.retain(|key, _| {
                !key.starts_with(&format!("{account}|")) || source_keys.contains(key)
            });
            for group in &quota.groups {
                let level = group_level(
                    group.remaining.map(|value| value * 100.0),
                    settings.warn_percent,
                    settings.critical_percent,
                );
                if level == "ok" {
                    self.entries.remove(&format!("{account}|{}", group.id));
                }
            }
        }
        let mut pending = Vec::new();
        for (index, alert) in current.iter().enumerate() {
            let key = format!("{}|{}", alert.account, alert.group_id);
            let previous = self.entries.get(&key).cloned().unwrap_or_default();
            let previous_rank = rank(&previous.level);
            let new_cycle =
                rank(&alert.level) > previous_rank || previous.reset_at != alert.reset_at;
            // Ertelenen yükselme/sıfırlanma yeni bildirim hakkını tüketmez.
            let notified_at = if new_cycle {
                None
            } else {
                previous.notified_at
            };
            if notified_at.is_none() {
                pending.push(index);
            }
            self.entries.insert(
                key,
                Seen {
                    level: alert.level.clone(),
                    rank: rank(&alert.level),
                    remaining: Some(alert.remaining),
                    reset_at: alert.reset_at.clone(),
                    notified_at,
                },
            );
        }
        self.version = 1;
        self.updated_at = now_iso();
        (current, pending)
    }

    pub(crate) fn mark_notified(&mut self, alert: &Alert) {
        if let Some(entry) = self
            .entries
            .get_mut(&format!("{}|{}", alert.account, alert.group_id))
        {
            entry.notified_at = Some(now_iso());
        }
    }
}
