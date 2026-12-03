//! The inspector: the selected variant, or the master design and the project it's filed under,
//! with the selected variant's approval at the foot.

use super::*;

pub(super) fn inspector(s: &Studio, p: Pal, width: f32) -> El {
    let body = if s.refinement.open {
        super::refinement::panel(s, p)
    } else if s.master_inspector && s.layer_panel && !s.canvas.selected.is_empty() {
        crate::layer_view::inspector(s)
    } else {
        artwork_panel(s, p)
    };
    let mut panel = sheet("inspector", p)
        .w(width)
        .h_full()
        .min_h(0.0)
        .child(
            row()
                .key("inspector-tools")
                .w_full()
                .px(12.0)
                .pt(12.0)
                .child(
                    segmented(
                        p,
                        "scope-tabs",
                        t!("inspector.scope.label"),
                        "tab",
                        vec![
                            Segment {
                                key: "variant-scope",
                                label: t!("inspector.scope.variant").into(),
                                selected: !s.master_inspector && !s.refinement.open,
                                on: Box::new(|s| {
                                    s.refinement.open = false;
                                    s.master_inspector = false;
                                }),
                            },
                            Segment {
                                key: "master-scope",
                                label: t!("inspector.scope.design").into(),
                                selected: s.master_inspector && !s.refinement.open,
                                on: Box::new(|s| {
                                    s.refinement.open = false;
                                    s.master_inspector = true;
                                }),
                            },
                            Segment {
                                key: "refine-scope",
                                label: t!("refine.title").into(),
                                selected: s.refinement.open,
                                on: Box::new(|s| s.refinement.open = true),
                            },
                        ],
                    )
                    .grow(1.0),
                ),
        )
        .child(
            col()
                .key("inspector-scroll")
                .scroll_edge_fade(24.0)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body.w_full().px(INSPECTOR_PAD).pt(16.0).pb(16.0)),
        );
    if !s.refinement.open
        && let Some(card) = approval_card(s, p)
    {
        panel = panel.child(card);
    }
    panel
}

