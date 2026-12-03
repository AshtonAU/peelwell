//! Files and export.

use super::*;

pub(super) fn files_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    let folder = match &st.design_folder {
        Some(d) if d.is_dir() => d.display().to_string(),
        Some(d) => t!("settings.files.folder_missing", path = d.display()),
        None => t!("settings.files.folder_unset").into(),
    };
    let mut buttons = row().key("folder-buttons").gap(8.0).child(button(
        p,
        "choose-folder",
        t!("settings.files.choose_folder"),
        Kind::Secondary,
        true,
        |s: &mut Studio, tx| {
            let options = rune::FileDialogOptions {
                title: t!("settings.files.folder_dialog_title").into(),
                directory: s.prefs.settings.design_folder.clone(),
                ..Default::default()
            };
            tx.open_folder(options, |s: &mut Studio, result, _| match result {
                Ok(Some(dir)) => s.change_settings(|p| p.design_folder = Some(dir)),
                Ok(None) => {}
                Err(e) => s.say(
                    Tone::Bad,
                    t!("settings.files.folder_picker_failed", error = e),
                ),
            });
        },
    ));
    if st.design_folder.is_some() {
        buttons = buttons.child(button(
            p,
            "clear-folder",
            t!("common.clear"),
            Kind::Quiet,
            true,
            |s, _| s.change_settings(|p| p.design_folder = None),
        ));
    }
    vec![
        setting(
            p,
            "folder",
            t!("settings.files.folder.title"),
            t!("settings.files.folder.detail"),
            col()
                .key("folder-control")
                .gap(8.0)
                .child(text(folder).key("path").font(ty::BODY).color(p.ink).wrap())
                .child(buttons),
        ),
        setting(
            p,
            "export-name",
            t!("settings.files.export_name.title"),
            t!("settings.files.export_name.detail"),
            choice(
                p,
                "export-choice",
                t!("settings.files.export_name.title"),
                st.export_name,
                vec![
                    (
                        "export-variant",
                        t!("settings.files.export_name.variant").into(),
                        ExportName::Variant,
                    ),
                    (
                        "export-both",
                        t!("settings.files.export_name.design_and_variant").into(),
                        ExportName::DesignAndVariant,
                    ),
                ],
                |s, v| s.export_name = v,
            ),
        ),
        note(p, "export-note", t!("settings.files.export_note"), None),
    ]
}
