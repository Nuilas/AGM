use super::{
    app::{self, Filter, Modal, Sort},
    demo, views,
};
use rune::{Env, Key, KeyEvent, Runtime};
use serde_json::Value;

const WINDOW_SIZES: [(f32, f32); 3] = [crate::WINDOW_SIZE, (640.0, 820.0), (1240.0, 820.0)];

fn a11y_node<'a>(tree: &'a Value, property: &str, value: &str) -> Option<&'a Value> {
    if tree[property].as_str() == Some(value) {
        return Some(tree);
    }
    tree["children"]
        .as_array()?
        .iter()
        .find_map(|child| a11y_node(child, property, value))
}

#[path = "ui_layout_tests.rs"]
mod layout_tests;

fn runtime(width: f32) -> Runtime<app::Model> {
    runtime_size(width, 820.0)
}

fn runtime_size(width: f32, height: f32) -> Runtime<app::Model> {
    let mut state = app::init();
    demo::dashboard(&mut state);
    let mut rt = Runtime::new(state, views::view, (width, height), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}
fn click(rt: &mut Runtime<app::Model>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("Öğe bulunamadı: {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}
fn select_account(rt: &mut Runtime<app::Model>, name: &str) {
    if !rt.state.overview {
        click(rt, "home");
    }
    click(rt, &format!("overview-account-{name}"));
}
#[test]
fn startup_failure_is_shown_in_login_instead_of_a_generic_queue_error() {
    let mut rt = runtime(1240.0);
    rt.update(|s, tx| {
        s.apply_event(app::Event::StartupFailed(
            "fixture: Windows veri klasörü açılamadı".into(),
        ));
        s.modal = Modal::Login;
        tx.instant();
    });
    rt.frame(0.0);
    assert_eq!(rt.state.login_phase(), app::LoginPhase::Failed);
    assert!(rt.state.login_message().contains("Windows veri klasörü"));
    assert!(!rt.state.worker_ready());
    assert!(rt.find("login-retry").is_none());
    assert!(rt.find("login-open-browser").is_none());
    assert!(rt.find("close-login").is_some());
}

#[test]
fn starting_worker_does_not_offer_google_login_as_ready() {
    let mut rt = runtime(1240.0);
    rt.update(|s, tx| {
        s.demo = false;
        tx.instant();
    });
    rt.frame(0.0);
    assert!(rt.state.locked());
    assert!(!rt.state.worker_ready());
    assert!(rt.find("startup-progress").is_some());
    assert!(!rt.state.login_in_progress());
}

#[test]
fn add_dialog_opens_without_os_access() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "add-account");
    assert_eq!(rt.state.modal, Modal::Add);
    assert!(rt.state.demo);
    click(&mut rt, "cancel-modal");
    assert_eq!(rt.state.modal, Modal::None);
}
#[test]
fn google_add_opens_native_login_preview_without_manual_configuration() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "add-account");
    click(&mut rt, "login");
    assert_eq!(rt.state.modal, Modal::Login);
    assert_eq!(rt.state.login_phase(), app::LoginPhase::Demo);
    assert!(rt.find("login-status").is_some());
    assert!(rt.find("close-login").is_some());
    click(&mut rt, "close-login");
    assert_eq!(rt.state.modal, Modal::None);
}

