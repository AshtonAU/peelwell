use super::*;

#[test]
fn stock_received_and_loaded_in_press_counts_a_confirmed_sample() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants[0].stock = peelwell::Stock::Silver;
    project.approve(0).unwrap();
    let path = sandbox.save("silver.peelwell", &project);
    let events = format!(
        r#"[{},
        {{"t":3.1,"type":"key","name":"Escape"}},
        {{"t":3.3,"key":"change-roll"}},
        {{"t":3.6,"key":"stock-add"}},
        {{"t":4.0,"key":"receive-m2-laser-silver-40x20"}},
        {{"t":4.3,"key":"stock-save"}},
        {{"t":4.7,"key":"stock-load-1"}},
        {{"t":5.0,"key":"print-sample"}},
        {{"t":5.3,"key":"confirm"}},
        {{"t":6.5,"key":"change-roll"}},
        {{"t":7.0,"type":"mark","name":"end"}}]"#,
        verify_in_press(&path, false)
    );
    let tree = sandbox.run_mode(&events, "end", "1440x900", "counted");
    assert_eq!(text_at(&tree, "roll-1/remaining/value"), "344 / 345");
    assert_eq!(Project::load(&path).unwrap().approvals[0].confirmed, 1);
}

#[test]
fn split_an_untagged_batch_across_two_inventory_rolls() {
    use peelwell::stock::Stock;
    let sandbox = Sandbox::new();
    let mut inventory = Stock::default();
    let product = "m2-laser-silver-40x20";
    let rolls = inventory.add_rolls(product, 2, "").unwrap();
    inventory.adjust_roll(rolls[0], 2).unwrap();
    inventory
        .set_loaded_roll("simulated-m3", Some(rolls[0]))
        .unwrap();
    let ribbon = inventory.add_ribbon("M3", "black").unwrap();
    inventory
        .set_loaded_ribbon("simulated-m3", Some(ribbon))
        .unwrap();
    let inventory_path = save_test_stock(&sandbox, &inventory);
    let mut project = Project::demo();
    project.variants[0].choose_product(inventory.loaded_roll("simulated-m3").unwrap().0);
    project.variants[0].ribbon = peelwell::Ribbon::Black;
    project.variants[0].quantity = 5;
    project.approve(0).unwrap();
    let path = sandbox.save("two-rolls.peelwell", &project);
    let events = format!(
        r#"[{},{{"t":3.1,"type":"key","name":"Escape"}},{{"t":3.4,"key":"split-roll"}},{{"t":3.7,"key":"confirm"}},{{"t":4.2,"key":"change-roll"}},{{"t":4.5,"key":"stock-load-2"}},{{"t":5.0,"key":"review-run"}},{{"t":5.4,"key":"confirm"}},{{"t":6.2,"type":"mark","name":"done"}}]"#,
        verify_in_press(&path, false)
    );
    let tree = sandbox.run_mode(&events, "done", "1440x900", "counted-untagged");
    assert_eq!(
        text_at(&tree, "loaded-roll/roll-product/name"),
        "Laser Silver"
    );
    assert_eq!(
        text_at(&tree, "loaded-roll/inventory-balance/value"),
        "342 of 345 left"
    );
    assert_eq!(
        text_at(&tree, "loaded-roll/inventory-balance/source"),
        "Stock count"
    );
    assert!(element(&tree, "loaded-roll/action-slot/change-roll").is_some());
    assert_eq!(
        text_at(&tree, "inventory-coverage"),
        "Order covered · 342 labels on hand"
    );
    let saved = Project::load(&path).unwrap();
    let proof = &saved.approvals[0];
    assert_eq!(proof.mask, project.approvals[0].mask);
    assert_eq!(
        proof
            .segments
            .iter()
            .map(|s| s.confirmed)
            .collect::<Vec<_>>(),
        [2, 3]
    );
    let stock: Stock = serde_json::from_slice(&std::fs::read(inventory_path).unwrap()).unwrap();
    assert_eq!(
        (stock.rolls[0].remaining, stock.rolls[1].remaining),
        (0, 342)
    );
    // Five 20 mm labels, each with the 3 mm gap after it.
    assert_eq!(stock.ribbons[0].remaining_mm, 25885);
}

