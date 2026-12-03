//! About and diagnostics, and resetting preferences.

use std::fmt::Display;

use rune_i18n::Key as Message;

use super::*;

/// The language a diagnostics fact is written in: the interface's on the About page, English
/// in the report copied for support, so whoever receives it can read it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Words {
    Shown,
    English,
}

impl Words {
    pub(crate) fn text(self, message: Message) -> &'static str {
        match self {
            Words::Shown => crate::i18n::tr(message),
            Words::English => crate::i18n::english(message),
        }
    }

    pub(crate) fn format(self, message: Message, args: &[(&str, &dyn Display)]) -> String {
        rune_i18n::render(self.text(message), args)
    }

    /// `n` things, by English's two plural forms or the current language's own.
    fn count(self, n: usize, one: Message, other: Message, shown: String) -> String {
        match self {
            Words::Shown => shown,
            Words::English => rune_i18n::render(
                self.text(if n == 1 { one } else { other }),
                &[("count", &n)],
            ),
        }
    }
}

#[cfg(target_os = "linux")]
fn bluetooth_adapters(words: Words) -> String {
    if cfg!(test) || peelwell::device::simulation().is_some() {
        return words.text(k!("settings.about.adapters_unreported")).into();
    }
    match std::fs::read_dir("/sys/class/bluetooth") {
        Ok(entries) => {
            let names: Vec<String> = entries
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.contains(':'))
                .collect();
            if names.is_empty() {
                words.text(k!("settings.about.adapters_none")).into()
            } else {
                names.join(", ")
            }
        }
        Err(_) => words.text(k!("settings.about.adapters_unreported")).into(),
    }
}

pub(super) fn rune_revision() -> &'static str {
    let manifest = include_str!("../../Cargo.toml");
    manifest
        .lines()
        .find(|l| l.starts_with("rune ="))
        .and_then(|l| l.split("rev = \"").nth(1))
        .and_then(|r| r.split('"').next())
        .map_or("unknown", |r| &r[..r.len().min(12)])
}

