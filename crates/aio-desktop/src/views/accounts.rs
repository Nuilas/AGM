use super::{button, heading, icons, label, meters, muted};
use crate::{
    app::{Modal, Model},
    quota_display::{
        DisplayQuota, LimitSlot, PlanTier, account_plan_tier, display_groups, summarize_limits,
    },
};
use rune::{Align, Color, El, TextStyle, col, el, icon, row, text};
use rune_kit::Kit;

pub(super) fn plan_pill(tier: PlanTier, k: &Kit) -> El {
    let (bg, fg) = match tier {
        PlanTier::Ultra => (k.c.bg_accent.alpha(0.22), k.c.bg_accent),
        PlanTier::Pro => (k.c.bg_accent.alpha(0.14), k.c.bg_accent),
        PlanTier::Plus => (k.c.success.bg, k.c.success.icon),
        PlanTier::Standard => (k.c.info.bg, k.c.info.icon),
        PlanTier::Free => (k.c.layer_02.alpha(0.55), k.c.text_muted.alpha(0.75)),
    };
    row()
        .px(4.5)
        .py(1.5)
        .radius(4.0)
        .fill(bg)
        .center()
        .shrink()
        .child(
            text(tier.label())
                .font(TextStyle::new(9.5, 600.0))
                .color(fg),
        )
}

pub(super) fn active_pill(k: &Kit) -> El {
    row()
        .gap(5.0)
        .center_y()
        .shrink()
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(k.c.success.icon)
                .a11y_hidden(),
        )
        .child(
            text("Aktif")
                .font(TextStyle::new(11.0, 500.0))
                .color(k.c.success.icon),
        )
}

fn metric_color(fraction: Option<f64>, k: &Kit) -> Color {
    match meters::valid(fraction) {
        Some(v) if v < 0.20 => k.c.danger.icon,
        Some(v) if v < 0.50 => k.c.warning.icon,
        Some(_) => k.c.text_base,
        None => k.c.text_muted.alpha(0.6),
    }
}

const COL_PLAN: f32 = 34.0;
const COL_WINDOW: f32 = 160.0;
const COL_ACTION: f32 = 26.0;

fn metric_cell(slot: &LimitSlot, k: &Kit) -> El {
    let mut cell = row().w(COL_WINDOW).gap(6.0).center_y().shrink();
    if slot.remaining.is_none() {
        return cell
            .child(
                text("—")
                    .font(TextStyle::new(11.5, 400.0))
                    .color(k.c.text_muted.alpha(0.35))
                    .w(112.0)
                    .align(Align::End),
            )
            .child(el().w(42.0).h(1.0).shrink().a11y_hidden());
    }
    let cd = slot.reset_at.as_deref().and_then(short_countdown);
    cell = cell
        .child(el().w(66.0).shrink().child(meters::bar(slot.remaining, k)))
        .child(
            text(meters::compact(slot.remaining))
                .font(TextStyle::new(11.5, 600.0).features("'tnum' 1"))
                .color(metric_color(slot.remaining, k))
                .w(40.0)
                .align(Align::End),
        )
        .child(
            text(cd.unwrap_or_default())
                .font(TextStyle::new(10.5, 400.0).features("'tnum' 1"))
                .color(k.c.text_muted.alpha(0.60))
                .w(42.0)
                .align(Align::End),
        );
    cell
}

fn table_header(k: &Kit) -> El {
    let hdr = |label_text: &str, width: Option<f32>, align: Align| {
        let mut t = text(label_text)
            .font(TextStyle::new(10.0, 600.0))
            .color(k.c.text_muted.alpha(0.55))
            .align(align);
        if let Some(w) = width {
            t = t.w(w).shrink();
        } else {
            t = t.grow(1.0).min_w(0.0);
        }
        t
    };
    row()
        .w_full()
        .gap(6.0)
        .px(6.0)
        .pt(2.0)
        .pb(4.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted.alpha(0.6))
        .child(hdr("HESAP", None, Align::Start))
        .child(hdr("5 SAATLİK", Some(COL_WINDOW), Align::Start))
        .child(hdr("HAFTALIK", Some(COL_WINDOW), Align::Start))
        .child(el().size(COL_ACTION, 1.0).shrink().a11y_hidden())
}