fn waiting_login() -> Runtime<app::Model> {
    let mut rt = runtime(1240.0);
    rt.update(|s, tx| {
        s.snapshot.login.running = true;
        s.snapshot.login.status = "waiting".into();
        s.snapshot.login.auth_url = Some(
            "https://accounts.google.com/o/oauth2/auth?state=fixture&code_challenge=fixture".into(),
        );
        s.modal = Modal::Login;
        tx.instant();
    });
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn login_cancel_is_available_while_other_actions_are_locked() {
    let mut rt = waiting_login();
    assert!(rt.state.locked());
    assert!(rt.find("login-open-browser").is_some());
    assert!(rt.find("login-cancel").is_some());
    click(&mut rt, "login-cancel");
    assert_eq!(rt.state.login_phase(), app::LoginPhase::Cancelling);
    assert_eq!(rt.state.modal, Modal::Login);
    assert!(rt.state.login_url().is_none());
}

#[test]
fn closing_active_login_requests_cancellation_instead_of_hiding_it() {
    let mut rt = waiting_login();
    rt.state.close_modal();
    assert_eq!(rt.state.modal, Modal::Login);
    assert_eq!(rt.state.login_phase(), app::LoginPhase::Cancelling);
}

#[test]
fn login_rejects_foreign_http_and_credential_bearing_browser_urls() {
    let mut rt = waiting_login();
    assert!(rt.state.login_url().is_some());
    for bad in [
        "https://evil.test/login",
        "http://accounts.google.com/login",
        "https://accounts.google.com:444/login",
        "https://accounts.google.com/login?access_token=private",
    ] {
        rt.state.snapshot.login.auth_url = Some(bad.into());
        assert!(rt.state.login_url().is_none());
    }
}

#[test]
fn terminal_login_event_cannot_be_reopened_by_an_old_observation() {
    let mut rt = waiting_login();
    let stale = rt.state.snapshot.clone();
    rt.state.apply_event(app::Event::LoginFinished {
        sequence: 10,
        message: "Hesap eklendi.".into(),
        error: false,
        cancelled: false,
    });
    rt.state.apply_snapshot(9, stale, None);
    assert_eq!(rt.state.login_phase(), app::LoginPhase::Success);
    assert!(!rt.state.login_in_progress());
    assert!(rt.state.snapshot.login.auth_url.is_none());
    rt.update(|_, tx| tx.instant());
    rt.frame(0.0);
    assert!(rt.find("login-retry").is_some());
    assert!(rt.find("close-login").is_some());
}

#[test]
fn cancelled_and_failed_login_states_are_visible_and_can_retry() {
    for cancelled in [false, true] {
        let mut rt = waiting_login();
        rt.state.apply_event(app::Event::LoginFinished {
            sequence: 10,
            message:
                "Giriş bitirildi https://accounts.google.com/o/oauth2/auth?state=PRIVATE_STATE"
                    .into(),
            error: true,
            cancelled,
        });
        assert_eq!(
            rt.state.login_phase(),
            if cancelled {
                app::LoginPhase::Cancelled
            } else {
                app::LoginPhase::Failed
            }
        );
        assert!(!rt.state.login_message().contains("PRIVATE_STATE"));
        assert!(!rt.state.message.contains("PRIVATE_STATE"));
        rt.update(|_, tx| tx.instant());
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("login-retry").is_some());
        click(&mut rt, "login-retry");
        assert_eq!(rt.state.login_phase(), app::LoginPhase::Demo);
    }
}

