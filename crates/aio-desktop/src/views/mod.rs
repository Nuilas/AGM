mod accounts;
mod dialogs;
mod icons;
mod meters;
mod palette;

use crate::app::{Command, Modal, Model};
use rune::{Color, Cx, El, Icon, TextStyle, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

pub fn view(s: &Model, cx: &mut Cx<Model>) -> El {
    let dark = match s.snapshot.settings.theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => cx.system_dark(),
    };
    let k = palette::kit(dark);
    cx.foreground(k.c.text_base);
    let overview = s.overview || s.snapshot.accounts.is_empty();
    let mut layers = vec![];
    let mut body = col().w_full().min_w(0.0).gap(10.0).px(10.0).py(12.0);
    body = body.child(header(s, &k, overview));
    if let Some(message) = s.startup_error() {
        let mut problem = col()
            .gap(8.0)
            .padding(12.0)
            .fill(k.c.danger.bg)
            .radius(6.0)
            .child(label("Uygulama hizmeti başlatılamadı", &k).wrap())
            .child(muted(message, &k).key("startup-error").wrap_anywhere());
        if s.can_retry_startup() {
            problem = problem.child(button(
                "Hizmeti yeniden dene",
                "retry-service",
                &k,
                false,
                |s| s.retry_startup(),
            ));
        }
        body = body.child(problem);
    } else if !s.worker_ready() {
        body = body.child(
            muted("Uygulama başlatılıyor; veri güvenliği denetleniyor…", &k)
                .key("startup-progress")
                .wrap(),
        );
    }
    if let Some(alert) = live_alert(s, &k) {
        body = body.child(alert);
    }
    if s.login_in_progress() && s.modal != Modal::Login {
        body = body.child(
            col()
                .gap(8.0)
                .padding(12.0)
                .fill(k.c.info.bg)
                .radius(6.0)
                .child(label(s.login_message(), &k).wrap())
                .child(
                    row()
                        .gap(8.0)
                        .flex_wrap()
                        .child(button("Girişe dön", "open-login", &k, false, |s| {
                            s.modal = Modal::Login
                        }))
                        .child(button(
                            "Girişi iptal et",
                            "banner-cancel-login",
                            &k,
                            false,
                            |s| s.cancel_login(),
                        )),
                ),
        );
    }
    body = body.child(if overview {
        accounts::overview(s, &k)
    } else {
        accounts::detail(s, &k)
    });
    let pane = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(
            k.scroll_bar(body.grow(1.0).min_h(0.0).scroll(rune::ScrollSpec {
                stick_bottom: false,
            })),
        )
        .child(status(s, &k));
    let shell_alpha = s.material.surface_alpha(dark);
    let tint = if shell_alpha >= 1.0 {
        k.c.page
    } else {
        k.c.page.alpha(shell_alpha)
    };
    let shell = row()
        .key("workspace")
        .w_full()
        .h_full()
        .fill(tint)
        .child(pane);
    dialogs::mount(s, &k, &mut layers);
    rune_kit::root(el().key("root").w_full().h_full().child(shell), layers)
}

fn overview_summary(s: &Model) -> String {
    let total = s.snapshot.accounts.len();
    let paid = s
        .snapshot
        .accounts
        .iter()
        .filter(|a| crate::quota_display::account_plan_tier(a).is_some_and(|t| t.is_paid()))
        .count();
    let attention = s
        .snapshot
        .accounts
        .iter()
        .filter(|a| a.profile.needs_login || a.quota.as_ref().is_some_and(|q| !q.ok))
        .count();
    let mut parts = vec![format!("{total} hesap")];
    if paid > 0 {
        parts.push(format!("{paid} Pro"));
    }
    if attention > 0 {
        parts.push(format!("{attention} sorunlu"));
    }
    parts.join(" · ")
}