fn danger_pill(label_text: &str, k: &Kit) -> El {
    row()
        .px(6.0)
        .py(1.5)
        .radius(5.0)
        .fill(k.c.danger.bg)
        .border(1.0, k.c.danger.icon.alpha(0.35))
        .center()
        .shrink()
        .child(
            text(label_text)
                .font(TextStyle::new(10.5, 600.0))
                .color(k.c.danger.icon),
        )
}

fn mask_account_name(value: &str) -> String {
    let trimmed = value.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    let len = chars.len();
    match len {
        0 => String::new(),
        1 => "*".into(),
        2 => format!("{}*", chars[0]),
        3..=4 => {
            let mut out = String::new();
            out.push(chars[0]);
            for _ in 0..(len - 2) {
                out.push('*');
            }
            out.push(chars[len - 1]);
            out
        }
        5..=7 => {
            let mut out: String = chars[..2].iter().collect();
            for _ in 0..(len - 4) {
                out.push('*');
            }
            out.extend(&chars[len - 2..]);
            out
        }
        _ => {
            let mut out: String = chars[..3].iter().collect();
            out.push_str("***");
            out.extend(&chars[len - 3..]);
            out
        }
    }
}

pub fn overview(s: &Model, k: &Kit) -> El {
    let accounts = s.accounts();
    let mut list = col().key("roster").w_full().gap(2.0).instant_changes();
    if !accounts.is_empty() {
        list = list.child(table_header(k));
    }
    let active_alpha = if s.material.enabled { 0.50 } else { 0.85 };

    for a in &accounts {
        let p = &a.profile;
        let name = p.name.clone();
        let switch_name = p.name.clone();
        let live = s.snapshot.live.available
            && s.snapshot.live.known_profile.as_deref() == Some(p.name.as_str());
        let tier = account_plan_tier(a);
        let quota_error = a.quota.as_ref().is_some_and(|q| !q.ok);
        let needs_login = p.needs_login || a.quota.as_ref().is_some_and(|q| q.needs_login);

        let plan_cell = row().w(COL_PLAN).center_y().shrink().child(match tier {
            Some(t) => plan_pill(t, k),
            None => text("—")
                .font(TextStyle::new(11.0, 400.0))
                .color(k.c.text_muted.alpha(0.35)),
        });

        let display_name = if s.mask_names {
            mask_account_name(&p.label)
        } else {
            p.label.clone()
        };

        let mut info = row()
            .key(format!("overview-account-{}", p.name))
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .py(8.5)
            .center_y()
            .role("button")
            .label(format!("{} hesap ayrıntılarını aç", p.label))
            .focusable(true)
            .focus_ring(1.5, 1.0, k.c.border_focus)
            .on_press(move |s: &mut Model| {
                s.selected = Some(name.clone());
                s.overview = false;
            })
            .child(plan_cell)
            .child(
                text(display_name)
                    .font(TextStyle::new(12.5, if live { 600.0 } else { 500.0 }))
                    .color(if live {
                        k.c.success.icon
                    } else {
                        k.c.text_base
                    })
                    .grow(1.0)
                    .min_w(0.0),
            );

        if !needs_login && quota_error {
            info = info.child(
                row()
                    .w(COL_WINDOW * 2.0 + 6.0)
                    .justify_end()
                    .center_y()
                    .shrink()
                    .child(danger_pill("! Hata", k)),
            );
        } else if let Some(q) = &a.quota {
            let limits = summarize_limits(q);
            info = info
                .child(metric_cell(&limits.five_hour, k))
                .child(metric_cell(&limits.weekly, k));
        } else {
            let empty = LimitSlot::default();
            info = info
                .child(metric_cell(&empty, k))
                .child(metric_cell(&empty, k));
        }

        let mut line = row()
            .key(format!("overview-row-{}", p.name))
            .w_full()
            .gap(6.0)
            .px(6.0)
            .radius(8.0)
            .center_y()
            .hover(k.c.hover)
            .child(info);
        if live {
            line = line.fill(k.c.layer_01.alpha(active_alpha));
        }

        if needs_login {
            let disabled = s.locked();
            let mut login_btn = row()
                .key(format!("relogin-{}", p.name))
                .w(COL_ACTION)
                .h(26.0)
                .radius(6.0)
                .fill(k.c.danger.bg)
                .hover(k.c.danger.icon.alpha(0.22))
                .center()
                .shrink()
                .role("button")
                .label(format!("{} için yeniden giriş yap", p.label))
                .help("Silmenize gerek yok; aynı Google hesabıyla giriş yapınca mevcut profil güncellenir.")
                .focusable(!disabled)
                .focus_ring(1.5, 1.0, k.c.border_focus)
                .child(
                    text("!")
                        .font(TextStyle::new(12.0, 700.0))
                        .color(if disabled {
                            k.c.text_muted
                        } else {
                            k.c.danger.icon
                        }),
                );
            if !disabled {
                login_btn = login_btn.on_press(|s: &mut Model| s.begin_login());
            }
            line = line.child(login_btn);
        } else if live {
            line = line.child(el().size(COL_ACTION, 26.0).shrink().a11y_hidden());
        } else if !quota_error {
            let disabled = s.locked();
            let mut switch_btn = row()
                .key(format!("quick-switch-{}", p.name))
                .size(COL_ACTION, 26.0)
                .radius(6.0)
                .hover(k.c.layer_02.alpha(0.6))
                .center()
                .shrink()
                .role("button")
                .label(format!("{} hesabına geç", p.label))
                .help(format!("{} hesabına geç", p.label))
                .focusable(!disabled)
                .focus_ring(1.5, 1.0, k.c.border_focus)
                .child(icon(&icons::ARROW, 14.0).color(if disabled {
                    k.c.text_muted.alpha(0.35)
                } else {
                    k.c.text_muted
                }));
            if !disabled {
                switch_btn = switch_btn.on_press(move |s: &mut Model| {
                    s.open(Modal::Switch(switch_name.clone()));
                });
            }
            line = line.child(switch_btn);
        } else {
            line = line.child(el().size(COL_ACTION, 26.0).shrink().a11y_hidden());
        }

        list = list.child(line);
    }
    if accounts.is_empty() {
        list = list.child(col().key("detail-empty").gap(12.0).py(32.0)
            .child(heading(if s.snapshot.accounts.is_empty() { "İlk hesabınızı ekleyin" } else { "Hesap bulunamadı" }, k).wrap())
            .child(muted(if s.snapshot.accounts.is_empty() { "Google hesabınızı ekleyin veya Antigravity’deki mevcut oturumunuzu kaydedin." } else { "Aramayı veya hesap filtresini değiştirin." }, k).wrap())
            .child(button("Hesap ekle", "empty-add", k, s.locked(), |s| s.open(Modal::Add)).self_start()));
    }
    list
}

