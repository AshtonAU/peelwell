//! Appearance, and library and startup.

use super::*;

pub(super) fn library_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    let last =
        st.last_design
            .as_ref()
            .map_or(t!("settings.library.no_last_design").to_string(), |d| {
                let file = d.file_name().map_or_else(
                    || d.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                if d.is_file() {
                    t!("settings.library.last_design", file = file)
                } else {
                    t!("settings.library.last_design_missing", file = file)
                }
            });
    vec![
        super::backups::backup_controls(s, p),
        setting(
            p,
            "welcome",
            t!("setup.title"),
            t!("setup.detail"),
            button(
                p,
                "open-welcome",
                t!("setup.open"),
                Kind::Secondary,
                s.job.is_none(),
                |s, _| {
                    s.stock_ui.refresh();
                    s.f.model_query = TextEdit::new("");
                    s.prompt = Some(Prompt::Welcome(WelcomeStep::Printer));
                },
            ),
        ),
        setting(
            p,
            "launch",
            t!("settings.library.launch.title"),
            &t!("settings.library.launch.detail", last_design = last),
            choice_then(
                p,
                "launch-choice",
                t!("settings.library.launch.title"),
                st.launch,
                vec![
                    (
                        "launch-library",
                        t!("settings.library.launch.show_projects").into(),
                        Launch::Library,
                    ),
                    (
                        "launch-last",
                        t!("settings.library.launch.reopen_last").into(),
                        Launch::LastDesign,
                    ),
                ],
                |s, v| s.launch = v,
                preference_only,
            ),
        ),
        setting(
            p,
            "order",
            t!("settings.library.order.title"),
            t!("settings.library.order.detail"),
            choice_then(
                p,
                "order-choice",
                t!("settings.library.order.label"),
                st.project_order,
                vec![
                    (
                        "order-recent",
                        t!("settings.library.order.recent").into(),
                        ProjectOrder::Recent,
                    ),
                    (
                        "order-name",
                        t!("settings.library.order.name").into(),
                        ProjectOrder::Name,
                    ),
                ],
                |s, v| s.project_order = v,
                preference_only,
            ),
        ),
        toggle_then(
            p,
            "samples",
            t!("settings.library.samples.title"),
            t!("settings.library.samples.detail"),
            st.show_samples,
            |s, v| s.show_samples = v,
            preference_only,
        ),
    ]
}

/// The interface languages as a list of choices: System first, then each language by the name
/// it calls itself. A choice applies at once, to every screen and to Rune's own menus.
fn language_choice(s: &Studio, p: Pal) -> El {
    let current = s.prefs.settings.language.as_deref();
    let system = t!(
        "settings.appearance.language.system_now",
        language = crate::i18n::system_language().label()
    );
    let options = std::iter::once(("language-system".to_string(), system, None)).chain(
        crate::i18n::languages().iter().map(|language| {
            (
                format!("language-{}", language.id()),
                language.label().to_string(),
                Some(language.id()),
            )
        }),
    );
    let mut list = col()
        .key("language-choice")
        .role("radiogroup")
        .label(t!("settings.appearance.language.label"))
        .w_full()
        .gap(2.0)
        .focus_group()
        .focus_follows();
    for (key, name, id) in options {
        let active = current == id;
        list = list.child(
            row()
                .key(key)
                .w_full()
                .h(crate::ui_theme::CONTROL_H)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .radius(R_CONTROL)
                .fill(if active { p.select } else { Color::TRANSPARENT })
                .role("radio")
                .label(name.clone())
                .checked(active)
                .focus_selected(active)
                .focusable(true)
                .focus_ring(2.0, 0.0, p.accent)
                .cursor(Cursor::Pointer)
                .hover(p.hover)
                .press(p.press)
                .on_press(move |s: &mut Studio| {
                    let choice = id.map(str::to_string);
                    s.change_settings(|settings| settings.language = choice);
                    crate::i18n::apply(id);
                    s.prefs.reword_problem();
                })
                .child(
                    text(name)
                        .key("name")
                        .font(if active { ty::BODY_BOLD } else { ty::BODY })
                        .color(p.ink)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    // A fixed slot, so the tick lines up whichever row holds it.
                    row().key("tick-slot").w(16.0).children(active.then(|| {
                        rune::icon(&icons::CHECK, 16.0)
                            .key("tick")
                            .color(p.ink)
                            .a11y_hidden()
                    })),
                ),
        );
    }
    list
}

pub(super) fn appearance_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    vec![
        tall_setting(
            p,
            "language",
            t!("settings.appearance.language.title"),
            t!("settings.appearance.language.detail"),
            language_choice(s, p),
        ),
        setting(
            p,
            "appearance",
            t!("settings.appearance.theme.title"),
            t!("settings.appearance.theme.detail"),
            choice_then(
                p,
                "appearance-choice",
                t!("settings.appearance.theme.label"),
                st.appearance,
                vec![
                    (
                        "appearance-system",
                        t!("settings.appearance.theme.system").into(),
                        Appearance::System,
                    ),
                    (
                        "appearance-light",
                        t!("settings.appearance.theme.light").into(),
                        Appearance::Light,
                    ),
                    (
                        "appearance-dark",
                        t!("settings.appearance.theme.dark").into(),
                        Appearance::Dark,
                    ),
                ],
                |s, v| s.appearance = v,
                preference_only,
            ),
        ),
        setting(
            p,
            "proof-view",
            t!("settings.appearance.proof_view.title"),
            t!("settings.appearance.proof_view.detail"),
            choice(
                p,
                "proof-choice",
                t!("settings.appearance.proof_view.label"),
                st.proof_view,
                vec![
                    (
                        "proof-artwork",
                        t!("settings.appearance.proof_view.artwork").into(),
                        ProofView::Artwork,
                    ),
                    (
                        "proof-finish",
                        t!("settings.appearance.proof_view.print").into(),
                        ProofView::Finish,
                    ),
                    (
                        "proof-plain",
                        t!("settings.appearance.proof_view.dots").into(),
                        ProofView::Plain,
                    ),
                ],
                |s, v| s.proof_view = v,
            ),
        ),
    ]
}