fn toolbar_actions(s: &Model, k: &Kit, overview: bool) -> El {
    let mut bar = row().gap(4.0).center_y().shrink();
    if overview {
        bar = bar.child(icon_button(
            if s.mask_names {
                &icons::EYE_OFF
            } else {
                &icons::EYE
            },
            if s.mask_names {
                "Hesap adlarını göster"
            } else {
                "Hesap adlarını gizle"
            },
            "toggle-mask",
            k,
            false,
            |s| s.mask_names = !s.mask_names,
        ));
    }
    bar.child(icon_button(
        &icons::PLUS,
        "+ Hesap ekle",
        "add-account",
        k,
        s.locked(),
        |s| s.open(Modal::Add),
    ))
    .child(
        icon_button(
            &icons::REFRESH,
            "Tümünü yenile",
            "refresh-all",
            k,
            s.locked(),
            |s| s.dispatch(Command::RefreshAll),
        )
        .help(format!(
            "Tüm kotaları yenile\n{} v{}",
            if s.demo { "Demo" } else { std::env::consts::OS },
            s.snapshot.version
        )),
    )
    .child(icon_button(
        &icons::SETTINGS,
        "Ayarlar",
        "settings",
        k,
        s.locked(),
        |s| s.open(Modal::Settings),
    ))
}

fn header(s: &Model, k: &Kit, overview: bool) -> El {
    let account = s
        .selected
        .as_deref()
        .and_then(|name| s.snapshot.accounts.iter().find(|a| a.profile.name == name));
    let live = s.snapshot.live.available
        && s.snapshot.live.known_profile.as_deref() == s.selected.as_deref();
    let tier = account.and_then(crate::quota_display::account_plan_tier);
    let mut meta: Vec<String> = vec![];
    if !overview && let Some(a) = account {
        meta.push(a.profile.email.clone());
        let plan = a
            .quota
            .as_ref()
            .and_then(|q| q.plan_name.as_deref())
            .or(a.profile.plan_name.as_deref());
        if let Some(plan) = plan
            && tier.is_none_or(|t| !plan.eq_ignore_ascii_case(t.label()))
        {
            meta.push(plan.to_string());
        }
    }
    let title_el = heading(
        if overview {
            "Hesaplar"
        } else {
            account.map_or("Hesabınız", |a| a.profile.label.as_str())
        },
        k,
    )
    .key("account-heading")
    .role("heading")
    .level(1);

    if overview {
        let left = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(1.0)
            .child(title_el.w_full().wrap_anywhere())
            .child(muted(overview_summary(s), k).key("account-summary"));
        return row()
            .key("account-header")
            .w_full()
            .gap(8.0)
            .center_y()
            .instant_changes()
            .child(left)
            .child(toolbar_actions(s, k, true));
    }

    let back = row()
        .key("home")
        .gap(5.0)
        .px(6.0)
        .py(4.0)
        .radius(6.0)
        .center_y()
        .hover(k.c.hover)
        .role("button")
        .label("Tüm hesaplar")
        .help("Tüm Antigravity hesapları")
        .focusable(true)
        .focus_ring(1.5, 1.0, k.c.border_focus)
        .on_press(|s: &mut Model| s.overview = true)
        .child(rune::icon(&icons::BACK, 15.0).color(k.c.text_muted))
        .child(muted("Hesaplar", k));
    let nav = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(back)
        .child(el().grow(1.0).min_w(0.0).h(0.0).a11y_hidden())
        .child(toolbar_actions(s, k, false));

    let mut title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(title_el.grow(1.0).min_w(0.0).wrap_anywhere());
    if let Some(tier) = tier {
        title_row = title_row.child(accounts::plan_pill(tier, k));
    }
    let mut identity = col()
        .key("account-header")
        .w_full()
        .gap(4.0)
        .child(title_row);
    if !meta.is_empty() {
        identity = identity.child(
            muted(meta.join(" · "), k)
                .key("account-meta")
                .w_full()
                .wrap_anywhere(),
        );
    }
    let mut header = col()
        .w_full()
        .gap(8.0)
        .instant_changes()
        .child(nav)
        .child(identity);
    if let Some(a) = account {
        let switch_name = a.profile.name.clone();
        let refresh_name = switch_name.clone();
        let mut actions = row().key("account-actions").w_full().gap(8.0).center_y();
        if live {
            actions = actions
                .child(accounts::active_pill(k))
                .child(el().grow(1.0).min_w(0.0).h(0.0).a11y_hidden())
                .child(el().key("switch-account").size(0.0, 0.0).a11y_hidden());
        } else {
            actions = actions.child(
                Button::new("Bu hesaba geç")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .icon(&icons::ARROW)
                    .disabled(s.locked())
                    .on_press(move |s: &mut Model| s.open(Modal::Switch(switch_name.clone())))
                    .build(k)
                    .key("switch-account")
                    .grow(1.0)
                    .min_w(0.0),
            );
        }
        header = header.child(actions.child(icon_button(
            &icons::REFRESH,
            "Kotayı oku",
            "refresh-one",
            k,
            s.locked(),
            move |s| {
                s.dispatch(Command::RefreshOne {
                    name: refresh_name.clone(),
                });
            },
        )));
    }
    header
}