#[test]
fn selects_account_without_switching_live_identity() {
    let mut rt = runtime(1240.0);
    select_account(&mut rt, "studio");
    assert_eq!(rt.state.selected.as_deref(), Some("studio"));
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
}
#[test]
fn switch_requires_confirmation() {
    let mut rt = runtime(1240.0);
    select_account(&mut rt, "studio");
    click(&mut rt, "switch-account");
    assert_eq!(rt.state.modal, Modal::Switch("studio".into()));
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
    assert!(rt.state.message.contains("Demo"));
}
#[test]
fn quick_switch_from_overview_opens_confirmation_modal() {
    let mut rt = runtime(640.0);
    click(&mut rt, "home");
    assert!(rt.state.overview);
    click(&mut rt, "quick-switch-studio");
    assert_eq!(rt.state.modal, Modal::Switch("studio".into()));
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
}
#[test]
fn relogin_button_on_expired_account_starts_login_flow() {
    let mut rt = runtime(640.0);
    rt.update(|s, tx| {
        s.snapshot.accounts[1].profile.needs_login = true;
        s.overview = true;
        tx.instant();
    });
    rt.frame(0.0);
    assert!(rt.find("quick-switch-studio").is_none());
    click(&mut rt, "relogin-studio");
    assert_eq!(rt.state.modal, Modal::Login);
    assert_eq!(rt.state.login_phase(), app::LoginPhase::Demo);
}
#[test]
fn downgrading_pro_account_to_free_reorders_list_immediately() {
    let mut rt = runtime(640.0);
    rt.update(|s, tx| {
        s.overview = true;
        // studio = Pro, research = Plus -> studio önce gelmeli
        s.snapshot.accounts[1].profile.plan_name = Some("Google AI Pro".into());
        if let Some(q) = &mut s.snapshot.accounts[1].quota {
            q.plan_id = Some("g1-pro-tier".into());
            q.plan_name = Some("Google AI Pro".into());
        }
        s.snapshot.accounts[2].profile.plan_name = Some("Google AI Plus".into());
        if let Some(q) = &mut s.snapshot.accounts[2].quota {
            q.plan_id = Some("g1-plus-tier".into());
            q.plan_name = Some("Google AI Plus".into());
        }
        tx.instant();
    });
    rt.frame(0.0);
    let before: Vec<_> = rt
        .state
        .accounts()
        .iter()
        .map(|a| a.profile.name.as_str())
        .collect();
    assert_eq!(before, vec!["main", "studio", "research"]);

    // Yenileme sonrası studio Free'ye düşüyor (eski plan_name "Pro" kalsa bile plan_id free-tier kazanır).
    rt.update(|s, tx| {
        if let Some(q) = &mut s.snapshot.accounts[1].quota {
            q.plan_id = Some("free-tier".into());
            q.plan_name = Some("Antigravity Starter Quota".into());
        }
        tx.instant();
    });
    rt.frame(0.0);
    let after: Vec<_> = rt
        .state
        .accounts()
        .iter()
        .map(|a| a.profile.name.as_str())
        .collect();
    assert_eq!(after, vec!["main", "research", "studio"]);
    let y_research = rt.presented("overview-row-research").unwrap().0[1];
    let y_studio = rt.presented("overview-row-studio").unwrap().0[1];
    assert!(y_research < y_studio, "Free'ye düşen hesap alta inmeli.");
}
#[test]
fn settings_reject_invalid_thresholds() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "settings");
    rt.state.warn = rune::TextEdit::new("not-a-number");
    rt.frame(0.0);
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::Settings);
    assert!(rt.state.error);
    assert_eq!(rt.state.snapshot.settings.warn_percent, 20.0);
}
#[test]
fn theme_can_be_chosen_inside_modal() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "settings");
    click(&mut rt, "theme-trigger");
    click(&mut rt, "option1");
    assert_eq!(rt.state.draft.theme, "light");
    assert_eq!(rt.state.modal, Modal::Settings);
    assert!(!rt.state.theme_open);
}
#[test]
fn ineligible_live_account_is_in_attention_filter_even_with_quota() {
    let mut rt = runtime(1240.0);
    rt.state.snapshot.live.auth = Some(aio_core::AuthStatus {
        ineligible: true,
        ..Default::default()
    });
    rt.state.filter = Filter::Attention;
    assert!(rt.state.accounts().iter().any(|a| a.profile.name == "main"));
}
#[test]
fn expired_access_token_with_refresh_token_does_not_demand_renewal() {
    let mut rt = runtime(1240.0);
    rt.update(|s, tx| {
        s.snapshot.live.expired = Some(true);
        s.snapshot.live.has_refresh_token = true;
        tx.instant();
    });
    rt.frame(1.0 / 60.0);
    let elements = rt.elements();
    let texts: Vec<_> = elements
        .iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| element.text.as_deref())
        .collect();
    assert!(!texts.iter().any(|text| text.contains("süresi dolmuş")));
}

#[test]
fn expired_access_token_without_refresh_token_asks_for_sign_in() {
    let mut rt = runtime(1240.0);
    rt.update(|s, tx| {
        s.snapshot.live.expired = Some(true);
        s.snapshot.live.has_refresh_token = false;
        tx.instant();
    });
    rt.frame(1.0 / 60.0);
    let elements = rt.elements();
    let texts: Vec<_> = elements
        .iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| element.text.as_deref())
        .collect();
    assert!(
        texts
            .iter()
            .any(|text| text.contains("yeniden giriş yapın"))
    );
}