#[test]
fn receiving_uses_the_edited_roll_capacity_and_low_stock_threshold() {
    let sandbox = Sandbox::new();
    let tree = sandbox.run_sized(
        r#"[
        {"t":0.4,"key":"nav-stock"},
        {"t":0.7,"key":"stock-add"},
        {"t":1.0,"key":"receive-m2-laser-silver-40x20"},
        {"t":1.3,"key":"stock-receive-edit"},
        {"t":1.6,"key":"field-stock-amount"},
        {"t":1.8,"type":"key","name":"a","cmd":true},
        {"t":2.0,"paste":"320"},
        {"t":2.2,"key":"field-stock-threshold"},
        {"t":2.4,"paste":"321"},
        {"t":2.6,"key":"stock-save"},
        {"t":3.0,"key":"stock-save"},
        {"t":3.4,"type":"mark","name":"end"}
    ]"#,
        "end",
        "1100x720",
    );
    assert_eq!(text_at(&tree, "roll-1/remaining/value"), "320 / 320");
    assert_eq!(
        text_at(&tree, "product-m2-laser-silver-40x20/total"),
        "320 labels left · Low stock"
    );
}

#[test]
fn order_selects_an_on_hand_gold_ribbon_and_keeps_its_material_group() {
    let sandbox = Sandbox::new();
    let mut stock = peelwell::stock::Stock::default();
    stock.add_ribbon("M3", "gold").unwrap();
    save_test_stock(&sandbox, &stock);
    let mut original = Project::demo();
    original.master.renderer = peelwell::RendererRevision::Original;
    let path = sandbox.save("gold-ribbon.peelwell", &original);
    let events = format!(
        r#"[{},{{"t":1.4,"key":"order"}},{{"t":1.7,"key":"order-ribbon-more"}},{{"t":2.1,"key":"ribbon-gold"}},{{"t":2.5,"type":"key","name":"s","cmd":true}},{{"t":3.2,"type":"mark","name":"done"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "done");
    assert!(element(&tree, "group-Gold-Gold").is_some());
    let saved = Project::load(&path).unwrap();
    assert_eq!(saved.variants[0].ribbon, peelwell::Ribbon::Gold);
    assert_eq!(serde_json::to_value(&saved).unwrap()["version"], 8);
}

#[cfg(unix)]
#[test]
fn a_failed_stock_write_keeps_the_reservation_and_asks_for_a_zero_count() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("jars.peelwell", &project);
    // A missing inventory reads as empty. Its dangling destination cannot be replaced.
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    std::os::unix::fs::symlink(state.join("missing"), state.join("stock.json")).unwrap();
    let tree = sandbox.run_mode(
        &format!(
            r#"[{},{{"t":3.1,"type":"key","name":"Escape"}},{{"t":3.4,"key":"print-sample"}},{{"t":3.7,"key":"confirm"}},{{"t":4.2,"type":"mark","name":"failed"}}]"#,
            verify_in_press(&path, false)
        ),
        "failed",
        "1440x900",
        "counted-untagged",
    );
    assert!(shows_text(&tree, "Count that run as 0 to release it."));
    let saved = Project::load(&path).unwrap();
    let segment = &saved.approvals[0].segments[0];
    assert_eq!(
        (segment.reserved, segment.confirmed, segment.pending()),
        (1, 0, 1)
    );
    assert_eq!(saved.approvals[0].mask, project.approvals[0].mask);
}

