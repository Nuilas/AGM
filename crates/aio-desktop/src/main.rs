#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod demo;
mod file_dialog;
mod input;
mod material;
mod quota_display;
mod tray;
mod views;

#[cfg(test)]
mod ui_tests;

pub const WINDOW_SIZE: (f32, f32) = (620.0, 640.0);

fn main() {
    let app = rune::App::new(rune::AppSpec {
        min_size: Some(WINDOW_SIZE),
        families: (
            "Segoe UI Variable Text, Segoe UI, Inter",
            "Cascadia Mono, Consolas, ui-monospace",
        ),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(input::on_key),
        scenes: &[
            ("dashboard", demo::dashboard),
            ("overview", demo::overview),
            ("empty", demo::empty),
            ("settings", demo::settings),
            ("error", demo::error),
        ],
        ..rune::AppSpec::new("Antigravity Manager", WINDOW_SIZE, app::init, views::view)
    })
    .on_focus(|s, focused, tx| {
        if !focused && !s.demo && !s.file_dialog_open {
            tray::note_focus_lost();
            tx.close_window();
        }
    })
    .on_close(|s, tx| s.on_window_closed(tx))
    .on_quit(|s, _| s.shutdown());
    let app = material::configure(app);
    let tray = tray::install(app.handle());
    let app = if tray.is_some() {
        app.keep_running().release_gpu_when_closed()
    } else {
        app
    };
    app.run();
    let _ = tray;
}
