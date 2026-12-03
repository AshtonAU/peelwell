//! The printer status, adapter line and scan results. Settings and Press draw these same
//! pieces from the same state, so they always agree.
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::settings_view::Words;
use crate::ui::printer::ago;
use crate::ui::{AdapterView, Link, Next, Studio, Tone};
use crate::ui_theme::{Pal, ty};
use crate::ui_widgets::{Kind, button};
use peelwell::device::{Adapter, Block};

/// A status dot's colour for `tone`.
pub fn tone_dot(p: Pal, tone: Tone) -> Color {
    match tone {
        Tone::Good => p.ok,
        Tone::Warn => p.warn,
        Tone::Bad => p.bad,
        Tone::Info => p.ink3,
    }
}

/// The chosen printer in a few words, for the library's foot and Press's printer chip: its
/// state's tone, its name, and its model and state.
pub fn chip_words(s: &Studio) -> (Tone, String, String) {
    let tone = s.printer_summary().tone;
    if s.printer.as_deref() == Some(crate::ui::VIRTUAL_PRINTER) {
        return (
            tone,
            t!("printers.chip.virtual_name").into(),
            t!("printers.chip.virtual_detail", model = s.job_model().name),
        );
    }
    let Some(name) = s.selected_name() else {
        if let Some(name) = s.disconnected_usb() {
            let state = t!("printers.chip.state.disconnected");
            return (
                tone,
                name,
                match s.remembered_usb() {
                    Some(r) => format!("{} · {state}", r.model),
                    None => state.into(),
                },
            );
        }
        return (
            tone,
            t!("printers.chip.none_chosen").into(),
            if s.scanning {
                t!("printers.chip.scanning").into()
            } else {
                t!("printers.chip.offline").into()
            },
        );
    };
    let model = s
        .selected_printer()
        .and_then(|pr| pr.model())
        .map_or(String::new(), |m| format!("{} · ", m.name));
    let state = match &s.link {
        Link::Unchecked if s.usb_watch.stranger.is_some() && s.usb_watch.stranger == s.printer => {
            t!("printers.chip.state.new_device")
        }
        Link::Unchecked => t!("printers.chip.state.unchecked"),
        Link::Checking if s.usb_watch.quiet.is_some() => t!("printers.chip.state.connecting"),
        Link::Checking => t!("printers.chip.state.checking"),
        Link::Verified { .. } if s.usb_connected() => t!("printers.chip.state.connected"),
        Link::Verified { .. } => t!("printers.chip.state.verified"),
        Link::Failed { .. } => t!("printers.chip.state.failed"),
    };
    (tone, name, format!("{model}{state}"))
}

pub fn try_virtual(s: &Studio, p: Pal) -> El {
    button(
        p,
        "try-virtual",
        t!("printers.status.try_virtual"),
        Kind::Secondary,
        s.job.is_none() && !s.scanning && s.link != Link::Checking,
        |s, _| s.use_virtual_printer(),
    )
    .help(t!("printers.status.try_virtual_help"))
}

