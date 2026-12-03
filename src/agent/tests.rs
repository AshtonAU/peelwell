//! The agent tools against real design files in a temporary folder. Every call passes an
//! explicit printer and size, so the person's own settings never change the outcome. Tools
//! that write outside the design (virtual prints, assets) are covered by the stdio server's
//! integration test, which runs in a sandboxed home.

use super::*;
use crate::Project;
use serde_json::json;

fn run(name: &str, args: Value) -> Value {
    let out = call(name, &args).unwrap_or_else(|e| panic!("{name} failed: {e}"));
    serde_json::from_str(&out.text).unwrap()
}

fn fails(name: &str, args: Value) -> String {
    match call(name, &args) {
        Ok(out) => panic!("{name} should have failed: {}", out.text),
        Err(e) => e,
    }
}

fn new_design(dir: &tempfile::TempDir) -> String {
    let path = dir.path().join("jar").display().to_string();
    let out = run(
        "create_design",
        json!({
            "path": path,
            "title": "Pantry jars",
            "printer": "M3",
            "width_mm": 50, "height_mm": 30,
            "built_in_layout": false,
            "variants": [{"name": "Rice", "detail": "Arborio", "quantity": 2}, {"name": "Oats"}],
            "layers": [
                {"type": "text", "name": "Name", "text": "{name}", "x_mm": 3, "y_mm": 3, "width_mm": 30, "height_mm": 8, "bold": true},
                {"type": "qr", "value": "jar:{name}", "x_mm": 36, "y_mm": 3, "width_mm": 11},
            ],
        }),
    );
    assert_eq!(out["created"], true);
    assert_eq!(out["proof"]["ok"], true, "{out:#}");
    out["saved"].as_str().unwrap().to_string()
}

fn design_fixture() -> (tempfile::TempDir, String) {
    let dir = crate::agent::paths::fixture_folder();
    let path = new_design(&dir);
    (dir, path)
}

#[test]
fn a_density_chart_refuses_an_added_row_without_its_own_density() {
    let dir = crate::agent::paths::fixture_folder();
    let file = dir.path().join("chart.peelwell");
    let chart =
        crate::calibration::density_sweep(&Project::demo(), 0, None, crate::PrintMode::Quality)
            .unwrap();
    chart.save(&file).unwrap();
    let path = file.display().to_string();
    let refused: String = crate::diag!("validation.chart_row").into();
    let error = fails(
        "add_variants",
        json!({"path": path, "variants": [{"name": "D1"}], "at": 0}),
    );
    assert!(error.contains(&refused), "{error}");
    assert_eq!(
        Project::load(&file).unwrap().variants.len(),
        chart.variants.len()
    );
    // Renaming the D5 row keeps its own legend and density.
    run(
        "update_variant",
        json!({"path": path, "variant": 4, "name": "D1"}),
    );
    let mut renamed = Project::load(&file).unwrap();
    assert_eq!(renamed.render(4).unwrap(), chart.render(4).unwrap());
    let id = renamed.approve(4).unwrap();
    let proof = renamed.approvals.iter().find(|a| a.id == id).unwrap();
    assert_eq!(proof.calibration_density, Some(5));
}

#[test]
fn every_listed_tool_dispatches_and_names_are_unique() {
    let tools = tools();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for name in &names {
        let error = call(name, &json!({"__probe": 1})).unwrap_err();
        assert!(error.starts_with("Unknown argument"), "{name}: {error}");
    }
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count, "duplicate tool names");
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object");
        assert!(t["description"].as_str().unwrap().len() > 20);
        // Every argument the schema advertises is one the tool accepts.
        let name = t["name"].as_str().unwrap();
        let every: serde_json::Map<String, Value> = t["inputSchema"]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(|k| (k.clone(), Value::Null))
            .collect();
        // Never touch Bluetooth from a test.
        if ["scan_printers", "printer_adapter"].contains(&name) {
            continue;
        }
        if let Err(e) = call(name, &Value::Object(every)) {
            assert!(!e.starts_with("Unknown argument"), "{name}: {e}");
        }
    }
}

#[test]
fn stock_schemas_describe_the_persisted_operations() {
    let listed = tools();
    for (name, keys, required, read_only) in [
        ("list_stock", vec![], vec![], true),
        (
            "add_stock",
            vec!["note", "product", "quantity", "ribbon"],
            vec![],
            false,
        ),
        (
            "set_loaded_roll",
            vec!["printer", "ribbon", "roll"],
            vec!["printer"],
            false,
        ),
        (
            "adjust_stock",
            vec!["remaining", "ribbon", "roll"],
            vec!["remaining"],
            false,
        ),
    ] {
        let entry = listed.iter().find(|t| t["name"] == name).unwrap();
        let schema = &entry["inputSchema"];
        let mut advertised: Vec<_> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        advertised.sort_unstable();
        assert_eq!(advertised, keys, "{name}");
        assert_eq!(schema["required"], json!(required));
        assert_eq!(entry["annotations"]["readOnlyHint"], read_only);
    }
}

#[test]
fn layer_schemas_advertise_every_accepted_field() {
    use std::collections::BTreeSet;

    let listed = tools();
    for name in ["create_design", "add_layers", "update_layer"] {
        let schema = &listed.iter().find(|t| t["name"] == name).unwrap()["inputSchema"];
        let mut expected: BTreeSet<_> = super::elements::layer_fields().into_iter().collect();
        let properties = if name == "update_layer" {
            expected.extend(["path", "layer", "variant", "preview", "foreground"]);
            &schema["properties"]
        } else {
            &schema["properties"]["layers"]["items"]["properties"]
        };
        let keys: BTreeSet<_> = properties
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, expected, "{name}");
    }
}

#[test]
fn a_design_is_built_checked_and_approved_in_millimetres() {
    let (_dir, path) = design_fixture();
    assert!(path.ends_with("jar.peelwell"));

    // The path works with or without the extension, as create_design took it.
    let read = run(
        "read_design",
        json!({"path": path.trim_end_matches(".peelwell")}),
    );
    assert_eq!(read["printer"]["name"], "M3");
    assert_eq!(read["size"]["width_dots"], 591);
    assert_eq!(read["built_in_layout"], false);
    assert_eq!(read["layers"][0]["x_mm"], 3.0);
    assert_eq!(read["layers"][1]["type"], "qr");
    assert_eq!(
        read["layers"][1]["height_mm"], 11.0,
        "a QR code is square by default"
    );
    assert_eq!(read["variants"][1]["quantity"], 1);

    // The proof comes back as a PNG with the fit.
    let proof = call("render_proof", &json!({"path": path, "variant": "oats"})).unwrap();
    let png = proof.image.expect("an image");
    assert_eq!(&png[1..4], b"PNG");
    let info: Value = serde_json::from_str(&proof.text).unwrap();
    assert_eq!(info["name"], "Oats");
    assert_eq!(info["fit"]["printable"], true);

    let moved = run(
        "update_layer",
        json!({"path": path, "layer": "Name", "y_mm": 15.5, "align": "centre"}),
    );
    assert_eq!(moved["layers"][0]["y_mm"], 15.5);
    assert_eq!(moved["layers"][0]["align"], "center");
    let reordered = run(
        "move_layer",
        json!({"path": path, "layer": 1, "to": "back"}),
    );
    assert_eq!(reordered["layers"][0]["type"], "qr");

    let added = run(
        "add_variants",
        json!({"path": path, "variants": [{"name": "Lentils", "stock": "white"}], "at": 1}),
    );
    assert_eq!(added["added"], json!([1]));
    assert_eq!(added["variants"][1]["name"], "Lentils");
    run(
        "update_variant",
        json!({"path": path, "variant": "Lentils", "quantity": 12}),
    );
    run(
        "remove_variant",
        json!({"path": path, "variant": 2, "confirm":true}),
    );

    let approved = run("approve_variant", json!({"path": path, "variant": "Rice"}));
    let id = approved["approval"].as_u64().unwrap();
    let again = run("approve_variant", json!({"path": path, "variant": 0}));
    assert_eq!(again["already_approved"], true);
    assert_eq!(again["approval"], id);

    let check = run("check_print", json!({"path": path, "approval": id}));
    assert_eq!(check["ready"], true, "{check:#}");
    assert_eq!(check["copies"], 2);
    let too_many = run(
        "check_print",
        json!({"path": path, "approval": id, "copies": 5}),
    );
    assert_eq!(too_many["ready"], false);

    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["variants"][0]["approved_as"], id);
    assert_eq!(read["variants"][1]["approved_as"], Value::Null);
    assert_eq!(read["approvals"][0]["remaining"], 2);
    assert_eq!(read["approvals"][0]["approved_by"], "automation");
    assert!(read["approvals"][0]["approved_at"].is_string());

    // Editing the master makes the approval stale; the approved dots stay as they were.
    run(
        "update_layer",
        json!({"path": path, "layer": "Name", "bold": false}),
    );
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["variants"][0]["approved_as"], Value::Null);
    assert_eq!(read["approvals"].as_array().unwrap().len(), 1);

    let removed = run(
        "remove_layer",
        json!({"path": path, "layer": "Name","confirm":true}),
    );
    assert_eq!(removed["removed"], "Name");
}

