use super::*;

#[test]
fn consumables_and_templates_use_the_saved_inventory() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let products = server.tool_json("list_stock_products", json!({}));
    let mut product = products["products"][0].clone();
    product["id"] = json!("test-material");
    server.tool_json("add_stock_product", json!({"product":product}));
    server.tool("add_stock_product", json!({"product":product}), false);
    server.tool_json(
        "update_stock_product",
        json!({"product":{"id":"test-material","name":"Pearl","threshold":12}}),
    );
    let roll =
        server.tool_json("add_stock", json!({"product":"test-material"}))["rolls"][0].clone();
    let ribbon = server.tool_json(
        "add_stock",
        json!({"ribbon":{"printer_family":"M3","colour":"black"}}),
    )["ribbon"]
        .clone();
    server.tool_json(
        "update_roll",
        json!({"roll":roll,"remaining":8,"note":"Shelf B"}),
    );
    server.tool_json(
        "update_ribbon",
        json!({"ribbon":ribbon,"remaining_mm":500,"colour":"red"}),
    );
    server.tool(
        "remove_stock_product",
        json!({"product":"test-material","confirm":true}),
        false,
    );
    let stock = server.tool_json("list_stock", json!({}));
    assert_eq!(stock["rolls"][0]["note"], "Shelf B");
    assert_eq!(stock["ribbons"][0]["remaining_mm"], 500);
    assert_eq!(stock["ribbons"][0]["colour"], "red");
    for (name, key, id) in [
        ("mark_roll_empty", "roll", &roll),
        ("mark_ribbon_empty", "ribbon", &ribbon),
    ] {
        server.tool(name, json!({key:id}), false);
        server.tool_json(name, json!({key:id,"confirm":true}));
    }
    let stock = server.tool_json("list_stock", json!({}));
    assert_eq!(stock["rolls"][0]["remaining"], 0);
    assert_eq!(stock["ribbons"][0]["remaining_mm"], 0);
    server.tool_json("remove_roll", json!({"roll":roll,"confirm":true}));
    server.tool_json("remove_ribbon", json!({"ribbon":ribbon,"confirm":true}));
    server.tool_json(
        "remove_stock_product",
        json!({"product":"test-material","confirm":true}),
    );
    let path = home.path().join("Labels/test.peelwell");
    let project = peelwell::Project::demo();
    project.save(&path).unwrap();
    let coverage = server.tool_json("stock_coverage", json!({"path":path}));
    let needed: u64 = ["products", "unmatched"]
        .into_iter()
        .flat_map(|key| coverage[key].as_array().unwrap())
        .map(|row| row["needed"].as_u64().unwrap())
        .sum();
    assert_eq!(
        needed,
        project
            .variants
            .iter()
            .map(|v| u64::from(v.quantity))
            .sum::<u64>()
    );
    let asset =
        server.tool_json("save_as_template", json!({"path":path,"name":"Demo"}))["asset"].clone();
    server.tool_json("rename_asset", json!({"asset":asset,"name":"Updated"}));
    assert!(
        server
            .tool_json("list_assets", json!({}))
            .to_string()
            .contains("Updated")
    );
    server.tool("delete_asset", json!({"asset":asset}), false);
    server.tool_json("delete_asset", json!({"asset":asset,"confirm":true}));
    assert!(
        !server
            .tool_json("list_assets", json!({}))
            .to_string()
            .contains("Updated")
    );
}

#[test]
fn clipboard_free_layer_copies_preserve_groups_and_proofs() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let src = home.path().join("Labels/source.peelwell");
    let dst = home.path().join("Labels/destination.peelwell");
    let mut p = peelwell::Project::demo();
    p.approve(0).unwrap();
    p.save(&src).unwrap();
    peelwell::Project::demo().save(&dst).unwrap();
    server.tool_json("add_layers",json!({"path":src,"layers":[{"type":"text","name":"One","text":"A","x_mm":1,"y_mm":1,"width_mm":4,"height_mm":4},{"type":"text","name":"Two","text":"B","x_mm":6,"y_mm":1,"width_mm":4,"height_mm":4}]}));
    server.tool_json("group_layers", json!({"path":src,"layers":[0,1]}));
    server.tool_json("duplicate_layers", json!({"path":src,"layers":[1,0]}));
    let project = peelwell::Project::load(&src).unwrap();
    assert_eq!(project.approvals, p.approvals);
    let layers = &project.master.layers;
    assert_eq!(layers.len(), 4);
    assert_eq!(layers[2].name, "One");
    assert_eq!(layers[2].group, layers[3].group);
    assert_ne!(layers[2].group, layers[0].group);
    server.tool_json("copy_layers", json!({"path":src,"to":dst,"layers":[0,1]}));
    let result = peelwell::Project::load(dst).unwrap();
    assert_eq!(result.master.layers.len(), 2);
    assert_eq!(result.master.layers[1].name, "Two");
}