#[test]
fn search_respects_turkish_dotted_and_dotless_i() {
    let mut rt = runtime(1240.0);
    rt.state.snapshot.accounts[0].profile.label = "İş hesabı".into();
    rt.state.search = rune::TextEdit::new("iş");
    assert_eq!(rt.state.accounts().len(), 1);
    assert_eq!(rt.state.accounts()[0].profile.name, "main");
}
#[test]
fn search_and_sort_preserve_selection() {
    let mut rt = runtime(1240.0);
    rt.state.search = rune::TextEdit::new("studio");
    rt.state.sort = Sort::QuotaDown;
    assert_eq!(rt.state.accounts().len(), 1);
    assert_eq!(rt.state.accounts()[0].profile.name, "studio");
    assert_eq!(rt.state.selected.as_deref(), Some("main"));
}
#[test]
fn quality_variants_render_one_model_with_grouped_counts_at_both_widths() {
    for width in [1240.0, 640.0] {
        let mut rt = runtime(width);
        let elements = rt.elements();
        let default_texts: Vec<_> = elements
            .iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.text.as_deref())
            .collect();
        assert!(default_texts.contains(&"5 saatlik limit"));
        assert!(default_texts.contains(&"Haftalık limit"));
        assert!(!default_texts.contains(&"Gemini Pro"));
        assert_eq!(
            elements
                .iter()
                .filter(|e| !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("quota-window-")))
                .count(),
            2
        );

        click(&mut rt, "model-details");
        let elements = rt.elements();
        let texts: Vec<_> = elements
            .iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.text.as_deref())
            .collect();
        assert_eq!(
            texts.iter().filter(|&&text| text == "Gemini Pro").count(),
            1
        );
        assert!(rt.find("model-summary").is_none());
        assert!(rt.find("family-gemini").is_none());
        for name in ["Gemini Pro High", "Gemini Pro Medium", "Gemini Pro Low"] {
            assert!(!texts.contains(&name));
        }
        for name in ["Gemini Flash", "Claude Sonnet", "GPT"] {
            assert!(
                texts.contains(&name),
                "Görünmeyen metin: {name}, genişlik: {width}"
            );
        }
        assert!(rt.find("quota-count").is_none());
        assert_eq!(
            elements
                .iter()
                .filter(|e| !e.exiting
                    && e.key.as_deref().is_some_and(|key| key.starts_with("quota-")
                        && !key.starts_with("quota-window-")
                        && key != "quota-count"))
                .count(),
            4
        );
        let quota = rt.state.snapshot.accounts[0].quota.as_ref().unwrap();
        assert_eq!(quota.raw_model_count, 6);
        assert_eq!(quota.groups.len(), 6);
    }
}

#[test]
fn grouped_quota_renders_the_lowest_value_and_matching_source_reset() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "model-details");
    rt.update(|s, tx| {
        let quota = s.snapshot.accounts[0].quota.as_mut().unwrap();
        for group in &mut quota.groups {
            match group.model_id.as_deref() {
                Some("gemini-pro-high") => {
                    group.remaining = Some(0.8);
                    group.reset_at = Some("2030-01-01T10:00:00Z".into());
                }
                Some("gemini-pro-medium") => {
                    group.remaining = Some(0.2);
                    group.reset_at = Some("2030-01-02T11:00:00Z".into());
                }
                Some("gemini-pro-low") => group.remaining = None,
                _ => {}
            }
        }
        quota.recompute();
        tx.instant();
    });
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    let elements = rt.elements();
    let rows: Vec<_> = elements
        .iter()
        .filter(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("quota-shared:"))
        })
        .collect();
    assert_eq!(rows.len(), 1);
    let help = rows[0].help.as_deref().unwrap();
    assert!(help.contains("Kalan oran: 0.2"));
    assert!(help.contains("Yenilenme: 2030-01-02T11:00:00Z"));
    assert!(!help.contains("2030-01-01T10:00:00Z"));
    for id in ["gemini-pro-high", "gemini-pro-medium", "gemini-pro-low"] {
        assert!(help.contains(id));
    }
    assert!(elements.iter().any(|e| e.text.as_deref() == Some("20%")));
    assert_eq!(
        rt.state.snapshot.accounts[0]
            .quota
            .as_ref()
            .unwrap()
            .groups
            .len(),
        6
    );
}

#[test]
fn unknown_model_is_not_exhausted() {
    let rt = runtime(1240.0);
    let q = rt.state.snapshot.accounts[0].quota.as_ref().unwrap();
    let unknown = q.groups.iter().find(|g| g.remaining.is_none()).unwrap();
    assert!(!unknown.exhausted);
    assert_eq!(unknown.remaining_percent, None);
}
#[test]
fn available_filter_excludes_stale_error_cache() {
    let mut rt = runtime(1240.0);
    demo::error(&mut rt.state);
    rt.state.filter = Filter::Available;
    assert!(
        rt.state
            .accounts()
            .iter()
            .all(|a| a.profile.name != "research")
    );
}
#[test]
fn narrow_view_mounts_controls() {
    let mut rt = runtime(640.0);
    assert!(rt.find("add-account").is_some());
    click(&mut rt, "home");
    assert!(rt.find("overview-account-main").is_some());
    assert!(rt.find("refresh-all").is_some());
    assert!(rt.find("settings").is_some());
}
#[test]
fn modal_inputs_survive_snapshot_update() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "add-account");
    rt.state.name = rune::TextEdit::new("unsaved-profile");
    let snap = rt.state.snapshot.clone();
    rt.state.snapshot = snap;
    rt.frame(0.0);
    assert_eq!(rt.state.name.text, "unsaved-profile");
}
#[test]
fn stale_observation_cannot_replace_newer_snapshot() {
    let mut rt = runtime(1240.0);
    let mut fresh = rt.state.snapshot.clone();
    fresh.active = Some("studio".into());
    let old = rt.state.snapshot.clone();
    rt.state.apply_snapshot(2, fresh, None);
    rt.state.apply_snapshot(1, old, None);
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("studio"));
}
#[test]
fn successful_rename_preserves_selection_without_overriding_other_selection() {
    let mut rt = runtime(1240.0);
    rt.state.selected = Some("studio".into());
    let mut next = rt.state.snapshot.clone();
    next.accounts
        .iter_mut()
        .find(|a| a.profile.name == "studio")
        .unwrap()
        .profile
        .name = "work".into();
    rt.state
        .apply_snapshot(1, next.clone(), Some(("studio".into(), "work".into())));
    assert_eq!(rt.state.selected.as_deref(), Some("work"));
    rt.state.selected = Some("main".into());
    rt.state
        .apply_snapshot(2, next, Some(("studio".into(), "work".into())));
    assert_eq!(rt.state.selected.as_deref(), Some("main"));
}
#[test]
fn malicious_label_stays_plain_text() {
    let mut rt = runtime(1240.0);
    rt.state.snapshot.accounts[0].profile.label = "<img src=x onerror=alert(1)>".into();
    rt.state.open(Modal::Delete("main".into()));
    rt.frame(0.0);
    assert_eq!(
        rt.state.snapshot.accounts[0].profile.label,
        "<img src=x onerror=alert(1)>"
    );
    assert!(rt.state.demo);
}