#[test]
fn barcodes_resolve_custom_fields_and_counters() {
    let dir = crate::agent::paths::fixture_folder();
    let path = dir.path().join("codes.peelwell");
    let mut p = Project::demo();
    p.variants.truncate(1);
    p.variants[0]
        .fields
        .insert("sku".into(), "012345678905".into());
    p.variants[0]
        .fields
        .insert("phone".into(), "+15550123".into());
    p.save(&path).unwrap();
    run(
        "add_layers",
        json!({"path":path,"layers":[
            {"x_mm":1,"y_mm":1,"width_mm":45,"height_mm":8,"type":"ean13","value":"{sku}"},
            {"x_mm":1,"y_mm":10,"width_mm":40,"height_mm":8,"type":"code39","value":"{serial}"},
            {"x_mm":1,"y_mm":20,"width_mm":9,"type":"qr","qr":{"kind":"phone","number":"{phone}"}}
        ]}),
    );
    let saved = Project::load(path).unwrap();
    let v = &saved.variants[0];
    let ctx = crate::fields::Context::now(v);
    let payloads: Vec<_> = saved
        .master
        .layers
        .iter()
        .map(|layer| {
            crate::layer_payload_at(&layer.kind, v, saved.master.dynamic_fields, &ctx).unwrap()
        })
        .collect();
    assert_eq!(payloads[0], "012345678905");
    assert_eq!(
        payloads[1],
        crate::fields::resolve("{serial}", v, &ctx).unwrap()
    );
    assert_eq!(payloads[2], "tel:+15550123");
}

#[test]
fn tables_are_built_filled_merged_and_restyled() {
    let (_dir, path) = design_fixture();
    let added = run(
        "add_layers",
        json!({"path": path, "layers": [{
            "type": "table", "x_mm": 3, "y_mm": 16, "width_mm": 44, "height_mm": 13,
            "columns": [12, "auto"], "rows": 3, "header": true,
            "cells": [["Spec", null], ["Size", "{detail}"], ["Lot", {"text": "{serial:0001}", "align": "right"}]],
            "merges": [{"row": 0, "column": 0, "rows": 1, "columns": 2}],
            "cell_style": {"font_size_mm": 2.2, "padding_mm": 0.4},
            "borders": {"vertical": false, "stroke_dots": 3},
        }]}),
    );
    assert_eq!(added["proof"]["ok"], true, "{added:#}");
    let read = run("read_design", json!({"path": path}));
    let table = &read["layers"][2];
    assert_eq!(table["type"], "table");
    assert_eq!(table["name"], "Table 3");
    assert_eq!(table["columns"], json!([12.0, "auto"]));
    assert_eq!(table["column_widths_mm"], json!([12.02, 32.0]));
    assert_eq!(table["rows"], json!(["auto", "auto", "auto"]));
    assert_eq!(table["cells"][0][1], Value::Null, "covered by the merge");
    assert_eq!(table["cells"][2][1]["align"], "right");
    assert_eq!(
        table["merges"],
        json!([{"row": 0, "column": 0, "rows": 1, "columns": 2}])
    );
    assert_eq!(
        table["borders"],
        json!({"outer": true, "horizontal": true, "vertical": false, "stroke_dots": 3})
    );
    assert_eq!(table["cell_style"]["font_size_mm"], 2.2);
    assert_eq!(table["header"], true);
    // A serial in a cell turns the design's fields on, as it does in text.
    let saved = Project::load(&path).unwrap();
    assert!(saved.master.dynamic_fields);

    // Growing the table keeps its cells; a new merge replaces the old one.
    let grown = run(
        "update_layer",
        json!({"path": path, "layer": "Table 3", "rows": 4, "merges": [{"row": 1, "column": 1, "rows": 2, "columns": 1}],
               "cells": [["Panel", "Batch"], null, [null, null], ["Note", "Dry"]]}),
    );
    let table = &grown["layers"][2];
    assert_eq!(table["rows"].as_array().unwrap().len(), 4);
    assert_eq!(table["cells"][0][1]["text"], "Batch");
    assert_eq!(table["cells"][1][1]["text"], "{detail}\n{serial:0001}");
    assert_eq!(table["cells"][2][1], Value::Null);
    assert_eq!(table["cells"][3][0]["text"], "Note");

    for (args, expected) in [
        (
            json!({"cells": [[], ["a", "b"], ["c", "d"]]}),
            "covered by a merged cell",
        ),
        (
            json!({"cells": [["a", "b", "c"]]}),
            "has 3 cells but the table has 2 columns",
        ),
        (json!({"rows": 0}), "at least one row"),
        (json!({"columns": [400, "auto"]}), "0.1–250 mm"),
        (
            json!({"merges": [{"row": 0, "column": 0, "rows": 2, "columns": 2}, {"row": 1, "column": 1, "rows": 1, "columns": 1}]}),
            "overlaps",
        ),
        (json!({"font_size_mm": 3}), "cell_style"),
        (json!({"text": "Hi"}), "doesn't apply to a table"),
        (json!({"borders": {"stroke_dots": 40}}), "1–32"),
    ] {
        let mut call = args.clone();
        call["path"] = json!(path);
        call["layer"] = json!("Table 3");
        let e = fails("update_layer", call);
        assert!(e.contains(expected), "{args}: {e}");
    }
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": "Name", "cells": [["x"]]}),
    );
    assert!(e.contains("\"cells\" doesn't apply to a text layer"), "{e}");
    let e = fails(
        "add_layers",
        json!({"path": path, "layers": [{"type": "table", "x_mm": 1, "y_mm": 1, "width_mm": 10, "height_mm": 5}]}),
    );
    assert!(e.contains("A table needs \"rows\""), "{e}");
    // Rows and columns can come from the cells alone.
    let shaped = run(
        "add_layers",
        json!({"path": path, "layers": [{"type": "table", "x_mm": 1, "y_mm": 1, "width_mm": 20, "height_mm": 8,
               "cells": [["A", "B", "C"], ["1", "2"]]}]}),
    );
    assert_eq!(
        shaped["layers"][3]["columns"],
        json!(["auto", "auto", "auto"])
    );
    assert_eq!(shaped["layers"][3]["cells"][1][2]["text"], "");
}

#[test]
fn text_layers_take_the_italic_faces() {
    let (_dir, path) = design_fixture();
    let upright = run("read_design", json!({"path": path}));
    assert_eq!(upright["layers"][0]["italic"], false, "{upright:#}");
    let out = run(
        "update_layer",
        json!({"path": path, "layer": "Name", "italic": true}),
    );
    assert_eq!(out["proof"]["ok"], true, "{out:#}");
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["layers"][0]["italic"], true, "{read:#}");
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 1, "italic": true}),
    );
    assert!(e.contains("\"italic\" doesn't apply"), "{e}");
}

