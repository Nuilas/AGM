use super::*;

#[test]
fn two_limit_windows_fit_cleanly_in_detail_without_duplicate_summary() {
    let (width, height) = crate::WINDOW_SIZE;
    let rt = runtime_size(width, height);
    let rows: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.role == "group"
                && e.key.as_deref().is_some_and(|k| k.starts_with("quota-"))
        })
        .collect();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_fully_visible(row, width, height);
    }
    assert_disjoint(rows[0].rect, rows[1].rect);
    assert!(rt.find("model-summary").is_none());
    assert!(rt.find("family-claude").is_none());
}

#[test]
fn overview_cards_are_spacious_and_disjoint() {
    let (width, height) = crate::WINDOW_SIZE;
    let mut rt = runtime_size(width, height);
    rt.update(|s, tx| {
        let base = s.snapshot.accounts[0].clone();
        s.snapshot.accounts = (0..5)
            .map(|i| {
                let mut a = base.clone();
                a.profile.name = format!("acc-{i}");
                a.profile.label = format!("Hesap {i}");
                a.profile.email = format!("hesap{i}@example.com");
                a.profile.primary = false;
                a.active = i == 0;
                a
            })
            .collect();
        s.snapshot.active = Some("acc-0".into());
        s.snapshot.primary = None;
        s.snapshot.live.known_profile = Some("acc-0".into());
        s.overview = true;
        tx.instant();
    });
    rt.frame(0.0);
    let footer = visible_rect(&rt, "status-bar", width, height);
    let cards: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("overview-account-"))
        })
        .collect();
    assert_eq!(cards.len(), 5);
    for pair in cards.windows(2) {
        assert_disjoint(pair[0].rect, pair[1].rect);
    }
    for card in &cards {
        assert_fully_visible(card, width, height);
        assert_disjoint(card.rect, footer);
    }
}

#[test]
fn account_options_are_collapsed_per_profile_and_keep_confirmations() {
    let mut rt = runtime(640.0);
    assert!(rt.find("rename").is_none());
    assert!(rt.find("delete").is_none());
    click(&mut rt, "account-options");
    assert!(rt.find("rename").is_some());
    assert!(rt.find("delete").is_some());
    let tree = rt.accessibility_json();
    assert!(
        a11y_node(&tree, "key", "account-options").unwrap()["states"]
            .as_array()
            .unwrap()
            .contains(&Value::from("expanded"))
    );
    click(&mut rt, "rename");
    assert_eq!(rt.state.modal, Modal::Rename("main".into()));
    rt.update(|s, tx| {
        s.close_modal();
        tx.instant();
    });
    rt.frame(0.0);
    select_account(&mut rt, "studio");
    assert!(rt.find("rename").is_none());
    click(&mut rt, "account-options");
    click(&mut rt, "delete");
    assert_eq!(rt.state.modal, Modal::Delete("studio".into()));
    assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
}

#[test]
fn missing_reset_time_is_not_formatted_as_a_countdown() {
    let mut rt = runtime(640.0);
    rt.update(|s, tx| {
        let quota = s.snapshot.accounts[0].quota.as_mut().unwrap();
        for window in &mut quota.windows {
            window.reset_at = None;
        }
        for group in &mut quota.groups {
            group.reset_at = None;
        }
        tx.instant();
    });
    rt.frame(0.0);
    let texts: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect();
    assert_eq!(
        texts
            .iter()
            .filter(|t| t.as_str() == "Yenilenme bildirilmedi")
            .count(),
        2
    );
    assert!(!texts.iter().any(|t| t.contains("Bildirilmedi sonra")));
}

fn visible_rect(rt: &Runtime<app::Model>, key: &str, width: f32, height: f32) -> [f32; 4] {
    let element = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("Öğe yok: {key}"));
    assert_fully_visible(&element, width, height);
    element.rect
}

fn assert_fully_visible(element: &rune::ElementInfo, width: f32, height: f32) {
    let [x, y, w, h] = element.rect;
    assert!(
        w > 0.0 && h > 0.0 && element.opacity > 0.0,
        "Görünmeyen öğe: {element:?}"
    );
    assert!(
        x >= -0.5 && y >= -0.5 && x + w <= width + 0.5 && y + h <= height + 0.5,
        "Pencere dışına taşan öğe ({width}×{height}): {element:?}"
    );
    assert!(
        element.visible[2] >= w - 0.5 && element.visible[3] >= h - 0.5,
        "Kırpılan öğe ({width}×{height}): {element:?}"
    );
}

fn assert_disjoint(a: [f32; 4], b: [f32; 4]) {
    let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    assert!(
        overlap_x <= 0.5 || overlap_y <= 0.5,
        "Çakışan öğeler: {a:?}, {b:?}"
    );
}

#[test]
fn header_actions_and_navigation_stay_visible_at_supported_sizes() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        for theme in ["dark", "light"] {
            for account in ["main", "studio", "research"] {
                rt.update(move |s, tx| {
                    s.snapshot.settings.theme = theme.into();
                    s.selected = Some(account.into());
                    tx.instant();
                });
                rt.frame(0.0);
                rt.frame(1.0 / 60.0);
                let title = &rt
                    .state
                    .snapshot
                    .accounts
                    .iter()
                    .find(|a| a.profile.name == account)
                    .unwrap()
                    .profile
                    .label;
                let heading = rt
                    .elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.text.as_deref() == Some(title.as_str()))
                    .expect("Hesap başlığı görünmeli.");
                assert_fully_visible(&heading, width, height);
                let refresh = visible_rect(&rt, "refresh-one", width, height);
                assert_disjoint(heading.rect, refresh);
                if account != "main" {
                    let switch = visible_rect(&rt, "switch-account", width, height);
                    assert_disjoint(heading.rect, switch);
                    assert_disjoint(switch, refresh);
                }
                for key in [
                    "home",
                    "add-account",
                    "settings",
                    "toggle-app",
                    "refresh-all",
                ] {
                    visible_rect(&rt, key, width, height);
                }
            }
        }
    }
}