#[test]
fn header_toolbar_is_stable_and_usable_at_all_window_widths() {
    for width in [crate::WINDOW_SIZE.0, 700.0, 1240.0] {
        let mut rt = runtime(width);
        click(&mut rt, "home");
        for key in [
            "toggle-mask",
            "add-account",
            "refresh-all",
            "settings",
            "overview-account-main",
            "overview-account-studio",
            "overview-account-research",
            "quick-switch-studio",
        ] {
            let rect = rt
                .presented(key)
                .unwrap_or_else(|| panic!("Öğe yok: {key}"))
                .0;
            assert!(
                rect[0] >= 0.0 && rect[0] + rect[2] <= width + 0.5,
                "Yatay taşan öğe: {key}"
            );
            assert!(
                rect[1] >= 0.0 && rect[1] + rect[3] <= 820.0,
                "Dikey taşan öğe: {key}"
            );
        }
        let eye = rt.presented("toggle-mask").unwrap().0;
        let plus = rt.presented("add-account").unwrap().0;
        assert!(
            eye[0] + eye[2] <= plus[0],
            "Göz düğmesi + düğmesinin solunda olmalı."
        );
    }
}

#[test]
fn toggle_mask_button_hides_and_reveals_account_names() {
    let mut rt = runtime(640.0);
    click(&mut rt, "home");
    assert!(rt.state.mask_names);
    let masked_texts: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect();
    assert!(masked_texts.iter().any(|t| t == "Ki***el"));
    assert!(masked_texts.iter().any(|t| t == "St**yo"));
    assert!(!masked_texts.iter().any(|t| t == "Stüdyo"));

    click(&mut rt, "toggle-mask");
    assert!(!rt.state.mask_names);
    let visible_texts: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect();
    assert!(visible_texts.iter().any(|t| t == "Kişisel"));
    assert!(visible_texts.iter().any(|t| t == "Stüdyo"));
}

#[test]
fn overview_and_account_navigation_do_not_switch_the_live_session() {
    let mut rt = runtime(640.0);
    let live = rt.state.snapshot.live.email.clone();
    click(&mut rt, "home");
    assert!(rt.state.overview);
    assert!(rt.find("overview-account-studio").is_some());
    click(&mut rt, "overview-account-studio");
    assert!(!rt.state.overview);
    assert_eq!(rt.state.selected.as_deref(), Some("studio"));
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
    assert_eq!(rt.state.snapshot.live.email, live);
    assert!(rt.find("switch-account").is_some());
}

#[test]
fn overview_search_filters_cards_without_removing_account_navigation() {
    let mut rt = runtime(640.0);
    click(&mut rt, "home");
    rt.update(|s, tx| {
        s.search = rune::TextEdit::new("studio");
        tx.instant();
    });
    rt.frame(0.0);
    assert!(rt.find("overview-account-studio").is_some());
    assert!(rt.find("overview-account-main").is_none());
    assert!(rt.find("add-account").is_some());
    assert!(rt.find("settings").is_some());
    assert_eq!(rt.state.selected.as_deref(), Some("main"));
}

