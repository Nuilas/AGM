use aio_core::{QuotaGroup, UserQuota};
use chrono::{DateTime, Utc};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LimitSlot {
    pub title: &'static str,
    pub remaining: Option<f64>,
    pub reset_at: Option<String>,
    pub sources: Vec<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LimitPair {
    pub five_hour: LimitSlot,
    pub weekly: LimitSlot,
}

fn valid_fraction(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn push_unique_source(sources: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !sources.iter().any(|item| item == value) {
        sources.push(value.to_string());
    }
}

fn update_slot(
    slot: &mut LimitSlot,
    remaining: Option<f64>,
    reset_at: Option<&str>,
    source: &str,
    note: Option<&str>,
) {
    push_unique_source(&mut slot.sources, source);
    let replace = match (slot.remaining, remaining) {
        (None, Some(_)) => true,
        (Some(current), Some(candidate)) => match candidate.total_cmp(&current) {
            Ordering::Less => true,
            Ordering::Equal => slot.reset_at.is_none() && reset_at.is_some(),
            Ordering::Greater => false,
        },
        (None, None) => slot.reset_at.is_none() && reset_at.is_some(),
        (Some(_), None) => false,
    };
    if replace {
        slot.remaining = remaining;
        slot.reset_at = reset_at.map(str::to_string);
        slot.note = note.map(str::to_string);
    } else if slot.note.is_none()
        && let Some(text) = note
        && slot.remaining == remaining
    {
        slot.note = Some(text.to_string());
    }
}

fn classify_text_window(window: &str) -> Option<&'static str> {
    let lower = window.to_lowercase();
    if [
        "5h",
        "5-h",
        "5_h",
        "5 hour",
        "five hour",
        "five_hour",
        "fivehour",
        "short",
        "300m",
    ]
    .iter()
    .any(|token| lower.contains(token))
    {
        return Some("five_hour");
    }
    if ["week", "7d", "7-d", "7_d", "7 day", "10080"]
        .iter()
        .any(|token| lower.contains(token))
    {
        return Some("weekly");
    }
    None
}

fn is_third_party_window(id: &str, label: &str) -> bool {
    let text = format!("{id} {label}").to_lowercase();
    text.starts_with("3p-")
        || text.starts_with("3p_")
        || text.contains(" 3p-")
        || text.contains(" 3p_")
        || text.contains("3p ")
        || text.contains("claude")
        || text.contains("gpt")
}

fn is_google_model_family(family: &str) -> bool {
    matches!(family, "carbon" | "neon" | "hydrogen" | "argon" | "gemini")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanTier {
    Ultra,
    Pro,
    Plus,
    Standard,
    Free,
}

impl PlanTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ultra => "Ultra",
            Self::Pro => "Pro",
            Self::Plus => "Plus",
            Self::Standard => "Standard",
            Self::Free => "Free",
        }
    }

    pub fn is_paid(self) -> bool {
        matches!(self, Self::Ultra | Self::Pro | Self::Plus | Self::Standard)
    }

    pub fn sort_rank(self) -> u8 {
        match self {
            Self::Ultra => 0,
            Self::Pro => 1,
            Self::Plus => 2,
            Self::Standard => 3,
            Self::Free => 4,
        }
    }
}

fn classify_tier_str(raw: &str) -> Option<PlanTier> {
    let lower = raw.trim().to_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("ultra") {
        Some(PlanTier::Ultra)
    } else if lower.contains("pro") {
        Some(PlanTier::Pro)
    } else if lower.contains("plus") {
        Some(PlanTier::Plus)
    } else if lower.contains("standard") {
        Some(PlanTier::Standard)
    } else if lower.contains("free") || lower.contains("starter") || lower.contains("antigravity") {
        Some(PlanTier::Free)
    } else {
        None
    }
}

