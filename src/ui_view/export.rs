use super::*;
use peelwell::export::{Format, Options, Paper, Selection};

fn choices<T: PartialEq + Copy + 'static>(
    p: Pal,
    key: &'static str,
    caption: &'static str,
    value: T,
    items: &[(&'static str, &'static str, T)],
    set: fn(&mut Options, T),
) -> El {
    let segments = items
        .iter()
        .map(|&(key, label, choice)| Segment {
            key,
            label: label.into(),
            selected: value == choice,
            on: Box::new(move |s| {
                if let Some(Prompt::ExportPages(o)) = &mut s.prompt {
                    set(o, choice);
                }
            }),
        })
        .collect();
    col()
        .key(key)
        .w_full()
        .gap(8.)
        .child(text(caption).font(ty::META).color(p.ink2))
        .child(segmented(p, "choices", caption, "radio", segments).w_full())
}

pub(super) fn options_dialog(s: &Studio, p: Pal, o: Options) -> (String, Vec<El>, Vec<El>) {
    let mut body = vec![
        choices(
            p,
            "export-format",
            t!("export.format"),
            o.format,
            &[("pdf", "PDF", Format::Pdf), ("svg", "SVG", Format::Svg)],
            |o, v| o.format = v,
        ),
        choices(
            p,
            "export-scope",
            t!("export.scope"),
            o.selection,
            &[
                (
                    "current",
                    t!("export.scope_selected"),
                    Selection::Variant(s.selected),
                ),
                ("all", t!("export.scope_all"), Selection::All),
                ("approved", t!("export.scope_approved"), Selection::Approved),
            ],
            |o, v| o.selection = v,
        ),
        choices(
            p,
            "export-paper",
            t!("export.paper"),
            o.paper,
            &[
                ("label", t!("export.paper_label"), Paper::Label),
                ("a4", "A4", Paper::A4),
                ("letter", t!("export.paper_letter"), Paper::Letter),
            ],
            |o, v| o.paper = v,
        ),
    ];
    if o.paper != Paper::Label {
        body.push(choices(
            p,
            "export-margin",
            t!("export.margin"),
            o.margin_mm,
            &[
                ("narrow", "5 mm", 5.),
                ("standard", "10 mm", 10.),
                ("wide", "15 mm", 15.),
            ],
            |o, v| o.margin_mm = v,
        ));
        body.push(choices(
            p,
            "export-marks",
            t!("export.cut_marks"),
            o.cut_marks,
            &[
                ("off", t!("common.off"), false),
                ("on", t!("common.on"), true),
            ],
            |o, v| o.cut_marks = v,
        ));
    }
    let proofs = match o.selection {
        Selection::Variant(_) => 1,
        Selection::All => s.project.variants.len(),
        Selection::Approved => s.project.approvals.len(),
    } as u32;
    if proofs > 0 {
        let summary = match o.paper {
            Paper::Label => tn!("export.summary_label", proofs),
            Paper::A4 => tn!("export.summary_a4", proofs),
            Paper::Letter => tn!("export.summary_letter", proofs),
        };
        body.push(
            text(summary)
                .key("export-summary")
                .font(ty::META)
                .color(p.ink)
                .wrap(),
        );
    }
    let warning = if o.selection == Selection::Approved && s.project.approvals.is_empty() {
        Some(t!("export.needs_approval"))
    } else if o.selection != Selection::Approved
        && s.project
            .master
            .imported
            .as_ref()
            .is_some_and(|v| !v.is_empty())
    {
        Some(t!("export.unsupported_artwork"))
    } else {
        None
    };
    if let Some(why) = warning {
        body.push(text(why).font(ty::META).color(p.warn).wrap());
    }
    (
        t!("export.title").into(),
        body,
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            ),
            button(
                p,
                "confirm",
                t!("export.choose_file"),
                Kind::Primary,
                warning.is_none(),
                move |s, tx| s.save_pages(tx, o),
            )
            .default_button(),
        ],
    )
}