/// The printer's state and its one next step. `key` keeps the two screens' copies distinct.
pub fn status(s: &Studio, p: Pal, key: &str) -> El {
    let summary = s.printer_summary();
    let primary = if matches!(s.prompt, Some(crate::ui::Prompt::Welcome(_))) {
        Kind::Secondary
    } else {
        Kind::Primary
    };
    let (ink, wash) = crate::ui_widgets::tone_colors(p, summary.tone);
    let busy = s.job.is_some();
    // With no next step, no empty row adds space under the words.
    let has_action = summary.next != Next::None;
    let mut actions = row().key("actions").gap(8.0).center_y();
    match summary.next {
        Next::CheckAdapter => {
            actions = actions.child(button(
                p,
                "check-adapter",
                t!("printers.status.check_adapter"),
                primary,
                s.adapter != AdapterView::Checking,
                |s, _| s.check_adapter(),
            ))
        }
        Next::Scan => {
            // The scan itself is the list's own button, just below on both screens. Press
            // also works end to end without a printer: the virtual one saves what it'd print.
            actions = actions.child(try_virtual(s, p));
        }
        Next::Choose => {
            if let Some(first) = s
                .printers
                .iter()
                .find(|pr| !pr.is_virtual() && pr.supported(s.experimental()))
            {
                let (id, name) = (first.id.clone(), first.name.clone());
                actions = actions.child(button(
                    p,
                    "choose-printer",
                    &t!("printers.status.use_printer", printer = first.name),
                    primary,
                    !busy,
                    move |s, _| s.choose_printer(&id, &name),
                ));
            }
        }
        Next::Verify => {
            let verified = matches!(s.link, Link::Verified { .. });
            actions = actions.child(
                button(
                    p,
                    "verify",
                    if verified {
                        t!("printers.status.verify_again")
                    } else {
                        t!("printers.status.verify")
                    },
                    if verified { Kind::Secondary } else { primary },
                    !busy && !s.scanning && s.link != Link::Checking,
                    |s, _| s.verify_printer(),
                )
                .help(t!("printers.status.verify_help")),
            );
        }
        Next::Cancel => {
            actions = actions.child(
                button(
                    p,
                    "cancel-check",
                    t!("common.cancel"),
                    Kind::Secondary,
                    true,
                    |s, _| s.cancel_radio_wait(),
                )
                .help(t!("printers.status.cancel_help")),
            );
        }
        Next::None => {}
    }
    // The action sits under the words, so a long title or advice keeps the full width.
    let panel = col()
        .key(key.to_string())
        .role("status")
        // The title and detail read as two sentences, whatever ends the title.
        .label(
            if summary
                .title
                .ends_with(['.', '…', '?', '!', '。', '？', '！', '：', ':'])
            {
                t!(
                    "printers.status.label_joined",
                    title = summary.title,
                    detail = summary.detail
                )
            } else {
                t!(
                    "printers.status.label",
                    title = summary.title,
                    detail = summary.detail
                )
            },
        )
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .radius(crate::ui_theme::R_ROW)
        .fill(wash)
        .child(
            col()
                .key("words")
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .a11y_hidden()
                .child(
                    text(summary.title)
                        .key("title")
                        .font(ty::BODY_BOLD)
                        .color(ink)
                        .wrap(),
                )
                .child(
                    text(summary.detail)
                        .key("detail")
                        .font(ty::SMALL)
                        .color(p.ink2)
                        .wrap(),
                ),
        );
    if has_action {
        panel.child(actions.flex_wrap())
    } else {
        panel
    }
}

/// A printer's signal as a word, from its strength in dBm.
fn signal_words(rssi: i16) -> &'static str {
    match rssi {
        -65.. => t!("printers.found.signal_strong"),
        -80..=-66 => t!("printers.found.signal_fair"),
        _ => t!("printers.found.signal_weak"),
    }
}

/// The adapter's state in plain words, shared by the adapter line and About.
pub fn adapter_words(adapter: &AdapterView) -> String {
    adapter_words_in(adapter, Words::Shown)
}

/// [`adapter_words`] in the interface's language or, for the diagnostics report, in English.
pub fn adapter_words_in(adapter: &AdapterView, words: Words) -> String {
    match adapter {
        AdapterView::Unknown => words.text(k!("printers.adapter.unchecked")).into(),
        AdapterView::Checking => words.text(k!("printers.adapter.checking")).into(),
        AdapterView::Known(Adapter::Ready { name }) => {
            words.format(k!("printers.adapter.ready"), &[("name", name)])
        }
        AdapterView::Known(Adapter::Off { blocked }) => match blocked {
            Some(Block::Hardware) => words.text(k!("printers.adapter.hardware_blocked")).into(),
            Some(Block::Software) => words.text(k!("printers.adapter.software_blocked")).into(),
            None => words.text(k!("printers.adapter.off")).into(),
        },
        AdapterView::Known(Adapter::Missing) => words.text(k!("printers.adapter.missing")).into(),
        AdapterView::Known(Adapter::Unavailable(why)) => {
            words.format(k!("printers.adapter.unavailable"), &[("error", why)])
        }
    }
}

