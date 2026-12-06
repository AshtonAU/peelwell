//! Preferences and portable archives use the same stores as the window.
use super::{Args, EDIT, Output, READ, REMOVE, SET, tool};
#[cfg(any(unix, windows))]
use crate::control;
use crate::{library::backup, settings};
use serde_json::{Value, json};

fn choices(values: &[&str]) -> Value {
    json!({"type":"string", "enum":values})
}

fn writable() -> Value {
    json!({
        "appearance":choices(&["system","light","dark"]),
        "language":{"type":["string","null"],"description":"Interface language ID, or null for system."},
        "launch":choices(&["library","last_design"]),
        "project_order":choices(&["recent","name"]),
        "show_samples":{"type":"boolean"},
        "units":choices(&["millimetres","inches"]),
        "open_scope":choices(&["variant","master"]),
        "size_step_mm":{"enum":crate::preferences::SIZE_STEPS},
        "proof_view":choices(&["artwork","finish","plain"]),
        "export_name":choices(&["variant","design_and_variant"]),
        "usual_product":{"type":["string","null"]},
        "label":{"type":"object","additionalProperties":false,"properties":{
            "width_mm":{"type":"number"},"height_mm":{"type":"number"},
            "quantity":{"type":"integer"},"brand":{"type":"string"},
            "stock":{"type":"string"},"ribbon":{"type":"string"},"layout":{"type":"string"}
        }},
        "features":{"type":"object","additionalProperties":false,"properties":{
            "order":{"type":"boolean"},"history":{"type":"boolean"},"assets":{"type":"boolean"},"finishes":{"type":"boolean"}
        }},
        "lineup_designs":{
            "type":"array",
            "items":{"type":"string"},
            "maxItems":crate::units::MAX_LINEUP_DESIGNS,
            "description":"Absolute paths of design files Press offers to print when lining up a new roll. A line-up label doesn't count toward the job; the first design whose current proof matches the job's printer and label size is used."
        }
    })
}

fn apply_patch(base: &mut Value, patch: &Value, properties: &Value) -> Result<(), String> {
    let entries = patch
        .as_object()
        .ok_or("Supply an object of preference changes.")?;
    for (key, value) in entries {
        let spec = properties
            .get(key)
            .ok_or_else(|| format!("Change {key} in Settings in the window."))?;
        if spec.get("properties").is_some() {
            apply_patch(&mut base[key], value, &spec["properties"])?;
        } else {
            base[key] = value.clone();
        }
    }
    Ok(())
}

pub(super) fn schemas() -> Vec<Value> {
    let zip = json!({"type":"string","description":"ZIP file in a permitted working folder."});
    vec![
        tool(
            "save_label_size",
            "Save label size",
            "Save a named roll width and feed length for use in new designs.",
            json!({"name":{"type":"string"},"across_mm":{"type":"number"},"along_mm":{"type":"number"}}),
            &["name", "across_mm", "along_mm"],
            EDIT,
        ),
        tool(
            "remove_label_size",
            "Remove saved size",
            "Remove a named custom size from the label library.",
            json!({"name":{"type":"string"},"confirm":{"const":true}}),
            &["name", "confirm"],
            REMOVE,
        ),
        tool(
            "read_diagnostics",
            "Read diagnostics",
            "Read the same English diagnostic facts as Copy diagnostics in the running window.",
            json!({}),
            &[],
            READ,
        ),
        tool(
            "read_print_log",
            "Read the last print log",
            "Read the latest local print diagnostic log. With no recorded run the log is null.",
            json!({}),
            &[],
            READ,
        ),
        tool(
            "reset_workspace_settings",
            "Reset workspace preferences",
            "Restore default interface, label and workspace choices. Keep hardware, folders and saved label sizes.",
            json!({"confirm":{"const":true}}),
            &["confirm"],
            REMOVE,
        ),
        tool(
            "read_settings",
            "Read preferences",
            "Read the validated preferences, including read-only hardware and folder choices.",
            json!({}),
            &[],
            READ,
        ),
        tool(
            "update_settings",
            "Change preferences",
            "Change interface and new-label defaults. Only supplied fields change.",
            json!({"changes":{"type":"object","additionalProperties":false,"properties":writable()}}),
            &["changes"],
            SET,
        ),
        tool(
            "backup_library",
            "Back up the library",
            "Save the Settings library archive to a new ZIP file.",
            json!({"path":zip}),
            &["path"],
            EDIT,
        ),
        tool(
            "restore_backup",
            "Restore a library backup",
            "Restore an archive while printing is idle. Existing designs with different contents are protected.",
            json!({"path":zip,"confirm":{"const":true}}),
            &["path", "confirm"],
            REMOVE,
        ),
    ]
}

