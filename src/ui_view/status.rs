//! The toast: the latest notice, in its own row. Its text stays a polite (or, for
//! failures, assertive) live region, so screen readers hear each new notice.

use super::*;

pub(super) fn toast(s: &Studio, p: Pal, width: f32, left: f32) -> El {
    let (tone, message) = match &s.notice {
        Some(n) => (n.tone, n.text.clone()),
        None => (Tone::Info, String::new()),
    };
    // Work in progress and unapplied fields show even without a notice.
    let state = if s.library_open || s.settings_open {
        ""
    } else if s.job.is_some() {
        t!("status.printing")
    } else if s.has_invalid_fields() {
        t!("status.unapplied_field")
    } else {
        ""
    };
    let live = text(message.clone())
        .key("notice")
        .role("status")
        .live_region(if tone == Tone::Bad {
            LiveRegion::Assertive
        } else {
            LiveRegion::Polite
        });
    if message.is_empty() && state.is_empty() {
        return row().key("toast").h(0.0).child(live.font(ty::SMALL));
    }
    let (ink, _) = tone_colors(p, tone);
    let dot = if message.is_empty() { p.ink2 } else { ink };
    let mut t = row()
        .key("notice-body")
        .max_w((width * 0.5).clamp(360.0, 640.0))
        .min_h(CONTROL_H + 4.0)
        .pl(12.0)
        .pr(8.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .radius(R_ROW)
        .fill(p.popover)
        .float()
        .child(
            el().key("tone")
                .size(7.0, 7.0)
                .radius(3.5)
                .fill(dot)
                .a11y_hidden(),
        );
    if !message.is_empty() {
        t = t.child(
            live.font(ty::SMALL)
                .color(if tone == Tone::Info { p.ink } else { ink })
                .shrink()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    } else {
        t = t.child(live.font(ty::SMALL));
    }
    if !state.is_empty() {
        t = t.child(
            text(state)
                .key("state")
                .font(ty::SMALL)
                .color(p.ink2)
                .shrink()
                .min_w(0.0),
        );
    }
    if s.notice
        .as_ref()
        .is_some_and(|notice| notice.filing.is_some())
    {
        t = t.child(button(
            p,
            "undo-filing",
            t!("common.undo"),
            Kind::Secondary,
            true,
            |s, _| {
                if let Some(change) = s.notice.take().and_then(|n| n.filing) {
                    match s.library.undo_filing(&change) {
                        Ok(()) => s.say(Tone::Info, t!("status.move_undone")),
                        Err(e) => s.say(Tone::Bad, e),
                    }
                }
            },
        ));
    }
    if let Some(file) = s.notice.as_ref().and_then(|n| n.file.clone()) {
        t = t.child(button(
            p,
            "show-in-folder",
            t!("status.show_in_folder"),
            Kind::Secondary,
            true,
            move |s, _| crate::desktop::reveal(s, &file),
        ));
    }
    if s.notice.is_some() {
        t = t.child(icon_button(
            p,
            "dismiss-notice",
            &icons::CLOSE,
            t!("status.dismiss"),
            true,
            |s, _| s.notice = None,
        ));
    } else {
        t = t.pr(14.0);
    }
    // One anchor everywhere: centred under the content, clear of the window's bottom edge.
    row()
        .key("toast")
        .w_full()
        .pl(left)
        .pr(FLOAT_GAP)
        .pb(8.0)
        .justify_center()
        .child(t)
}
