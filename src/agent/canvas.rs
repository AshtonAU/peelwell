//! Window canvas controls and clipboard-independent copies of saved layers.
use super::{Args, EDIT, Output, REMOVE, SET, args, design, path, tool};
use crate::control::{self, CanvasAction, Request};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) fn schemas() -> Vec<Value> {
    let layers = json!({"type":"array","items":{"oneOf":[{"type":"string"},{"type":"integer","minimum":0}]},"description":"Layer names or zero-based indices. Copies preserve their stacking order."});
    let confirm = json!({"type":"boolean","const":true});
    vec![
        tool(
            "app_select_layers",
            "Select canvas layers",
            "Select named or indexed layers in the open saved design. An empty array clears the selection.",
            json!({"path":path(),"layers":layers}),
            &["path", "layers"],
            SET,
        ),
        tool(
            "app_set_canvas",
            "Change canvas controls",
            "Set the window's zoom, pan, grid spacing or rulers without changing the design. Pan uses fractions of half the zoomed label width and height.",
            json!({"path":path(),"zoom_percent":{"type":"integer","minimum":1,"maximum":800},"fit":{"type":"boolean"},"pan":{"type":"array","items":{"type":"number","minimum":-1,"maximum":1},"minItems":2,"maxItems":2},"grid_mm":{"enum":[0,1,2,5]},"rulers":{"type":"boolean"}}),
            &["path"],
            SET,
        ),
        tool(
            "app_undo",
            "Undo saved edit",
            "Undo and save one artwork edit in the open saved design. Production counts and proofs remain frozen.",
            json!({"path":path(),"confirm":confirm}),
            &["path", "confirm"],
            REMOVE,
        ),
        tool(
            "app_redo",
            "Redo saved edit",
            "Redo and save one artwork edit in the open saved design after an undo.",
            json!({"path":path(),"confirm":confirm}),
            &["path", "confirm"],
            REMOVE,
        ),
        tool(
            "duplicate_layers",
            "Duplicate layers",
            "Duplicate layers into the same saved design, preserving stack order and remapping their groups.",
            json!({"path":path(),"layers":layers}),
            &["path", "layers"],
            EDIT,
        ),
        tool(
            "copy_layers",
            "Copy layers between designs",
            "Copy selected layers to the front of another existing saved design with the same four-dot offset as Paste.",
            json!({"path":path(),"layers":layers,"to":path()}),
            &["path", "layers", "to"],
            EDIT,
        ),
    ]
}