pub(super) fn call(name: &str, a: &Args) -> Result<Output, String> {
    match name {
        "save_label_size"
        | "remove_label_size"
        | "reset_workspace_settings"
        | "read_settings"
        | "update_settings" => preferences(name, a, settings::Store::load()),
        "read_diagnostics" => {
            let r = crate::control::send(&crate::control::Request::Diagnostics)?;
            if !r.ok {
                return Err(r
                    .error
                    .unwrap_or_else(|| "Open the window and try again.".into()));
            }
            let facts = r
                .status
                .and_then(|s| s.diagnostics)
                .ok_or("Open the matching version of Peelwell first.")?;
            Ok(Output::json(json!({"diagnostics":facts})))
        }
        "read_print_log" => Ok(Output::json(
            json!({"log":crate::print_log::latest().map_err(|e|e.to_string())?}),
        )),
        _ => {
            let restore = name == "restore_backup";
            if restore {
                a.confirmed("Pass confirm: true to restore this archive.")?;
            }
            let path = super::paths::typed(a.path("path")?, &["zip"])?;
            #[cfg(windows)]
            let _guard = restore.then(control::guard_external_save).transpose()?;
            #[cfg(unix)]
            if restore
                && control::window_statuses()?
                    .iter()
                    .any(|s| s.printing || s.unsaved)
            {
                return Err("Save open edits and finish printing before restoring.".into());
            }
            super::paths::recheck(&path)?;
            let f = backup::Folders::current().map_err(|e| e.to_string())?;
            let result = if restore {
                backup::restore_portable(&path, &f)
            } else {
                backup::save_new(&path, &f)
            };
            result.map_err(|e| e.to_string())?;
            Ok(Output::json(json!({"path":path})))
        }
    }
}

