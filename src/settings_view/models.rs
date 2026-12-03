//! Printer models: every known model, its support tier, and the one new designs use.

use super::*;

pub(super) fn default_model(s: &Studio) -> Model {
    printers::named(&s.prefs.settings.printer_model).unwrap_or_else(printers::default_model)
}

pub(super) fn model_words(m: &Model) -> String {
    if !m.has_geometry() {
        return crate::i18n::names::tier(m).into();
    }
    if m.direction.sideways() {
        t!(
            "settings.models.geometry_sideways",
            dpi = m.dpi,
            dots = m.head_dots,
            width = fmt_len(m.head_mm()),
            unit = unit(),
            min = m.density_min,
            max = m.density_max
        )
    } else {
        t!(
            "settings.models.geometry_top_first",
            dpi = m.dpi,
            dots = m.head_dots,
            width = fmt_len(m.head_mm()),
            unit = unit(),
            min = m.density_min,
            max = m.density_max
        )
    }
}

pub(super) fn models_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    // Names read "B21 Pro"; someone may still type the identifier "B21_PRO".
    let q = s.f.model_query.text.trim().to_lowercase().replace('_', " ");
    let all = printers::all();
    let count = |t: Tier| all.iter().filter(|m| m.tier == t).count();
    let mut out = vec![
        note(
            p,
            "evidence",
            t!("settings.models.evidence"),
            Some(Tone::Warn),
        ),
        toggle(
            p,
            "experimental",
            t!("settings.models.experimental.title"),
            t!("settings.models.experimental.detail"),
            st.experimental,
            |s, v| s.experimental = v,
        ),
        crate::ui_widgets::search_box(
            p,
            "models-query",
            &s.f.model_query,
            t!("settings.models.search_label"),
            t!("settings.models.search_placeholder"),
            |s| &mut s.f.model_query,
        ),
    ];
    for (tier, title, key) in [
        (
            Tier::Supported,
            t!("settings.models.tier.supported"),
            "tier-supported",
        ),
        (
            Tier::Experimental,
            t!("settings.models.tier.experimental"),
            "tier-experimental",
        ),
        (
            Tier::Unsupported,
            t!("settings.models.tier.unsupported"),
            "tier-unsupported",
        ),
        (
            Tier::Ambiguous,
            t!("settings.models.tier.ambiguous"),
            "tier-ambiguous",
        ),
    ] {
        let mut rows = Vec::new();
        for m in all.iter().filter(|m| m.tier == tier) {
            if !q.is_empty()
                && !peelwell::printers::display_name(m.name)
                    .to_lowercase()
                    .contains(&q)
            {
                continue;
            }
            let model = *m;
            let default = st.printer_model == m.name;
            let mut item = row()
                .key(format!("model-{}", m.name.to_lowercase()))
                .w_full()
                .gap(16.0)
                .py(6.0)
                .center_y()
                .child(
                    col()
                        .key("words")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(peelwell::printers::display_name(m.name))
                                .key("name")
                                .font(ty::BODY_BOLD)
                                .color(p.ink),
                        )
                        .child(
                            text(model_words(m))
                                .key("detail")
                                .font(ty::SMALL)
                                .color(p.ink2)
                                .wrap(),
                        ),
                );
            // One fixed trailing slot, so every row's action lines up whatever it says.
            let slot = row().key("action").w(120.0).justify_end().center_y();
            let action = if default {
                slot.child(
                    row()
                        .key("default")
                        .role("status")
                        .label(t!("settings.models.default_status"))
                        .gap(4.0)
                        .center_y()
                        .child(
                            rune::icon(&icons::CHECK, 16.0)
                                .key("tick")
                                .color(p.ok)
                                .a11y_hidden(),
                        )
                        .child(
                            text(t!("settings.models.default_tag"))
                                .key("tag")
                                .font(ty::LABEL)
                                .color(p.ink)
                                .a11y_hidden(),
                        ),
                )
            } else if m.printable(st.experimental) {
                slot.child(
                    button(
                        p,
                        "use",
                        t!("settings.models.use"),
                        Kind::Secondary,
                        true,
                        move |s, _| {
                            s.change_settings(|p| p.choose_model(model));
                            after_change(s);
                        },
                    )
                    .label(t!(
                        "settings.models.use_label",
                        printer = peelwell::printers::display_name(m.name)
                    ))
                    .help(t!("settings.models.use_help")),
                )
            } else if m.tier == Tier::Experimental {
                slot.child(
                    text(t!("settings.models.needs_experimental"))
                        .key("why")
                        .font(ty::SMALL)
                        .color(p.ink3)
                        .wrap(),
                )
            } else {
                slot
            };
            item = item.child(action);
            rows.push(item);
        }
        let total = count(tier);
        if rows.is_empty() {
            if q.is_empty() {
                continue;
            }
            rows.push(
                text(t!("settings.models.no_match"))
                    .key("none")
                    .font(ty::SMALL)
                    .color(p.ink3),
            );
        }
        let detail = match tier {
            Tier::Supported => t!("settings.models.detail.supported"),
            Tier::Experimental if st.experimental => {
                t!("settings.models.detail.experimental_allowed")
            }
            Tier::Experimental => t!("settings.models.detail.experimental_hidden"),
            Tier::Unsupported => t!("settings.models.detail.unsupported"),
            Tier::Ambiguous => t!("settings.models.detail.ambiguous"),
        };
        let mut children = vec![
            text(detail)
                .key("detail")
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
        ];
        children.extend(rows);
        out.push(group(
            p,
            key,
            &t!(
                "settings.models.group_title",
                tier = title,
                total = crate::i18n::count(total)
            ),
            children,
        ));
    }
    out
}
