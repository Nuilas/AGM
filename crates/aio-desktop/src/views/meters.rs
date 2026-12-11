use rune::{El, el};
use rune_kit::Kit;

pub fn valid(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

pub fn percent(value: Option<f64>) -> String {
    aio_core::util::format_percent(valid(value).map(|v| v * 100.0)).replace('.', ",")
}

pub fn compact(value: Option<f64>) -> String {
    match valid(value) {
        None => "—".into(),
        Some(0.0) => "0%".into(),
        Some(1.0) => "100%".into(),
        Some(v) if v < 0.01 => "<1%".into(),
        Some(v) if v > 0.99 => ">99%".into(),
        Some(v) => format!("{:.1}%", (v * 1000.0).floor() / 10.0)
            .replace(".0%", "%")
            .replace('.', ","),
    }
}

pub fn bar(value: Option<f64>, k: &Kit) -> El {
    let mut track = el()
        .w_full()
        .h(5.0)
        .radius(2.5)
        .fill(k.c.page.mix(k.c.text_muted, 0.16));
    if let Some(value) = valid(value).filter(|v| *v > 0.0) {
        let fill = if value < 0.20 {
            k.c.danger.icon
        } else if value < 0.50 {
            k.c.warning.icon
        } else {
            k.c.success.icon
        };
        track = track.child(el().w_frac(value as f32).h_full().radius(2.5).fill(fill));
    }
    track.a11y_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_values_never_turn_partials_into_empty_or_full() {
        assert_eq!(compact(Some(0.0)), "0%");
        assert_eq!(compact(Some(1.0)), "100%");
        assert_eq!(compact(Some(0.00001)), "<1%");
        assert_eq!(compact(Some(0.99998707)), ">99%");
        assert_eq!(compact(Some(0.135)), "13,5%");
        assert_eq!(compact(None), "—");
    }

    #[test]
    fn invalid_values_remain_unknown() {
        for value in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            assert_eq!(valid(Some(value)), None);
            assert_eq!(compact(Some(value)), "—");
        }
    }

    #[test]
    fn precise_values_remain_available_for_accessibility_and_help() {
        assert_eq!(percent(Some(0.99998707)), "99,9987%");
        assert_eq!(percent(Some(0.00000001)), "<0,0001%");
        assert_eq!(percent(None), "—");
    }
}
