use crate::{
    models::{QuotaGroup, QuotaWindow, UserQuota},
    util::{now_iso, parse_iso, redact},
};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(redact)
}

fn fraction(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    let number = value
        .as_f64()
        .or_else(|| value.as_str()?.parse::<f64>().ok())?;
    (number.is_finite() && (0.0..=1.0).contains(&number)).then_some(number)
}

fn integer(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    if let Some(integer) = value.as_i64() {
        return Some(integer);
    }
    if let Some(text) = value.as_str() {
        return text.parse().ok();
    }
    let number = value.as_f64()?;
    (number.is_finite() && number >= i64::MIN as f64 && number < i64::MAX as f64)
        .then_some(number as i64)
}

fn model_identity(model: &Value) -> Option<String> {
    [
        model.get("modelId"),
        model
            .get("modelOrAlias")
            .and_then(|alias| alias.get("model")),
        model
            .get("modelOrAlias")
            .and_then(|alias| alias.get("alias")),
        model.get("model"),
        model.get("label"),
    ]
    .into_iter()
    .find_map(text)
}

fn family(model: &str, label: &str) -> &'static str {
    let text = format!("{model} {label}").to_lowercase();
    [
        "carbon", "neon", "hydrogen", "argon", "gemini", "claude", "gpt",
    ]
    .into_iter()
    .find(|family| text.contains(family))
    .unwrap_or("other")
}

fn family_rank(family: &str) -> u8 {
    match family {
        "carbon" => 0,
        "neon" => 1,
        "hydrogen" => 2,
        "argon" => 3,
        "gemini" => 4,
        "claude" => 5,
        "gpt" => 6,
        _ => 7,
    }
}

fn sort_groups(groups: &mut [QuotaGroup]) {
    groups.sort_by(|left, right| {
        left.remaining
            .is_none()
            .cmp(&right.remaining.is_none())
            .then_with(|| {
                left.remaining
                    .unwrap_or_default()
                    .total_cmp(&right.remaining.unwrap_or_default())
            })
            .then_with(|| family_rank(&left.family).cmp(&family_rank(&right.family)))
            .then_with(|| left.name.cmp(&right.name))
    });
}

