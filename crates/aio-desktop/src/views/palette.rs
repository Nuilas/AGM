use super::hex;
use rune::TextStyle;
use rune_kit::{Elevation, Kit, Radius};

pub fn kit(dark: bool) -> Kit {
    let mut k = Kit::neutral(dark);
    let c = &mut k.c;
    c.page = hex(if dark { "#191c24" } else { "#f6f8fc" });
    c.bg_base = c.page;
    c.bg_deep = hex(if dark { "#12151c" } else { "#e8edf5" });
    c.layer_01 = hex(if dark { "#252a35" } else { "#ffffff" });
    c.layer_02 = hex(if dark { "#303746" } else { "#e3e9f3" });
    c.layer_03 = hex(if dark { "#3b4455" } else { "#d5deeb" });
    c.layer_04 = c.layer_03;
    c.bg_button_neutral = c.layer_01;
    c.text_base = hex(if dark { "#f3f5fa" } else { "#202631" });
    c.text_muted = hex(if dark { "#b9c1d2" } else { "#59647a" });
    c.text_faint = c.text_muted;
    c.bg_accent = hex(if dark { "#5b91e8" } else { "#3166b8" });
    c.text_accent = c.bg_accent;
    c.icon_base = c.text_base;
    c.icon_muted = c.text_muted;
    c.icon_faint = c.text_muted;
    c.icon_accent = c.bg_accent;
    c.border_muted = c.text_muted.alpha(if dark { 0.15 } else { 0.20 });
    c.border_base = c.text_muted.alpha(0.25);
    c.border_strong = c.text_muted.alpha(0.45);
    c.border_focus = c.bg_accent;
    c.hover = c.text_base.alpha(0.055);
    c.pressed = c.text_base.alpha(0.10);
    c.scrim = hex("#100d15").alpha(0.50);
    c.surface_base = c.layer_01;
    c.surface_weak = c.bg_deep;
    c.surface_hover = c.layer_02;
    c.surface_raised = c.layer_01;
    c.surface_raised_base = c.layer_01;
    c.surface_raised_hover = c.layer_02;
    c.surface_float = c.layer_01;
    c.surface_disabled = c.layer_02;
    c.border_weak = c.border_muted;
    c.border_hover = c.border_base;
    c.border_active = c.bg_accent;
    c.border_disabled = c.border_muted;
    c.text_strong = c.text_base;
    c.text_weak = c.text_muted;
    c.icon_weaker = c.text_muted;
    c.std_border = c.border_base;
    c.std_icon = c.icon_base;
    c.std_text = c.text_base;
    k.elevation = Elevation::default();
    k.radius = Radius {
        xs: 3.0,
        sm: 5.0,
        md: 6.0,
        lg: 8.0,
        xl: 12.0,
    };
    k.ty.ui = TextStyle::new(13.0, 400.0);
    k.ty.ui_medium = TextStyle::new(13.0, 550.0);
    k.ty.ui_compact = TextStyle::new(12.0, 400.0);
    k.ty.small = TextStyle::new(11.0, 400.0);
    k.ty.small_medium = TextStyle::new(11.0, 550.0);
    k
}