pub(super) fn call(name: &str, a: &Args) -> Result<Output, String> {
    let (path, source) = a.design()?;
    let indices = || -> Result<BTreeSet<usize>, String> {
        a.array("layers")?
            .iter()
            .map(|v| args::layer_index(&source, Some(v)))
            .collect()
    };
    let action = match name {
        "duplicate_layers" | "copy_layers" => {
            let picked = indices()?;
            if picked.is_empty() {
                return Err("Choose at least one layer to copy.".into());
            }
            let from_dpi = source.master.dpi;
            let mut layers: Vec<_> = picked
                .into_iter()
                .map(|i| source.master.layers[i].clone())
                .collect();
            let (destination, mut next) = if name == "copy_layers" {
                let dest = a.design_path("to")?;
                let next = crate::Project::load(&dest)?;
                (dest, next)
            } else {
                (path, source)
            };
            for layer in &mut layers {
                layer.rescale(from_dpi, next.master.dpi)?;
            }
            let added = crate::arrange::paste_layers(&mut next.master.layers, layers, 4.)?;
            design::save(&next, &destination)?;
            return Ok(Output::json(
                json!({"saved":destination,"layers":added.collect::<Vec<_>>()}),
            ));
        }
        "app_select_layers" => CanvasAction::Select {
            layers: indices()?.into_iter().collect(),
        },
        "app_undo" | "app_redo" => {
            a.confirmed("Confirm the saved artwork edit with confirm: true.")?;
            if name == "app_undo" {
                CanvasAction::Undo
            } else {
                CanvasAction::Redo
            }
        }
        _ => {
            let pan = a
                .get("pan")
                .map(|p| {
                    serde_json::from_value::<[f32; 2]>(p.clone())
                        .map_err(|_| "Supply two pan fractions from -1 to 1.")
                })
                .transpose()?;
            CanvasAction::Set {
                zoom: a.opt_u32("zoom_percent")?,
                fit: a.bool_or("fit", false)?,
                pan,
                grid_mm: a.opt_u32("grid_mm")?,
                rulers: a.opt_bool("rulers")?,
            }
        }
    };
    let digest = source
        .saved_digest()
        .ok_or("Open a saved design.")?
        .to_string();
    let response = control::send(&Request::Canvas {
        path,
        digest,
        action,
    })
    .map_err(String::from)?;
    if !response.ok {
        return Err(response
            .error
            .unwrap_or_else(|| "The window refused the canvas change.".into()));
    }
    Ok(Output::json(json!({"status":response.status})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Layer, LayerKind, Project};

    fn design() -> Project {
        let mut p = Project::demo();
        for (i, name) in ["Border", "Marker"].into_iter().enumerate() {
            p.master.layers.push(Layer {
                name: name.into(),
                x: 4. + 8. * i as f32,
                y: 4.,
                width: 8.,
                height: 8.,
                rotation: 0.,
                group: Some(1),
                locked: false,
                hidden: false,
                kind: LayerKind::shape("rect", 1.),
            });
        }
        p
    }

    #[test]
    fn pasted_layers_keep_stack_order_offset_and_independent_groups() {
        let dir = crate::agent::paths::fixture_folder();
        let source = dir.path().join("source.peelwell");
        let destination = dir.path().join("destination.peelwell");
        let original = design();
        original.save(&source).unwrap();
        original.save(&destination).unwrap();
        for (name, path) in [("copy_layers", &destination), ("duplicate_layers", &source)] {
            let mut args = json!({"path":source,"layers":["Marker",0,"Marker"]});
            if name == "copy_layers" {
                args["to"] = json!(destination);
            }
            let out = call(name, &Args::new(&args).unwrap()).unwrap();
            let json: Value = serde_json::from_str(&out.text).unwrap();
            assert_eq!(json["layers"], json!([2, 3]));
            let saved = Project::load(path).unwrap();
            let layers = &saved.master.layers;
            assert_eq!(&layers[..2], &original.master.layers);
            assert_eq!(layers[2].name, "Border");
            assert_eq!(layers[3].name, "Marker");
            assert_eq!(layers[2].x, layers[0].x + 4.);
            assert_eq!(layers[3].y, layers[1].y + 4.);
            assert_eq!(layers[2].group, layers[3].group);
            assert_ne!(layers[2].group, layers[0].group);
            if name == "copy_layers" {
                assert_eq!(
                    Project::load(&source).unwrap().master.layers,
                    original.master.layers
                );
            }
        }
    }

    #[test]
    fn copy_keeps_physical_width_across_printers() {
        let dir = crate::agent::paths::fixture_folder();
        let source = dir.path().join("source.peelwell");
        let target = dir.path().join("target.peelwell");
        design().save(&source).unwrap();
        let mut destination = Project::demo();
        destination
            .master
            .retarget(&crate::printers::named("D11").unwrap())
            .unwrap();
        destination.save(&target).unwrap();
        let args = json!({"path":source,"layers":[0],"to":target});
        call("copy_layers", &Args::new(&args).unwrap()).unwrap();
        let saved = Project::load(target).unwrap();
        let copy = saved.master.layers.last().unwrap();
        assert!((copy.width - 8. * 203. / 300.).abs() < 0.001);
        assert!((copy.x - (4. * 203. / 300. + 4.)).abs() < 0.001);
    }

    #[test]
    fn window_requests_validate_the_file_selection_pan_and_undo_confirmation() {
        let dir = crate::agent::paths::fixture_folder();
        let path = dir.path().join("canvas.peelwell");
        design().save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        for (name, args, reason) in [
            (
                "app_select_layers",
                json!({"path":path,"layers":["Absent"]}),
                "Absent",
            ),
            (
                "app_set_canvas",
                json!({"path":path,"pan":[0.5]}),
                "two pan fractions",
            ),
            ("app_undo", json!({"path":path}), "confirm"),
            ("app_redo", json!({"path":path,"confirm":false}), "confirm"),
        ] {
            let error = call(name, &Args::new(&args).unwrap()).unwrap_err();
            assert!(error.contains(reason), "{name}: {error}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