#[test]
fn navigation_stays_available_while_mutating_actions_are_locked() {
    let mut rt = runtime(640.0);
    rt.update(|s, tx| {
        s.busy = true;
        tx.instant();
    });
    rt.frame(0.0);
    select_account(&mut rt, "studio");
    assert_eq!(rt.state.selected.as_deref(), Some("studio"));
    click(&mut rt, "switch-account");
    assert_eq!(rt.state.modal, Modal::None);
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
}

#[test]
fn unknown_quotas_stay_unknown_in_the_single_model_list() {
    let mut rt = runtime(640.0);
    rt.update(|s, tx| {
        for account in &mut s.snapshot.accounts {
            if let Some(quota) = &mut account.quota {
                for window in &mut quota.windows {
                    window.remaining = None;
                    window.remaining_percent = None;
                }
                for group in &mut quota.groups {
                    group.remaining = None;
                    group.remaining_percent = None;
                }
                quota.recompute();
            }
        }
        tx.instant();
    });
    rt.frame(0.0);
    let elements = rt.elements();
    let texts: Vec<_> = elements
        .iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text.as_deref())
        .collect();
    assert!(!texts.contains(&"0%"));
    assert!(texts.contains(&"Kota bildirilmedi"));
    assert!(!texts.contains(&"Kalan kota"));
    assert!(
        !elements
            .iter()
            .any(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("meter-")))
    );
    assert_eq!(
        elements
            .iter()
            .filter(|e| !e.exiting
                && e.role == "group"
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("quota-window-")))
            .count(),
        2
    );

    click(&mut rt, "model-details");
    let elements = rt.elements();
    assert_eq!(
        elements
            .iter()
            .filter(|e| !e.exiting
                && e.role == "group"
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("quota-") && !k.starts_with("quota-window-")))
            .count(),
        4
    );
}

#[test]
fn account_navigation_exposes_the_current_page_to_assistive_technology() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        for (selected, overview, title) in [
            ("main", false, "Kişisel"),
            ("studio", false, "Stüdyo"),
            ("studio", true, "Hesaplar"),
        ] {
            rt.update(move |s, tx| {
                s.selected = Some(selected.into());
                s.overview = overview;
                tx.instant();
            });
            rt.frame(0.0);
            let tree = rt.accessibility_json();
            let heading = a11y_node(&tree, "role", "heading")
                .expect("Görünür sayfa başlığı başlık gezinmesinde bulunmalı.");
            assert_eq!(heading["name"], title);
            assert_eq!(heading["level"], 1);
            if overview {
                for (key, name) in [
                    ("overview-account-main", "Kişisel hesap ayrıntılarını aç"),
                    ("overview-account-studio", "Stüdyo hesap ayrıntılarını aç"),
                    ("quick-switch-studio", "Stüdyo hesabına geç"),
                ] {
                    let node = a11y_node(&tree, "key", key).unwrap();
                    assert_eq!(node["role"], "button");
                    assert_eq!(node["name"], name);
                    assert!(
                        node["actions"]
                            .as_array()
                            .unwrap()
                            .contains(&Value::from("focus"))
                    );
                }
            } else {
                let back = a11y_node(&tree, "key", "home").unwrap();
                assert_eq!(back["role"], "button");
                assert_eq!(back["name"], "Tüm hesaplar");
                assert!(
                    back["actions"]
                        .as_array()
                        .unwrap()
                        .contains(&Value::from("focus"))
                );
            }
        }
    }
}

#[test]
fn live_switch_placeholder_keeps_its_key_without_an_accessible_action() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        for account in ["main", "studio", "main"] {
            select_account(&mut rt, account);
            let switches: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| !e.exiting && e.key.as_deref() == Some("switch-account"))
                .collect();
            assert_eq!(switches.len(), 1, "Geçiş anahtarı tekil kalmalı.");
            let tree = rt.accessibility_json();
            let accessible_switch = a11y_node(&tree, "key", "switch-account");
            if account == "main" {
                assert!(!switches[0].focusable);
                assert_eq!(&switches[0].target[2..], &[0.0, 0.0]);
                assert!(
                    accessible_switch.is_none(),
                    "Yer tutucu AX ağacına girmemeli."
                );
            } else {
                let switch = accessible_switch.expect("Geçiş düğmesi AX ağacında olmalı.");
                assert_eq!(switch["role"], "button");
                assert_eq!(switch["name"], "Bu hesaba geç");
                let actions = switch["actions"].as_array().unwrap();
                assert!(actions.contains(&Value::from("click")));
                assert!(actions.contains(&Value::from("focus")));
            }
            for (key, name) in [
                ("refresh-one", "Kotayı oku"),
                ("refresh-all", "Tümünü yenile"),
            ] {
                assert_eq!(a11y_node(&tree, "key", key).unwrap()["name"], name);
            }
        }
        // Yer tutucu yalnız sıfır boyutlu değil, klavye sırasının da dışında kalmalı.
        for _ in 0..20 {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Default::default(),
            });
            rt.frame(1.0 / 60.0);
            assert!(!rt.elements().iter().any(|e| {
                !e.exiting && e.key.as_deref() == Some("switch-account") && e.focused
            }));
        }
    }
}