#[test]
fn counting_after_a_worker_panic_debits_only_confirmed_stock_once() {
    use peelwell::stock::Stock;
    let sandbox = Sandbox::new();
    let mut inventory = Stock::default();
    let roll = inventory.add_rolls("m2-laser-silver-40x20", 1, "").unwrap()[0];
    let ribbon = inventory.add_ribbon("M3", "black").unwrap();
    inventory
        .set_loaded_roll("simulated-m3", Some(roll))
        .unwrap();
    inventory
        .set_loaded_ribbon("simulated-m3", Some(ribbon))
        .unwrap();
    let stock_path = save_test_stock(&sandbox, &inventory);
    let balance = || {
        let stock: Stock = serde_json::from_slice(&std::fs::read(&stock_path).unwrap()).unwrap();
        (stock.rolls[0].remaining, stock.ribbons[0].remaining_mm)
    };
    let mut project = Project::demo();
    project.variants[0].choose_product(inventory.loaded_roll("simulated-m3").unwrap().0);
    project.variants[0].ribbon = peelwell::Ribbon::Black;
    project.variants[0].quantity = 3;
    project.approve(0).unwrap();
    let path = sandbox.save("pending.peelwell", &project);
    let initial = balance();
    let steps = format!(
        r#"[{},{{"t":3.1,"type":"key","name":"Escape"}},{{"t":3.4,"key":"review-run"}},{{"t":3.7,"key":"confirm"}},{{"t":4.4,"type":"mark","name":"end"}}]"#,
        verify_in_press(&path, false)
    );
    sandbox.run_mode(&steps, "end", "1440x900", "worker-panic");
    let proof = Project::load(&path).unwrap().approvals.remove(0);
    assert_eq!((proof.sent, proof.confirmed), (3, 0));
    assert_eq!(balance(), initial);
    let reopen = format!(r#"{},{{"t":1.3,"key":"press"}}"#, open(&path));
    sandbox.run_sized(&format!(r#"[{reopen},{{"t":1.6,"key":"reconcile"}},{{"t":1.9,"key":"field-reconcile"}},{{"t":2.0,"type":"type","text":"2"}},{{"t":2.4,"key":"confirm"}},{{"t":3.0,"type":"mark","name":"end"}}]"#),"end","1240x820");
    let proof = Project::load(&path).unwrap().approvals.remove(0);
    assert_eq!((proof.sent, proof.confirmed), (2, 2));
    let settled = (initial.0 - 2, initial.1 - 2 * 23);
    assert_eq!(balance(), settled);
    sandbox.run_sized(
        &format!(r#"[{reopen},{{"t":2.0,"type":"mark","name":"end"}}]"#),
        "end",
        "1240x820",
    );
    assert_eq!(balance(), settled);
}

#[cfg(unix)]
#[test]
fn stock_page_follows_a_roll_received_while_the_window_is_open() {
    use peelwell::control::{Reply, Request, View, read_message, write_message};
    use serde_json::json;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    let sandbox = Sandbox {
        dir: tempfile::tempdir_in("/tmp").unwrap(),
    };
    std::fs::set_permissions(sandbox.dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let program = |exe| common::command(exe, sandbox.dir.path());
    common::welcome_seen(sandbox.dir.path());
    let script = sandbox.path("hold.json");
    std::fs::write(&script, br#"[{"t":120,"type":"mark","name":"stock"}]"#).unwrap();
    let mut app = program(env!("CARGO_BIN_EXE_peelwell"));
    let mut app = app
        .env("PEELWELL_HEADLESS_CONTROL", "1")
        .args(["--realtime", "--fps", "12", "--script"])
        .arg(script)
        .arg("--trace")
        .arg(sandbox.path("stock.jsonl"))
        .args(["--at", "mark:stock"])
        .spawn()
        .unwrap();
    let stream = common::wait_for_socket(&mut app, &sandbox.path("control.sock"));
    write_message(
        &stream,
        &Request::Show {
            view: View::Stock,
            approval: None,
            variant: None,
        },
    )
    .unwrap();
    assert!(read_message::<Reply>(stream).unwrap().ok);
    let mut client = program(env!("CARGO_BIN_EXE_peelwell-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = client.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"add_stock","arguments":{"product":{"id":"bakery-paper","name":"Bakery paper","material":"PET","finish":"Gloss","colour":"gold","families":["M3"],"media":"gap","across_mm":40,"along_mm":20,"labels_per_roll":120},"note":"Upper shelf"}}}),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    drop(input);
    let result = client.timed_output().unwrap();
    assert!(result.status.success());
    let messages = String::from_utf8(result.stdout).unwrap();
    let receipt: Value = serde_json::from_str(messages.lines().last().unwrap()).unwrap();
    assert_eq!(receipt["result"]["isError"], false, "{receipt}");
    common::wait_for_elements(
        &mut app,
        &sandbox.path("stock.jsonl"),
        &["product-bakery-paper".into()],
    );
}