fn live_alert(s: &Model, k: &Kit) -> Option<El> {
    let live = &s.snapshot.live;
    let expired = live.expired == Some(true) && !live.has_refresh_token;
    let verify_url = live
        .auth
        .as_ref()
        .and_then(|a| a.verification_url.as_ref())
        .filter(|u| safe_google_url(u))
        .cloned();
    if !expired && verify_url.is_none() {
        return None;
    }
    let mut alert = col().key("live-session").gap(6.0);
    if expired {
        alert = alert.child(
            muted(
                "Access token süresi dolmuş ve yenileme anahtarı yok; Antigravity'de yeniden giriş yapın.",
                k,
            )
            .wrap(),
        );
    }
    if let Some(url) = verify_url {
        alert = alert.child(
            button(
                "Doğrulamayı aç",
                "verify-account",
                k,
                s.locked(),
                move |_| {
                    let _ = open::that(&url);
                },
            )
            .self_start(),
        );
    }
    Some(alert)
}

fn status(s: &Model, k: &Kit) -> El {
    let message = if s.snapshot.refresh.running {
        format!(
            "Kota taranıyor: {} / {} · {}",
            s.snapshot.refresh.done,
            s.snapshot.refresh.total,
            s.snapshot.refresh.current.as_deref().unwrap_or("")
        )
    } else if s.error || s.busy {
        s.message.clone()
    } else if s.snapshot.app.running {
        "Antigravity açık".into()
    } else {
        "Antigravity kapalı".into()
    };
    let dot_color = if s.error {
        k.c.danger.icon
    } else if s.snapshot.app.running {
        k.c.success.icon
    } else {
        k.c.text_muted
    };
    let mut line = row()
        .key("status-bar")
        .gap(8.0)
        .center_y()
        .px(12.0)
        .py(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(dot_color)
                .a11y_hidden(),
        )
        .child(muted(message, k).role("status").wrap().grow(1.0).min_w(0.0))
        .child(icon_button(
            &icons::POWER,
            if s.snapshot.app.running {
                "Antigravity’yi kapat"
            } else {
                "Antigravity’yi aç"
            },
            "toggle-app",
            k,
            s.locked(),
            |s| {
                if s.snapshot.app.running {
                    s.open(Modal::Stop);
                } else {
                    s.dispatch(Command::Start);
                }
            },
        ));
    if !s.snapshot.login.running && !["", "idle"].contains(&s.snapshot.login.status.as_str()) {
        line = line.child(button(
            "Giriş bilgisini temizle",
            "reset-login",
            k,
            s.locked(),
            |s| s.dispatch(Command::ResetLogin),
        ));
    }
    line
}

pub(super) fn label(value: impl Into<String>, k: &Kit) -> El {
    text(value)
        .font(TextStyle::new(13.0, 500.0))
        .color(k.c.text_base)
}
pub(super) fn muted(value: impl Into<String>, k: &Kit) -> El {
    text(value)
        .font(TextStyle::new(12.0, 400.0))
        .color(k.c.text_muted)
}
pub(super) fn heading(value: impl Into<String>, k: &Kit) -> El {
    text(value)
        .font(TextStyle::new(16.0, 600.0))
        .color(k.c.text_base)
}
pub(super) fn button(
    value: &str,
    key: &str,
    k: &Kit,
    disabled: bool,
    f: impl Fn(&mut Model) + 'static,
) -> El {
    Button::new(value)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .disabled(disabled)
        .on_press(f)
        .build(k)
        .key(key)
}
pub(super) fn icon_button(
    glyph: &'static Icon,
    title: &str,
    key: &str,
    k: &Kit,
    disabled: bool,
    f: impl Fn(&mut Model) + 'static,
) -> El {
    IconButton::new(glyph)
        .label(title)
        .help(title)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .disabled(disabled)
        .on_press(f)
        .build(k)
        .key(key)
}
pub(super) fn hex(value: &str) -> Color {
    rune::color::hex(value).unwrap_or(Color::TRANSPARENT)
}
pub(super) fn safe_google_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://accounts.google.com/") else {
        return false;
    };
    !rest.contains(['\r', '\n', '\\'])
}