#[test]
fn compact_list_percentages_keep_precise_accessible_values() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        for (fraction, compact, precise) in [
            (Some(0.99998707), ">99%", "99,9987%"),
            (Some(0.00000001), "<1%", "<0,0001%"),
            (None, "—", "—"),
        ] {
            rt.update(move |s, tx| {
                let quota = s.snapshot.accounts[0].quota.as_mut().unwrap();
                let window = quota
                    .windows
                    .iter_mut()
                    .find(|w| w.kind == "five_hour")
                    .unwrap();
                window.remaining = fraction;
                window.remaining_percent = fraction.map(|v| v * 100.0);
                quota.recompute();
                tx.instant();
            });
            rt.frame(0.0);
            let elements = rt.elements();
            let meter = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("quota-window-5h"))
                .expect("5 saatlik limit satırı olmalı.");
            assert!(elements.iter().any(|e| {
                !e.exiting
                    && e.path.starts_with(&format!("{}/", meter.path))
                    && e.text.as_deref() == Some(compact)
            }));
            let tree = rt.accessibility_json();
            let accessible = a11y_node(&tree, "key", "quota-window-5h").unwrap();
            assert_eq!(accessible["role"], "group");
            assert!(
                accessible["name"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{precise} kalan kota"))
            );
            assert!(
                accessible["description"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("Kalan kota: {precise}"))
            );
            assert!(
                accessible["actions"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::from("focus"))
            );
        }
    }
}

#[test]
fn snapshot_updates_preserve_the_overview_page() {
    let mut rt = runtime(640.0);
    click(&mut rt, "home");
    let snapshot = rt.state.snapshot.clone();
    rt.state.apply_snapshot(50, snapshot, None);
    assert!(rt.state.overview);
    assert_eq!(rt.state.selected.as_deref(), Some("main"));
}

