use crate::app::{Command, Modal, Model};
use rune::{Key, KeyEvent, TextEdit, Tx};

pub fn on_key(s: &mut Model, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.modal != Modal::None {
        return false;
    }
    if event.key == Key::Escape {
        if !s.search.text.is_empty() {
            s.search = TextEdit::new("");
            return true;
        }
        if !s.demo {
            crate::tray::note_focus_lost();
            tx.close_window();
            return true;
        }
    }
    if s.locked()
        || event.mods.cmd
        || event.mods.ctrl
        || event.mods.alt
        || event.mods.logo
        || tx.focused().is_some()
    {
        return false;
    }
    match &event.key {
        Key::Text(value) if value == "/" => {
            s.overview = true;
            s.search.focused = true;
            true
        }
        Key::Text(value) if value.eq_ignore_ascii_case("r") => {
            s.dispatch(Command::RefreshAll);
            true
        }
        Key::Text(value) if value.eq_ignore_ascii_case("n") => {
            s.open(Modal::Add);
            true
        }
        _ => false,
    }
}