pub(crate) fn account_plan_tier(account: &aio_core::AccountView) -> Option<PlanTier> {
    let q = account.quota.as_ref();
    let p = &account.profile;
    let quota_name = q.and_then(|q| q.plan_name.as_deref());
    let fallback_name = if q.is_some_and(|q| q.plan_id.is_some() || q.plan_name.is_some()) {
        quota_name
    } else {
        quota_name.or(p.plan_name.as_deref())
    };
    plan_tier(
        q.and_then(|q| q.plan_id.as_deref()),
        fallback_name,
        q.and_then(|q| q.teams_tier.as_deref()),
    )
}

pub(crate) fn plan_tier(
    plan_id: Option<&str>,
    plan_name: Option<&str>,
    teams_tier: Option<&str>,
) -> Option<PlanTier> {
    // Önce Google'ın yetkili makine kimliği olan plan_id değerlendirilir;
    // free-tier'a düşmüş bir hesap eski/önbellek plan_name ("Pro") yüzünden Pro görünmemelidir.
    plan_id
        .and_then(classify_tier_str)
        .or_else(|| plan_name.and_then(classify_tier_str))
        .or_else(|| teams_tier.and_then(classify_tier_str))
}

pub(crate) fn summarize_limits(quota: &UserQuota) -> LimitPair {
    let mut five_hour = LimitSlot {
        title: "5 saatlik",
        ..Default::default()
    };
    let mut weekly = LimitSlot {
        title: "Haftalık",
        ..Default::default()
    };

    for window in quota
        .windows
        .iter()
        .filter(|w| !w.disabled && !is_third_party_window(&w.id, &w.label))
    {
        let rem = valid_fraction(window.remaining);
        let source = if window.id.is_empty() {
            window.label.as_str()
        } else {
            window.id.as_str()
        };
        match window.kind.as_str() {
            "five_hour" => update_slot(
                &mut five_hour,
                rem,
                window.reset_at.as_deref(),
                source,
                window.description.as_deref(),
            ),
            "weekly" => update_slot(
                &mut weekly,
                rem,
                window.reset_at.as_deref(),
                source,
                window.description.as_deref(),
            ),
            _ => {}
        }
    }

    let five_from_windows = !five_hour.sources.is_empty();
    let weekly_from_windows = !weekly.sources.is_empty();

    if !five_from_windows || !weekly_from_windows {
        let reference = DateTime::parse_from_rfc3339(&quota.fetched_at)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        for group in quota
            .groups
            .iter()
            .filter(|g| is_google_model_family(&g.family))
        {
            let rem = valid_fraction(group.remaining);
            if rem.is_none() && group.reset_at.is_none() {
                continue;
            }
            let kind = classify_text_window(&group.window).or_else(|| {
                let reset = group
                    .reset_at
                    .as_deref()
                    .and_then(|text| DateTime::parse_from_rfc3339(text).ok())?
                    .with_timezone(&Utc);
                let seconds = (reset - reference).num_seconds();
                if seconds <= 0 {
                    None
                } else if seconds <= 21_600 {
                    Some("five_hour")
                } else {
                    Some("weekly")
                }
            });
            let source = group.model_id.as_deref().unwrap_or(&group.id);
            match kind {
                Some("five_hour") if !five_from_windows => {
                    update_slot(&mut five_hour, rem, group.reset_at.as_deref(), source, None);
                }
                Some("weekly") if !weekly_from_windows => {
                    update_slot(&mut weekly, rem, group.reset_at.as_deref(), source, None);
                }
                _ => {}
            }
        }
    }

    LimitPair { five_hour, weekly }
}

pub(crate) struct DisplayQuota<'a> {
    pub id: String,
    pub family: String,
    pub name: String,
    pub sample: &'a QuotaGroup,
    pub sources: Vec<&'a QuotaGroup>,
}

impl DisplayQuota<'_> {
    pub fn remaining(&self) -> Option<f64> {
        valid_remaining(self.sample)
    }
}

fn valid_remaining(source: &QuotaGroup) -> Option<f64> {
    source
        .remaining
        .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
}