fn limit_help(title: &str, slot: &LimitSlot) -> String {
    let sources = if slot.sources.is_empty() {
        "yok".into()
    } else {
        slot.sources.join("\n")
    };
    let mut out = format!(
        "{title}\nKalan kota: {}\nKalan oran: {}\nYenilenme: {}\nKaynaklar: {sources}",
        meters::percent(slot.remaining),
        slot.remaining
            .map(|v| v.to_string())
            .unwrap_or_else(|| "bilinmiyor".into()),
        slot.reset_at.as_deref().unwrap_or("bildirilmedi"),
    );
    if let Some(note) = &slot.note {
        out.push('\n');
        out.push_str(note);
    }
    out
}

fn limit_row(row_key: &str, title: &str, slot: &LimitSlot, s: &Model, k: &Kit) -> El {
    let fraction = slot.remaining;
    let reset = slot.reset_at.as_deref().map(countdown);
    let reset_text = match reset.as_deref() {
        Some("Bilinmiyor") => "Yenilenme bilinmiyor".into(),
        Some("Sıfırlanma bekleniyor") => "Sıfırlanma bekleniyor".into(),
        Some(value) => format!("{value} sonra"),
        None => "Yenilenme bildirilmedi".into(),
    };
    let status = if fraction == Some(0.0) {
        Some("! Kota doldu")
    } else if fraction.is_some_and(|v| v * 100.0 <= s.snapshot.settings.warn_percent) {
        Some("! Kota azalıyor")
    } else if fraction.is_none() {
        Some("Kota bildirilmedi")
    } else {
        slot.note.as_deref()
    };
    let mut meta = row().gap(8.0).justify_between().flex_wrap().w_full();
    if let Some(status) = status {
        meta = meta.child(muted(status, k));
    } else {
        meta = meta.child(el().grow(1.0).h(0.0).a11y_hidden());
    }
    col()
        .key(row_key)
        .w_full()
        .gap(5.0)
        .py(8.0)
        .role("group")
        .label(format!("{title}: {} kalan kota", meters::percent(fraction)))
        .help(limit_help(title, slot))
        .focusable(true)
        .focus_ring(1.0, 2.0, k.c.border_focus)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(label(title, k).grow(1.0).min_w(0.0).wrap_anywhere())
                .child(
                    label(meters::compact(fraction), k)
                        .font(TextStyle::new(14.0, 600.0).features("'tnum' 1")),
                ),
        )
        .child(meters::bar(fraction, k))
        .child(meta.child(muted(reset_text, k)))
}