#[test]
fn long_account_identity_stays_above_the_action_row() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        rt.update(|s, tx| {
            s.selected = Some("studio".into());
            let profile = &mut s.snapshot.accounts[1].profile;
            profile.label = "Uzun adlandırılmış araştırma ve geliştirme hesabı".into();
            profile.email = "arastirma.gelistirme.ekibi.uzun.hesap@example.com".into();
            tx.instant();
        });
        rt.frame(0.0);
        let title = visible_rect(&rt, "account-heading", width, height);
        let meta = visible_rect(&rt, "account-meta", width, height);
        let actions = visible_rect(&rt, "account-actions", width, height);
        assert!(title[1] + title[3] <= meta[1] + 0.5);
        assert!(meta[1] + meta[3] + 8.0 <= actions[1] + 0.5);
        assert_disjoint(actions, title);
        assert_disjoint(actions, meta);
        assert_disjoint(
            visible_rect(&rt, "switch-account", width, height),
            visible_rect(&rt, "refresh-one", width, height),
        );
    }
}

#[test]
fn quota_rows_and_options_do_not_cover_the_persistent_footer() {
    let (width, height) = crate::WINDOW_SIZE;
    let mut rt = runtime_size(width, height);
    select_account(&mut rt, "studio");
    let footer = visible_rect(&rt, "status-bar", width, height);
    let options = visible_rect(&rt, "account-options", width, height);
    assert_disjoint(options, footer);
    let rows: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("quota-")))
        .collect();
    for pair in rows.windows(2) {
        assert_disjoint(pair[0].rect, pair[1].rect);
    }
    for row in rows {
        assert_fully_visible(&row, width, height);
        assert_disjoint(row.rect, footer);
        assert_disjoint(row.rect, options);
    }
}

#[test]
fn rapid_navigation_keeps_the_switch_target_separate_and_current() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        let live = rt.state.snapshot.live.email.clone();
        for account in ["studio", "main", "research", "studio", "main", "research"] {
            select_account(&mut rt, account);
            assert_eq!(rt.state.selected.as_deref(), Some(account));
            if account != "main" {
                let switch = visible_rect(&rt, "switch-account", width, height);
                let refresh = visible_rect(&rt, "refresh-one", width, height);
                assert_disjoint(switch, refresh);
            }
        }
        click(&mut rt, "switch-account");
        assert_eq!(rt.state.modal, Modal::Switch("research".into()));
        assert_eq!(rt.state.snapshot.active.as_deref(), Some("main"));
        assert_eq!(rt.state.snapshot.live.email, live);
        assert!(rt.state.demo);
    }
}

#[test]
fn status_messages_remain_visible_and_announced_while_refreshing_or_in_error() {
    for (width, height) in WINDOW_SIZES {
        let mut rt = runtime_size(width, height);
        for refreshing in [false, true] {
            rt.update(move |s, tx| {
                s.message = "Kota yenilenemedi; son bilinen değerler gösteriliyor.".into();
                s.error = !refreshing;
                s.snapshot.refresh.running = refreshing;
                s.snapshot.refresh.done = 1;
                s.snapshot.refresh.total = 3;
                s.snapshot.refresh.current = Some("studio".into());
                tx.instant();
            });
            rt.frame(0.0);
            let expected = if refreshing {
                "Kota taranıyor: 1 / 3 · studio"
            } else {
                "Kota yenilenemedi; son bilinen değerler gösteriliyor."
            };
            let status = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.role == "status")
                .expect("Durum öğesi olmalı.");
            assert_eq!(status.text.as_deref(), Some(expected));
            assert_fully_visible(&status, width, height);
            assert_disjoint(status.rect, visible_rect(&rt, "refresh-all", width, height));
            let tree = rt.accessibility_json();
            let accessible = a11y_node(&tree, "role", "status").unwrap();
            assert_eq!(accessible["name"], expected);
            assert!(
                accessible["states"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::from("live-polite"))
            );
        }
    }
}

#[test]
fn dialogs_stay_inside_the_smallest_supported_window() {
    let (width, height) = crate::WINDOW_SIZE;
    for modal in [
        Modal::Settings,
        Modal::Add,
        Modal::Export,
        Modal::Import,
        Modal::Switch("studio".into()),
    ] {
        let mut rt = runtime_size(width, height);
        rt.update(move |s, tx| {
            s.open(modal);
            tx.instant();
        });
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let rect = rt
            .presented("main-modal-dialog")
            .expect("Modal açılmalı.")
            .0;
        assert!(
            rect[0] >= 0.0 && rect[0] + rect[2] <= width,
            "Modal yatay taşıyor: {rect:?}"
        );
        assert!(
            rect[1] >= 0.0 && rect[1] + rect[3] <= height,
            "Modal dikey taşıyor: {rect:?}"
        );
    }
}
