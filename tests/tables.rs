//! Table layers: dot-exact rules and header shading, cell text that fits and resolves fields as
//! text layers do, frozen approvals, and files that round-trip and say what reads them.
//! `fixtures/table-masks.txt` holds a hash of every variant of `fixtures/table-panel.peelwell`
//! as the renderer drew it when tables were added; any difference is a regression.

use std::path::Path;

use peelwell::tables::{Area, Axis, Table};
use peelwell::{Layer, LayerKind, Mask, Project};

fn hash(mask: &Mask) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&mask.width.to_le_bytes());
    h.update(&mask.height.to_le_bytes());
    h.update(&mask.bits);
    h.finalize().to_hex()[..32].to_string()
}

fn fixture() -> Project {
    Project::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/table-panel.peelwell"))
        .unwrap()
}

/// A free-form 40 × 30 mm label at 300 dpi with `table` as its only layer, at (10, 10).
fn design(table: Table, width: f32, height: f32) -> Project {
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.layers.push(Layer::placed(
        "Table".into(),
        [10., 10., width, height],
        LayerKind::Table { table },
    ));
    p
}

fn table_of(p: &mut Project) -> &mut Table {
    match &mut p.master.layers[0].kind {
        LayerKind::Table { table } => table,
        other => panic!("not a table: {other:?}"),
    }
}

#[test]
fn the_table_panel_renders_bit_for_bit() {
    let project = fixture();
    let got: Vec<String> = (0..project.variants.len())
        .map(|i| format!("table-panel {i} {}", hash(&project.render(i).unwrap())))
        .collect();
    let expected: Vec<&str> = include_str!("fixtures/table-masks.txt")
        .lines()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        got,
        expected,
        "table proofs changed; the renderer now draws:\n{}",
        got.join("\n")
    );
}

#[test]
fn rules_are_whole_dots_on_their_edges_and_skip_merged_cells() {
    let mut table = Table::new(2, 3).unwrap();
    table.borders.stroke = 3;
    let mut p = design(table.clone(), 300., 100.);
    let mask = p.render(0).unwrap();
    // Columns at 0, 100, 200, 300 and rows at 0, 50, 100, in the layer at (10, 10).
    let ink = |x: u32, y: u32| mask.ink(x + 10, y + 10);
    for y in [0, 1, 2, 97, 98, 99] {
        assert!((0..300).all(|x| ink(x, y)), "outer rule at row {y}");
    }
    assert!(!ink(150, 3) && !ink(150, 96), "outer rule is three dots");
    // An inner rule centres its three dots on the edge: 49, 50 and 51.
    for y in [49, 50, 51] {
        assert!((3..297).all(|x| ink(x, y)), "row rule at {y}");
    }
    assert!(!ink(150, 48) && !ink(150, 52));
    for x in [99, 100, 101, 199, 200, 201] {
        assert!((3..97).all(|y| ink(x, y)), "column rule at {x}");
    }
    assert!(!ink(98, 25) && !ink(102, 25));
    // Merging the top row's first two cells removes the rule between them, there only.
    table.merge(Area::spanning((0, 0), (0, 1))).unwrap();
    *table_of(&mut p) = table;
    let merged = p.render(0).unwrap();
    let ink = |x: u32, y: u32| merged.ink(x + 10, y + 10);
    assert!(
        (3..48).all(|y| !ink(100, y)),
        "no rule inside the merged cell"
    );
    assert!(
        (52..97).all(|y| ink(100, y)),
        "the row below keeps its rule"
    );
    assert!((3..97).all(|y| ink(200, y)));
    // Only horizontal rules: no outer box, no column rules.
    let t = table_of(&mut p);
    t.borders.outer = false;
    t.borders.vertical = false;
    let open = p.render(0).unwrap();
    assert!((0..300).all(|x| open.ink(x + 10, 60)));
    assert!(!open.ink(10, 30) && !open.ink(210, 30) && !open.ink(160, 10));
}