fn quota_help(model: &DisplayQuota<'_>) -> String {
    let ids = model
        .sources
        .iter()
        .map(|source| source.model_id.as_deref().unwrap_or(&source.id))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "Model ailesi: {}\nKaynak model ID’leri: {ids}\nKalan kota: {}\nKalan oran: {}\nYenilenme: {}",
        model.family,
        meters::percent(model.remaining()),
        model
            .remaining()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "bilinmiyor".into()),
        model.sample.reset_at.as_deref().unwrap_or("bildirilmedi")
    )
}

pub fn detail(s: &Model, k: &Kit) -> El {
    let Some(a) = s
        .selected
        .as_deref()
        .and_then(|name| s.snapshot.accounts.iter().find(|a| a.profile.name == name))
    else {
        return col()
            .gap(10.0)
            .child(heading("Bir hesap seçin", k))
            .child(muted(
                "Hesaplar listesine dönüp bir hesap seçebilirsiniz.",
                k,
            ));
    };
    let p = &a.profile;
    let options_key = format!("{}:options", p.name);
    let options_open = s.expanded.contains(&options_key);
    let models_key = format!("{}:models", p.name);
    let models_open = s.expanded.contains(&models_key);
    let mut notes = vec![];
    let mut body = col().key("detail").w_full().gap(10.0);
    let needs_login = p.needs_login || a.quota.as_ref().is_some_and(|q| q.needs_login);
    if needs_login {
        body = body.child(
            col()
                .gap(8.0)
                .padding(10.0)
                .radius(8.0)
                .fill(k.c.danger.bg)
                .border(1.0, k.c.danger.icon.alpha(0.35))
                .child(label("! Bu hesap için yeniden giriş gerekli.", k).wrap())
                .child(
                    muted(
                        "Hesabı silmenize gerek yok; aynı Google hesabıyla giriş yapınca mevcut profil güncellenir.",
                        k,
                    )
                    .wrap(),
                )
                .child(
                    button(
                        "Google ile yeniden giriş yap",
                        "detail-relogin",
                        k,
                        s.locked(),
                        |s| s.begin_login(),
                    )
                    .self_start(),
                ),
        );
    }
    let mut model_rows: Vec<El> = Vec::new();
    let mut model_count = 0usize;
    if let Some(q) = &a.quota {
        if let Some(error) = &q.error {
            body = body.child(
                col()
                    .gap(5.0)
                    .padding(10.0)
                    .radius(6.0)
                    .fill(k.c.danger.bg)
                    .child(label("! Kota okunamadı", k))
                    .child(muted(error, k).wrap()),
            );
        }
        let limits = summarize_limits(q);
        body = body.child(
            col()
                .key("limit-list")
                .w_full()
                .gap(2.0)
                .child(limit_row(
                    "quota-window-5h",
                    "5 saatlik limit",
                    &limits.five_hour,
                    s,
                    k,
                ))
                .child(limit_row(
                    "quota-window-weekly",
                    "Haftalık limit",
                    &limits.weekly,
                    s,
                    k,
                )),
        );
        let groups = display_groups(&q.groups);
        model_count = groups.len();
        if models_open {
            for model in &groups {
                let fraction = model.remaining();
                let reset = model.sample.reset_at.as_deref().map(countdown);
                let reset_text = match reset.as_deref() {
                    Some("Bilinmiyor") => "Yenilenme bilinmiyor".into(),
                    Some("Sıfırlanma bekleniyor") => "Sıfırlanma bekleniyor".into(),
                    Some(value) => format!("{value} sonra"),
                    None => "Yenilenme bildirilmedi".into(),
                };
                let status = if fraction == Some(0.0) {
                    Some("! Kota doldu")
                } else if fraction.is_some_and(|v| v * 100.0 <= s.snapshot.settings.warn_percent) {
                    Some("! Kota azalıyor")
                } else if fraction.is_none() {
                    Some("Kota bildirilmedi")
                } else {
                    None
                };
                let mut meta = row().gap(8.0).justify_between().flex_wrap().w_full();
                if let Some(status) = status {
                    meta = meta.child(muted(status, k));
                } else {
                    meta = meta.child(el().grow(1.0).h(0.0).a11y_hidden());
                }
                model_rows.push(
                    col()
                        .key(format!("quota-{}", model.id))
                        .w_full()
                        .gap(4.0)
                        .py(6.0)
                        .role("group")
                        .label(format!(
                            "{}: {} kalan kota",
                            model.name,
                            meters::percent(fraction)
                        ))
                        .help(quota_help(model))
                        .focusable(true)
                        .focus_ring(1.0, 2.0, k.c.border_focus)
                        .child(
                            row()
                                .gap(10.0)
                                .center_y()
                                .child(label(&model.name, k).grow(1.0).min_w(0.0).wrap_anywhere())
                                .child(
                                    label(meters::compact(fraction), k)
                                        .font(TextStyle::new(13.0, 600.0).features("'tnum' 1")),
                                ),
                        )
                        .child(meters::bar(fraction, k))
                        .child(meta.child(muted(reset_text, k))),
                );
            }
        }
        if let Some(prompt) = q.credits_prompt {
            notes.push(format!(
                "Prompt kredisi {prompt} / {}",
                q.monthly_prompt
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into())
            ));
        }
        if let Some(flow) = q.credits_flow {
            notes.push(format!(
                "Flow kredisi {flow} / {}",
                q.monthly_flow
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into())
            ));
        }
    } else {
        body = body.child(
            col()
                .gap(8.0)
                .py(16.0)
                .child(label("Kota henüz okunmadı", k))
                .child(muted("Limitler için Kotayı oku düğmesini kullanın.", k).wrap()),
        );
    }
    let mut toggles = row().gap(16.0).flex_wrap().center_y().child(
        row()
            .key("account-options")
            .gap(7.0)
            .py(4.0)
            .center_y()
            .role("button")
            .label("Hesap seçenekleri")
            .expanded(options_open)
            .focusable(true)
            .focus_ring(1.0, 2.0, k.c.border_focus)
            .on_press_tx(move |s: &mut Model, tx| {
                if !s.expanded.remove(&options_key) {
                    s.expanded.insert(options_key.clone());
                }
                tx.instant();
            })
            .child(muted(if options_open { "⌄" } else { "›" }, k))
            .child(muted("Hesap seçenekleri", k)),
    );
    if model_count > 0 {
        toggles = toggles.child(
            row()
                .key("model-details")
                .gap(7.0)
                .py(4.0)
                .center_y()
                .role("button")
                .label("Modeller")
                .expanded(models_open)
                .focusable(true)
                .focus_ring(1.0, 2.0, k.c.border_focus)
                .on_press_tx(move |s: &mut Model, tx| {
                    if !s.expanded.remove(&models_key) {
                        s.expanded.insert(models_key.clone());
                    }
                    tx.instant();
                })
                .child(muted(if models_open { "⌄" } else { "›" }, k))
                .child(muted(format!("Modeller ({model_count})"), k)),
        );
    }
    body = body.child(toggles);
    if options_open {
        if !notes.is_empty() {
            body = body.child(muted(notes.join(", "), k).wrap());
        }
        let mut secondary = row().gap(8.0).flex_wrap();
        let name = p.name.clone();
        secondary = secondary.child(button(
            "Yeniden adlandır",
            "rename",
            k,
            s.locked(),
            move |s| s.open(Modal::Rename(name.clone())),
        ));
        let name = p.name.clone();
        secondary = secondary.child(button(
            "Profili sil",
            "delete",
            k,
            s.locked() || a.active,
            move |s| s.open(Modal::Delete(name.clone())),
        ));
        body = body.child(secondary);
    }
    if models_open && !model_rows.is_empty() {
        let mut models = col().key("model-list").w_full().gap(0.0);
        for row_el in model_rows {
            models = models.child(row_el);
        }
        body = body.child(models);
    }
    body
}