#[test]
fn export_and_import_modals_open_from_settings_and_add() {
    let mut rt = runtime(1240.0);

    click(&mut rt, "settings");
    assert_eq!(rt.state.modal, Modal::Settings);
    assert!(rt.find("export-accounts").is_some());
    assert!(rt.find("import-accounts").is_some());

    click(&mut rt, "export-accounts");
    assert_eq!(rt.state.modal, Modal::Export);
    assert!(rt.state.transfer_path.text.is_empty());
    assert!(rt.find("export-path").is_some());
    assert!(rt.find("export-browse").is_some());
    assert!(rt.find("export-passphrase").is_some());
    assert!(rt.find("export-passphrase-confirm").is_some());
    click(&mut rt, "export-browse");
    assert!(rt.state.message.contains("dosya seçici"));
    click(&mut rt, "cancel-modal");
    assert_eq!(rt.state.modal, Modal::None);

    click(&mut rt, "settings");
    click(&mut rt, "import-accounts");
    assert_eq!(rt.state.modal, Modal::Import);
    assert!(rt.state.transfer_path.text.is_empty());
    assert!(rt.find("import-path").is_some());
    assert!(rt.find("import-browse").is_some());
    assert!(rt.find("import-passphrase").is_some());
    assert!(rt.find("import-overwrite").is_some());
    click(&mut rt, "import-browse");
    assert!(rt.state.message.contains("dosya seçici"));
    click(&mut rt, "cancel-modal");
    assert_eq!(rt.state.modal, Modal::None);

    let mut rt = runtime(1240.0);
    click(&mut rt, "add-account");
    assert_eq!(rt.state.modal, Modal::Add);
    assert!(rt.find("add-import-accounts").is_some());
    click(&mut rt, "add-import-accounts");
    assert_eq!(rt.state.modal, Modal::Import);
    click(&mut rt, "cancel-modal");
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn export_validates_passphrase_and_clears_secrets_on_close_and_submit() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "settings");
    click(&mut rt, "export-accounts");
    assert_eq!(rt.state.modal, Modal::Export);

    // Boş dosya yolu reddedilir ve modal açık kalır.
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::Export);
    assert!(rt.state.error);
    assert!(rt.state.message.contains("boş olamaz"));

    // Kısa parola reddedilir ve modal açık kalır.
    rt.update(|s, tx| {
        s.transfer_path = rune::TextEdit::new("C:\\temp\\accounts.aio.json");
        s.passphrase = rune::TextEdit::new("kisa").secure();
        s.passphrase_confirm = rune::TextEdit::new("kisa").secure();
        tx.instant();
    });
    rt.frame(0.0);
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::Export);
    assert!(rt.state.error);
    assert!(rt.state.message.contains("8 karakter"));

    // Eşleşmeyen parola onayı reddedilir ve modal açık kalır.
    rt.update(|s, tx| {
        s.passphrase = rune::TextEdit::new("uzun-parola-1").secure();
        s.passphrase_confirm = rune::TextEdit::new("uzun-parola-2").secure();
        tx.instant();
    });
    rt.frame(0.0);
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::Export);
    assert!(rt.state.error);
    assert!(rt.state.message.contains("eşleşmiyor"));

    // Modal kapatıldığında parolalar temizlenir.
    click(&mut rt, "cancel-modal");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.passphrase.text.is_empty());
    assert!(rt.state.passphrase_confirm.text.is_empty());

    // Geçerli gönderimde modal kapanır, parolalar temizlenir ve demo mesajı gösterilir.
    click(&mut rt, "settings");
    click(&mut rt, "export-accounts");
    rt.update(|s, tx| {
        s.transfer_path = rune::TextEdit::new("C:\\temp\\accounts.aio.json");
        s.passphrase = rune::TextEdit::new("guclu-parola-123").secure();
        s.passphrase_confirm = rune::TextEdit::new("guclu-parola-123").secure();
        tx.instant();
    });
    rt.frame(0.0);
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(!rt.state.error);
    assert!(rt.state.passphrase.text.is_empty());
    assert!(rt.state.passphrase_confirm.text.is_empty());
    assert!(
        rt.state
            .message
            .contains("Demo görünümünde dışa/içe aktarma")
    );
}

#[test]
fn import_validates_inputs_and_clears_secret_on_submit() {
    let mut rt = runtime(1240.0);
    click(&mut rt, "settings");
    click(&mut rt, "import-accounts");
    assert_eq!(rt.state.modal, Modal::Import);

    // Boş dosya yolu reddedilir.
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::Import);
    assert!(rt.state.error);

    // Boş parola reddedilir.
    rt.update(|s, tx| {
        s.transfer_path = rune::TextEdit::new("C:\\temp\\accounts.aio.json");
        tx.instant();
    });
    rt.frame(0.0);
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::Import);
    assert!(rt.state.error);

    // Geçerli gönderim demo mesajı gösterir ve parolayı temizler.
    rt.update(|s, tx| {
        s.passphrase = rune::TextEdit::new("guclu-parola-123").secure();
        tx.instant();
    });
    rt.frame(0.0);
    click(&mut rt, "import-overwrite");
    assert!(rt.state.transfer_overwrite);
    click(&mut rt, "confirm-modal");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(!rt.state.error);
    assert!(rt.state.passphrase.text.is_empty());
    assert!(
        rt.state
            .message
            .contains("Demo görünümünde dışa/içe aktarma")
    );
}

#[test]
fn refresh_buttons_dispatch_directly_while_antigravity_is_running() {
    let mut rt = runtime(1240.0);
    rt.update(|s, tx| {
        s.snapshot.app.running = true;
        tx.instant();
    });
    rt.frame(0.0);

    // Canlı olmayan hesapta refresh-one doğrudan çalışır, modal açmaz.
    select_account(&mut rt, "studio");
    click(&mut rt, "refresh-one");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.message.contains("Demo"));

    // refresh-all da modal açmadan doğrudan çalışır.
    rt.state.message.clear();
    click(&mut rt, "refresh-all");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.message.contains("Demo"));

    // Ayarlar iletişim kutusunda güncel otomatik yenileme etiketi görünür.
    click(&mut rt, "settings");
    assert_eq!(rt.state.modal, Modal::Settings);
    let elements = rt.elements();
    let texts: Vec<_> = elements
        .iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text.as_deref())
        .collect();
    assert!(texts.contains(&"Tüm hesapları otomatik yenile"));
    assert!(!texts.contains(&"Antigravity kapalıyken tümünü yenile"));
}
