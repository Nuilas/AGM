use rune::{App, WindowHandle};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Material {
    window: Option<WindowHandle>,
    checked: Option<Instant>,
    theme: String,
    cleared_size: (i32, i32),
    demo: bool,
    pub enabled: bool,
}

impl Material {
    pub fn attach(&mut self, window: WindowHandle, theme: &str, demo: bool) {
        install_frameless_flyout(&window, !demo);
        self.window = Some(window);
        self.checked = None;
        self.cleared_size = (0, 0);
        self.demo = demo;
        self.poll(theme);
        if !demo {
            self.place_and_activate();
        }
    }

    pub fn place_and_activate(&self) {
        if let Some(window) = &self.window {
            place_near_tray(window, !self.demo);
        }
    }

    pub fn attached(&self) -> bool {
        self.window.is_some()
    }

    pub fn detach(&mut self) {
        self.window = None;
        self.checked = None;
        self.cleared_size = (0, 0);
    }

    /// Native malzeme kendi tintini taşır; UI yalnız kabuk rengini ekler.
    /// Opak fallback, metinler dahil bütün pencerenin opacity'sini değiştirmez.
    pub fn surface_alpha(&self, dark: bool) -> f32 {
        if !self.enabled {
            1.0
        } else if dark {
            0.10
        } else {
            0.16
        }
    }

    pub fn poll(&mut self, theme: &str) -> bool {
        let Some(window) = &self.window else {
            return false;
        };
        if self.theme == theme
            && self
                .checked
                .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
        {
            if self.enabled {
                ensure_client_gdi_cleared(window, &mut self.cleared_size);
            }
            return false;
        }
        self.checked = Some(Instant::now());
        self.theme = theme.into();
        let enabled = apply(window, theme);
        let changed = self.enabled != enabled;
        self.enabled = enabled;
        if enabled {
            self.cleared_size = (0, 0);
            ensure_client_gdi_cleared(window, &mut self.cleared_size);
        }
        changed
    }
}

pub fn configure(app: App<crate::app::Model>) -> App<crate::app::Model> {
    if !cfg!(target_os = "windows") {
        return app;
    }
    let demo = rune::is_headless()
        || std::env::var_os("AIO_DEMO").is_some()
        || std::env::args().any(|a| a == "--demo");
    let handle = app.handle();
    app.window_options(rune::WindowOptions {
        transparent: !opted_out(),
        borderless: true,
        resizable: false,
        position: if demo {
            None
        } else {
            initial_tray_position(crate::WINDOW_SIZE)
        },
        min_size: Some(crate::WINDOW_SIZE),
        max_size: Some(crate::WINDOW_SIZE),
        ..Default::default()
    })
    .on_window(move |window| {
        let window = window.clone();
        handle.update(move |s, tx| {
            s.on_window_attached(window, tx);
        });
    })
}

/// `AIO_MATERIAL=off|none|0|false`, başlangıçta saydam pencere yüzeyini kapatır.
pub fn opted_out() -> bool {
    std::env::var("AIO_MATERIAL").is_ok_and(|value| opt_out(Some(&value)))
}

fn opt_out(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "off" | "none" | "0" | "false"
        )
    })
}

#[cfg(any(target_os = "windows", test))]
fn effects_allowed(remote: bool, high_contrast: bool, advanced: Option<bool>) -> bool {
    !remote && !high_contrast && advanced == Some(true)
}

#[cfg(any(target_os = "windows", test))]
fn material_allowed(
    remote: bool,
    high_contrast: bool,
    advanced: Option<bool>,
    opt_out: bool,
) -> bool {
    !opt_out && effects_allowed(remote, high_contrast, advanced)
}

