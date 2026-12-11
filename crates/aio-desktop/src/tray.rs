use crate::app::Model;
use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const SHOW: &str = "show";
const EXIT: &str = "exit";
const ICON_SIZE: u32 = 32;

static EPOCH: OnceLock<Instant> = OnceLock::new();
static FOCUS_LOST_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

pub fn note_focus_lost() {
    FOCUS_LOST_MS.store(now_ms(), Ordering::Release);
}

fn focus_lost_within(window: Duration) -> bool {
    let last = FOCUS_LOST_MS.load(Ordering::Acquire);
    last != 0 && now_ms().saturating_sub(last) <= window.as_millis() as u64
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Toggle,
    Show,
    Exit,
}

fn action(event: TrayEvent) -> Option<Action> {
    match event {
        TrayEvent::Activate { .. } => Some(Action::Toggle),
        TrayEvent::Menu(id) if id == SHOW => Some(Action::Show),
        TrayEvent::Menu(id) if id == EXIT => Some(Action::Exit),
        _ => None,
    }
}

fn menu() -> Vec<TrayItem> {
    vec![
        TrayItem::action(SHOW, "Göster"),
        TrayItem::Separator,
        TrayItem::action(EXIT, "Çıkış"),
    ]
}

fn icon_pixels() -> Vec<u8> {
    const GLYPH: [&[u8; 8]; 10] = [
        b"   ##   ",
        b"  ####  ",
        b" ##  ## ",
        b" ##  ## ",
        b" ##  ## ",
        b" ###### ",
        b" ##  ## ",
        b" ##  ## ",
        b" ##  ## ",
        b" ##  ## ",
    ];
    let mut pixels = Vec::with_capacity((ICON_SIZE * ICON_SIZE * 4) as usize);
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let dx = x.abs_diff(x.clamp(6, 25));
            let dy = y.abs_diff(y.clamp(6, 25));
            let pixel = if dx * dx + dy * dy > 36 {
                [0, 0, 0, 0]
            } else if (8..24).contains(&x)
                && (6..26).contains(&y)
                && GLYPH[((y - 6) / 2) as usize][((x - 8) / 2) as usize] == b'#'
            {
                [255, 255, 255, 255]
            } else {
                [42, 120, 214, 255]
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    pixels
}

pub fn install(handle: AppHandle<Model>) -> Option<Tray> {
    // Linux'ta host yokken de Tray::new başarılıdır; erişilemez pencere gizlenmemeli.
    if !cfg!(target_os = "windows") || rune::is_headless() {
        return None;
    }
    let spec = TraySpec::new(
        "antigravity-manager",
        "Antigravity Manager",
        TrayIcon::rgba(ICON_SIZE, ICON_SIZE, icon_pixels()),
    )
    .tooltip("Antigravity Manager")
    .menu(menu());
    match Tray::new(spec, move |event| match action(event) {
        Some(Action::Toggle) => {
            if handle.is_visible() {
                handle.close();
            } else if !focus_lost_within(Duration::from_millis(250)) {
                open_flyout(&handle);
            }
        }
        Some(Action::Show) => open_flyout(&handle),
        Some(Action::Exit) => handle.quit(),
        None => {}
    }) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!(
                "Sistem tepsisi başlatılamadı; pencereyi kapatmak uygulamadan çıkar: {error}"
            );
            None
        }
    }
}

fn open_flyout(handle: &AppHandle<Model>) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::{
            System::Threading::GetCurrentProcessId,
            UI::WindowsAndMessaging::AllowSetForegroundWindow,
        };
        AllowSetForegroundWindow(GetCurrentProcessId());
    }
    handle.open();
    handle.focus();
    handle.update(|s, tx| {
        s.material.place_and_activate();
        tx.instant();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_and_show_menu_restore_the_window() {
        assert_eq!(
            action(TrayEvent::Activate { token: None }),
            Some(Action::Toggle)
        );
        assert_eq!(
            action(TrayEvent::Activate {
                token: Some("activation-token".into()),
            }),
            Some(Action::Toggle)
        );
        assert_eq!(action(TrayEvent::Menu(SHOW.into())), Some(Action::Show));
    }

    #[test]
    fn only_the_explicit_exit_item_quits() {
        assert_eq!(action(TrayEvent::Menu(EXIT.into())), Some(Action::Exit));
        assert_eq!(action(TrayEvent::Menu("unknown".into())), None);
        assert_eq!(action(TrayEvent::Menu(String::new())), None);
    }

    #[test]
    fn menu_has_enabled_show_and_exit_with_a_separator() {
        assert_eq!(
            menu(),
            vec![
                TrayItem::Action {
                    id: SHOW.into(),
                    label: "Göster".into(),
                    enabled: true,
                },
                TrayItem::Separator,
                TrayItem::Action {
                    id: EXIT.into(),
                    label: "Çıkış".into(),
                    enabled: true,
                },
            ]
        );
    }

    #[test]
    fn icon_is_bounded_rgba_with_a_visible_mark() {
        let pixels = icon_pixels();
        assert_eq!(pixels.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(&pixels[..4], &[0, 0, 0, 0]);
        let (pixels, remainder) = pixels.as_chunks::<4>();
        assert!(remainder.is_empty());
        assert!(pixels.contains(&[42, 120, 214, 255]));
        assert!(pixels.contains(&[255, 255, 255, 255]));
        assert!(pixels.iter().all(|p| p[3] == 0 || p[3] == 255));
    }

    #[test]
    fn recent_focus_loss_is_detected_for_tray_toggle_debounce() {
        FOCUS_LOST_MS.store(0, Ordering::Relaxed);
        assert!(!focus_lost_within(Duration::from_millis(250)));
        note_focus_lost();
        assert!(focus_lost_within(Duration::from_millis(250)));
    }
}
