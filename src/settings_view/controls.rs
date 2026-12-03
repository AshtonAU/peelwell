//! Building blocks every settings page uses: choices, switches, labelled settings, notes, facts
//! and groups, and keeping the screen in step after a change.

use super::*;

pub(super) fn choice<T: Copy + PartialEq + 'static>(
    p: Pal,
    key: &str,
    label: &str,
    current: T,
    options: Vec<(&'static str, String, T)>,
    set: fn(&mut Settings, T),
) -> El {
    choice_then(p, key, label, current, options, set, after_change)
}

/// A preference that changes nothing else on screen: how the window looks, what opens at
/// launch, the sidebar's order. Saving it leaves the open design's fields, including any
/// entry still being corrected, exactly as they are.
pub(super) fn preference_only(_: &mut Studio) {}

/// [`choice`] that runs `then` after saving the choice, in place of [`after_change`].
pub(super) fn choice_then<T: Copy + PartialEq + 'static>(
    p: Pal,
    key: &str,
    label: &str,
    current: T,
    options: Vec<(&'static str, String, T)>,
    set: fn(&mut Settings, T),
    then: fn(&mut Studio),
) -> El {
    let segments = options
        .into_iter()
        .map(|(k, text, value)| Segment {
            key: k,
            label: text,
            selected: current == value,
            on: Box::new(move |s: &mut Studio| {
                s.change_settings(|p| set(p, value));
                then(s);
            }),
        })
        .collect();
    // It fills the settings' right-hand lane, so every control ends on one edge.
    segmented(p, key, label, "radio", segments).w_full()
}

/// Keeps what's on screen consistent with a changed preference.
pub(crate) fn after_change(s: &mut Studio) {
    let settings = &s.prefs.settings;
    s.sf.width = TextEdit::new(fmt_len(settings.label.width_mm));
    s.sf.height = TextEdit::new(fmt_len(settings.label.height_mm));
    s.sf.width_error = None;
    s.sf.height_error = None;
    // The bench's size fields show the open design in the chosen unit; its stored size is
    // untouched.
    s.load_fields();
    s.refresh_proof();
    // Features and the virtual printer show or hide whole parts of the app.
    s.sync_virtual();
    let f = s.features();
    if (s.tab == crate::ui::Tab::Order && !f.order)
        || (s.tab == crate::ui::Tab::History && !f.history)
    {
        s.tab = crate::ui::Tab::Artwork;
    }
    if !f.assets && s.library.filter == crate::library::Filter::Assets {
        s.library.filter = crate::library::Filter::Home;
    }
}

pub(super) fn toggle(
    p: Pal,
    key: &str,
    title: &str,
    detail: &str,
    on: bool,
    set: fn(&mut Settings, bool),
) -> El {
    toggle_then(p, key, title, detail, on, set, after_change)
}

/// [`toggle`] that runs `then` after saving the switch, in place of [`after_change`].
pub(super) fn toggle_then(
    p: Pal,
    key: &str,
    title: &str,
    detail: &str,
    on: bool,
    set: fn(&mut Settings, bool),
    then: fn(&mut Studio),
) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .gap(14.0)
        .center_y()
        .py(6.0)
        .role("switch")
        .label(format!("{title}. {detail}"))
        .checked(on)
        .focusable(true)
        .focus_ring(2.0, 2.0, p.accent)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut Studio| {
            s.change_settings(|p| set(p, !on));
            then(s);
        })
        .child(
            col()
                .key("text")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .a11y_hidden()
                .child(text(title).key("title").font(ty::BODY_BOLD).color(p.ink))
                .child(
                    text(detail)
                        .key("detail")
                        .font(ty::META)
                        .color(p.ink2)
                        .wrap(),
                ),
        )
        .child(
            row()
                .key("track")
                .size(38.0, 22.0)
                .px(3.0)
                .radius(11.0)
                .center_y()
                .fill(if on { p.accent } else { p.field })
                .border(1.0, if on { p.accent } else { p.field_line })
                .a11y_hidden()
                .child(if on {
                    spacer().key("push")
                } else {
                    el().key("push").w(0.0)
                })
                .child(el().key("knob").size(14.0, 14.0).radius(7.0).fill(if on {
                    p.action_ink
                } else {
                    p.ink3
                })),
        )
}

/// The width of the right-hand lane every setting's control sits in.
pub(super) const LANE: f32 = 340.0;

/// A labelled setting: what it does on the left, its control in the right-hand lane.
pub(super) fn setting(p: Pal, key: &str, title: &str, detail: &str, control: El) -> El {
    setting_row(p, key, title, detail, control).center_y()
}

/// [`setting`] for a control taller than its words, such as a list of choices: the words
/// line up with its first row.
pub(super) fn tall_setting(p: Pal, key: &str, title: &str, detail: &str, control: El) -> El {
    setting_row(p, key, title, detail, control).items_start()
}

fn setting_row(p: Pal, key: &str, title: &str, detail: &str, control: El) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .gap(32.0)
        .child(
            col()
                .key("words")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).key("title").font(ty::BODY_BOLD).color(p.ink))
                .child(
                    text(detail)
                        .key("detail")
                        .font(ty::META)
                        .color(p.ink2)
                        .wrap(),
                ),
        )
        .child(
            col()
                .key("control")
                .w(LANE)
                .shrink()
                .min_w(0.0)
                .items_end()
                .child(control),
        )
}

pub(super) fn note(p: Pal, key: &str, words: &str, tone: Option<Tone>) -> El {
    let (ink, wash) = match tone {
        Some(Tone::Warn) => (p.warn, p.warn_wash),
        Some(Tone::Good) => (p.ok, p.ok_wash),
        Some(Tone::Bad) => (p.bad, p.bad_wash),
        // A plain note is just quiet text: only a status gets a wash.
        _ => {
            return text(words)
                .key(key.to_string())
                .font(ty::META)
                .color(p.ink2)
                .w_full()
                .wrap();
        }
    };
    row()
        .key(key.to_string())
        .w_full()
        .px(16.0)
        .py(12.0)
        .radius(crate::ui_theme::R_ROW)
        .fill(wash)
        .child(
            text(words)
                .key("text")
                .font(ty::META)
                .color(ink)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
}

pub(super) fn fact(p: Pal, key: &str, k: &str, v: String) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .gap(16.0)
        .py(4.0)
        .child(text(k).key("k").font(ty::META).color(p.ink2).w(150.0))
        .child(
            text(v)
                .key("v")
                .font(ty::META)
                .color(p.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

pub(super) fn group(p: Pal, key: &str, title: &str, children: Vec<El>) -> El {
    let mut c = col()
        .key(key.to_string())
        .role("group")
        .label(title)
        .w_full()
        .gap(16.0)
        .child(overline(p, "group-title", title));
    for child in children {
        c = c.child(child);
    }
    c
}