#[cfg(target_os = "windows")]
fn ensure_client_gdi_cleared(window: &WindowHandle, cleared_size: &mut (i32, i32)) {
    use rune::raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{BLACKNESS, GetDC, PatBlt, ReleaseDC},
        UI::WindowsAndMessaging::{GetClientRect, IsWindowVisible},
    };
    let _ = window.with_raw_handle(|handle| {
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return;
        };
        let hwnd = raw.hwnd.get() as HWND;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            if IsWindowVisible(hwnd) != 0
                && GetClientRect(hwnd, &mut rect) != 0
                && rect.right > 0
                && rect.bottom > 0
            {
                let size = (rect.right, rect.bottom);
                if *cleared_size != size {
                    let dc = GetDC(hwnd);
                    if !dc.is_null() {
                        PatBlt(dc, 0, 0, rect.right, rect.bottom, BLACKNESS);
                        ReleaseDC(hwnd, dc);
                        *cleared_size = size;
                    }
                }
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn ensure_client_gdi_cleared(_: &WindowHandle, _: &mut (i32, i32)) {}

#[cfg(target_os = "windows")]
fn tray_work_area(
    dpi_hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<(
    windows_sys::Win32::Foundation::RECT,
    windows_sys::Win32::Foundation::RECT,
    f32,
)> {
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
            MonitorFromWindow,
        },
        UI::{
            HiDpi::{GetDpiForSystem, GetDpiForWindow},
            WindowsAndMessaging::FindWindowW,
        },
    };
    unsafe {
        let tray_class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
        let tray_hwnd = FindWindowW(tray_class.as_ptr(), std::ptr::null());
        let monitor = if !tray_hwnd.is_null() {
            MonitorFromWindow(tray_hwnd, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let dpi = if !dpi_hwnd.is_null() {
            GetDpiForWindow(dpi_hwnd)
        } else if !tray_hwnd.is_null() {
            GetDpiForWindow(tray_hwnd)
        } else {
            GetDpiForSystem()
        };
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let work: RECT = info.rcWork;
        let mon: RECT = info.rcMonitor;
        Some((work, mon, scale))
    }
}

#[cfg(target_os = "windows")]
fn flyout_coords(
    work: windows_sys::Win32::Foundation::RECT,
    mon: windows_sys::Win32::Foundation::RECT,
    width: i32,
    height: i32,
    scale: f32,
) -> (i32, i32) {
    let margin = (12.0 * scale).round() as i32;
    let x = if work.left > mon.left {
        work.left + margin
    } else {
        work.right - width - margin
    };
    let y = if work.top > mon.top && work.bottom == mon.bottom {
        work.top + margin
    } else {
        work.bottom - height - margin
    };
    (x, y)
}

#[cfg(target_os = "windows")]
fn initial_tray_position(logical_size: (f32, f32)) -> Option<(i32, i32)> {
    let (work, mon, scale) = tray_work_area(std::ptr::null_mut())?;
    let width = (logical_size.0 * scale).round() as i32;
    let height = (logical_size.1 * scale).round() as i32;
    Some(flyout_coords(work, mon, width, height, scale))
}

#[cfg(not(target_os = "windows"))]
fn initial_tray_position(_: (f32, f32)) -> Option<(i32, i32)> {
    None
}

#[cfg(target_os = "windows")]
const FLYOUT_SUBCLASS_ID: usize = 0x4149_4f46;

#[cfg(target_os = "windows")]
unsafe extern "system" fn flyout_subclass(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    _: usize,
    data: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCDESTROY, WM_STYLECHANGING,
            WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
        },
    };
    unsafe {
        match message {
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(flyout_subclass), FLYOUT_SUBCLASS_ID);
            }
            WM_STYLECHANGING if lparam != 0 => {
                let style = &mut *(lparam as *mut STYLESTRUCT);
                if wparam == GWL_STYLE as usize {
                    style.styleNew &= !(WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
                    return 0;
                }
                if wparam == GWL_EXSTYLE as usize && data != 0 {
                    style.styleNew = (style.styleNew | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
                    return 0;
                }
            }
            WM_NCACTIVATE => return DefSubclassProc(hwnd, message, wparam, -1),
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

#[cfg(target_os = "windows")]
fn strip_hwnd_frame_controls(hwnd: windows_sys::Win32::Foundation::HWND, tool_window: bool) {
    use windows_sys::Win32::UI::{
        Controls::{
            SetWindowThemeAttribute, WTA_NONCLIENT, WTA_OPTIONS, WTNCA_NODRAWCAPTION,
            WTNCA_NODRAWICON, WTNCA_NOMIRRORHELP, WTNCA_NOSYSMENU,
        },
        WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW,
            SetWindowPos, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
            WS_SYSMENU,
        },
    };
    unsafe {
        let mask = WTNCA_NODRAWCAPTION | WTNCA_NODRAWICON | WTNCA_NOSYSMENU | WTNCA_NOMIRRORHELP;
        let options = WTA_OPTIONS {
            dwFlags: mask,
            dwMask: mask,
        };
        SetWindowThemeAttribute(
            hwnd,
            WTA_NONCLIENT,
            (&options as *const WTA_OPTIONS).cast(),
            std::mem::size_of::<WTA_OPTIONS>() as u32,
        );
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let next_style = style & !(WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
        let mut changed = false;
        if next_style != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, next_style as isize);
            changed = true;
        }
        if tool_window {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let next_ex = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
            if next_ex != ex {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as isize);
                changed = true;
            }
        }
        if changed {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn install_frameless_flyout(window: &WindowHandle, tool_window: bool) {
    use rune::raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::{Foundation::HWND, UI::Shell::SetWindowSubclass};
    let _ = window.with_raw_handle(|handle| {
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return;
        };
        let hwnd = raw.hwnd.get() as HWND;
        unsafe {
            SetWindowSubclass(
                hwnd,
                Some(flyout_subclass),
                FLYOUT_SUBCLASS_ID,
                usize::from(tool_window),
            );
        }
        strip_hwnd_frame_controls(hwnd, tool_window);
    });
}

#[cfg(not(target_os = "windows"))]
fn install_frameless_flyout(_: &WindowHandle, _: bool) {}

#[cfg(target_os = "windows")]
fn place_near_tray(window: &WindowHandle, activate: bool) {
    use rune::raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            GetWindowRect, HWND_TOP, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
            SetWindowPos,
        },
    };
    let _ = window.with_raw_handle(|handle| {
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return;
        };
        let hwnd = raw.hwnd.get() as HWND;
        strip_hwnd_frame_controls(hwnd, activate);
        unsafe {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) != 0
                && let Some((work, mon, scale)) = tray_work_area(hwnd)
            {
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                if width > 0 && height > 0 {
                    let (x, y) = flyout_coords(work, mon, width, height, scale);
                    SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        x,
                        y,
                        0,
                        0,
                        SWP_NOSIZE
                            | if activate {
                                0
                            } else {
                                SWP_NOZORDER | SWP_NOACTIVATE
                            },
                    );
                }
            }
            if activate {
                SetForegroundWindow(hwnd);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn place_near_tray(_: &WindowHandle, _: bool) {}

#[cfg(target_os = "windows")]
fn apply(window: &WindowHandle, theme: &str) -> bool {
    use rune::raw_window_handle::RawWindowHandle;
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    use windows_sys::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{
            DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_CAPTION_COLOR, DWMWA_COLOR_NONE,
            DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
            DwmSetWindowAttribute,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::MARGINS,
            WindowsAndMessaging::{
                GetSystemMetrics, SM_REMOTESESSION, SPI_GETHIGHCONTRAST, SystemParametersInfoW,
            },
        },
    };
    let settings = UISettings::new().ok();
    let advanced = settings
        .as_ref()
        .and_then(|s| s.AdvancedEffectsEnabled().ok());
    let system_dark = settings
        .as_ref()
        .and_then(|s| s.GetColorValue(UIColorType::Background).ok())
        .is_none_or(|c| u32::from(c.R) + u32::from(c.G) + u32::from(c.B) < 384);
    let dark = match theme {
        "light" => false,
        "dark" => true,
        _ => system_dark,
    };
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        dwFlags: 0,
        lpszDefaultScheme: std::ptr::null_mut(),
    };
    // Sistem bu yapının içine yazar; yapı çağrı boyunca geçerlidir.
    let high_contrast = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            std::ptr::from_mut(&mut contrast).cast(),
            0,
        ) == 0
            || contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    };
    let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    let allowed = material_allowed(remote, high_contrast, advanced, opted_out());
    window
        .with_raw_handle(|handle| {
            let RawWindowHandle::Win32(raw) = handle.as_raw() else {
                return false;
            };
            let hwnd = raw.hwnd.get() as HWND;
            strip_hwnd_frame_controls(hwnd, false);
            let margins = if allowed {
                MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                }
            } else {
                MARGINS {
                    cxLeftWidth: 0,
                    cxRightWidth: 0,
                    cyTopHeight: 0,
                    cyBottomHeight: 0,
                }
            };
            let backdrop = if allowed {
                DWMSBT_TRANSIENTWINDOW
            } else {
                DWMSBT_NONE
            };
            let corner_preference: i32 = DWMWCP_ROUND;
            let dark_mode: i32 = i32::from(dark);
            let caption: u32 = DWMWA_COLOR_NONE;
            // HWND yalnız bu callback boyunca geçerlidir; DWM değerleri çağrı içinde kopyalar.
            unsafe {
                let extended = DwmExtendFrameIntoClientArea(hwnd, &margins);
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    std::ptr::from_ref(&corner_preference).cast(),
                    size_of_val(&corner_preference) as u32,
                );
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    std::ptr::from_ref(&dark_mode).cast(),
                    size_of_val(&dark_mode) as u32,
                );
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_CAPTION_COLOR as u32,
                    std::ptr::from_ref(&caption).cast(),
                    size_of_val(&caption) as u32,
                );
                let result = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE as u32,
                    std::ptr::from_ref(&backdrop).cast(),
                    size_of_val(&backdrop) as u32,
                );
                allowed && extended >= 0 && result >= 0
            }
        })
        .unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