#[test]
fn the_header_prints_inverted_and_covers_artwork_beneath() {
    let mut table = Table::new(2, 2).unwrap();
    table.header = true;
    table.cells[0][0].text = "Size".into();
    table.cells[1][0].text = "Size".into();
    let mut p = design(table, 300., 100.);
    // A filled rectangle under the whole table, drawn first.
    p.master.layers.insert(
        0,
        Layer::placed(
            "Ground".into(),
            [0., 0., 400., 200.],
            LayerKind::Shape {
                shape: "rect".into(),
                filled: true,
                stroke: 1.,
                options: Default::default(),
            },
        ),
    );
    let mask = p.render(0).unwrap();
    let inked = |x0: u32, y0: u32, x1: u32, y1: u32| {
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                n += u32::from(mask.ink(x, y));
            }
        }
        n
    };
    let header = (110 - 10) * (60 - 10);
    let header_ink = inked(10, 10, 110, 60);
    // The header cell is ink with paper letters cut out of it, even over the rectangle.
    assert!(
        header_ink < header && header_ink > header * 3 / 4,
        "{header_ink}"
    );
    // The empty header cell is solid ink.
    assert_eq!(inked(160, 13, 300, 47), 140 * 34);
    // Body cells don't cover: the rectangle shows through around their words.
    assert_eq!(inked(160, 63, 300, 97), 140 * 34);
    // The header's words are the body's, bold, cut from the ink instead of printed on paper.
    let mut plain = p.clone();
    plain.master.layers.remove(0);
    let t = table_of(&mut plain);
    t.cells[1][0].style.weight = Some(700);
    let (xs, ys) = t.grid(300, 100, 300);
    let [_, head_top, ..] = t.text_box(Area::cell(0, 0), &xs, &ys, 300);
    let [_, body_top, ..] = t.text_box(Area::cell(1, 0), &xs, &ys, 300);
    let shift = (body_top - head_top) as u32;
    let alone = plain.render(0).unwrap();
    let body_letters: Vec<(u32, u32)> = (63..97)
        .flat_map(|y| (13..110).map(move |x| (x, y)))
        .filter(|&(x, y)| alone.ink(x, y))
        .map(|(x, y)| (x, y - shift))
        .collect();
    assert!(!body_letters.is_empty());
    let header_paper: Vec<(u32, u32)> = (13..97 - shift)
        .flat_map(|y| (13..110).map(move |x| (x, y)))
        .filter(|&(x, y)| !alone.ink(x, y))
        .collect();
    assert_eq!(header_paper, body_letters);
}

#[test]
fn cell_text_never_leaves_its_cell() {
    let mut table = Table::new(2, 2).unwrap();
    let long = "Store in a cool dry place away from direct sunlight once opened";
    for line in &mut table.cells {
        for cell in line {
            cell.text = long.into();
        }
    }
    table.style.font_size = Some(80.);
    for wrap in peelwell::Wrap::ALL {
        let mut t = table.clone();
        t.style.wrap = Some(wrap);
        let (w, h) = (300, 100);
        let p = design(t.clone(), w as f32, h as f32);
        let mask = p.render(0).unwrap();
        let (xs, ys) = t.grid(w, h, 300);
        let boxes: Vec<[i32; 4]> = t
            .areas()
            .into_iter()
            .map(|a| t.text_box(a, &xs, &ys, 300))
            .collect();
        for y in 0..h {
            for x in 0..w {
                let inside = boxes
                    .iter()
                    .any(|&[bx, by, bw, bh]| x >= bx && y >= by && x < bx + bw && y < by + bh);
                let rule = x < 2
                    || y < 2
                    || x >= w - 2
                    || y >= h - 2
                    || (149..151).contains(&x)
                    || (49..51).contains(&y);
                if !inside && !rule {
                    assert!(
                        !mask.ink((x + 10) as u32, (y + 10) as u32),
                        "{wrap:?}: ink outside a cell at {x},{y}"
                    );
                }
            }
        }
        assert!(mask.ink_bounds().is_some());
    }
}