const QUALITY_VARIANTS: &[&str] = &[
    "extra high",
    "extra-high",
    "extra_high",
    "x-high",
    "xhigh",
    "medium",
    "high",
    "med",
    "low",
];

fn separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '-' | '_' | ':' | '–' | '—')
}

fn quality(value: &str) -> bool {
    QUALITY_VARIANTS
        .iter()
        .any(|variant| value.eq_ignore_ascii_case(variant))
}

fn base_name(name: &str) -> Option<&str> {
    let name = name.trim();
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(inner) = name.strip_suffix(close)
            && let Some((base, variant)) = inner.rsplit_once(open)
            && quality(variant.trim())
        {
            let base = base.trim_end_matches(separator);
            return (!base.is_empty()).then_some(base);
        }
    }
    for variant in QUALITY_VARIANTS {
        if name.eq_ignore_ascii_case(variant) {
            return None;
        }
        let Some(index) = name.len().checked_sub(variant.len()) else {
            continue;
        };
        if let Some(suffix) = name.get(index..)
            && suffix.eq_ignore_ascii_case(variant)
            && let Some(base) = name.get(..index)
            && base.chars().next_back().is_some_and(separator)
        {
            let base = base.trim_end_matches(separator);
            return (!base.is_empty()).then_some(base);
        }
    }
    None
}

