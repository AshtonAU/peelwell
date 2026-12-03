//! Features: switches for the parts of Peelwell someone may not use.

use super::*;

pub(super) fn features_page(s: &Studio, p: Pal) -> Vec<El> {
    let f = s.prefs.settings.features;
    vec![
        note(p, "features-note", t!("settings.features.note"), None),
        #[cfg(feature = "background-removal")]
        setting(
            p,
            "picture-background",
            t!("settings.features.picture_background.title"),
            t!("settings.features.picture_background.detail"),
            crate::background_view::controls(s, crate::background_view::Panel::Settings),
        ),
        toggle(
            p,
            "feature-order",
            t!("settings.features.order.title"),
            t!("settings.features.order.detail"),
            f.order,
            |s, v| s.features.order = v,
        ),
        toggle(
            p,
            "feature-history",
            t!("settings.features.history.title"),
            t!("settings.features.history.detail"),
            f.history,
            |s, v| s.features.history = v,
        ),
        toggle(
            p,
            "feature-assets",
            t!("settings.features.assets.title"),
            t!("settings.features.assets.detail"),
            f.assets,
            |s, v| s.features.assets = v,
        ),
        toggle(
            p,
            "feature-finishes",
            t!("settings.features.finishes.title"),
            t!("settings.features.finishes.detail"),
            f.finishes,
            |s, v| s.features.finishes = v,
        ),
        toggle(
            p,
            "feature-sample",
            t!("settings.features.sample_step.title"),
            t!("settings.features.sample_step.detail"),
            f.sample_step,
            |s, v| s.features.sample_step = v,
        ),
    ]
}