#[test]
fn text_layers_take_fonts_spacing_and_several_lines() {
    let (_dir, path) = design_fixture();
    let fonts = run("list_fonts", json!({"installed": false}));
    let bundled = fonts["bundled"].as_array().unwrap();
    assert!(bundled.len() >= 12, "{fonts:#}");
    assert_eq!(bundled[0]["name"], "Barlow Semi Condensed");
    assert!(
        bundled
            .iter()
            .any(|f| f["name"] == "Inter" && f["italic"] == true)
    );
    assert_eq!(fonts["installed"], Value::Null);

    let out = run(
        "add_layers",
        json!({"path": path, "layers": [{
            "type": "text", "name": "Care",
            "text": "Keep sealed\nStore cool and dry, away from light",
            "x_mm": 3, "y_mm": 13, "width_mm": 30, "height_mm": 14,
            "font": "inter", "weight": 700, "letter_spacing_mm": 0.1,
            "line_height": 1.15, "wrap": "fit", "uppercase": true, "align": "justify",
        }]}),
    );
    assert_eq!(out["proof"]["ok"], true, "{out:#}");
    let read = run("read_design", json!({"path": path}));
    let care = &read["layers"][2];
    assert_eq!(care["font"], "Inter", "{care:#}");
    assert_eq!(care["weight"], 700);
    assert_eq!(care["bold"], true);
    assert_eq!(care["letter_spacing_mm"], 0.1);
    assert_eq!(care["line_height"], 1.15);
    assert_eq!(care["wrap"], "fit");
    assert_eq!(care["uppercase"], true);
    assert_eq!(care["align"], "justify");
    assert!(care["text"].as_str().unwrap().contains('\n'));
    assert_eq!(read["layers"][0]["font"], "Barlow Semi Condensed");
    assert_eq!(read["layers"][0]["line_height"], "auto");

    // A weight between the faces a family has is kept; bold resets it.
    run(
        "update_layer",
        json!({"path": path, "layer": "Care", "weight": 500, "line_height": "auto", "font": "default"}),
    );
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["layers"][2]["weight"], 500);
    assert_eq!(read["layers"][2]["line_height"], "auto");
    assert_eq!(read["layers"][2]["font"], "Barlow Semi Condensed");
    run(
        "update_layer",
        json!({"path": path, "layer": "Care", "bold": false}),
    );
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["layers"][2]["weight"], 400);

    // The built-in layout takes a family of its own.
    let out = run(
        "update_design",
        json!({"path": path, "built_in_layout": true, "label_font": "Oswald"}),
    );
    assert_eq!(out["proof"]["ok"], true, "{out:#}");
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["label_font"], "Oswald");
    assert_eq!(read["missing_fonts"], json!([]));
}

#[test]
fn a_missing_font_is_reported_and_blocks_approval() {
    let (_dir, path) = design_fixture();
    let mut project = crate::Project::load(&path).unwrap();
    if let crate::LayerKind::Text { font, .. } = &mut project.master.layers[0].kind {
        *font = "Gone Grotesk".into();
    }
    project.save(&path).unwrap();
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["missing_fonts"], json!(["Gone Grotesk"]));
    assert_eq!(read["layers"][0]["font"], "Gone Grotesk");
    assert!(read["layers"][0]["font_missing"].is_string());
    let warnings = read["proof"]["fit"]["warnings"].to_string();
    assert!(
        warnings.contains("Gone Grotesk") && warnings.contains("Barlow Semi Condensed"),
        "{warnings}"
    );
    let e = fails("approve_variant", json!({"path": path, "variant": 0}));
    assert!(e.contains("Gone Grotesk isn't installed"), "{e}");
}

#[test]
fn mistakes_come_back_as_instructions() {
    let (_dir, path) = design_fixture();
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 0, "font_size": 3}),
    );
    assert!(
        e.contains("Unknown argument \"font_size\"") && e.contains("font_size_mm"),
        "{e}"
    );
    let e = fails(
        "add_layers",
        json!({"path": path, "layers": [{"type": "star", "x_mm": 0, "y_mm": 0, "width_mm": 5}]}),
    );
    assert!(e.contains("Unknown layer type"), "{e}");
    let e = fails("update_layer", json!({"path": path, "layer": "Missing"}));
    assert!(
        e.contains("no layer called") && e.contains("0: Name"),
        "{e}"
    );
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 1, "type": "text"}),
    );
    assert!(e.contains("can't change type"), "{e}");
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 1, "rotation": 45}),
    );
    assert!(e.contains("right-angle"), "{e}");
    let e = fails(
        "add_layers",
        json!({"path": path, "layers": [{"type": "text", "text": "a", "font": "Comic Imaginary", "x_mm": 0, "y_mm": 0, "width_mm": 5, "height_mm": 5}]}),
    );
    assert!(
        e.contains("isn't bundled or installed") && e.contains("list_fonts"),
        "{e}"
    );
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 0, "wrap": "sideways"}),
    );
    assert!(e.contains("shrink") && e.contains("fit"), "{e}");
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 0, "line_height": 9}),
    );
    assert!(e.contains("\"line_height\""), "{e}");
    let e = fails(
        "update_layer",
        json!({"path": path, "layer": 1, "letter_spacing_mm": 0.2}),
    );
    assert!(e.contains("doesn't apply"), "{e}");
    let e = fails("create_design", json!({"path": path, "title": "Again"}));
    assert!(e.contains("already exists"), "{e}");
    let e = fails("update_design", json!({"path": path, "printer": "NOPE"}));
    assert!(e.contains("list_printers"), "{e}");

    // A code pushed off the label is reported by the proof check rather than saved silently.
    let out = run(
        "update_layer",
        json!({"path": path, "layer": 1, "x_mm": 45}),
    );
    assert_eq!(out["proof"]["ok"], false);
    assert!(
        out["proof"]["error"]
            .as_str()
            .unwrap()
            .contains("printable area")
    );
    let e = fails("approve_variant", json!({"path": path, "variant": 0}));
    assert!(e.contains("printable area"), "{e}");
}

#[test]
fn a_label_wider_than_the_printhead_cannot_be_approved() {
    let dir = crate::agent::paths::fixture_folder();
    let path = dir.path().join("wide.peelwell").display().to_string();
    run(
        "create_design",
        json!({"path": path, "title": "Wide", "printer": "M3", "width_mm": 100, "height_mm": 30}),
    );
    let e = fails("approve_variant", json!({"path": path, "variant": 0}));
    assert!(
        e.contains("dots across the printhead") && e.contains("M3"),
        "{e}"
    );
    assert!(crate::Project::load(&path).unwrap().approvals.is_empty());
    run("update_design", json!({"path": path, "width_mm": 50}));
    run("approve_variant", json!({"path": path, "variant": 0}));
}

#[test]
fn a_blank_free_form_label_is_flagged_and_cannot_be_approved() {
    let dir = crate::agent::paths::fixture_folder();
    let path = dir.path().join("blank.peelwell").display().to_string();
    let out = run(
        "create_design",
        json!({"path": path, "title": "Blank", "printer": "D110", "width_mm": 30, "height_mm": 15, "built_in_layout": false}),
    );
    assert_eq!(out["proof"]["fit"]["printable"], false);
    assert!(
        out["proof"]["fit"]["warnings"][0]
            .as_str()
            .unwrap()
            .contains("blank")
    );
    assert!(
        fails("approve_variant", json!({"path": path, "variant": 0})).contains("no printable dots")
    );

    // Retargeting keeps physical sizes.
    run(
        "add_layers",
        json!({"path": path, "layers": [{"type": "rect", "x_mm": 2, "y_mm": 2, "width_mm": 10, "height_mm": 5, "filled": true}]}),
    );
    let out = run("update_design", json!({"path": path, "printer": "M3"}));
    assert_eq!(out["size"]["dpi"], 300);
    let layer = &out["layers"][0];
    assert!(
        (layer["width_mm"].as_f64().unwrap() - 10.0).abs() < 0.02,
        "{layer}"
    );
}