fn preferences(name: &str, a: &Args, mut store: settings::Store) -> Result<Output, String> {
    if let Some(problem) = &store.problem {
        return Err(problem.clone());
    }
    match name {
        "save_label_size" | "remove_label_size" => {
            if name == "save_label_size" {
                store.add_label_size(crate::labels::Custom {
                    name: a.str("name")?.trim().into(),
                    across_mm: a.f32("across_mm")?,
                    along_mm: a.f32("along_mm")?,
                })?;
            } else {
                a.confirmed("Pass confirm: true to remove the saved size.")?;
                store.remove_label_size(a.str("name")?)?;
            }
            Ok(Output::json(json!({"labels":store.settings.labels})))
        }
        "reset_workspace_settings" => {
            a.confirmed("Pass confirm: true to reset workspace preferences.")?;
            store.change(|current| {
                current.apply_workspace_preferences(settings::Settings::default());
            })?;
            Ok(Output::json(json!(store.settings)))
        }
        _ => {
            let update = name == "update_settings";
            if update {
                let patch = a.get("changes").ok_or("Supply changes.")?;
                store.try_change(|s| {
                    let mut value = json!(s);
                    apply_patch(&mut value, patch, &writable())?;
                    let next: settings::Settings = serde_json::from_value(value)
                        .map_err(|e| format!("Check the preference value: {e}"))?;
                    if next.clone().sanitised() != next {
                        return Err("Choose a supported preference value or label size.".into());
                    }
                    *s = next;
                    Ok(())
                })?;
            }
            Ok(Output::json(json!(store.settings)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_operations_preserve_hardware_choices_and_handle_missing_sizes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json");
        std::fs::write(&path, br#"{"version":1,"experimental":true}"#).unwrap();
        let prefs = |name, input: Value| {
            let args = Args::new(&input).unwrap();
            preferences(
                name,
                &args,
                settings::Store::from_dir(Some(temp.path().into())),
            )
            .map(|out| serde_json::from_str::<Value>(&out.text).unwrap())
        };
        assert_eq!(
            prefs("read_settings", json!({})).unwrap()["experimental"],
            true
        );
        assert!(prefs("update_settings", json!({"changes":{"experimental":false}})).is_err());
        assert_eq!(
            prefs(
                "update_settings",
                json!({"changes":{"label":{"brand":"Studio"}}})
            )
            .unwrap()["label"]["brand"],
            "Studio"
        );
        // Line-up designs: absolute paths only, read back as written.
        let promo = temp.path().join("promo.peelwell");
        assert_eq!(
            prefs(
                "update_settings",
                json!({"changes":{"lineup_designs":[promo]}})
            )
            .unwrap()["lineup_designs"],
            json!([promo])
        );
        assert_eq!(
            prefs("read_settings", json!({})).unwrap()["lineup_designs"],
            json!([promo])
        );
        assert!(
            prefs(
                "update_settings",
                json!({"changes":{"lineup_designs":["relative.peelwell"]}})
            )
            .is_err()
        );
        assert!(
            prefs(
                "update_settings",
                json!({"changes":{"lineup_designs":[promo, promo]}})
            )
            .is_err()
        );
        let size = json!({"name":"Shelf edge","across_mm":40,"along_mm":20});
        assert_eq!(
            prefs("save_label_size", size.clone()).unwrap()["labels"][0]["name"],
            "Shelf edge"
        );
        assert!(prefs("save_label_size", size).is_err());
        let reset = prefs("reset_workspace_settings", json!({"confirm":true})).unwrap();
        assert_eq!(reset["experimental"], true);
        assert_eq!(reset["labels"].as_array().unwrap().len(), 1);
        assert_ne!(reset["label"]["brand"], "Studio");
        assert!(prefs("remove_label_size", json!({"name":"Shelf edge"})).is_err());
        let remove = json!({"name":"Shelf edge","confirm":true});
        assert_eq!(
            prefs("remove_label_size", remove.clone()).unwrap()["labels"],
            json!([])
        );
        assert!(prefs("remove_label_size", remove).is_err());
        std::fs::write(&path, b"unreadable").unwrap();
        assert!(prefs("reset_workspace_settings", json!({"confirm":true})).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"unreadable");
    }

    #[test]
    fn diagnostic_reads_have_no_caller_selected_paths() {
        for name in ["read_diagnostics", "read_print_log"] {
            let input = json!({"path":"an unrelated file"});
            assert_eq!(
                crate::agent::call(name, &input).unwrap_err(),
                Args::new(&input).unwrap().only(&[]).unwrap_err()
            );
        }
    }

    #[test]
    fn portable_archives_require_an_idle_press_and_keep_local_device_preferences() {
        let temp = crate::agent::paths::fixture_folder();
        let folders = |name| {
            let base = temp.path().join(name);
            backup::Folders {
                config: base.join("config"),
                state: base.join("state"),
                data: base.join("data"),
            }
        };
        let source = folders("source");
        let destination = folders("restored");
        let set = |f: &backup::Folders, prefs: Value| {
            std::fs::create_dir_all(&f.config).unwrap();
            std::fs::write(f.config.join("settings.json"), prefs.to_string()).unwrap();
        };
        set(
            &source,
            json!({"version":1,"experimental":true,"appearance":"light"}),
        );
        let keep = temp.path().join("my-labels");
        set(
            &destination,
            json!({"version":1,"design_folder":keep,"appearance":"dark"}),
        );
        let archive = temp.path().join("library.zip");
        backup::save_new(&archive, &source).unwrap();
        assert!(backup::save_new(&archive, &source).is_err());
        std::fs::create_dir_all(&destination.state).unwrap();
        let activity =
            std::fs::File::create(destination.state.join("stock.printing.lock")).unwrap();
        activity.lock().unwrap();
        let restore = || backup::restore_portable(&archive, &destination);
        assert!(restore().unwrap_err().to_string().contains("printing"));
        let read = || {
            settings::read_backup(&destination.config.join("settings.json"))
                .unwrap()
                .unwrap()
        };
        assert_eq!(read().appearance, settings::Appearance::Dark);
        drop(activity);
        restore().unwrap();
        let restored = read();
        assert_eq!(restored.appearance, settings::Appearance::Light);
        assert_eq!(restored.design_folder.as_ref(), Some(&keep));
        assert!(!restored.experimental);
    }
}
