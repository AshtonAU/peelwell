//! New labels and units: the size, finish and text a new design starts with, and saved sizes.

use super::*;

pub(super) fn apply_length(s: &mut Studio, width: bool) {
    let text = if width {
        &s.sf.width.text
    } else {
        &s.sf.height.text
    };
    let result = match parse_len(text) {
        None => Err(if unit() == "in" {
            t!("settings.labels.length_not_number_in").to_string()
        } else {
            t!("settings.labels.length_not_number_mm").to_string()
        }),
        Some(v) if !peelwell::units::label_side_ok(v) => Err(t!(
            "settings.labels.length_out_of_range",
            min = fmt_len(*peelwell::units::LABEL_MM.start()),
            max = fmt_len(*peelwell::units::LABEL_MM.end()),
            unit = unit()
        )),
        Some(v) => Ok(v),
    };
    match result {
        Ok(v) => {
            if width {
                s.sf.width_error = None;
                s.change_settings(|p| p.label.width_mm = v);
            } else {
                s.sf.height_error = None;
                s.change_settings(|p| p.label.height_mm = v);
            }
        }
        Err(e) if width => s.sf.width_error = Some(e),
        Err(e) => s.sf.height_error = Some(e),
    }
}

pub(super) fn apply_width(s: &mut Studio, _: &mut Tx) {
    apply_length(s, true);
}

pub(super) fn apply_height(s: &mut Studio, _: &mut Tx) {
    apply_length(s, false);
}

pub(super) fn apply_brand(s: &mut Studio, _: &mut Tx) {
    let text = s.sf.brand.text.clone();
    if text.trim().is_empty()
        || text.chars().count() > peelwell::units::LINE_CHARS
        || text.chars().any(char::is_control)
    {
        s.sf.brand_error = Some(t!("settings.labels.brand_invalid").into());
    } else {
        s.sf.brand_error = None;
        s.change_settings(|p| p.label.brand = text);
    }
}

pub(super) fn apply_quantity(s: &mut Studio, _: &mut Tx) {
    match peelwell::units::parse_count(&s.sf.quantity.text) {
        Some(q) if peelwell::units::QUANTITY.contains(&q) => {
            s.sf.quantity_error = None;
            s.change_settings(|p| p.label.quantity = q);
        }
        _ => {
            s.sf.quantity_error = Some(t!(
                "settings.labels.quantity_invalid",
                min = crate::i18n::count(*peelwell::units::QUANTITY.start()),
                max = crate::i18n::count(*peelwell::units::QUANTITY.end())
            ))
        }
    }
}