/// One line about the Bluetooth adapter, read from BlueZ without changing it.
pub fn adapter_line(s: &Studio, p: Pal) -> El {
    use crate::ui_widgets::{Segment, segmented};
    let vendor = s.discovery_vendor();
    if vendor == peelwell::printers::Vendor::Brother {
        return text(if cfg!(target_os = "linux") {
            "Brother USB · Linux usblp"
        } else {
            t!("printers.transport.brother_needs_linux")
        })
        .key("usb-transport")
        .font(ty::BODY)
        .color(p.ink2);
    }
    let phomemo = vendor == peelwell::printers::Vendor::Phomemo;
    // Phomemo models without a USB printer port reach Bluetooth only.
    if !cfg!(target_os = "linux") || (phomemo && !s.phomemo_usb_available()) {
        return bluetooth_adapter_line(s, p);
    }
    let segments = [
        (false, "transport-ble", "Bluetooth"),
        (
            true,
            "transport-usb",
            if phomemo {
                "USB"
            } else {
                t!("printers.transport.usb_serial")
            },
        ),
    ]
    .into_iter()
    .map(|(usb, key, label)| Segment {
        key,
        label: label.into(),
        selected: s.usb_selected == usb,
        on: Box::new(move |s| s.set_usb_selected(usb)),
    })
    .collect();
    let choices = segmented(
        p,
        "transport",
        t!("printers.transport.label"),
        "radio",
        segments,
    )
    .disabled(s.scanning || s.link == Link::Checking || s.job.is_some());
    let panel = col().key("connection").w_full().gap(8.0).child(choices);
    if s.usb_selected {
        panel
    } else {
        panel.child(bluetooth_adapter_line(s, p))
    }
}

fn bluetooth_adapter_line(s: &Studio, p: Pal) -> El {
    let dot = match &s.adapter {
        AdapterView::Unknown | AdapterView::Checking => p.ink3,
        AdapterView::Known(Adapter::Ready { .. }) => p.ok,
        AdapterView::Known(_) => p.warn,
    };
    let words = adapter_words(&s.adapter);
    row()
        .key("adapter")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            el().key("dot")
                .size(8.0, 8.0)
                .radius(4.0)
                .fill(dot)
                .a11y_hidden(),
        )
        .child(
            text(words)
                .key("text")
                .role("status")
                .font(ty::SMALL)
                .color(p.ink2)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(button(
            p,
            "adapter-refresh",
            t!("printers.adapter.refresh"),
            Kind::Quiet,
            s.adapter != AdapterView::Checking,
            |s, _| s.check_adapter(),
        ))
}