/// GetUserStatus içindeki her model, bilinmeyen kota ve yinelenen kimlikler dahil,
/// bağımsız satırdır. Eşit kotalar ortak havuz sayılmaz; eksik oran sıfır değildir.
pub fn parse_user_status(data: &Value) -> UserQuota {
    if !data.is_object() {
        return UserQuota {
            error: Some("RPC yanıtı JSON nesnesi değil.".into()),
            ..Default::default()
        };
    }
    let Some(status) = data.get("userStatus").filter(|status| status.is_object()) else {
        return UserQuota {
            error: Some("RPC yanıtında userStatus yok.".into()),
            ..Default::default()
        };
    };
    let plan_status = &status["planStatus"];
    let plan_info = &plan_status["planInfo"];
    let tier = &status["userTier"];
    let configs = status
        .get("cascadeModelConfigData")
        .and_then(|data| data.get("clientModelConfigs"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let reserved: BTreeSet<_> = configs
        .iter()
        .filter(|model| model.is_object())
        .filter_map(model_identity)
        .map(|identity| format!("model:{identity}"))
        .collect();
    let mut used = BTreeSet::new();
    let mut occurrences = BTreeMap::<String, usize>::new();
    let mut groups = Vec::new();
    let now = Utc::now();
    for (index, model) in configs
        .iter()
        .enumerate()
        .filter(|(_, model)| model.is_object())
    {
        let identity = model_identity(model);
        let label = text(model.get("label"))
            .or_else(|| identity.clone())
            .unwrap_or_else(|| "Kimliği bildirilmemiş model".into());
        let quota = &model["quotaInfo"];
        let remaining = fraction(quota.get("remainingFraction"));
        let reset = quota
            .get("resetTime")
            .and_then(Value::as_str)
            .and_then(parse_iso);
        let base = identity
            .as_deref()
            .map(|identity| format!("model:{identity}"))
            .unwrap_or_else(|| format!("unknown:{index}"));
        let occurrence = occurrences.entry(base.clone()).or_default();
        *occurrence += 1;
        let mut id = if *occurrence == 1 {
            base.clone()
        } else {
            format!("{base}:record:{occurrence}")
        };
        while used.contains(&id) || (*occurrence > 1 && reserved.contains(&id)) {
            *occurrence += 1;
            id = format!("{base}:record:{occurrence}");
        }
        used.insert(id.clone());
        groups.push(QuotaGroup {
            id,
            family: family(identity.as_deref().unwrap_or_default(), &label).into(),
            name: label.clone(),
            window: "bilinmiyor".into(),
            remaining,
            remaining_percent: remaining.map(|remaining| remaining * 100.0),
            reset_at: reset.map(|date| date.to_rfc3339()),
            reset_in_seconds: reset.map(|date| (date - now).num_seconds().max(0)),
            exhausted: remaining == Some(0.0),
            models: vec![label],
            model_id: identity,
        });
    }
    sort_groups(&mut groups);
    let email = text(status.get("email"));
    UserQuota {
        ok: email.is_some(),
        error: email
            .is_none()
            .then(|| "RPC yanıtında hesap e-postası yok.".into()),
        email,
        account_name: text(status.get("name")),
        plan_name: text(plan_info.get("planName")).or_else(|| text(tier.get("name"))),
        plan_id: text(tier.get("id")).or_else(|| text(plan_info.get("teamsTier"))),
        teams_tier: text(plan_info.get("teamsTier")),
        credits_prompt: integer(plan_status.get("availablePromptCredits")),
        credits_flow: integer(plan_status.get("availableFlowCredits")),
        monthly_prompt: integer(plan_info.get("monthlyPromptCredits")),
        monthly_flow: integer(plan_info.get("monthlyFlowCredits")),
        worst_remaining: groups
            .iter()
            .filter_map(|group| group.remaining)
            .reduce(f64::min),
        raw_model_count: groups.len(),
        groups,
        fetched_at: now_iso(),
        ..Default::default()
    }
}

fn window_kind(
    id: &str,
    label: &str,
    window: &str,
    reset: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> &'static str {
    let haystack = format!("{id} {label} {window}").to_lowercase();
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
    .any(|token| haystack.contains(token))
    {
        return "five_hour";
    }
    if ["week", "7d", "7-d", "7_d", "7 day", "10080"]
        .iter()
        .any(|token| haystack.contains(token))
    {
        return "weekly";
    }
    if let Some(reset) = reset {
        let seconds = (reset - now).num_seconds();
        if seconds > 0 {
            return if seconds <= 21_600 {
                "five_hour"
            } else {
                "weekly"
            };
        }
    }
    "other"
}

fn push_bucket(
    bucket: &Value,
    group_label: Option<&str>,
    index: usize,
    now: DateTime<Utc>,
    seen: &mut BTreeSet<(String, String)>,
    out: &mut Vec<QuotaWindow>,
) {
    if !bucket.is_object() {
        return;
    }
    let id = text(
        bucket
            .get("bucketId")
            .or_else(|| bucket.get("bucket_id"))
            .or_else(|| bucket.get("id")),
    )
    .unwrap_or_else(|| format!("bucket:{index}"));
    let label = text(
        bucket
            .get("displayName")
            .or_else(|| bucket.get("display_name")),
    )
    .unwrap_or_else(|| match group_label {
        Some(group) if !group.is_empty() => format!("{group} ({id})"),
        _ => id.clone(),
    });
    if !seen.insert((id.clone(), label.clone())) {
        return;
    }
    let window = text(
        bucket
            .get("window")
            .or_else(|| bucket.get("refreshWindowLabel"))
            .or_else(|| bucket.get("refresh_window_label")),
    )
    .unwrap_or_default();
    let description = text(bucket.get("description"));
    let disabled = bucket
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let remaining = fraction(
        bucket
            .get("remainingFraction")
            .or_else(|| bucket.get("remaining_fraction")),
    );
    let reset = bucket
        .get("resetTime")
        .or_else(|| bucket.get("reset_time"))
        .and_then(Value::as_str)
        .and_then(parse_iso)
        .filter(|dt| dt.timestamp() > 0);
    let kind = window_kind(&id, &label, &window, reset, now).to_string();
    out.push(QuotaWindow {
        id,
        kind,
        label,
        window,
        remaining,
        remaining_percent: remaining.map(|value| value * 100.0),
        reset_at: reset.map(|date| date.to_rfc3339()),
        reset_in_seconds: reset.map(|date| (date - now).num_seconds().max(0)),
        exhausted: remaining == Some(0.0),
        disabled,
        description,
    });
}

/// `RetrieveUserQuotaSummary` yanıtındaki pencere kovalarını (`5 saatlik` / `Haftalık`) ayrıştırır.
pub fn parse_quota_summary(data: &Value) -> Vec<QuotaWindow> {
    let root = data
        .get("response")
        .or_else(|| data.get("quotaSummary"))
        .unwrap_or(data);
    if !root.is_object() {
        return Vec::new();
    }
    let now = Utc::now();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut index = 0usize;
    if let Some(buckets) = root.get("buckets").and_then(Value::as_array) {
        for bucket in buckets {
            push_bucket(bucket, None, index, now, &mut seen, &mut out);
            index += 1;
        }
    }
    if let Some(groups) = root.get("groups").and_then(Value::as_array) {
        for group in groups {
            if !group.is_object() {
                continue;
            }
            let group_label = text(
                group
                    .get("displayName")
                    .or_else(|| group.get("display_name")),
            );
            if let Some(buckets) = group.get("buckets").and_then(Value::as_array) {
                for bucket in buckets {
                    push_bucket(
                        bucket,
                        group_label.as_deref(),
                        index,
                        now,
                        &mut seen,
                        &mut out,
                    );
                    index += 1;
                }
            }
        }
    }
    out
}

/// Doğrudan Cloud Code API (`loadCodeAssist`, `fetchAvailableModels`, isteğe bağlı
/// `retrieveUserQuotaSummary`) yanıtlarından `UserQuota` üretir.
pub fn parse_cloud_quota(
    email: Option<&str>,
    load_code_assist: &Value,
    available_models: &Value,
    quota_summary: Option<&Value>,
) -> UserQuota {
    let email = email
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(redact);
    let tiers = ["paidTier", "g1Tier", "currentTier"]
        .into_iter()
        .filter_map(|key| load_code_assist.get(key).filter(|value| value.is_object()))
        .collect::<Vec<_>>();
    let mut plan_name = tiers.iter().find_map(|tier| text(tier.get("name")));
    let mut plan_id = tiers.iter().find_map(|tier| text(tier.get("id")));
    let windows = quota_summary.map(parse_quota_summary).unwrap_or_default();
    if plan_id.is_none() && plan_name.is_none() {
        let allowed_tier_id = load_code_assist
            .get("allowedTiers")
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|t| t.get("isDefault").and_then(Value::as_bool) == Some(true))
                    .or_else(|| list.first())
            })
            .and_then(|tier| text(tier.get("id")));
        if let Some(id) = allowed_tier_id {
            let is_consumer = load_code_assist
                .get("isWorkspaceUser")
                .and_then(Value::as_bool)
                == Some(false);
            let has_five_hour = windows.iter().any(|w| {
                !w.disabled && w.kind == "five_hour" && !w.id.to_ascii_lowercase().starts_with("3p")
            });
            if id.eq_ignore_ascii_case("standard-tier") && is_consumer && has_five_hour {
                plan_id = Some("g1-pro-tier".into());
                plan_name = Some("Google AI Pro".into());
            } else {
                plan_id = Some(id);
            }
        }
    }
    let now = Utc::now();
    let mut groups = Vec::new();
    let mut used = BTreeSet::new();
    let mut occurrences = BTreeMap::<String, usize>::new();
    if let Some(models) = available_models.get("models").and_then(Value::as_object) {
        for (model_id, details) in models {
            if !details.is_object() {
                continue;
            }
            if details.get("isInternal").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let identity = (!model_id.is_empty()).then(|| redact(model_id));
            let label = text(details.get("displayName"))
                .or_else(|| identity.clone())
                .unwrap_or_else(|| "Kimliği bildirilmemiş model".into());
            let quota_info = details.get("quotaInfo");
            let remaining = fraction(quota_info.and_then(|q| q.get("remainingFraction")));
            let reset = quota_info
                .and_then(|q| q.get("resetTime"))
                .and_then(Value::as_str)
                .and_then(parse_iso);
            let base = identity
                .as_deref()
                .map(|id| format!("model:{id}"))
                .unwrap_or_else(|| format!("unknown:{}", groups.len()));
            let occurrence = occurrences.entry(base.clone()).or_default();
            *occurrence += 1;
            let mut id = if *occurrence == 1 {
                base.clone()
            } else {
                format!("{base}:record:{occurrence}")
            };
            while used.contains(&id) {
                *occurrence += 1;
                id = format!("{base}:record:{occurrence}");
            }
            used.insert(id.clone());
            groups.push(QuotaGroup {
                id,
                family: family(identity.as_deref().unwrap_or_default(), &label).into(),
                name: label.clone(),
                window: "bilinmiyor".into(),
                remaining,
                remaining_percent: remaining.map(|value| value * 100.0),
                reset_at: reset.map(|date| date.to_rfc3339()),
                reset_in_seconds: reset.map(|date| (date - now).num_seconds().max(0)),
                exhausted: remaining == Some(0.0),
                models: vec![label],
                model_id: identity,
            });
        }
    }
    sort_groups(&mut groups);
    let raw_model_count = groups.len();
    let mut quota = UserQuota {
        ok: email.is_some(),
        error: email
            .is_none()
            .then(|| "Hesap e-postası bilinmiyor.".into()),
        email,
        plan_name,
        plan_id,
        groups,
        windows,
        raw_model_count,
        fetched_at: now_iso(),
        source: "direct".into(),
        ..Default::default()
    };
    quota.recompute();
    quota
}