fn short_countdown(value: &str) -> Option<String> {
    let date = chrono::DateTime::parse_from_rfc3339(value).ok()?;
    let seconds = (date.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    if seconds <= 0 {
        None
    } else if seconds < 60 {
        Some("<1d".into())
    } else if seconds < 3600 {
        Some(format!("{}d", seconds / 60))
    } else if seconds < 86400 {
        Some(format!("{}s {}d", seconds / 3600, (seconds % 3600) / 60))
    } else {
        Some(format!(
            "{}g {}s",
            seconds / 86400,
            (seconds % 86400) / 3600
        ))
    }
}

fn countdown(value: &str) -> String {
    let Ok(date) = chrono::DateTime::parse_from_rfc3339(value) else {
        return "Bilinmiyor".into();
    };
    let seconds = (date.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    if seconds <= 0 {
        "Sıfırlanma bekleniyor".into()
    } else if seconds < 60 {
        "< 1 dk".into()
    } else if seconds < 3600 {
        format!("{} dk", seconds / 60)
    } else if seconds < 86400 {
        format!("{} sa {} dk", seconds / 3600, (seconds % 3600) / 60)
    } else {
        format!("{} gün {} sa", seconds / 86400, (seconds % 86400) / 3600)
    }
}

#[cfg(test)]
mod tests {
    use super::mask_account_name;

    #[test]
    fn masks_middle_characters_preserving_start_and_end_unicode_safely() {
        assert_eq!(mask_account_name("a"), "*");
        assert_eq!(mask_account_name("ab"), "a*");
        assert_eq!(mask_account_name("main"), "m**n");
        assert_eq!(mask_account_name("Stüdyo"), "St**yo");
        assert_eq!(mask_account_name("Kişisel"), "Ki***el");
        assert_eq!(mask_account_name("nuilas111"), "nui***111");
        assert_eq!(mask_account_name("exampleusername"), "exa***ame");
    }
}