/// Plain-text facts for the About page, in the interface's language, and for "Copy
/// diagnostics", in English. Words other screens supply (the printer's state, a scan error)
/// come in the interface's language either way.
pub fn diagnostics(s: &Studio, words: Words) -> Vec<(&'static str, String)> {
    let lib = &s.library;
    let state = peelwell::dirs::state_dir();
    let unavailable = || words.text(k!("settings.about.unavailable")).to_string();
    let (groups, designs, quick, missing) = (
        lib.projects.len(),
        lib.designs.len(),
        lib.unfiled_count(),
        lib.unavailable.len(),
    );
    let mut facts = vec![(
        words.text(k!("settings.about.fact.version")),
        format!("Peelwell {}", env!("CARGO_PKG_VERSION")),
    )];
    // Facts for whoever helps with a problem, not for the About page.
    if words == Words::English {
        facts.push((
            words.text(k!("settings.about.fact.build")),
            if cfg!(debug_assertions) {
                words.text(k!("settings.about.build_development")).into()
            } else {
                words.text(k!("settings.about.build_release")).into()
            },
        ));
        facts.push((
            words.text(k!("settings.about.fact.rune_revision")),
            rune_revision().into(),
        ));
    }
    facts.extend([
        (
            words.text(k!("settings.about.fact.system")),
            format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ),
        (
            words.text(k!("settings.about.fact.settings_file")),
            s.prefs
                .path()
                .map_or_else(unavailable, |p| p.display().to_string()),
        ),
        (
            words.text(k!("settings.about.fact.library_data")),
            state.map_or_else(unavailable, |p| {
                p.join("catalogue.json").display().to_string()
            }),
        ),
        (
            words.text(k!("settings.about.fact.library")),
            [
                words.count(
                    groups,
                    k!("count.projects.one"),
                    k!("count.projects.other"),
                    tn!("count.projects", groups),
                ),
                words.count(
                    designs,
                    k!("count.designs.one"),
                    k!("count.designs.other"),
                    tn!("count.designs", designs),
                ),
                words.count(
                    quick,
                    k!("count.quick_labels.one"),
                    k!("count.quick_labels.other"),
                    tn!("count.quick_labels", quick),
                ),
                words.count(
                    missing,
                    k!("count.missing_files.one"),
                    k!("count.missing_files.other"),
                    tn!("count.missing_files", missing),
                ),
            ]
            .join(" · "),
        ),
        (
            words.text(k!("settings.about.fact.bluetooth_adapter")),
            match &s.adapter {
                #[cfg(target_os = "linux")]
                adapter if *adapter != crate::ui::AdapterView::Checking => words.format(
                    k!("settings.about.adapter_with_present"),
                    &[
                        (
                            "adapter",
                            &crate::printer_view::adapter_words_in(adapter, words),
                        ),
                        ("adapters", &bluetooth_adapters(words)),
                    ],
                ),
                adapter => crate::printer_view::adapter_words_in(adapter, words),
            },
        ),
        (
            words.text(k!("settings.about.fact.printer")),
            match s.selected_name() {
                Some(name) => {
                    let sum = s.printer_summary();
                    let title = if sum.title.contains(name.as_str()) {
                        sum.title
                    } else {
                        format!("{name} · {}", sum.title)
                    };
                    match s.printer.as_deref() {
                        Some(id) if words == Words::English && id != crate::ui::VIRTUAL_PRINTER => {
                            format!("{title} ({id})")
                        }
                        _ => title,
                    }
                }
                None => words.text(k!("settings.about.no_printer")).into(),
            },
        ),
        (
            words.text(k!("settings.about.fact.printers_found")),
            if s.printers.is_empty() {
                s.scan_error.as_ref().map_or_else(
                    || words.text(k!("settings.about.not_scanned")).into(),
                    |e| e.detail.clone(),
                )
            } else {
                s.printers
                    .iter()
                    .map(|p| {
                        // The address tells two printers of one name apart for support.
                        let name = if words == Words::English && !p.is_virtual() {
                            format!("{} ({})", p.name, p.id)
                        } else {
                            p.name.clone()
                        };
                        if p.supported(s.experimental()) {
                            name
                        } else {
                            words.format(
                                k!("settings.about.printer_not_supported"),
                                &[("printer", &name)],
                            )
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        ),
        (
            words.text(k!("settings.about.fact.new_designs")),
            words.format(
                if s.prefs.settings.experimental {
                    k!("settings.about.new_designs_experimental")
                } else {
                    k!("settings.about.new_designs")
                },
                &[
                    (
                        "printer",
                        &peelwell::printers::display_name(&s.prefs.settings.printer_model),
                    ),
                    ("density", &s.prefs.settings.density),
                ],
            ),
        ),
        (words.text(k!("settings.about.fact.units")), unit().into()),
    ]);
    facts
}

pub(super) fn about_page(s: &Studio, p: Pal) -> Vec<El> {
    let mut facts = col().key("facts").w_full();
    let list = diagnostics(s, Words::Shown);
    for (i, (k, v)) in list.into_iter().enumerate() {
        facts = facts.child(fact(p, &format!("fact-{i}"), k, v));
    }
    vec![
        super::updates::section(s, p),
        facts,
        row()
            .key("about-actions")
            .gap(8.0)
            .child(button(
                p,
                "copy-diagnostics",
                t!("settings.about.copy_diagnostics"),
                Kind::Secondary,
                true,
                |s, tx| {
                    // English, for whoever helps with the problem.
                    let text = diagnostics(s, Words::English)
                        .into_iter()
                        .map(|(k, v)| format!("{k}: {v}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    tx.copy(text);
                    s.say(Tone::Good, t!("settings.about.copied_diagnostics"));
                },
            ))
            .child(button(
                p,
                "open-settings-folder",
                t!("settings.about.open_settings_folder"),
                Kind::Quiet,
                true,
                |s, _| {
                    let dir = s
                        .prefs
                        .path()
                        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
                    crate::desktop::open_folder(s, dir)
                },
            ))
            .child(button(
                p,
                "open-library-folder",
                t!("settings.about.open_library_folder"),
                Kind::Quiet,
                true,
                |s, _| crate::desktop::open_folder(s, peelwell::dirs::state_dir()),
            )),
        row()
            .key("print-log-actions")
            .gap(8.0)
            .flex_wrap()
            .child(button(
                p,
                "copy-print-log",
                t!("settings.about.copy_log"),
                Kind::Secondary,
                true,
                |s, tx| match peelwell::print_log::latest() {
                    Ok(Some(log)) => {
                        tx.copy(log);
                        s.say(Tone::Good, t!("settings.about.log_copied"));
                    }
                    Ok(None) => s.say(Tone::Info, t!("settings.about.no_log")),
                    Err(e) => s.say(Tone::Bad, t!("settings.about.log_error", error = e)),
                },
            ))
            .child(button(
                p,
                "show-print-logs",
                t!("settings.about.show_logs"),
                Kind::Quiet,
                true,
                |s, _| {
                    let dir = peelwell::print_log::directory();
                    if let Some(path) = &dir
                        && let Err(e) = std::fs::create_dir_all(path)
                    {
                        return s.say(Tone::Bad, t!("settings.about.log_error", error = e));
                    }
                    crate::desktop::open_folder(s, dir)
                },
            )),
        setting(
            p,
            "reset",
            t!("settings.about.reset.title"),
            t!("settings.about.reset.detail"),
            button(
                p,
                "reset-settings",
                t!("settings.about.reset.button"),
                Kind::Danger,
                true,
                |s, _| s.prompt = Some(Prompt::ResetSettings),
            ),
        ),
        legal(p),
    ]
}

/// The licence and the trademark notice, in the interface's language.
fn legal(p: Pal) -> El {
    let line = |key: &str, words: &str| {
        text(words)
            .key(key.to_string())
            .font(ty::META)
            .color(p.ink2)
            .w_full()
            .wrap()
    };
    col()
        .key("legal")
        .w_full()
        .gap(8.0)
        .child(line("licence", t!("settings.about.licence")))
        .child(line("trademarks", t!("settings.about.trademarks")))
}

pub fn reset_dialog(_: &Studio, p: Pal) -> (String, Vec<El>, Vec<El>) {
    (
        t!("settings.about.reset_dialog.title").into(),
        vec![
            text(t!("settings.about.reset_dialog.body"))
                .key("body")
                .font(ty::BODY)
                .color(p.ink2)
                .wrap(),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            )
            .default_button(),
            button(
                p,
                "confirm",
                t!("settings.about.reset_dialog.confirm"),
                Kind::Danger,
                true,
                |s, _| {
                    s.prompt = None;
                    if let Err(reason) = s.prefs.reset() {
                        return s.say(Tone::Warn, reason);
                    }
                    crate::i18n::apply(s.prefs.settings.language.as_deref());
                    s.prefs.reword_problem();
                    after_change(s);
                    s.sf = Fields::from(&s.prefs.settings);
                    s.say(Tone::Info, t!("settings.about.reset_dialog.done"));
                },
            ),
        ],
    )
}