#[test]
fn cells_resolve_fields_exactly_as_text_does() {
    let mut fielded = Table::new(1, 2).unwrap();
    fielded.cells[0][0].text = "{name} · {lot}".into();
    fielded.cells[0][1].text = "{date:%d %b %Y}".into();
    let mut literal = fielded.clone();
    let mut p = design(fielded, 400., 60.);
    p.master.dynamic_fields = true;
    p.variants[0].fields.insert("lot".into(), "L-0412".into());
    let stamp = peelwell::fields::Context {
        stamp: "2026-03-04T09:00:00+00:00".parse().unwrap(),
        number: 1,
    };
    literal.cells[0][0].text = format!("{} · L-0412", p.variants[0].name);
    literal.cells[0][1].text = "04 Mar 2026".into();
    let mut q = design(literal, 400., 60.);
    q.master.dynamic_fields = true;
    assert_eq!(
        p.render_at(0, &stamp).unwrap(),
        q.render_at(0, &stamp).unwrap()
    );
    // The dates a design prints include its cells'.
    let usage = peelwell::fields::usage(&p.master, &p.variants[0], &stamp).unwrap();
    assert_eq!(
        usage.dates.values().collect::<Vec<_>>(),
        ["04 Mar 2026"],
        "{:?}",
        usage.dates
    );
    // A dated approval freezes the date a cell printed.
    p.approve_at(0, stamp).unwrap();
    let approval = &p.approvals[0];
    let date = approval.date.as_ref().expect("a dated proof");
    assert!(
        date.values.values().any(|v| v == "04 Mar 2026"),
        "{:?}",
        date.values
    );
}

#[test]
fn approvals_keep_their_dots_after_the_table_changes() {
    let mut p = fixture();
    let id = p.approve(0).unwrap();
    let approved = p.approvals[0].mask.clone();
    assert_eq!(approved, p.render(0).unwrap());
    assert_eq!(p.current_approval(0).map(|a| a.id), Some(id));
    let t = table_of(&mut p);
    t.insert(Axis::Rows, 2).unwrap();
    t.cells[2][0].text = "Fibre".into();
    t.split(Area::cell(0, 0));
    t.borders.stroke = 4;
    let edited = p.render(0).unwrap();
    assert_ne!(edited, approved);
    assert_eq!(p.approvals[0].mask, approved, "the approval keeps its dots");
    assert!(p.current_approval(0).is_none(), "the edit supersedes it");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("panel.peelwell");
    p.save(&path).unwrap();
    assert_eq!(Project::load(&path).unwrap().approvals[0].mask, approved);
}

#[test]
fn tables_round_trip_and_raise_the_file_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("panel.peelwell");
    let p = fixture();
    p.save(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["version"], 7);
    let layer = &saved["master"]["layers"][0]["kind"];
    assert_eq!(layer["type"], "table");
    assert_eq!(layer["columns"], serde_json::json!([null, 14.0]));
    // Defaults stay out of the file: one span, every rule, no own style.
    assert!(layer.get("borders").is_none());
    assert_eq!(layer["cells"][0][1], serde_json::json!({}));
    assert_eq!(layer["cells"][0][0]["col_span"], 2);
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.master, p.master);
    assert_eq!(loaded.render(1).unwrap(), p.render(1).unwrap());
    // Without its tables the design goes back to the version its other artwork needs.
    let mut plain = loaded;
    plain.master.layers.clear();
    plain.save(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(saved["version"].as_u64().unwrap() < 7);
    // A saved version that still has a table keeps the file at 7.
    let mut versioned = fixture();
    versioned.capture_version().unwrap();
    versioned.master.layers.clear();
    let other = dir.path().join("versioned.peelwell");
    versioned.save(&other).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&other).unwrap()).unwrap();
    assert_eq!(saved["version"], 7);
}

#[test]
fn a_damaged_table_is_refused_when_opening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("panel.peelwell");
    let mut saved: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/table-panel.peelwell")).unwrap();
    saved["master"]["layers"][0]["kind"]["cells"][1][0]["row_span"] = 9.into();
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    let error = Project::load(&path).unwrap_err();
    assert!(error.contains("past the edge"), "{error}");
}

#[test]
fn moving_to_another_printer_keeps_the_table_physical() {
    let mut p = fixture();
    let before = table_of(&mut p).clone();
    p.master
        .retarget(&peelwell::printers::named("D11").unwrap())
        .unwrap();
    let k = 203. / 300.;
    let after = table_of(&mut p).clone();
    // Track sizes are millimetres already; dot lengths scale.
    assert_eq!(after.columns, before.columns);
    assert_eq!(after.style.font_size, Some(30. * k));
    assert_eq!(after.borders.stroke, 1);
    p.render(0).unwrap();
}