pub(super) fn labels_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    let d = &st.label;
    // The element keys keep their English names whatever the language.
    let stocks = [
        (Stock::Gold, "default-stock-gold"),
        (Stock::Silver, "default-stock-silver"),
        (Stock::White, "default-stock-white"),
    ]
    .into_iter()
    .map(|(v, key)| {
        swatch(
            p,
            key,
            stock_name(v),
            stock_chip(v),
            d.stock == v,
            move |s: &mut Studio| s.change_settings(|p| p.label.stock = v),
        )
    })
    .collect();
    let ribbons = [
        (Ribbon::Black, "default-ribbon-black"),
        (Ribbon::Green, "default-ribbon-green"),
    ]
    .into_iter()
    .map(|(v, key)| {
        swatch(
            p,
            key,
            ribbon_name(v),
            ribbon_chip(v),
            d.ribbon == v,
            move |s: &mut Studio| s.change_settings(|p| p.label.ribbon = v),
        )
    })
    .collect();
    let mut presets = row()
        .key("presets")
        .w_full()
        .flex_wrap()
        .gap(6.0)
        .role("group")
        .label(t!("settings.labels.common_sizes"));
    let model = default_model(s);
    let library: Vec<(f32, f32)> = labels::BUILT_IN
        .iter()
        .map(|p| (p.across_mm, p.along_mm))
        .chain(st.labels.iter().map(|c| (c.across_mm, c.along_mm)))
        .filter(|&(across, _)| labels::fits(&model, across))
        .map(|(across, along)| labels::design_size(&model, across, along))
        .collect();
    for (i, (w, h)) in library.into_iter().enumerate() {
        let chosen = d.width_mm == w && d.height_mm == h;
        let preset = button(
            p,
            &format!("preset-{i}"),
            &fmt_size(w, h),
            Kind::Secondary,
            true,
            move |s, _| {
                s.change_settings(|p| {
                    p.label.width_mm = w;
                    p.label.height_mm = h;
                });
                after_change(s);
            },
        )
        .checked(chosen);
        // Selected like a row: the selection fill and an ink outline.
        presets = presets.child(if chosen {
            preset.fill(p.select).border(1.0, p.accent.alpha(0.45))
        } else {
            preset
        });
    }
    let size = row()
        .key("size")
        .w_full()
        .max_w(420.0)
        .gap(10.0)
        .child(
            col().key("w").grow(1.0).min_w(0.0).child(field(
                p,
                &s.sf.width,
                FieldSpec::text(
                    "default-width",
                    t!("settings.labels.width"),
                    |s| &mut s.sf.width,
                    apply_width,
                )
                .suffix(unit())
                .error(s.sf.width_error.as_ref()),
            )),
        )
        .child(
            col().key("h").grow(1.0).min_w(0.0).child(field(
                p,
                &s.sf.height,
                FieldSpec::text(
                    "default-height",
                    t!("settings.labels.height"),
                    |s| &mut s.sf.height,
                    apply_height,
                )
                .suffix(unit())
                .error(s.sf.height_error.as_ref()),
            )),
        );
    let mut out = vec![
        note(p, "scope-note", t!("settings.labels.scope_note"), None),
        setting(
            p,
            "units",
            t!("settings.labels.units.title"),
            t!("settings.labels.units.detail"),
            choice(
                p,
                "units-choice",
                t!("settings.labels.units.title"),
                st.units,
                vec![
                    (
                        "units-mm",
                        t!("settings.labels.units.millimetres").into(),
                        Units::Millimetres,
                    ),
                    (
                        "units-in",
                        t!("settings.labels.units.inches").into(),
                        Units::Inches,
                    ),
                ],
                |s, v| s.units = v,
            ),
        ),
        group(
            p,
            "label-size",
            t!("settings.labels.size.title"),
            vec![
                text(if unit() == "in" {
                    t!("settings.labels.size.hint_in")
                } else {
                    t!("settings.labels.size.hint_mm")
                })
                .key("hint")
                .font(ty::SMALL)
                .color(p.ink2),
                size,
                presets,
            ],
        ),
    ];
    let (across, _) = labels::roll_size(&model, d.width_mm, d.height_mm);
    if !labels::fits(&model, across) {
        out.push(note(
            p,
            "wide-note",
            &t!(
                "settings.labels.too_wide",
                size = fmt_size(d.width_mm, d.height_mm),
                printer = model.name,
                head = fmt_len(model.head_mm()),
                unit = unit()
            ),
            Some(Tone::Warn),
        ));
    }
    out.push(saved_sizes(s, p));
    out.push(setting(
        p,
        "finish-stock",
        t!("settings.labels.stock.title"),
        t!("settings.labels.stock.detail"),
        swatch_row("default-stock", t!("settings.labels.stock.label"), stocks),
    ));
    out.push(setting(
        p,
        "finish-ribbon",
        t!("settings.labels.ribbon.title"),
        t!("settings.labels.ribbon.detail"),
        swatch_row(
            "default-ribbon",
            t!("settings.labels.ribbon.label"),
            ribbons,
        ),
    ));
    out.push(setting(
        p,
        "layout",
        t!("settings.labels.header.title"),
        t!("settings.labels.header.detail"),
        choice(
            p,
            "layout-choice",
            t!("settings.labels.header.title"),
            d.layout,
            vec![
                (
                    "layout-solid",
                    t!("settings.labels.header.solid").into(),
                    Layout::SolidHeader,
                ),
                (
                    "layout-open",
                    t!("settings.labels.header.open").into(),
                    Layout::OpenHeader,
                ),
            ],
            |s, v| s.label.layout = v,
        ),
    ));
    out.push(setting(
        p,
        "brand-default",
        t!("settings.labels.brand.title"),
        t!("settings.labels.brand.detail"),
        field(
            p,
            &s.sf.brand,
            FieldSpec::text(
                "default-brand",
                t!("settings.labels.brand.title"),
                |s| &mut s.sf.brand,
                apply_brand,
            )
            .inline()
            .error(s.sf.brand_error.as_ref()),
        )
        .w_full(),
    ));
    if let Some(e) = &s.sf.brand_error {
        out.push(note(p, "brand-error", e, Some(Tone::Bad)));
    }
    out.push(setting(
        p,
        "quantity-default",
        t!("settings.labels.quantity.title"),
        t!("settings.labels.quantity.detail"),
        field(
            p,
            &s.sf.quantity,
            FieldSpec::text(
                "default-quantity",
                t!("settings.labels.quantity.title"),
                |s| &mut s.sf.quantity,
                apply_quantity,
            )
            .inline()
            .suffix(t!("settings.labels.quantity.suffix"))
            .error(s.sf.quantity_error.as_ref()),
        )
        .w(160.0),
    ));
    if let Some(e) = &s.sf.quantity_error {
        out.push(note(p, "quantity-error", e, Some(Tone::Bad)));
    }
    out
}

/// Sizes saved from a design's Label sizes dialog, for every printer they fit.
pub(super) fn saved_sizes(s: &Studio, p: Pal) -> El {
    let saved = &s.prefs.settings.labels;
    let mut rows = vec![
        text(if saved.is_empty() {
            t!("settings.labels.saved.empty")
        } else {
            t!("settings.labels.saved.hint")
        })
        .key("hint")
        .font(ty::SMALL)
        .color(p.ink2)
        .wrap(),
    ];
    for (i, c) in saved.iter().enumerate() {
        rows.push(
            row()
                .key(format!("saved-{i}"))
                .w_full()
                .gap(10.0)
                .py(4.0)
                .center_y()
                .child(
                    text(&c.name)
                        .key("name")
                        .font(ty::BODY_BOLD)
                        .color(p.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(labels::describe(c.across_mm, c.along_mm))
                        .key("size")
                        .font(ty::SMALL)
                        .color(p.ink2),
                )
                .child(
                    button(
                        p,
                        "remove",
                        t!("common.remove"),
                        Kind::Quiet,
                        true,
                        move |s, _| {
                            s.remove_label_size(i);
                            after_change(s);
                        },
                    )
                    .label(t!("settings.labels.saved.remove_label", name = c.name)),
                ),
        );
    }
    group(p, "saved-sizes", t!("settings.labels.saved.title"), rows)
}
