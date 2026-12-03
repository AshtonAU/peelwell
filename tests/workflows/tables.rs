//! Tables built and edited on the canvas: Add ▸ Table, typing through the cells, the cell menu,
//! the inspector's structure and rules, and divider drags, saved and read back.
use super::{Path, Project, Sandbox, element, open};
use peelwell::LayerKind;
use peelwell::tables::Table;

fn blank(sandbox: &Sandbox) -> std::path::PathBuf {
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    project.variants[0]
        .fields
        .insert("lot".into(), "L-0412".into());
    sandbox.save("spec.peelwell", &project)
}

fn table(project: &Project, index: usize) -> &Table {
    match &project.master.layers[index].kind {
        LayerKind::Table { table } => table,
        other => panic!("not a table: {other:?}"),
    }
}

fn run(sandbox: &Sandbox, path: &Path, events: &str) -> (String, Project) {
    let tree = sandbox.run_sized(
        &format!(
            r#"[{},{{"t":1.0,"key":"show-layers"}},{events}]"#,
            open(path)
        ),
        "saved",
        "1280x1700",
    );
    (tree, Project::load(path).unwrap())
}

#[test]
fn a_table_is_added_and_filled_from_the_keyboard() {
    let sandbox = Sandbox::new();
    let path = blank(&sandbox);
    let (_, saved) = run(
        &sandbox,
        &path,
        r#"{"t":1.3,"key":"add-artwork"},{"t":1.6,"key":"add-table"},
        {"t":1.9,"type":"key","name":"Down"},{"t":2.0,"type":"key","name":"Left"},
        {"t":2.2,"type":"key","name":"Enter"},
        {"t":2.6,"type":"type","text":"Size"},{"t":2.9,"type":"key","name":"Tab"},
        {"t":3.1,"type":"type","text":"{detail}"},{"t":3.4,"type":"key","name":"Tab"},
        {"t":3.6,"type":"type","text":"Batch"},{"t":3.9,"type":"key","name":"Tab"},
        {"t":4.1,"type":"type","text":"{lot}"},{"t":4.4,"type":"key","name":"Tab","shift":true},
        {"t":4.6,"type":"type","text":"Lot"},{"t":4.9,"type":"key","name":"Escape"},
        {"t":5.2,"type":"key","name":"s","cmd":true},{"t":5.7,"type":"mark","name":"saved"}"#,
    );
    // The picker opens on 3 × 2; Down and Left made it 4 rows by 1 column.
    let t = table(&saved, 0);
    assert_eq!((t.row_count(), t.column_count()), (4, 1));
    let words: Vec<&str> = t.cells.iter().map(|r| r[0].text.as_str()).collect();
    assert_eq!(words, ["Size", "{detail}", "Lot", "{lot}"]);
    assert_eq!(saved.master.layers[0].name, "Table 1");
    let proof = saved.render(0).unwrap();
    assert!(proof.ink_bounds().is_some());
}

#[test]
fn cells_are_merged_resized_and_restyled_on_the_canvas() {
    let sandbox = Sandbox::new();
    let mut project = Project::load(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/table-panel.peelwell"),
    )
    .unwrap();
    project.master.layers.truncate(1);
    let path = sandbox.save("panel.peelwell", &project);
    let (tree, saved) = run(
        &sandbox,
        &path,
        r#"{"t":1.3,"key":"layer-0"},
        {"t":1.6,"type":"click","key":"table-cell-2-0"},
        {"t":1.8,"type":"secondary-click","key":"table-cell-2-0"},
        {"t":2.1,"key":"table-insert-row-below"},
        {"t":2.4,"type":"click","key":"table-cell-3-0"},
        {"t":2.5,"hold":"shift"},{"t":2.6,"type":"click","key":"table-cell-3-1"},{"t":2.7,"hold":""},
        {"t":2.9,"type":"secondary-click","key":"table-cell-3-1"},
        {"t":3.2,"key":"table-merge-cells"},
        {"t":4.0,"type":"double-click","key":"table-cell-3-0"},
        {"t":4.4,"type":"type","text":"Allergens: none"},
        {"t":5.2,"type":"key","name":"Escape"},
        {"t":5.4,"type":"drag","key":"table-column-divider-1","dx":-40,"dy":0,"dur":0.15},
        {"t":5.9,"key":"rule-columns"},
        {"t":6.2,"key":"table-header"},
        {"t":6.5,"type":"key","name":"s","cmd":true},{"t":7.0,"type":"mark","name":"saved"}"#,
    );
    let t = table(&saved, 0);
    assert_eq!(t.row_count(), 6, "a row was inserted below Protein");
    assert_eq!(t.cells[3][0].col_span, 2, "the new row's cells were merged");
    assert_eq!(t.cells[3][0].text, "Allergens: none");
    assert!(t.cells[2][0].text == "Protein" && t.cells[4][0].text == "Batch");
    // The new row took the style of the row above it, not the italic Batch row below.
    assert_eq!(t.cells[3][0].style.italic, None);
    // The divider drag fixed both columns, the first narrower than it was.
    let width = |mm: Option<f32>| mm.expect("a fixed column");
    assert!(
        width(t.columns[0]) < 22.0 && t.columns[1].is_some(),
        "{:?}",
        t.columns
    );
    assert!(!t.borders.vertical && t.borders.outer);
    assert!(!t.header);
    saved.render(0).unwrap();
    // The inspector names the chosen cell.
    let place = element(&tree, "cell-place").expect("the cell section");
    assert_eq!(place["text"], "Merged cell at row 4, column 1");
}

#[test]
fn the_inspector_sets_type_and_tracks_for_the_chosen_cells() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    let mut grid = Table::new(2, 2).unwrap();
    grid.cells[0][0].text = "Size".into();
    project.master.layers.push(peelwell::Layer::placed(
        "Grid".into(),
        [20., 20., 400., 160.],
        LayerKind::Table { table: grid },
    ));
    let path = sandbox.save("grid.peelwell", &project);
    let (_, saved) = run(
        &sandbox,
        &path,
        r#"{"t":1.3,"key":"layer-0"},
        {"t":1.6,"type":"click","key":"table-cell-0-0"},
        {"t":1.9,"key":"cell-align-center"},
        {"t":2.1,"key":"cell-weight-700"},
        {"t":2.4,"type":"click","key":"value-32"},{"t":2.5,"type":"key","name":"a","cmd":true},
        {"t":2.6,"type":"type","text":"12"},
        {"t":3.0,"key":"table-column-right"},
        {"t":3.3,"key":"rule-outer"},
        {"t":3.6,"type":"key","name":"s","cmd":true},{"t":4.1,"type":"mark","name":"saved"}"#,
    );
    let t = table(&saved, 0);
    assert_eq!(t.column_count(), 3);
    let first = &t.cells[0][0].style;
    assert_eq!(first.align.as_deref(), Some("center"));
    assert_eq!(first.weight, Some(700));
    assert_eq!(t.columns[0], Some(12.0));
    assert!(!t.borders.outer);
    // Only the chosen cell changed.
    assert_eq!(t.cells[1][0].style.align, None);
}