/// The big heading at the top of an inspector tab, with what its edits change under it.
fn heading(p: Pal, title: &str, scope: &str, trailing: Option<El>) -> El {
    let mut top = row().key("heading-row").w_full().gap(8.0).center_y().child(
        text(title.to_string())
            .key("heading")
            .role("heading")
            .font(ty::PAGE_TITLE)
            .color(p.ink)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if let Some(t) = trailing {
        top = top.child(t);
    }
    col().key("head").w_full().gap(2.0).child(top).child(
        text(scope.to_string())
            .key("scope")
            .font(ty::SMALL)
            .color(p.ink2)
            .wrap(),
    )
}

/// The selected variant's approval: approved with a way to Press, changed since its last
/// approval, or not approved yet. Approving itself is the top bar's primary action.
fn approval_card(s: &Studio, p: Pal) -> Option<El> {
    let v = s.project.variants.get(s.selected)?;
    let blocker = s
        .proof_approval
        .is_none()
        .then(|| s.approval_blocker())
        .flatten();
    let blocked = s.proof_error.is_some() || blocker.is_some();
    let card = if blocked {
        col().items_start()
    } else {
        row().center_y()
    }
    .key("approval-card")
    .role("group")
    .mx(12.0)
    .mb(12.0)
    .px(16.0)
    .py(14.0)
    .gap(12.0)
    .radius(R_ROW);
    let words = |title: String, detail: String| {
        let lane = if blocked {
            col().w_full()
        } else {
            col().grow(1.0)
        };
        lane.key("words")
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(title)
                    .key("title")
                    .font(ty::BODY_BOLD)
                    .color(p.ink)
                    .truncate(),
            )
            .child(
                text(detail)
                    .key("detail")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .wrap(),
            )
    };
    if let Some(reason) = &s.proof_error {
        let mut blocked = card
            .label(t!("inspector.approval.blocked_label", reason = reason))
            .fill(p.card)
            .child(words(
                t!("inspector.approval.blocked").into(),
                reason.clone(),
            ));
        if let Some(i) = s.proof_issue_layer {
            blocked = blocked.child(button(
                p,
                "select-conflict",
                t!("inspector.approval.select_conflict"),
                Kind::Secondary,
                s.job.is_none(),
                move |s, tx| {
                    s.select_layer(i);
                    tx.focus_when_shown(format!("layer-{i}"), true);
                    tx.scroll_into_view(format!("layer-{i}"));
                },
            ));
        }
        return Some(blocked);
    }
    if let Some(reason) = blocker {
        let unconverted = s.project.master.unconverted().len();
        let mut blocked = card
            .label(t!("inspector.approval.blocked_label", reason = reason))
            .fill(p.card)
            .child(words(t!("inspector.approval.blocked").into(), reason));
        if unconverted > 0 {
            blocked = blocked.child(
                button(
                    p,
                    "remove-unsupported",
                    &tn!("inspector.approval.remove_unsupported", unconverted),
                    Kind::Secondary,
                    s.job.is_none(),
                    |s, _| s.remove_unconverted(None),
                )
                .help(t!("inspector.approval.remove_unsupported_help")),
            );
        }
        return Some(blocked);
    }
    if let Some(id) = s.proof_approval {
        let open = row()
            .key("to-press")
            .role("link")
            .label(t!("inspector.approval.open_in_press"))
            .help(t!("inspector.approval.open_in_press_help"))
            .h(CONTROL_H)
            .px(8.0)
            .gap(4.0)
            .center_y()
            .radius(R_CONTROL)
            .focusable(true)
            .focus_ring(2.0, 0.0, p.accent)
            .hover(p.hover)
            .press(p.press)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| {
                s.select_approval(id);
                s.open_tab(Tab::Press);
            })
            .child(
                text(t!("inspector.approval.press"))
                    .key("text")
                    .font(ty::BUTTON_STRONG)
                    .color(p.ink)
                    .a11y_hidden(),
            )
            .child(
                icon(&icons::CHEVRON, 14.0)
                    .key("icon")
                    .color(p.ink)
                    .a11y_hidden(),
            );
        return Some(
            card.label(t!("inspector.approval.approved_label", id = id))
                .fill(p.select)
                .child(
                    icon(&icons::APPROVED, 20.0)
                        .key("mark")
                        .color(p.ok)
                        .a11y_hidden(),
                )
                .child(words(
                    t!("inspector.approval.approved_title", id = id),
                    t!("inspector.approval.frozen").into(),
                ))
                .child(open),
        );
    }
    // The latest approval this variant had, if its artwork or material changed since.
    let earlier = s
        .project
        .approvals
        .iter()
        .filter(|a| s.project.variant_of(a) == Some(s.selected))
        .map(|a| a.id)
        .max();
    let (title, detail) = match earlier {
        Some(id) => (
            t!("inspector.approval.changed").to_string(),
            t!("inspector.approval.changed_detail", id = id),
        ),
        None => (
            t!("inspector.approval.not_approved").to_string(),
            t!("inspector.approval.not_approved_detail").to_string(),
        ),
    };
    let head = row()
        .key("state")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            icon(&icons::PENDING, 20.0)
                .key("mark")
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(words(title.clone(), detail.clone()));
    // One step from artwork to a label in hand: the same approval as the top bar's, then
    // the confirmation for one sample.
    let can_sample = s.features().sample_step && s.job.is_none() && s.approval_blocker().is_none();
    let sample = icon_text_button(
        p,
        "approve-sample",
        Some(&icons::CHECK),
        t!("inspector.approval.sample"),
        Kind::Secondary,
        can_sample,
        |s: &mut Studio, tx| s.approve_and_sample(tx),
    )
    .w_full()
    .help(t!("inspector.approval.sample_help"));
    let mut body = col().key("body").w_full().gap(12.0).child(head);
    if let Some(review) = dot_warnings(s, p) {
        body = body.child(review);
    }
    Some(
        card.label(t!(
            "inspector.approval.card_label",
            title = title,
            name = v.name,
            detail = detail
        ))
        .fill(p.card)
        .border(1.0, p.rule)
        .child(body.child(sample)),
    )
}