#[test]
fn changes_need_a_target_and_exports_never_replace_files() {
    let (dir, path) = design_fixture();
    let e = fails("remove_variant", json!({"path": path}));
    assert!(e.contains("\"variant\" is required"), "{e}");
    let e = fails(
        "update_variant",
        json!({"path": path, "variant": null, "quantity": 9}),
    );
    assert!(e.contains("\"variant\" is required"), "{e}");
    run(
        "add_variants",
        json!({"path": path, "variants": [{"name": "Rice"}]}),
    );
    let e = fails("remove_variant", json!({"path": path, "variant": "Rice"}));
    assert!(e.contains("More than one variant"), "{e}");

    // A misspelt preview variant fails before anything is written.
    let before = std::fs::read(&path).unwrap();
    let layer = json!({"type": "rect", "x_mm": 2, "y_mm": 2, "width_mm": 4, "height_mm": 4});
    let e = fails(
        "add_layers",
        json!({"path": path, "layers": [layer], "variant": "Ryce"}),
    );
    assert!(e.contains("no variant called"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // Exports go only to new files of their own type.
    let e = fails("export_png", json!({"path": path, "to": path}));
    assert!(e.contains(".png"), "{e}");
    let existing = dir.path().join("taken.png");
    std::fs::write(&existing, b"keep").unwrap();
    let e = fails("export_png", json!({"path": path, "to": existing}));
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
    let e = fails(
        "export_csv",
        json!({"path": path, "to": dir.path().join("rows.peelwell")}),
    );
    assert!(e.contains(".csv"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    run(
        "export_png",
        json!({"path": path, "to": dir.path().join("rice.png")}),
    );
    // The name is claimed before anything is written, so a second export to it is refused.
    let e = fails(
        "export_png",
        json!({"path": path, "to": dir.path().join("rice.png")}),
    );
    assert!(e.contains("already exists"), "{e}");
}

#[test]
fn only_the_current_approval_is_offered_for_printing() {
    let (_dir, path) = design_fixture();
    let first = run("approve_variant", json!({"path": path, "variant": 0}))["approval"].clone();
    run(
        "update_layer",
        json!({"path": path, "layer": "Name", "bold": false}),
    );
    let second = run("approve_variant", json!({"path": path, "variant": 0}))["approval"].clone();
    assert_ne!(first, second);
    // Back to the first artwork: Press would treat approval 1 as superseded, so it isn't
    // handed back; a new approval is made instead.
    run(
        "update_layer",
        json!({"path": path, "layer": "Name", "bold": true}),
    );
    let third = run("approve_variant", json!({"path": path, "variant": 0}));
    assert_ne!(third["already_approved"], true);
    let check = run("check_print", json!({"path": path, "approval": first}));
    assert_eq!(check["ready"], false);
    assert!(check["notes"][0].as_str().unwrap().contains("superseded"));
    let e = fails("virtual_print", json!({"path": path, "approval": first}));
    assert!(e.contains("superseded"), "{e}");
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["variants"][0]["approved_as"], third["approval"]);
    assert_eq!(read["approvals"][0]["current"], false);
}

#[test]
fn a_line_takes_its_requested_stroke() {
    let (_dir, path) = design_fixture();
    let out = run(
        "add_layers",
        json!({"path": path, "layers": [{"type": "line", "x_mm": 3, "y_mm": 25, "width_mm": 20, "stroke_mm": 2}]}),
    );
    let line = out["layers"].as_array().unwrap().last().unwrap().clone();
    // The layer is as tall as the stroke as rendered: 2 mm is 24 dots at 300 dpi.
    assert!(
        line["height_mm"].as_f64().unwrap() >= line["stroke_mm"].as_f64().unwrap(),
        "{line}"
    );
    assert_eq!(line["stroke_mm"], 2.0, "{line}");
}

#[test]
fn group_arrangement_and_visible_only_approval() {
    let (_dir, path) = design_fixture();
    run("group_layers", json!({"path":path,"layers":[0,1]}));
    run(
        "arrange_layers",
        json!({"path":path,"layers":[0],"operation":"left","to_label":true}),
    );
    let info = run("read_design", json!({"path":path}));
    assert_eq!(info["layers"][0]["x_mm"], 0.);
    assert!(info["layers"][0]["group"].is_number());
    assert_eq!(info["layers"][0]["group"], info["layers"][1]["group"]);
    run(
        "update_layer",
        json!({"path":path,"layer":1,"hidden":true,"locked":true}),
    );
    assert!(fails("move_layer", json!({"path":path,"layer":1,"to":"back"})).contains("Unlock"));
    assert!(fails("approve_variant", json!({"path":path,"variant":0})).contains("allow_hidden"));
    let proof = run(
        "approve_variant",
        json!({"path":path,"variant":0,"allow_hidden":true}),
    );
    assert!(proof["approval"].is_number());
}

#[test]
fn shape_settings_round_trip_and_invalid_updates_preserve_the_design() {
    let (_dir, path) = design_fixture();
    let out = run(
        "add_layers",
        json!({"path":path,"layers":[
            {"type":"polygon","name":"Seal","x_mm":1,"y_mm":1,"width_mm":3,"height_mm":3,"sides":7,"pattern":"dotted"},
            {"type":"rounded_rect","name":"Frame","x_mm":1,"y_mm":1,"width_mm":5,"height_mm":3,"radius_mm":1},
            {"type":"arrow","name":"Direction","x_mm":1,"y_mm":1,"width_mm":3,"height_mm":3,"endpoints":[0,1,1,0]}
        ]}),
    );
    let shapes = out["layers"].as_array().unwrap();
    assert!(
        shapes
            .iter()
            .any(|v| v["type"] == "polygon" && v["sides"] == 7 && v["pattern"] == "dotted")
    );
    assert!(
        shapes
            .iter()
            .any(|v| v["type"] == "rounded_rect" && v["radius_mm"] == 1.)
    );
    assert!(
        shapes
            .iter()
            .any(|v| v["type"] == "arrow" && v["endpoints"] == json!([0., 1., 1., 0.]))
    );
    let bytes = std::fs::read(&path).unwrap();
    for edit in [
        json!({"layer":"Seal","sides":2}),
        json!({"layer":"Frame","radius_mm":-1}),
        json!({"layer":"Direction","endpoints":[0,0,0,0]}),
    ] {
        let mut edit = edit;
        edit["path"] = json!(path);
        fails("update_layer", edit);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}
#[test]
fn printable_exports_select_saved_proofs_and_preserve_destinations() {
    let (dir, path) = design_fixture();
    run("approve_variant", json!({"path":path, "variant":0}));
    for (name, extension) in [("export_pdf", "pdf"), ("export_svg", "svg")] {
        let to = dir.path().join(format!("proofs.{extension}"));
        let args = json!({"path":path,"to":to,"selection":"approved","paper":"a4","margin_mm":8,"cut_marks":true});
        assert_eq!(run(name, args.clone())["pages"], 1);
        let bytes = std::fs::read(&to).unwrap();
        assert!(fails(name, args).contains("already exists"));
        assert_eq!(std::fs::read(&to).unwrap(), bytes);
    }
}

#[test]
fn label_import_creates_only_a_new_document_and_keeps_source_artwork() {
    let dir = crate::agent::paths::fixture_folder();
    let source = dir.path().join("spools.glabels");
    let path = dir.path().join("imported.peelwell");
    let bytes = include_bytes!("../../tests/fixtures/import/spools.glabels");
    std::fs::write(&source, bytes).unwrap();
    let args = json!({"source": source, "path": path});
    let out = call("import_design", &args).unwrap();
    assert!(out.text.contains("1 object couldn’t be converted"));
    let saved = std::fs::read(&path).unwrap();
    assert!(call("import_design", &args).is_err());
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    // The unconverted object blocks approval until it's removed.
    assert!(fails("approve_variant", json!({"path": path, "variant": 0})).contains("Resolve"));
    run(
        "update_design",
        json!({"path": path, "remove_unconverted": true,"confirm":true}),
    );
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["unconverted_objects"], 0);
    run("approve_variant", json!({"path": path, "variant": 0}));
}

#[test]
fn setting_and_clearing_a_text_arc_restores_the_straight_proof() {
    let (_dir, path) = design_fixture();
    let before = crate::Project::load(&path).unwrap().render(0).unwrap();
    run(
        "update_layer",
        json!({"path":path, "layer":0, "arc":{"radius":24,"start_angle":60}}),
    );
    let curved = crate::Project::load(&path).unwrap().render(0).unwrap();
    assert_ne!(before.bits, curved.bits);
    fails(
        "update_layer",
        json!({"path":path,"layer":0,"arc":{"radius":-1}}),
    );
    run("update_layer", json!({"path":path,"layer":0,"arc":null}));
    let restored = crate::Project::load(&path).unwrap().render(0).unwrap();
    assert_eq!(before.bits, restored.bits);
}

#[test]
fn styled_text_round_trips_and_rejects_ranges_beyond_the_template() {
    let (_dir, path) = design_fixture();
    let styled =
        json!([{"start":0,"end":6,"font_size":32,"italic":true,"underline":false,"weight":400}]);
    let edit = |spans: Value| json!({"path":path,"layer":0,"spans":spans});
    run("update_layer", edit(styled.clone()));
    let project = crate::Project::load(&path).unwrap();
    let layer = &project.master.layers[0];
    let saved = super::convert::layer_json(0, layer, project.master.dpi);
    assert_eq!(saved["spans"][0]["font_size"].as_f64(), Some(32.));
    assert_eq!(saved["spans"][0]["weight"], 400);
    let before = std::fs::read(&path).unwrap();
    fails(
        "update_layer",
        edit(json!([{"start":1,"end":8,"weight":600}])),
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    run("update_layer", edit(json!([])));
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"spans\"")
    );
}

#[test]
fn placing_svg_text_or_a_file_keeps_the_vectors_when_mirrored() {
    let (dir, path) = design_fixture();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M0 0h10v32H0Z"/></svg>"#;
    let file = dir.path().join("mark.svg");
    std::fs::write(&file, svg).unwrap();
    let compressed = dir.path().join("mark.SVGZ");
    let mut gzip = flate2::write::GzEncoder::new(
        std::fs::File::create(&compressed).unwrap(),
        flate2::Compression::fast(),
    );
    std::io::Write::write_all(&mut gzip, svg.as_bytes()).unwrap();
    gzip.finish().unwrap();
    for args in [
        json!({"path":path,"svg_path":compressed}),
        json!({"path":path,"svg_text":svg}),
        json!({"path":path,"svg_path":file}),
    ] {
        let added = run("add_svg", args);
        let ix = added["added"][0].as_u64().unwrap() as usize;
        assert_eq!(added["proof"]["ok"], true);
        run(
            "update_layer",
            json!({"path":path,"layer":ix,"flip_horizontal":true}),
        );
        let project = crate::Project::load(&path).unwrap();
        let crate::LayerKind::Svg { artwork } = &project.master.layers[ix].kind else {
            panic!("expected a vector drawing")
        };
        assert_eq!(artwork.svg.as_ref(), svg);
        assert!(artwork.flip_horizontal);
    }
    let before = std::fs::read(&path).unwrap();
    assert!(
        fails(
            "add_svg",
            json!({"path":path,"svg_path":file,"svg_text":svg})
        )
        .contains("exactly one")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn templates_can_be_found_by_use_and_create_independent_designs() {
    let dir = crate::agent::paths::fixture_folder();
    let arg = json!({"printer":"D11","category":"Office","query":"folder"});
    let result = call("list_templates", &arg).unwrap();
    let found: Value = serde_json::from_str(&result.text).unwrap();
    let entry = &found["templates"][0];
    assert_eq!(entry["id"], "folder");
    assert_eq!(entry["fits"], true);
    let path = dir.path().join("filing.peelwell");
    call(
        "new_from_template",
        &json!({"path":path,"template":entry["id"],"printer":"D11"}),
    )
    .unwrap();
    let p = crate::Project::load(&path).unwrap();
    assert_eq!(p.master.printer_name(), "D11");
    assert!(p.identity.is_some() && p.approvals.is_empty());
    assert!(
        call(
            "new_from_template",
            &json!({"path":path,"template":"folder"})
        )
        .is_err()
    );
}

#[test]
fn mapped_rows_and_custom_fields_survive_round_trip() {
    let (dir, path) = design_fixture();
    let source = dir.path().join("lots.csv");
    std::fs::write(&source, "Item,Units,Batch,Internal\nCumin,8,A09,discard\n").unwrap();
    run(
        "import_csv",
        json!({"path":path,"csv":source,"replace":true,"confirm":true,
        "mapping":{"Item":"name","Units":"quantity","Batch":"lot","Internal":null}}),
    );
    run(
        "add_variants",
        json!({"path":path,"variants":[{"name":"Thyme","fields":{"lot":"A10","origin":"Garden"}}]}),
    );
    assert_eq!(
        run("list_fields", json!({"path":path}))["fields"],
        json!(["name", "detail", "lot", "origin"])
    );
    let changed = run(
        "update_variant",
        json!({"path":path,"variant":"Cumin","fields":{"lot":"B13"},"counter":{"start":7,"step":2,"prefix":"JAR-"}}),
    );
    assert_eq!(changed["variant"]["fields"], json!({"lot":"B13"}));
    assert_eq!(changed["variant"]["counter"]["start"], 7);
    assert!(
        fails(
            "update_variant",
            json!({"path":path,"variant":0,"fields":{"lot":5}})
        )
        .contains("string")
    );
    let read = run("read_design", json!({"path":path}));
    assert_eq!(read["variants"][0]["fields"]["lot"], "B13");
    assert_eq!(read["variants"][0]["quantity"], 8);
}

#[test]
fn numbered_rows_refuse_csv_replacement_and_duplicate_design_preserves_spent_serials() {
    let (dir, path) = design_fixture();
    run(
        "update_layer",
        json!({"path":path,"layer":0,"text":"{serial}"}),
    );
    let mut project = Project::load(&path).unwrap();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 1).unwrap();
    project.record_confirmed(id, 1).unwrap();
    project.save(&path).unwrap();
    let original = std::fs::read(&path).unwrap();
    let csv = dir.path().join("order.csv");
    std::fs::write(&csv, "name\nNew row\n").unwrap();
    assert!(
        fails(
            "import_csv",
            json!({"path":path,"csv":csv,"replace":true,"confirm":true})
        )
        .contains("numbered approvals")
    );
    let to = dir.path().join("second.peelwell");
    run("duplicate_design", json!({"path":path,"to":to}));
    let mut pending = Project::load(&to).unwrap();
    assert!(pending.approvals.is_empty());
    pending.approve(0).unwrap();
    assert!(pending.next_range(&pending.approvals[0], 1).is_err());
    let before = std::fs::read(&to).unwrap();
    assert!(
        fails(
            "update_variant",
            json!({"path":to,"variant":0,"series_choice":"continue","counter":{"start":5}})
        )
        .contains("can't continue")
    );
    assert_eq!(before, std::fs::read(&to).unwrap());
    run(
        "update_variant",
        json!({"path":to,"variant":0,"series_choice":"new","counter":{"prefix":"COPY-","start":2}}),
    );
    let mut copy = Project::load(&to).unwrap();
    copy.approve(0).unwrap();
    assert_eq!(
        copy.next_range(&copy.approvals[0], 1)
            .unwrap()
            .unwrap()
            .first,
        2
    );
    assert_eq!(original, std::fs::read(&path).unwrap());
}

#[test]
fn calendar_approval_requires_the_displayed_values_and_freezes_the_preview_stamp() {
    let (_dir, path) = design_fixture();
    let mut p = Project::load(&path).unwrap();
    p.master.dynamic_fields = true;
    if let crate::LayerKind::Text { value, .. } = &mut p.master.layers[0].kind {
        *value = "{date} {time}".into();
    }
    p.save(&path).unwrap();
    let args = json!({"path":path,"variant":0});
    assert!(fails("approve_variant", args.clone()).contains("preview_stamp"));
    let mut stale = args.clone();
    stale["preview_stamp"] = json!("2000-01-01T23:59:59+00:00");
    assert!(fails("approve_variant", stale).contains("confirm"));
    assert!(Project::load(&path).unwrap().approvals.is_empty());
    let preview = run("render_proof", args.clone());
    let mut confirm = args;
    confirm["preview_stamp"] = preview["preview_stamp"].clone();
    // Hold the confirmation clock at the displayed instant, even across a minute rollover.
    let stamp = preview["preview_stamp"].as_str().unwrap().parse().unwrap();
    production::approve_variant_at(&args::Args::new(&confirm).unwrap(), |v| {
        crate::fields::Context {
            stamp,
            number: v.counter.start,
        }
    })
    .unwrap();
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.approvals[0].date.as_ref().unwrap().stamp,
        preview["preview_stamp"]
    );
}

#[test]
fn print_readiness_checks_legacy_layouts_and_every_number_without_spending_any() {
    let (_dir, path) = design_fixture();
    run(
        "update_layer",
        json!({"path":path,"layer":0,"text":"{serial}kg"}),
    );
    run(
        "update_variant",
        json!({"path":path,"variant":0,"counter":{"start":9}}),
    );
    let id = run("approve_variant", json!({"path":path,"variant":0}))["approval"]
        .as_u64()
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    let one = run("check_print", json!({"path":path,"approval":id,"copies":1}));
    assert_eq!(one["ready"], true, "{one}");
    let range = run("check_print", json!({"path":path,"approval":id,"copies":2}));
    assert_eq!(range["ready"], false);
    assert!(range["notes"].to_string().contains("Serial 10"), "{range}");
    assert_eq!(before, std::fs::read(&path).unwrap());
    let mut old: Value = serde_json::from_slice(&before).unwrap();
    old["approvals"][0]["numbered"]
        .as_object_mut()
        .unwrap()
        .remove("layout");
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let legacy = run("check_print", json!({"path":path,"approval":id,"copies":1}));
    assert_eq!(legacy["ready"], false);
    assert!(
        legacy["notes"].to_string().contains("fixed serial layouts"),
        "{legacy}"
    );
}

#[test]
fn mapped_import_selects_the_requested_workbook_sheet() {
    let (dir, path) = design_fixture();
    for ext in ["xlsx", "ods"] {
        let file = dir.path().join(format!("order-sheets.{ext}"));
        std::fs::copy(format!("tests/fixtures/order-sheets.{ext}"), &file).unwrap();
        run(
            "import_csv",
            json!({"path":path,"csv":file,"sheet":"Labels","replace":true,"confirm":true}),
        );
        let project = Project::load(&path).unwrap();
        assert_eq!(project.variants[0].fields["Batch"], "B117");
        assert_eq!(project.variants[0].name, "Cardamom");
    }
}

#[test]
fn print_readiness_requires_reconciliation_on_an_earlier_numbered_revision() {
    let (_dir, path) = design_fixture();
    run(
        "update_layer",
        json!({"path":path, "layer":0, "text":"{serial}"}),
    );
    let mut p = Project::load(&path).unwrap();
    let first = p.approve(0).unwrap();
    p.record_sent(first, 1).unwrap();
    p.variants[0].counter.prefix = "JAR-".into();
    let second = p.approve(0).unwrap();
    p.save(&path).unwrap();
    let check = run(
        "check_print",
        json!({"path":path, "approval":second, "copies":1}),
    );
    assert_eq!(check["ready"], false, "{check}");
    assert!(
        check["notes"]
            .to_string()
            .contains("outstanding submission"),
        "{check}"
    );
}

#[test]
fn counters_report_their_mark_and_restart_only_with_a_new_series() {
    let (_dir, path) = design_fixture();
    run(
        "update_layer",
        json!({"path":path,"layer":0,"text":"LOT-{serial}"}),
    );
    let mut p = Project::load(&path).unwrap();
    p.variants[0].quantity = 10;
    let id = p.approve(0).unwrap();
    p.record_sent(id, 3).unwrap();
    p.record_confirmed(id, 3).unwrap();
    p.save(&path).unwrap();
    let read = run("read_design", json!({"path":path}));
    assert_eq!(read["variants"][0]["last_reserved"], 3);
    run(
        "update_layer",
        json!({"path":path,"layer":0,"text":"No. {serial}"}),
    );
    run(
        "update_variant",
        json!({"path":path,"variant":0,"counter":{"start":1}}),
    );
    let mut p = Project::load(&path).unwrap();
    p.approve(0).unwrap();
    assert_eq!(
        p.next_range(p.approvals.last().unwrap(), 1)
            .unwrap()
            .unwrap()
            .first,
        4
    );
    assert!(
        fails(
            "update_variant",
            json!({"path":path,"variant":0,"series_choice":"new","counter":{"prefix":" "}})
        )
        .contains("visible")
    );
    run(
        "update_variant",
        json!({"path":path,"variant":0,"series_choice":"new","counter":{"prefix":"B-"}}),
    );
    let mut p = Project::load(&path).unwrap();
    assert_eq!(p.variants[0].counter.id.len(), 32);
    p.approve(0).unwrap();
    assert_eq!(
        p.next_range(p.approvals.last().unwrap(), 1)
            .unwrap()
            .unwrap()
            .first,
        1
    );
}

#[test]
fn print_tools_refuse_a_mode_other_than_the_frozen_one() {
    let (_dir, path) = design_fixture();
    let quality = run(
        "approve_variant",
        json!({"path": path, "variant": 0, "print_mode": "quality"}),
    );
    assert_eq!(quality["print_mode"], "quality");
    let id = quality["approval"].as_u64().unwrap();
    for name in ["virtual_print", "check_print"] {
        let refused = fails(
            name,
            json!({"path": path, "approval": id, "print_mode": "speed"}),
        );
        assert!(
            refused.contains("approved for Quality"),
            "{name}: {refused}"
        );
    }
    assert!(
        fails(
            "approve_variant",
            json!({"path": path, "variant": 0, "print_mode": "fast"})
        )
        .contains("quality or speed")
    );
    let read = run("read_design", json!({"path": path}));
    assert_eq!(read["approvals"][0]["print_mode"], "quality");
}

#[test]
fn check_dots_finds_a_closed_counter_and_render_proof_sums_it_up() {
    let dir = crate::agent::paths::fixture_folder();
    let path = dir.path().join("supplements").display().to_string();
    // About 1 mm capitals in a bold italic face whose hairlines are finer than a dot.
    run(
        "create_design",
        json!({
            "path": path, "title": "Supplements", "printer": "M3",
            "width_mm": 40, "height_mm": 20, "built_in_layout": false,
            "variants": [{"name": "Oats"}],
            "layers": [
                {"type": "text", "name": "Supplements", "text": "SUPPLEMENTS", "x_mm": 1.7, "y_mm": 1.7,
                 "width_mm": 35.56, "height_mm": 1.44, "font_size_mm": 1.1006, "font": "Playfair Display",
                 "weight": 700, "italic": true},
                {"type": "rect", "name": "Frame", "x_mm": 0.5, "y_mm": 0.5, "width_mm": 39, "height_mm": 19, "stroke_mm": 0.4},
            ],
        }),
    );
    let revised = run("check_dots", json!({"path": path, "variant": "Oats"}));
    assert!(
        revised["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] != "closed_counter")
    );

    // The original glyph loses its bowl and must still produce the historical warning.
    let file = std::path::Path::new(&path).with_extension("peelwell");
    let mut original = Project::load(&file).unwrap();
    original.master.renderer = crate::RendererRevision::Original;
    original.save(&file).unwrap();
    let checked = run("check_dots", json!({"path": path, "variant": "Oats"}));
    assert_eq!(checked["variant"], 0);
    assert_eq!(checked["dpi"], 300);
    let counters: Vec<&Value> = checked["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "closed_counter")
        .collect();
    assert!(!counters.is_empty(), "{checked:#}");
    let first = counters[0];
    assert_eq!(first["severity"], "warning");
    assert_eq!(first["layer"], 0);
    assert_eq!(first["layer_name"], "Supplements");
    let spot = &first["spots"][0];
    assert_eq!(spot["character"], "P");
    assert_eq!(spot["character_index"], 2);
    let x = spot["x_mm"].as_f64().unwrap();
    assert!((1.7..37.3).contains(&x), "{spot}");
    assert!(spot["x_dots"].as_u64().unwrap() >= 20);
    assert!(
        first["advice"]
            .as_str()
            .unwrap()
            .contains("larger type size")
    );
    assert!(checked["warnings"].as_u64().unwrap() >= 1);

    let proof = call("render_proof", &json!({"path": path})).unwrap();
    let info: Value = serde_json::from_str(&proof.text).unwrap();
    let brief = &info["dot_check"];
    assert_eq!(brief["summary"], checked["summary"]);
    assert!(
        brief["findings"][0]
            .as_str()
            .unwrap()
            .starts_with("Supplements (warning): The counter of \"P\""),
        "{brief:#}"
    );

    // A clean label says so.
    let clean = new_design(&dir);
    let clean = run("check_dots", json!({"path": clean}));
    assert_eq!(clean["summary"], "No problems found");
    assert_eq!(clean["findings"], json!([]));
}

#[test]
fn the_agent_guide_names_every_tool() {
    let guide = include_str!("../../docs/agents.md");
    for t in tools() {
        let name = t["name"].as_str().unwrap();
        assert!(
            guide.contains(&format!("`{name}`")),
            "docs/agents.md doesn't mention `{name}`"
        );
    }
}

#[test]
fn artwork_tools_draw_smooth_previews_and_never_touch_the_proof() {
    let (dir, path) = design_fixture();
    let before = std::fs::read(&path).unwrap();
    let proof = Project::load(&path).unwrap().render(1).unwrap();

    let out = call("render_artwork", &json!({"path": path, "variant": "Oats"})).unwrap();
    let info: Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(info["name"], "Oats");
    let scale = info["scale"].as_u64().unwrap() as u32;
    assert!(scale >= 2, "{info:#}");
    let image = image::load_from_memory(&out.image.expect("an image")).unwrap();
    assert_eq!(
        (image.width(), image.height()),
        (proof.width * scale, proof.height * scale)
    );
    let e = fails("render_artwork", json!({"path": path, "scale": 0}));
    assert!(e.contains("1–16"), "{e}");

    let png = dir.path().join("oats.png");
    let saved = run(
        "export_artwork_png",
        json!({"path": path, "variant": 1, "to": png, "scale": 3}),
    );
    assert_eq!(saved["pixels"], json!([proof.width * 3, proof.height * 3]));
    assert_eq!(saved["dpi"], 900);
    assert_eq!(image::open(&png).unwrap().width(), proof.width * 3);
    let e = fails(
        "export_artwork_png",
        json!({"path": path, "to": png, "scale": 3}),
    );
    assert!(e.contains("already exists"), "{e}");

    let sheet = dir.path().join("sheet.png");
    let saved = run(
        "export_artwork_sheet",
        json!({"path": path, "to": sheet, "scale": 2}),
    );
    assert_eq!(saved["variants"], 2);
    assert_eq!(
        image::open(&sheet).unwrap().width(),
        saved["pixels"][0].as_u64().unwrap() as u32
    );
    let e = fails(
        "export_artwork_sheet",
        json!({"path": path, "to": dir.path().join("sheet.jpg")}),
    );
    assert!(e.contains(".png"), "{e}");

    // The design and its dots are exactly as they were.
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(Project::load(&path).unwrap().render(1).unwrap(), proof);
}

#[test]
fn design_and_import_paths_require_supported_extensions() {
    let (dir, path) = design_fixture();
    let bad = dir.path().join("output.txt");
    assert!(fails("duplicate_design", json!({"path":path,"to":bad})).contains(".peelwell"));
    assert!(!bad.exists());
    std::fs::write(&bad, "name\nRice\n").unwrap();
    assert!(fails("import_csv", json!({"path":path,"csv":bad})).contains(".csv"));
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), "name\nRice\n");
}

#[cfg(unix)]
#[test]
fn input_and_output_links_cannot_escape_the_working_folder() {
    use std::os::unix::fs::symlink;
    let dir = crate::agent::paths::fixture_folder();
    let outside = tempfile::tempdir().unwrap();
    let output = outside.path().join("proof.peelwell");
    let link = dir.path().join("link.peelwell");
    symlink(&output, &link).unwrap();
    let path = new_design(&dir);
    assert!(fails("duplicate_design", json!({"path":path, "to":link})).contains("symbolic"));
    assert!(!output.exists());
    let folder = dir.path().join("elsewhere");
    symlink(outside.path(), &folder).unwrap();
    assert!(
        fails(
            "duplicate_design",
            json!({"path":path, "to":folder.join("outside.peelwell")})
        )
        .contains("working folder")
    );
}

#[test]
fn job_card_and_selected_rows_round_trip_through_saved_design() {
    let (_dir, path) = design_fixture();
    run(
        "set_job_card",
        json!({"path":path,"card":{"reference":"Lot 12","due":"2027-01-12"}}),
    );
    run(
        "edit_order_rows",
        json!({"path":path,"rows":[0,1],"ribbon":"green","stock":"silver","quantity":80,"replace":["Rice","Millet"]}),
    );
    let out = run("read_design", json!({"path":path}));
    assert_eq!(out["job_card"]["reference"], "Lot 12");
    assert_eq!(out["job_status"], "designed");
    assert_eq!(out["variants"][0]["name"], "Millet");
    assert_eq!(out["variants"][1]["quantity"], 80);
    assert!(
        fails(
            "set_job_card",
            json!({"path":path,"card":{"due":"yesterday"}})
        )
        .contains("YYYY-MM-DD")
    );
}

#[test]
fn import_review_reads_duplicate_columns_and_refuses_changed_rows() {
    let (dir, path) = design_fixture();
    let csv = dir.path().join("labels.csv");
    std::fs::write(&csv, "Item,Item,Unused\nJar,Label,skip\n").unwrap();
    let before = std::fs::read(&path).unwrap();
    let base = json!({"path":path,"csv":csv,"preview":true,"replace":true});
    let inspect = run("import_csv", base.clone());
    assert_eq!(inspect["headers"], json!(["Item", "Item", "Unused"]));
    assert!(!inspect["errors"].as_array().unwrap().is_empty());
    let mut mapped = base;
    mapped["columns"] = json!(["name", "detail", null]);
    let preview = run("import_csv", mapped.clone());
    assert_eq!(preview["sample"][0]["name"], "Jar");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    mapped["review_token"] = preview["review_token"].clone();
    mapped["preview"] = false.into();
    assert!(fails("import_csv", mapped.clone()).contains("confirm"));
    mapped["confirm"] = true.into();
    std::fs::write(&csv, "Item,Item,Unused\nBottle,Label,skip\n").unwrap();
    assert!(fails("import_csv", mapped.clone()).contains("Preview"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::write(&csv, "Item,Item,Unused\nJar,Label,skip\n").unwrap();
    run("import_csv", mapped);
    assert_eq!(Project::load(&path).unwrap().variants.len(), 1);
}

#[test]
fn removing_layers_and_rows_needs_an_explicit_confirmation() {
    let (_dir, path) = design_fixture();
    let before = std::fs::read(&path).unwrap();
    assert!(fails("remove_layer", json!({"path":path,"layer":0})).contains("confirm"));
    assert!(
        fails(
            "remove_variant",
            json!({"path":path,"variant":1,"confirm":false})
        )
        .contains("confirm")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn alignment_chart_and_reprints_use_the_saved_proof_and_recorded_serials() {
    let (dir, path) = design_fixture();
    run(
        "update_layer",
        json!({"path":path,"layer":0,"text":"{serial}"}),
    );
    run(
        "update_variant",
        json!({"path":path,"variant":0,"counter":{"start":7}}),
    );
    let mut project = Project::load(&path).unwrap();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 2).unwrap();
    project.record_confirmed(id, 2).unwrap();
    project.save(&path).unwrap();
    let chart = dir.path().join("ruler.peelwell");
    run(
        "create_calibration_chart",
        json!({"path":path,"to":chart,"approval":id}),
    );
    let chart = Project::load(chart).unwrap();
    assert!(chart.approvals.is_empty());
    assert_eq!(chart.master.printer_name(), project.master.printer_name());
    assert!(
        fails(
            "prepare_numbered_reprint",
            json!({"path":path,"approval":id,"number":6})
        )
        .contains("reserved")
    );
    let number = run(
        "prepare_numbered_reprint",
        json!({"path":path,"approval":id,"number":7}),
    )["approval"]
        .as_u64()
        .unwrap();
    let again = run("prepare_repeat", json!({"path":path,"approval":id}))["approval"]
        .as_u64()
        .unwrap();
    let saved = Project::load(path).unwrap();
    assert_eq!(saved.approvals[0], project.approvals[0]);
    assert!(
        saved
            .approvals
            .iter()
            .any(|a| a.id == number && a.reprint.unwrap().number == 7)
    );
    assert!(saved.approvals.iter().any(|a| a.id == again
        && a.sent == 0
        && a.approved_by == Some(crate::ApprovalOrigin::Automation)));
}

#[test]
fn sample_design_exports_exact_frozen_png_after_an_edit() {
    let dir = crate::agent::paths::fixture_folder();
    let path = dir.path().join("field.peelwell");
    run("save_sample_design", json!({"path":path}));
    let saved = Project::load(&path).unwrap();
    let demo = Project::demo();
    for i in 0..demo.variants.len() {
        assert_eq!(saved.render(i).unwrap(), demo.render(i).unwrap());
    }
    assert!(fails("save_sample_design", json!({"path":path})).contains("already exists"));
    let id = run("approve_variant", json!({"path":path,"variant":0}))["approval"].clone();
    run(
        "update_variant",
        json!({"path":path,"variant":0,"name":"New sample"}),
    );
    let saved = Project::load(&path).unwrap();
    assert_ne!(saved.render(0).unwrap(), saved.approvals[0].mask);
    let to = dir.path().join("approved.png");
    assert!(
        fails(
            "export_png",
            json!({"path":path,"variant":0,"approval":id,"to":to})
        )
        .contains("either")
    );
    run("export_png", json!({"path":path,"approval":id,"to":to}));
    assert_eq!(
        std::fs::read(to).unwrap(),
        saved.approvals[0].mask.png().unwrap()
    );
}

#[test]
fn removal_of_one_import_object_keeps_the_others_and_requires_confirmation() {
    let (_dir, path) = design_fixture();
    let mut p = Project::load(&path).unwrap();
    p.master.imported = Some(vec![
        json!({"type":"stamp","reason":"Unknown shape"}),
        json!({"type":"font","reason":"Unknown font"}),
    ]);
    p.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    for choice in [json!(0), json!(true)] {
        assert!(
            fails(
                "update_design",
                json!({"path":path,"remove_unconverted":choice})
            )
            .contains("confirm")
        );
    }
    assert!(
        fails(
            "update_design",
            json!({"path":path,"remove_unconverted":2,"confirm":true})
        )
        .contains("doesn't exist")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    run(
        "update_design",
        json!({"path":path,"remove_unconverted":0,"confirm":true}),
    );
    let saved = run("read_design", json!({"path":path}));
    assert_eq!(saved["unconverted_objects"], 1);
    assert_eq!(
        saved["unconverted_items"],
        json!([{"index":0,"type":"font","reason":"Unknown font"}])
    );
}

#[test]
fn font_edits_respect_the_print_limit_and_keep_legacy_sizes_and_proofs() {
    let (_dir, path) = design_fixture();
    let mut legacy = Project::load(&path).unwrap();
    let crate::LayerKind::Text { font_size, .. } = &mut legacy.master.layers[0].kind else {
        panic!("fixture's first layer is text");
    };
    *font_size = 600.;
    legacy.approve(0).unwrap();
    let before = legacy.render(0).unwrap();
    legacy.save(&path).unwrap();
    let e = fails(
        "update_layer",
        json!({"path":path,"layer":0,"font_size_mm":50.8}),
    );
    assert_eq!(e, crate::diag!("table.error.type_size"));
    let e = fails(
        "update_layer",
        json!({"path":path,"layer":0,"spans":[{"start":0,"end":1,"font_size":600.}]}),
    );
    assert_eq!(e, crate::diag!("table.error.type_size"));
    run(
        "update_layer",
        json!({"path":path,"layer":0,"name":"Product"}),
    );
    let edited = Project::load(&path).unwrap();
    assert!(matches!(
        edited.master.layers[0].kind,
        crate::LayerKind::Text {
            font_size: 600.,
            ..
        }
    ));
    assert_eq!(edited.approvals, legacy.approvals);
    assert_eq!(edited.render(0).unwrap(), before);
}

#[test]
fn a_composed_field_line_can_be_measured_checked_and_aligned() {
    let (_dir, path) = design_fixture();
    let result = run(
        "compose_line",
        json!({"path":path,"name":"Product","parts":[
        {"field":"name","font_size_mm":3.},{"field":"detail","font_size_mm":2.}
    ],"x_mm":5.,"y_mm":17.,"width_mm":36.,"height_mm":7.}),
    );
    let layer = result["layer"].as_u64().unwrap();
    let measured = run("measure_layout", json!({"path":path,"variant":"Rice"}));
    assert_eq!(measured["variants"].as_array().unwrap().len(), 1);
    assert!(measured["variants"][0]["layers"][layer as usize]["ink_dots"].is_array());
    run(
        "arrange_layers",
        json!({"path":path,"layers":[layer],"operation":"center","target":"printable","optical":true,"variant":"Rice"}),
    );
    run(
        "update_layer",
        json!({"path":path,"layer":layer,"uniform_size":false}),
    );
    let before = std::fs::read(&path).unwrap();
    let checked = run("check_layout", json!({"path":path}));
    let refined = run("refine_design", json!({"path":path}));
    assert_eq!(checked["issues"], refined["issues"]);
    assert_eq!(refined["dot_checks"].as_array().unwrap().len(), 2);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn upgrading_printed_type_keeps_the_saved_approval() {
    let dir = crate::agent::paths::fixture_folder();
    let path = dir.path().join("original.peelwell");
    std::fs::write(
        &path,
        include_bytes!("../../tests/fixtures/pantry-jars.peelwell"),
    )
    .unwrap();
    let before = Project::load(&path).unwrap();
    assert_eq!(
        run("read_design", json!({"path":path}))["renderer"],
        "original"
    );
    run(
        "update_design",
        json!({"path":path,"upgrade_renderer":true}),
    );
    let after = Project::load(&path).unwrap();
    assert_eq!(after.approvals, before.approvals);
    assert_eq!(after.master.renderer, crate::RendererRevision::Crisp);
    assert!(after.current_approval(0).is_none());
}

#[test]
fn agents_change_a_quantity_in_place_and_add_extras_to_the_same_row() {
    let dir = crate::agent::paths::fixture_folder();
    let path = new_design(&dir);
    let approved = run("approve_variant", json!({"path": path, "variant": "Rice"}));
    let id = approved["approval"].as_u64().unwrap();
    let mut project = Project::load(&path).unwrap();
    let frozen = project.approvals[0].clone();
    project.record_sent(id, 1).unwrap();
    project.record_confirmed(id, 1).unwrap();
    project.save(&path).unwrap();

    run(
        "update_variant",
        json!({"path": path, "variant": "Rice", "quantity": 5}),
    );
    let changed = run("approve_variant", json!({"path": path, "variant": "Rice"}));
    assert_eq!(changed["approval"], id);
    assert_eq!(changed["updated_in_place"], true);
    assert_eq!(changed["quantity"], 5);
    let mut project = Project::load(&path).unwrap();
    project.record_sent(id, 3).unwrap();
    project.record_confirmed(id, 3).unwrap();
    project.save(&path).unwrap();
    run(
        "update_variant",
        json!({"path": path, "variant": "Rice", "quantity": 3}),
    );
    let e = fails("approve_variant", json!({"path": path, "variant": "Rice"}));
    assert!(e.contains("4 labels"), "{e}");
    run(
        "update_variant",
        json!({"path": path, "variant": "Rice", "quantity": 5}),
    );

    let extra = run(
        "prepare_extra_run",
        json!({"path": path, "approval": id, "copies": 2}),
    );
    assert_eq!(extra["approval"], id);
    assert_eq!(
        (extra["ordered"].as_u64(), extra["extras"].as_u64()),
        (Some(5), Some(2))
    );
    let history = run("read_history", json!({"path": path}));
    let rows = history["approvals"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "no second row for the extras");
    assert_eq!(rows[0]["quantity"], 7);
    assert_eq!(rows[0]["extras"], 2);
    assert_eq!(rows[0]["quantity_changes"].as_array().unwrap().len(), 2);
    let saved = Project::load(&path).unwrap();
    let a = &saved.approvals[0];
    assert_eq!(a.mask, frozen.mask);
    assert_eq!(a.approved_by, frozen.approved_by);
    assert_eq!((a.sent, a.confirmed), (4, 4));
    assert!(saved.is_current(a));
}

#[test]
fn density_chart_tool_makes_the_same_chart_as_the_window() {
    let dir = crate::agent::paths::fixture_folder();
    let path = new_design(&dir);
    run(
        "add_layers",
        json!({"path":path,"layers":[{"type":"text","name":"Band","text":"5 mg","x_mm":3,"y_mm":14,"width_mm":10,"height_mm":3,"invert":true}]}),
    );
    let source = Project::load(&path).unwrap();
    let to = dir.path().join("density.peelwell");
    assert!(
        fails(
            "create_density_chart",
            json!({"path":path,"to":to,"layer":"Name"})
        )
        .contains("inverted")
    );
    assert!(!to.exists());
    let out = run(
        "create_density_chart",
        json!({"path":path,"to":to,"variant":"Oats","layer":"Band"}),
    );
    let chart = Project::load(&to).unwrap();
    let expected =
        crate::calibration::density_sweep(&source, 1, Some(2), crate::PrintMode::Quality).unwrap();
    assert_eq!(chart.title, expected.title);
    assert_eq!(chart.master.layers, expected.master.layers);
    let model = source.master.printer_model().unwrap();
    let densities: Vec<_> = chart
        .variants
        .iter()
        .map(|v| v.calibration.as_ref().unwrap().density)
        .collect();
    assert_eq!(
        densities,
        (model.density_min..=model.density_max).collect::<Vec<_>>()
    );
    assert_eq!(out["variants"].as_array().unwrap().len(), densities.len());
    assert!(chart.approvals.is_empty());
    assert_eq!(Project::load(&path).unwrap().approvals, source.approvals);
}
