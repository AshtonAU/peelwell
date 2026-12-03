use super::*;

#[test]
fn mapped_formula_errors_appear_in_the_order_preview() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("order.peelwell", &Project::demo());
    let workbook = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/order-sheets.xlsx");
    let tree = sandbox.run_sized(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"import-csv"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},
        {{"t":2.0,"key":"map-0"}},{{"t":2.2,"key":"map-option-name"}},
        {{"t":2.4,"type":"mark","name":"mapped"}},{{"t":3.0,"type":"mark","name":"review"}}]"#,
            open(&path),
            workbook.to_str().unwrap()
        ),
        "review",
        "1440x900",
    );
    assert!(text_at(&tree, "issue-0").contains("Order record 2, column formula"));
    assert!(text_at(&tree, "issue-0").contains("spreadsheet error #DIV/0!"));
    assert_eq!(
        Project::load(path).unwrap().variants,
        Project::demo().variants
    );
}

#[test]
fn numeric_fields_show_stored_values_before_import() {
    let sandbox = Sandbox::new();
    let design = sandbox.save("order.peelwell", &Project::demo());
    let workbook = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/order-numbers.ods");
    let tree=sandbox.run_sized(&format!(r#"[{},{{"t":1.2,"key":"import-csv"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},{{"t":2.5,"type":"mark","name":"review"}}]"#,open(&design),workbook.to_str().unwrap()),"review","1440x900");
    assert!(element(&tree, "numeric-text").is_some());
    assert_eq!(
        text_at(&tree, "numeric-0"),
        "Order record 2, column SKU → SKU: 12"
    );
    assert_eq!(
        text_at(&tree, "numeric-1"),
        "Order record 2, column Concentration → Concentration: 0.25"
    );
    assert_eq!(
        text_at(&tree, "numeric-2"),
        "Order record 2, column Reading → Reading: 0.30000000000000004"
    );
    assert!(element(&tree, "commit-import").is_some());
}

#[test]
fn columns_map_from_a_list_and_formula_results_get_a_quiet_note() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("order.peelwell", &Project::demo());
    let workbook = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/order-formulas.xlsx");
    let tree = sandbox.run_sized(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"import-csv"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},
        {{"t":2.2,"key":"map-3"}},{{"t":2.4,"key":"map-option-ignore"}},
        {{"t":2.7,"key":"map-4"}},{{"t":2.9,"key":"map-option-detail"}},
        {{"t":3.2,"key":"map-name-2"}},{{"t":3.3,"type":"key","name":"a","cmd":true}},
        {{"t":3.4,"type":"type","text":"Lot"}},
        {{"t":3.9,"key":"map-4"}},{{"t":4.1,"type":"mark","name":"review"}}]"#,
            open(&path),
            workbook.to_str().unwrap()
        ),
        "review",
        "1440x900",
    );
    assert_eq!(
        text_at(&tree, "formula-note"),
        peelwell::tn!(
            "order.import.formula_note",
            2,
            places = [2, 4]
                .map(|row| peelwell::t!(
                    "order.import.formula_place",
                    row = row,
                    column = "quantity"
                ))
                .join("; ")
        )
    );
    assert!(element(&tree, "map-option-ignore").is_some());
    assert!(element(&tree, "map-name-3").is_none());
    // The open list marks the current choice and the fields already in use.
    assert!(element(&tree, "map-menu").is_some());
    assert!(shows_text(
        &tree,
        &peelwell::t!("order.mapping.used_by", column = "name")
    ));
    assert!(element(&tree, "map-new-2/new-tag").is_some());
    sandbox.run_sized(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"import-csv"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},
        {{"t":2.2,"key":"map-3"}},{{"t":2.4,"key":"map-option-ignore"}},
        {{"t":2.7,"key":"map-4"}},{{"t":2.9,"key":"map-option-detail"}},
        {{"t":3.2,"key":"map-name-2"}},{{"t":3.3,"type":"key","name":"a","cmd":true}},
        {{"t":3.4,"type":"type","text":"Lot"}},
        {{"t":4.0,"key":"commit-import"}},{{"t":4.4,"type":"key","name":"s","cmd":true}},
        {{"t":5.0,"type":"mark","name":"end"}}]"#,
            open(&path),
            workbook.to_str().unwrap()
        ),
        "end",
        "1440x900",
    );
    let saved = Project::load(&path).unwrap();
    let imported = saved.variants.last().unwrap();
    assert_eq!(imported.name, "Sumac");
    assert_eq!(imported.quantity, 5);
    assert_eq!(imported.detail, "2027-01");
    assert_eq!(
        imported.fields,
        std::collections::BTreeMap::from([("Lot".to_string(), "B119".to_string())])
    );
}