/// The dot check's warnings, which never block approval but are worth a look first. Opens
/// the list under the label.
fn dot_warnings(s: &Studio, p: Pal) -> Option<El> {
    let words = match (s.dot_warnings(), s.dot_advisories()) {
        (0, 0) => return None,
        (n, 0) => tn!("inspector.approval.dot_warnings", n),
        (0, a) => tn!("count.advisories", a),
        (n, a) => format!(
            "{} · {}",
            tn!("inspector.approval.dot_warnings", n),
            tn!("count.advisories", a)
        ),
    };
    Some(
        row()
            .key("dot-warnings")
            .role("button")
            .label(words.clone())
            .help(t!("inspector.approval.dot_warnings_help"))
            .w_full()
            .h(CONTROL_H)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(R_CONTROL)
            .fill(p.warn_wash)
            .focusable(true)
            .focus_ring(2.0, 0.0, p.accent)
            .hover(p.hover)
            .press(p.press)
            .cursor(Cursor::Pointer)
            .on_press_tx(super::dot_check::open_list)
            .child(
                el().key("dot")
                    .size(7.0, 7.0)
                    .radius(3.5)
                    .fill(p.warn)
                    .a11y_hidden(),
            )
            .child(
                text(words)
                    .key("text")
                    .font(ty::BUTTON)
                    .color(p.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate()
                    .a11y_hidden(),
            )
            .child(
                icon(&icons::CHEVRON, 14.0)
                    .key("icon")
                    .color(p.ink2)
                    .a11y_hidden(),
            ),
    )
}

/// The selected variant: what makes this label different, then what it prints on.
fn variant_panel(s: &Studio, p: Pal, v: &peelwell::Variant) -> El {
    let menu_open = s.menu == Some(Menu::Variant);
    let more = icon_button(
        p,
        "variant-more",
        &icons::MORE,
        &t!("inspector.variant.more", name = v.name),
        true,
        move |s: &mut Studio, tx| {
            if menu_open {
                s.menu = None;
            } else {
                s.menu = Some(Menu::Variant);
                tx.focus(variant_focus(s), true);
            }
        },
    )
    .expanded(menu_open)
    .help(t!("inspector.variant.more_help"));
    let mut panel = col().key("artwork").gap(16.0).child(
        col()
            .key("sec-variant")
            .role("group")
            .label(t!("inspector.variant.group_label", name = v.name))
            .w_full()
            .gap(16.0)
            .child(heading(
                p,
                &v.name,
                t!("inspector.variant.scope"),
                Some(more),
            ))
            .child(field(
                p,
                &s.f.name,
                FieldSpec::text(
                    "name",
                    t!("inspector.variant.name"),
                    |s| &mut s.f.name,
                    Studio::apply_name,
                )
                .document(),
            ))
            .child(field(
                p,
                &s.f.detail,
                FieldSpec::text(
                    "detail",
                    t!("inspector.variant.detail"),
                    |s| &mut s.f.detail,
                    Studio::apply_detail,
                )
                .document()
                .placeholder(t!("inspector.field.optional")),
            ))
            .child(field(
                p,
                &s.f.quantity,
                FieldSpec::text(
                    "quantity",
                    t!("inspector.variant.quantity"),
                    |s| &mut s.f.quantity,
                    Studio::apply_quantity,
                )
                .document()
                .number(
                    Numeric::Quantity,
                    Some(t!("inspector.variant.quantity_unit")),
                )
                .error(s.errors.quantity.as_ref()),
            )),
    );
    if s.features().finishes {
        let stocks = crate::ui_widgets::stock_swatches(p, v, |s| {
            format!("stock-{}", s.name().to_ascii_lowercase())
        });
        let ribbons = crate::ui_widgets::ribbon_swatches(p, v, |r| {
            format!("ribbon-{}", r.name().to_ascii_lowercase())
        });
        let mut inks = col()
            .key("ribbon-group")
            .w_full()
            .gap(8.0)
            .child(overline(p, "label", t!("inspector.finish.ribbon")))
            .child(swatch_row("ribbon", t!("inspector.finish.ribbon"), ribbons));
        if let Some(more) = crate::order_view::ribbon_more(s, p) {
            inks = inks.child(more);
        }
        panel = panel.child(
            col()
                .key("sec-finish")
                .role("group")
                .label(t!("inspector.finish.label", name = v.name))
                .w_full()
                .gap(12.0)
                .child(
                    col()
                        .key("stock-group")
                        .w_full()
                        .gap(10.0)
                        .child(overline(p, "label", t!("inspector.finish.stock")))
                        .child(swatch_row("stock", t!("inspector.finish.stock"), stocks)),
                )
                .child(inks),
        );
    }
    panel
}

pub(super) fn artwork_panel(s: &Studio, p: Pal) -> El {
    let m = &s.project.master;
    let busy = s.job.is_some();
    let count = s.project.variants.len();

    if !s.master_inspector {
        return match s.project.variants.get(s.selected) {
            Some(v) => variant_panel(s, p, v),
            None => col().key("artwork").child(heading(
                p,
                t!("inspector.design.no_variants"),
                t!("inspector.design.no_variants_detail"),
                None,
            )),
        };
    }
    let shared = match count {
        0 | 1 => t!("inspector.design.applies_to_every").to_string(),
        n => tn!("inspector.design.applies_to_all", n),
    };
    let mut panel =
        col()
            .key("artwork")
            .gap(28.0)
            .child(heading(p, &s.project.title, &shared, None));
    if m.renderer != peelwell::RendererRevision::Crisp {
        panel = panel.child(
            col()
                .key("print-type")
                .w_full()
                .gap(8.0)
                .child(
                    text(t!("inspector.design.print_type_hint"))
                        .font(ty::SMALL)
                        .color(p.ink2)
                        .wrap(),
                )
                .child(button(
                    p,
                    "upgrade-renderer",
                    t!("inspector.design.upgrade_renderer"),
                    Kind::Secondary,
                    !busy,
                    |s: &mut Studio, _| s.prompt = Some(Prompt::UpgradeRenderer),
                )),
        );
    }
    if let Some(warning) = m.missing_fonts_warning() {
        panel = panel.child(banner(
            p,
            "missing-fonts",
            Tone::Warn,
            t!("inspector.design.missing_font"),
            &t!("inspector.design.missing_font_detail", warning = warning),
            None,
        ));
    }
    let layout = segmented(
        p,
        "layout",
        t!("inspector.design.header_style"),
        "radio",
        vec![
            Segment {
                key: "layout-solid",
                label: t!("inspector.design.header_solid").into(),
                selected: m.layout == Layout::SolidHeader,
                on: Box::new(|s: &mut Studio| s.set_layout(Layout::SolidHeader)),
            },
            Segment {
                key: "layout-open",
                label: t!("inspector.design.header_open").into(),
                selected: m.layout == Layout::OpenHeader,
                on: Box::new(|s: &mut Studio| s.set_layout(Layout::OpenHeader)),
            },
        ],
    );
    let logo_text = match &m.logo {
        Some(l) => t!(
            "inspector.design.logo_size",
            width = l.width,
            height = l.height
        ),
        None => t!("inspector.design.no_logo").to_string(),
    };
    let mut logo = row().key("logo").w_full().gap(6.0).center_y().child(
        text(logo_text)
            .key("text")
            .font(ty::BODY)
            .color(if m.logo.is_some() { p.ink } else { p.ink2 })
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if m.logo.is_some() {
        logo = logo.child(
            button(
                p,
                "remove-logo",
                t!("common.remove"),
                Kind::Quiet,
                true,
                |s: &mut Studio, _| s.remove_logo(),
            )
            .label(t!("inspector.design.remove_logo")),
        );
    }
    logo = logo.child(
        button(
            p,
            "place-logo",
            if m.logo.is_some() {
                t!("inspector.design.replace_logo_button")
            } else {
                t!("inspector.design.place_image_button")
            },
            Kind::Secondary,
            true,
            |s: &mut Studio, tx| s.place_logo(tx),
        )
        .label(if m.logo.is_some() {
            t!("inspector.design.replace_logo")
        } else {
            t!("inspector.design.place_logo")
        }),
    );
    let layers = row()
        .key("layers")
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            col()
                .key("text")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(if m.built_in_layout() {
                        format!(
                            "{} · {}",
                            tn!(
                                "inspector.design.template_fields",
                                peelwell::TemplateField::ALL.len()
                            ),
                            tn!("inspector.design.placed_layers", m.layers.len())
                        )
                    } else {
                        tn!("inspector.design.placed_layers", m.layers.len())
                    })
                    .key("count")
                    .font(ty::BODY)
                    .color(p.ink),
                )
                .child(
                    text(t!("inspector.design.layers_hint"))
                        .key("hint")
                        .font(ty::SMALL)
                        .color(p.ink3)
                        .wrap(),
                ),
        )
        .child(button(
            p,
            "edit-layers",
            t!("inspector.design.edit_layers"),
            Kind::Secondary,
            !busy,
            |s: &mut Studio, _| s.open_layers(),
        ));

    let shared = t!("inspector.design.shared");
    panel
        .child(crate::label_view::section(s, p))
        .child(hairline(p, "printer-rule"))
        .child(scoped_section(
            p,
            "sec-master",
            t!("inspector.design.master"),
            shared,
            None,
            vec![
                field(
                    p,
                    &s.f.brand,
                    FieldSpec::text(
                        "brand",
                        t!("inspector.design.brand"),
                        |s| &mut s.f.brand,
                        Studio::apply_brand,
                    )
                    .document()
                    .placeholder(t!("inspector.design.brand_placeholder")),
                ),
                field(
                    p,
                    &s.f.footer,
                    FieldSpec::text(
                        "footer",
                        t!("inspector.design.footer"),
                        |s| &mut s.f.footer,
                        Studio::apply_footer,
                    )
                    .document()
                    .placeholder(t!("inspector.field.optional")),
                ),
                crate::font_picker::field(
                    "label-font",
                    t!("inspector.design.label_font"),
                    &m.label_font,
                    |s: &mut Studio, tx: &mut Tx| {
                        s.menu = None;
                        s.label_fonts.show();
                        tx.focus("font-search", true);
                    },
                ),
                col()
                    .key("layout-group")
                    .w_full()
                    .gap(6.0)
                    .child(
                        text(t!("inspector.design.header_style"))
                            .key("label")
                            .font(ty::LABEL)
                            .color(p.ink2)
                            .a11y_hidden(),
                    )
                    .child(layout),
                crate::layer_view::logo_dither(
                    s,
                    col()
                        .key("logo-group")
                        .w_full()
                        .gap(6.0)
                        .child(
                            text(t!("inspector.design.logo"))
                                .key("label")
                                .font(ty::LABEL)
                                .color(p.ink2)
                                .a11y_hidden(),
                        )
                        .child(logo),
                ),
                layers,
            ],
        ))
        .child(hairline(p, "project-rule"))
        .child(scoped_section(
            p,
            "sec-project",
            t!("inspector.project.section"),
            t!("inspector.project.section_scope"),
            None,
            vec![
                field(
                    p,
                    &s.f.title,
                    FieldSpec::text(
                        "title",
                        t!("inspector.project.title"),
                        |s| &mut s.f.title,
                        Studio::apply_title,
                    )
                    .document(),
                ),
                project_line(s, p),
            ],
        ))
}