fn identity(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn sample_order(left: &QuotaGroup, right: &QuotaGroup) -> Ordering {
    let left_remaining = valid_remaining(left);
    let right_remaining = valid_remaining(right);
    left_remaining
        .is_none()
        .cmp(&right_remaining.is_none())
        .then_with(|| {
            left_remaining
                .unwrap_or_default()
                .total_cmp(&right_remaining.unwrap_or_default())
        })
        .then_with(|| left.id.cmp(&right.id))
        .then_with(|| left.name.cmp(&right.name))
        .then_with(|| left.reset_at.cmp(&right.reset_at))
}

pub(crate) fn display_groups(source: &[QuotaGroup]) -> Vec<DisplayQuota<'_>> {
    let names: Vec<_> = source
        .iter()
        .map(|group| {
            let base = base_name(&group.name);
            let name = base.unwrap_or(&group.name);
            (
                (identity(&group.family), identity(name)),
                name,
                base.is_some(),
            )
        })
        .collect();
    let variants: BTreeSet<_> = names
        .iter()
        .filter(|(_, _, variant)| *variant)
        .map(|(key, _, _)| key.clone())
        .collect();
    let mut positions = BTreeMap::<(String, String), usize>::new();
    let mut occurrences = BTreeMap::<&str, usize>::new();
    let mut result: Vec<DisplayQuota<'_>> = Vec::new();
    for (group, (key, name, _)) in source.iter().zip(names) {
        if variants.contains(&key) {
            if let Some(&index) = positions.get(&key) {
                let row = &mut result[index];
                row.sources.push(group);
                if sample_order(group, row.sample).is_lt() {
                    row.sample = group;
                }
            } else {
                let id = format!("shared:{}:{}:{}:{}", key.0.len(), key.0, key.1.len(), key.1);
                positions.insert(key.clone(), result.len());
                result.push(DisplayQuota {
                    id,
                    family: key.0,
                    name: name.into(),
                    sample: group,
                    sources: vec![group],
                });
            }
        } else {
            let occurrence = occurrences.entry(&group.id).or_default();
            let id = format!("record:{}:{}:{occurrence}", group.id.len(), group.id);
            *occurrence += 1;
            result.push(DisplayQuota {
                id,
                family: key.0,
                name: group.name.clone(),
                sample: group,
                sources: vec![group],
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, name: &str, family: &str, remaining: Option<f64>) -> QuotaGroup {
        QuotaGroup {
            id: format!("model:{id}"),
            family: family.into(),
            name: name.into(),
            remaining,
            remaining_percent: remaining.map(|value| value * 100.0),
            model_id: Some(id.into()),
            models: vec![name.into()],
            ..Default::default()
        }
    }

    #[test]
    fn quality_variants_share_one_row_without_modifying_raw_records() {
        let source = vec![
            model("opaque-1", "Gemini 3.1 Pro (High)", "gemini", Some(0.72)),
            model("opaque-2", "Gemini 3.1 Pro Medium", "gemini", Some(0.72)),
            model("opaque-3", "Gemini 3.1 Pro Low", "gemini", Some(0.72)),
        ];
        let before = source.clone();
        let rows = display_groups(&source);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Gemini 3.1 Pro");
        assert_eq!(rows[0].remaining(), Some(0.72));
        assert_eq!(rows[0].sources.len(), 3);
        assert_eq!(source, before);
    }

    #[test]
    fn differing_values_keep_the_lowest_sample_and_its_reset_window() {
        let mut source = vec![
            model("high", "Gemini Pro High", "gemini", Some(0.8)),
            model("low", "Gemini Pro Low", "gemini", Some(0.2)),
        ];
        source[0].reset_at = Some("2026-11-10T10:00:00Z".into());
        source[0].window = "high-window".into();
        source[1].reset_at = Some("2026-11-10T11:00:00Z".into());
        source[1].window = "low-window".into();
        let rows = display_groups(&source);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].remaining(), Some(0.2));
        assert_eq!(rows[0].sample.reset_at, source[1].reset_at);
        assert_eq!(rows[0].sample.window, "low-window");
    }

    #[test]
    fn unknown_and_zero_are_distinct_and_invalid_fractions_are_unknown() {
        for unknown in [None, Some(f64::NAN), Some(-0.5), Some(1.5)] {
            let source = vec![
                model("high", "Gemini Pro High", "gemini", unknown),
                model("low", "Gemini Pro Low", "gemini", Some(0.0)),
            ];
            let rows = display_groups(&source);
            assert_eq!(rows[0].remaining(), Some(0.0));
            assert_eq!(rows[0].sample.model_id.as_deref(), Some("low"));
        }
        let source = vec![
            model("high", "Gemini Pro High", "gemini", None),
            model("low", "Gemini Pro Low", "gemini", None),
        ];
        assert_eq!(display_groups(&source)[0].remaining(), None);
    }

    #[test]
    fn a_known_variant_is_not_lost_to_an_unknown_variant() {
        let source = vec![
            model("high", "Gemini Pro High", "gemini", None),
            model("low", "Gemini Pro Low", "gemini", Some(0.8)),
        ];
        assert_eq!(display_groups(&source)[0].remaining(), Some(0.8));
    }

    #[test]
    fn families_generations_and_distinct_models_never_merge_on_quota() {
        let source = vec![
            model("pro-high", "Gemini 3 Pro High", "gemini", Some(0.5)),
            model("pro-low", "Gemini 3 Pro Low", "gemini", Some(0.5)),
            model("next", "Gemini 3.1 Pro High", "gemini", Some(0.5)),
            model("flash", "Gemini 3 Flash High", "gemini", Some(0.5)),
            model("sonnet", "Claude Sonnet", "claude", Some(0.5)),
            model("opus", "Claude Opus", "claude", Some(0.5)),
            model("foreign", "Gemini 3 Pro High", "other", Some(0.5)),
        ];
        assert_eq!(display_groups(&source).len(), 6);
    }

    #[test]
    fn case_and_common_quality_suffix_delimiters_are_supported() {
        let source = vec![
            model("1", "Gemini Pro (HIGH)", "gemini", Some(0.6)),
            model("2", "gemini pro [Medium]", "gemini", Some(0.6)),
            model("3", "Gemini  Pro - Low", "gemini", Some(0.6)),
            model("4", "Gemini Pro:Med", "gemini", Some(0.6)),
            model("5", "Gemini Pro_High", "gemini", Some(0.6)),
            model("6", "Gemini Pro — Low", "gemini", Some(0.6)),
        ];
        assert_eq!(display_groups(&source).len(), 1);
    }

    #[test]
    fn model_words_versions_and_non_suffix_quality_are_preserved() {
        for name in [
            "Highlander",
            "Gemini Flow",
            "Gemini Prohigh",
            "Low",
            "High",
            "Gemini Pro High Thinking",
            "GPT 5.1",
            "Gemini 3.1 Pro",
        ] {
            assert_eq!(base_name(name), None, "{name}");
        }
        let source = vec![model("one", "Gemini 3.1 Pro (High)", "gemini", None)];
        assert_eq!(display_groups(&source)[0].name, "Gemini 3.1 Pro");
    }

    #[test]
    fn an_unsuffixed_base_can_join_its_explicit_variants() {
        let source = vec![
            model("base", "Gemini Pro", "gemini", Some(0.6)),
            model("high", "Gemini Pro High", "gemini", Some(0.6)),
        ];
        assert_eq!(display_groups(&source).len(), 1);
    }

    #[test]
    fn independent_same_named_records_are_not_deduplicated() {
        let source = vec![
            model("one", "Gemini Pro", "gemini", Some(0.6)),
            model("two", "Gemini Pro", "gemini", Some(0.6)),
        ];
        let rows = display_groups(&source);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].id, rows[1].id);
    }

    #[test]
    fn keys_and_sample_are_stable_when_variants_are_reordered_or_added() {
        let mut source = vec![
            model("high", "Gemini Pro High", "gemini", Some(0.6)),
            model("low", "Gemini Pro Low", "gemini", Some(0.6)),
        ];
        let key = display_groups(&source)[0].id.clone();
        let sample = display_groups(&source)[0].sample.id.clone();
        source.reverse();
        let rows = display_groups(&source);
        assert_eq!(rows[0].id, key);
        assert_eq!(rows[0].sample.id, sample);
        source.push(model("med", "Gemini Pro Medium", "gemini", Some(0.6)));
        assert_eq!(display_groups(&source)[0].id, key);
        source.truncate(1);
        assert_eq!(display_groups(&source)[0].id, key);
    }

    #[test]
    fn synthetic_keys_cannot_collide_with_raw_ids_or_duplicate_ids() {
        let first = model("one", "Gemini Pro High", "gemini", Some(0.6));
        let key = display_groups(std::slice::from_ref(&first))[0].id.clone();
        let mut raw = model("two", "GPT", "gpt", None);
        raw.id = key;
        let source = vec![first, raw.clone(), raw];
        let rows = display_groups(&source);
        assert_eq!(
            rows.iter()
                .map(|row| &row.id)
                .collect::<BTreeSet<_>>()
                .len(),
            3
        );
    }

    #[test]
    fn gemini_4_xhigh_variants_merge_without_modifying_raw_records() {
        let source = vec![
            model(
                "gemini-4-hydrogen-xhigh",
                "Gemini 4 Hydrogen (XHigh)",
                "hydrogen",
                Some(0.9892),
            ),
            model(
                "gemini-4-hydrogen-high",
                "Gemini 4 Hydrogen (High)",
                "hydrogen",
                Some(0.9892),
            ),
            model(
                "gemini-4-hydrogen-medium",
                "Gemini 4 Hydrogen (Medium)",
                "hydrogen",
                Some(0.9892),
            ),
            model(
                "gemini-4-hydrogen-low",
                "Gemini 4 Hydrogen (Low)",
                "hydrogen",
                Some(0.9892),
            ),
        ];
        let before = source.clone();
        let rows = display_groups(&source);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Gemini 4 Hydrogen");
        assert_eq!(rows[0].family, "hydrogen");
        assert_eq!(rows[0].remaining(), Some(0.9892));
        assert_eq!(rows[0].sources.len(), 4);
        assert_eq!(source, before);
    }

    #[test]
    fn extra_high_and_xhigh_delimiters_merge_for_gemini_4_neon() {
        let source = vec![
            model("1", "Gemini 4 Neon (Extra High)", "neon", Some(0.6)),
            model("2", "Gemini 4 Neon [X-High]", "neon", Some(0.6)),
            model("3", "Gemini 4 Neon - XHigh", "neon", Some(0.6)),
            model("4", "Gemini 4 Neon_xhigh", "neon", Some(0.6)),
            model("5", "Gemini 4 Neon Low", "neon", Some(0.6)),
        ];
        let rows = display_groups(&source);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Gemini 4 Neon");
        assert_eq!(rows[0].sources.len(), 5);
    }

    #[test]
    fn distinct_gemini_4_models_and_3_8_flash_never_merge_on_equal_quota() {
        let source = vec![
            model("c", "Gemini 4 Carbon (High)", "carbon", Some(0.75)),
            model("n", "Gemini 4 Neon (XHigh)", "neon", Some(0.75)),
            model("h", "Gemini 4 Hydrogen (XHigh)", "hydrogen", Some(0.75)),
            model("a", "Gemini 4 Argon (High)", "argon", Some(0.75)),
            model("f", "Gemini 3.8 Flash (High)", "gemini", Some(0.75)),
        ];
        let rows = display_groups(&source);
        assert_eq!(rows.len(), 5);
        let names: BTreeSet<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            BTreeSet::from([
                "Gemini 4 Carbon",
                "Gemini 4 Neon",
                "Gemini 4 Hydrogen",
                "Gemini 4 Argon",
                "Gemini 3.8 Flash",
            ])
        );
    }

    #[test]
    fn standalone_xhigh_and_extra_high_names_are_preserved() {
        for name in ["XHigh", "Extra High", "x-high", "extra_high"] {
            assert_eq!(base_name(name), None, "{name}");
        }
    }

    #[test]
    fn summarize_limits_prefers_google_quota_windows_and_ignores_third_party() {
        use aio_core::QuotaWindow;
        let quota = UserQuota {
            ok: true,
            fetched_at: "2026-12-01T00:00:00Z".into(),
            windows: vec![
                QuotaWindow {
                    id: "gemini-5h".into(),
                    kind: "five_hour".into(),
                    label: "Five Hour".into(),
                    remaining: Some(0.9),
                    reset_at: Some("2026-12-01T04:00:00Z".into()),
                    ..Default::default()
                },
                QuotaWindow {
                    id: "gemini-5h-low".into(),
                    kind: "five_hour".into(),
                    label: "Gemini Five Hour".into(),
                    remaining: Some(0.45),
                    reset_at: Some("2026-12-01T03:00:00Z".into()),
                    description: Some("Gemini havuzu".into()),
                    ..Default::default()
                },
                QuotaWindow {
                    id: "3p-5h".into(),
                    kind: "five_hour".into(),
                    label: "3P Five Hour".into(),
                    remaining: Some(0.10),
                    reset_at: Some("2026-12-01T02:00:00Z".into()),
                    description: Some("3P havuzu".into()),
                    ..Default::default()
                },
                QuotaWindow {
                    id: "gemini-weekly".into(),
                    kind: "weekly".into(),
                    label: "Weekly".into(),
                    remaining: Some(0.70),
                    reset_at: Some("2026-12-08T00:00:00Z".into()),
                    ..Default::default()
                },
                QuotaWindow {
                    id: "disabled-weekly".into(),
                    kind: "weekly".into(),
                    label: "Disabled".into(),
                    remaining: Some(0.0),
                    disabled: true,
                    ..Default::default()
                },
            ],
            groups: vec![model("fallback-5h", "Fallback", "gemini", Some(0.05))],
            ..Default::default()
        };
        let limits = summarize_limits(&quota);
        assert_eq!(limits.five_hour.remaining, Some(0.45));
        assert_eq!(
            limits.five_hour.reset_at.as_deref(),
            Some("2026-12-01T03:00:00Z")
        );
        assert_eq!(limits.five_hour.note.as_deref(), Some("Gemini havuzu"));
        assert_eq!(limits.five_hour.sources, vec!["gemini-5h", "gemini-5h-low"]);
        assert_eq!(limits.weekly.remaining, Some(0.70));
        assert_eq!(limits.weekly.sources, vec!["gemini-weekly"]);
    }

    #[test]
    fn summarize_limits_falls_back_to_google_groups_and_skips_third_party_and_disabled() {
        let mut five = model("gemini-3.8-flash", "Gemini 3.8 Flash", "gemini", Some(0.8));
        five.reset_at = Some("2026-12-01T03:30:00Z".into());
        let mut claude = model("claude-sonnet", "Claude Sonnet", "claude", Some(0.15));
        claude.reset_at = Some("2026-12-07T12:00:00Z".into());
        let mut week = model(
            "gemini-4-hydrogen",
            "Gemini 4 Hydrogen",
            "hydrogen",
            Some(0.55),
        );
        week.reset_at = Some("2026-12-07T12:00:00Z".into());
        let disabled = model(
            "gemini-4-carbon-disabled",
            "Gemini 4 Carbon",
            "carbon",
            None,
        );
        let mut invalid = model("bad", "Bad", "other", Some(f64::NAN));
        invalid.reset_at = Some("2026-12-01T02:00:00Z".into());

        let quota = UserQuota {
            ok: true,
            fetched_at: "2026-12-01T00:00:00Z".into(),
            groups: vec![five, claude, week, disabled, invalid],
            ..Default::default()
        };
        let limits = summarize_limits(&quota);
        assert_eq!(limits.five_hour.remaining, Some(0.8));
        assert_eq!(
            limits.five_hour.reset_at.as_deref(),
            Some("2026-12-01T03:30:00Z")
        );
        assert_eq!(limits.five_hour.sources, vec!["gemini-3.8-flash"]);
        assert_eq!(limits.weekly.remaining, Some(0.55));
        assert_eq!(
            limits.weekly.reset_at.as_deref(),
            Some("2026-12-07T12:00:00Z")
        );
        assert_eq!(limits.weekly.sources, vec!["gemini-4-hydrogen"]);
    }

    #[test]
    fn plan_tier_classifies_subscriptions() {
        assert_eq!(
            plan_tier(Some("g1-ultra-tier"), Some("Google AI Ultra"), None),
            Some(PlanTier::Ultra)
        );
        assert_eq!(
            plan_tier(Some("g1-pro-tier"), Some("Google AI Pro"), None),
            Some(PlanTier::Pro)
        );
        assert_eq!(
            plan_tier(Some("g1-plus-tier"), Some("Google AI Plus"), None),
            Some(PlanTier::Plus)
        );
        assert_eq!(
            plan_tier(Some("standard-tier"), Some("Standard"), None),
            Some(PlanTier::Standard)
        );
        assert_eq!(
            plan_tier(Some("free-tier"), Some("Antigravity"), None),
            Some(PlanTier::Free)
        );
        assert_eq!(
            plan_tier(Some("free-tier"), Some("Pro"), Some("TEAMS_TIER_PRO")),
            Some(PlanTier::Free)
        );
        assert_eq!(plan_tier(None, None, None), None);
    }

    #[test]
    fn summarize_limits_leaves_missing_window_as_none() {
        let mut week_only = model(
            "gemini-4-hydrogen",
            "Gemini 4 Hydrogen",
            "hydrogen",
            Some(0.9),
        );
        week_only.reset_at = Some("2026-12-08T00:00:00Z".into());
        let quota = UserQuota {
            ok: true,
            fetched_at: "2026-12-01T00:00:00Z".into(),
            groups: vec![week_only],
            ..Default::default()
        };
        let limits = summarize_limits(&quota);
        assert_eq!(limits.five_hour.remaining, None);
        assert_eq!(limits.five_hour.reset_at, None);
        assert_eq!(limits.weekly.remaining, Some(0.9));
    }
}