fn apply(_: &WindowHandle, _: &str) -> bool {
    false
}

/// Pencere kapandıktan sonra kullanılmayan bellek sayfalarını Windows çalışma kümesinden bırakır.
pub fn trim_working_set() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acrylic_requires_explicit_system_permission_and_a_local_standard_session() {
        assert!(effects_allowed(false, false, Some(true)));
        assert!(!effects_allowed(true, false, Some(true)));
        assert!(!effects_allowed(false, true, Some(true)));
        assert!(!effects_allowed(false, false, Some(false)));
        assert!(!effects_allowed(false, false, None));
    }

    #[test]
    fn the_user_opt_out_wins_over_every_system_signal() {
        assert!(material_allowed(false, false, Some(true), false));
        assert!(!material_allowed(false, false, Some(true), true));
        assert!(!material_allowed(true, false, Some(true), false));
        for value in ["off", " none ", "0", "FALSE"] {
            assert!(opt_out(Some(value)), "{value}");
        }
        for value in ["", "on", "auto", "1", "true"] {
            assert!(!opt_out(Some(value)), "{value}");
        }
        assert!(!opt_out(None));
    }

    #[test]
    fn headless_and_unattached_models_stay_opaque() {
        let mut material = Material::default();
        assert!(!material.attached());
        assert!(!material.poll("dark"));
        assert!(!material.enabled);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn flyout_coords_place_window_near_the_tray_edge() {
        use windows_sys::Win32::Foundation::RECT;
        let mon = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let bottom_bar = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        assert_eq!(
            flyout_coords(bottom_bar, mon, 400, 520, 1.0),
            (1920 - 400 - 12, 1032 - 520 - 12)
        );
        let left_bar = RECT {
            left: 64,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(
            flyout_coords(left_bar, mon, 400, 520, 1.0),
            (64 + 12, 1080 - 520 - 12)
        );
    }
}