/// The project this design is filed under, with the control that changes it.
pub(super) fn project_line(s: &Studio, p: Pal) -> El {
    let group = s.doc_group();
    let unlinked = s.doc_id.is_none() && s.path.is_some();
    let detail = if unlinked {
        t!("inspector.project.unlinked")
    } else if s.path.is_none() {
        t!("inspector.project.unsaved")
    } else {
        t!("inspector.project.saved")
    };
    col()
        .key("project-group")
        .w_full()
        .gap(6.0)
        .child(
            text(t!("inspector.project.label"))
                .key("label")
                .font(ty::LABEL)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(
            row()
                .key("project-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .key("who")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(
                                group.map_or(t!("inspector.project.quick_label"), |g| {
                                    g.name.as_str()
                                }),
                            )
                            .key("name")
                            .font(ty::BODY_BOLD)
                            .color(if group.is_some() { p.ink } else { p.ink2 })
                            .truncate(),
                        )
                        .child(
                            text(detail)
                                .key("where")
                                .font(ty::SMALL)
                                .color(p.ink3)
                                .wrap(),
                        ),
                )
                .child(
                    button(
                        p,
                        "choose-project",
                        if group.is_some() {
                            t!("inspector.project.move")
                        } else {
                            t!("inspector.project.choose")
                        },
                        Kind::Secondary,
                        !unlinked,
                        |s: &mut Studio, tx| {
                            crate::library_view::open_assign(s, tx, crate::ui::Target::Current)
                        },
                    )
                    .label(t!("inspector.project.choose_label")),
                ),
        )
}

pub(super) fn banner(
    p: Pal,
    key: &str,
    tone: Tone,
    title: &str,
    body: &str,
    action: Option<El>,
) -> El {
    let (ink, wash) = tone_colors(p, tone);
    let mut b = row()
        .key(key)
        .role("status")
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .radius(R_ROW)
        .fill(wash)
        .child(
            col()
                .key("text")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).key("title").font(ty::BODY_BOLD).color(ink))
                .child(if body.is_empty() {
                    el().key("body")
                } else {
                    text(body).key("body").font(ty::META).color(p.ink2).wrap()
                }),
        );
    if let Some(a) = action {
        b = b.child(a);
    }
    b
}