/// Scan results: choose a supported printer, or see why another device can't be used.
pub fn found(s: &Studio, p: Pal) -> El {
    let busy = s.job.is_some() || s.link == Link::Checking;
    let mut list = col()
        .key("printers")
        .w_full()
        .gap(6.0)
        .role("radiogroup")
        .label(t!("printers.found.label"))
        .focus_group();
    for pr in &s.printers {
        let selected = s.printer.as_deref() == Some(pr.id.as_str());
        let usable = pr.supported(s.experimental()) || crate::ui::printer::usb_id(&pr.id);
        // Why the printer can't be used, or that it's experimental: its tag, and its row's
        // spoken name.
        let why = match pr.model() {
            Some(m) if m.tier == peelwell::printers::Tier::Experimental && !usable => Some((
                t!("printers.found.experimental_off"),
                t!("printers.found.row_experimental_off", printer = pr.name),
            )),
            Some(m) if m.tier == peelwell::printers::Tier::Experimental => Some((
                t!("printers.found.experimental"),
                t!("printers.found.row_experimental", printer = pr.name),
            )),
            _ if !usable => Some((
                t!("printers.found.not_supported"),
                t!("printers.found.row_not_supported", printer = pr.name),
            )),
            _ => None,
        };
        let (id, name) = (pr.id.clone(), pr.name.clone());
        let mut item = row()
            .key(format!("printer-{}", pr.id))
            .role("radio")
            .label(
                why.as_ref()
                    .map_or_else(|| pr.name.clone(), |(_, spoken)| spoken.clone()),
            )
            .checked(selected)
            .focus_selected(selected)
            .w_full()
            .min_h(48.0)
            .px(12.0)
            .py(8.0)
            .gap(10.0)
            .center_y()
            .radius(crate::ui_theme::R_ROW)
            .fill(if selected {
                p.select
            } else {
                Color::TRANSPARENT
            })
            .border(1.0, if selected { p.accent } else { p.rule })
            .child(
                el().key("mark")
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .border(1.5, if selected { p.accent } else { p.ink3 })
                    .fill(if selected {
                        p.accent
                    } else {
                        Color::TRANSPARENT
                    })
                    .a11y_hidden(),
            )
            .child(
                col()
                    .key("who")
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .a11y_hidden()
                    .child(
                        text(&pr.name)
                            .key("name")
                            .font(ty::BODY_BOLD)
                            .color(p.ink)
                            .truncate(),
                    )
                    .child(
                        text(if pr.is_virtual() {
                            t!("printers.found.virtual_detail").to_string()
                        } else {
                            // The model and how well it's heard; its address is in Copy
                            // diagnostics.
                            let model = pr.model().map(|m| {
                                if m.has_geometry() {
                                    format!(
                                        "{} · {} dpi",
                                        peelwell::printers::display_name(m.name),
                                        m.dpi
                                    )
                                } else {
                                    peelwell::printers::display_name(m.name)
                                }
                            });
                            let signal = pr.rssi.map(|r| signal_words(r).to_string());
                            match (model, signal) {
                                (Some(m), Some(s)) => format!("{m} · {s}"),
                                (Some(m), None) => m,
                                (None, Some(s)) => s,
                                // A USB or serial port: its path is how to tell ports apart.
                                (None, None) => pr.id.clone(),
                            }
                        })
                        .key("id")
                        .font(ty::SMALL)
                        .color(p.ink3)
                        .wrap(),
                    ),
            );
        if !usable {
            item = item.disabled(true).child(
                text(why.map_or("", |(tag, _)| tag))
                    .key("tag")
                    .font(ty::LABEL)
                    .color(p.ink2)
                    .a11y_hidden(),
            );
        } else if selected {
            item = item.child(
                // A usable printer is tagged only when it's experimental.
                text(if why.is_none() {
                    t!("printers.found.chosen")
                } else {
                    t!("printers.found.experimental_chosen")
                })
                .key("tag")
                .font(ty::LABEL)
                .color(p.accent)
                .a11y_hidden(),
            );
        } else if !busy {
            item = item
                .focusable(true)
                .focus_ring(2.0, 1.0, p.ink)
                .cursor(Cursor::Pointer)
                .hover(p.hover)
                .press(p.press)
                .on_press(move |s: &mut Studio| s.choose_printer(&id, &name))
                .child(
                    text(t!("printers.found.use"))
                        .key("tag")
                        .font(ty::LABEL)
                        .color(p.ink)
                        .a11y_hidden(),
                );
        }
        list = list.child(item);
    }
    let heading = match (s.scanning, s.scanned_at) {
        (true, _) => t!("printers.found.scanning").to_string(),
        (false, Some(at)) if s.printers.is_empty() => {
            t!("printers.found.nothing_found", when = ago(at))
        }
        (false, Some(at)) => t!("printers.found.found", when = ago(at)),
        (false, None) => t!("printers.found.not_scanned").to_string(),
    };
    col()
        .key("found")
        .w_full()
        .gap(8.0)
        .child(
            row()
                .key("head")
                .w_full()
                .center_y()
                .child(text(heading).key("title").font(ty::LABEL).color(p.ink2))
                .child(spacer())
                .child(button(
                    p,
                    "scan",
                    if s.serial_selected() {
                        t!("printers.found.refresh_ports")
                    } else if s.scanning {
                        t!("printers.found.scanning")
                    } else {
                        t!("printers.found.scan")
                    },
                    // With no printer to choose yet, scanning is the next step.
                    if s.printer_summary().next == Next::Scan
                        && !matches!(s.prompt, Some(crate::ui::Prompt::Welcome(_)))
                    {
                        Kind::Primary
                    } else {
                        Kind::Secondary
                    },
                    !s.scanning && !busy,
                    |s, _| s.scan(),
                )),
        )
        .child(list)
}
