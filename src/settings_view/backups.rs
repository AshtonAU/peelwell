//! Backup and restoration share the same library snapshot format.
use super::*;
use crate::library::backup;
use std::path::Path;

pub(super) fn backup_controls(s: &Studio, p: Pal) -> El {
    let available = s.job.is_none() && !s.dirty();
    let controls = row()
        .key("backup-actions")
        .center_y()
        .gap(8.)
        .child(button(
            p,
            "backup-save",
            t!("backup.save"),
            Kind::Secondary,
            available,
            |_, tx| {
                let options = rune::FileDialogOptions {
                    title: t!("backup.save").into(),
                    file_name: Some("Peelwell.zip".into()),
                    ..Default::default()
                }
                .filter("ZIP", &["zip"]);
                tx.save_file(options, |s: &mut Studio, result, _| match result {
                    Ok(Some(path)) if s.job.is_none() && !s.dirty() => {
                        run(s, path, false);
                    }
                    Ok(Some(_)) => s.say(Tone::Warn, t!("backup.busy")),
                    Ok(None) => (),
                    Err(error) => s.say(Tone::Bad, t!("backup.failed", error = error)),
                });
            },
        ))
        .child(button(
            p,
            "backup-restore",
            t!("backup.restore"),
            Kind::Secondary,
            available,
            |_, tx| {
                let options = rune::FileDialogOptions {
                    title: t!("backup.restore").into(),
                    ..Default::default()
                }
                .filter("ZIP", &["zip"]);
                tx.open_file(options, |s: &mut Studio, result, tx| match result {
                    Ok(Some(path)) if s.job.is_none() && !s.dirty() => {
                        s.prompt = Some(Prompt::RestoreBackup(path));
                        tx.focus("cancel", true);
                    }
                    Ok(Some(_)) => s.say(Tone::Warn, t!("backup.busy")),
                    Ok(None) => (),
                    Err(error) => s.say(Tone::Bad, t!("backup.failed", error = error)),
                });
            },
        ));
    setting(
        p,
        "library-backup",
        t!("backup.title"),
        t!("backup.detail"),
        controls,
    )
}

pub(crate) fn restore_dialog(s: &Studio, p: Pal, path: &Path) -> (String, Vec<El>, Vec<El>) {
    let path = path.to_owned();
    let body = vec![
        text(t!("backup.warning"))
            .key("warning")
            .font(ty::BODY)
            .color(p.ink2)
            .wrap(),
        text(
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        )
        .key("archive-name")
        .font(ty::LABEL)
        .color(p.ink)
        .wrap(),
    ];
    let actions = vec![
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
            "confirm-restore",
            t!("backup.restore"),
            Kind::Danger,
            s.job.is_none() && !s.dirty(),
            move |s, _| {
                s.prompt = None;
                if s.job.is_some() || s.dirty() {
                    return;
                }
                run(s, path.clone(), true);
            },
        ),
    ];
    (t!("backup.confirm").into(), body, actions)
}

fn run(s: &mut Studio, path: std::path::PathBuf, restore: bool) {
    let Some(handle) = s.handle.clone() else {
        return s.say(Tone::Bad, t!("workflow.documents.no_window"));
    };
    s.prompt = Some(if restore {
        Prompt::RestoringBackup
    } else {
        Prompt::WritingBackup
    });
    let work = move || {
        backup::Folders::current()
            .and_then(|f| {
                if restore {
                    backup::restore(&path, &f)
                } else {
                    backup::save(&path, &f)
                }
            })
            .map_err(|e| e.to_string())
    };
    let finish = move |s: &mut Studio, result: Result<(), String>| {
        s.prompt = None;
        match result {
            Ok(()) if restore => {
                s.prefs = crate::settings::Store::load();
                crate::i18n::apply(s.prefs.settings.language.as_deref());
                s.sf = Fields::from(&s.prefs.settings);
                s.assets.reload();
                s.stock_ui.refresh();
                s.library.refresh();
                super::controls::after_change(s);
                s.say(Tone::Good, t!("backup.restored"));
            }
            Ok(()) => s.say(Tone::Good, t!("backup.done")),
            Err(error) => s.say(Tone::Bad, t!("backup.failed", error = error)),
        }
    };
    if rune::tooling::is_headless() {
        finish(s, work());
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("peelwell-library-backup".into())
        .spawn(move || {
            let result = work();
            handle.update(move |s, _| finish(s, result));
        });
    if let Err(error) = spawned {
        s.prompt = None;
        s.say(Tone::Bad, t!("backup.failed", error = error));
    }
}
