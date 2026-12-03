use super::{Sandbox, element, save_test_stock, text_at};
use peelwell::stock::Stock;
use serde_json::json;

#[test]
fn stock_load_actions_are_only_shown_for_a_physical_printer() {
    let sandbox = Sandbox::new();
    let mut stock = Stock::default();
    let roll = stock.add_rolls("m2-laser-silver-40x20", 1, "").unwrap()[0];
    let ribbon = stock.add_ribbon("M3", "black").unwrap();
    stock
        .set_loaded_ribbon("simulated-m3", Some(ribbon))
        .unwrap();
    save_test_stock(&sandbox, &stock);
    let config = sandbox.config_dir();
    std::fs::create_dir_all(&config).unwrap();
    for printer in [None, Some("virtual"), Some("simulated-m3")] {
        let prefs = json!({
            "version": 1, "remember_printer": true,
            "last_printer": printer, "virtual_printer": printer == Some("virtual")
        });
        std::fs::write(config.join("settings.json"), prefs.to_string()).unwrap();
        let tree = sandbox.run(
            r#"[{"t":0.4,"key":"nav-stock"},{"t":0.8,"type":"mark","name":"stock"}]"#,
            "stock",
        );
        assert!(element(&tree, &format!("roll-{roll}")).is_some());
        assert!(element(&tree, &format!("ribbon-{ribbon}")).is_some());
        for (id, label) in [(roll, "Load"), (ribbon, "Unload")] {
            let control = element(&tree, &format!("stock-load-{id}"));
            if printer == Some("simulated-m3") {
                let control = control.expect("the selected printer can load supplies");
                assert_eq!(control["label"], label);
                assert_eq!(control["focusable"], true);
            } else {
                assert!(
                    control.is_none(),
                    "unexpected {label} action for {printer:?}"
                );
            }
        }
    }
}

/// Stock with a roll and ribbon loaded in the simulated M3, held by a run of six labels from a
/// design file that no longer exists.
fn orphaned_run(sandbox: &Sandbox) -> (std::path::PathBuf, u64, u64) {
    let mut stock = Stock::default();
    let roll = stock.add_rolls("m2-laser-silver-40x20", 1, "").unwrap()[0];
    let ribbon = stock.add_ribbon("M3", "black").unwrap();
    stock.set_loaded_roll("simulated-m3", Some(roll)).unwrap();
    stock
        .set_loaded_ribbon("simulated-m3", Some(ribbon))
        .unwrap();
    let mut project = peelwell::Project::demo();
    project.title = "Spice jars".into();
    project.variants[0].choose_product(stock.loaded_roll("simulated-m3").unwrap().0);
    project.variants[0].ribbon = peelwell::Ribbon::Black;
    let id = project.approve(0).unwrap();
    let owner = peelwell::stock::usage::Owner {
        path: sandbox.path("moved-away.peelwell"),
        title: project.title.clone(),
        identity: None,
        approval: id,
    };
    let proof = &project.approvals[0];
    stock
        .bind_run(
            "simulated-m3",
            proof,
            6,
            None,
            stock.assignment("simulated-m3"),
            Some(owner),
        )
        .unwrap();
    (save_test_stock(sandbox, &stock), roll, ribbon)
}

fn read_stock(path: &std::path::Path) -> Stock {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn a_run_whose_design_is_gone_is_settled_once_from_stock() {
    let sandbox = Sandbox::new();
    let (path, roll, ribbon) = orphaned_run(&sandbox);
    let open = format!(
        r#"{{"t":0.4,"key":"nav-stock"}},{{"t":0.8,"key":"stock-settle-{roll}"}},{{"t":1.2,"type":"mark","name":"run"}}"#
    );
    let tree = sandbox.run(&format!("[{open}]"), "run");
    assert_eq!(text_at(&tree, "design/name"), "Spice jars");
    assert_eq!(
        text_at(&tree, "facts/sent"),
        "6 labels went to the printer. 0 counted so far."
    );
    assert_eq!(
        text_at(&tree, "facts/where"),
        "This design has moved or been deleted. Count the run here."
    );
    assert!(element(&tree, "stock-open-design").is_none());
    let tree = sandbox.run(
        &format!(
            r#"[{open},{{"t":1.4,"key":"field-stock-amount"}},{{"t":1.6,"type":"type","text":"7"}},{{"t":1.8,"key":"stock-settle-save"}},{{"t":2.1,"type":"mark","name":"refused"}}]"#
        ),
        "refused",
    );
    assert_eq!(text_at(&tree, "stock-error"), "Enter 0–6 labels.");
    assert_eq!(read_stock(&path).rolls[0].remaining, 345);
    let tree = sandbox.run(
        &format!(
            r#"[{open},{{"t":1.4,"key":"field-stock-amount"}},{{"t":1.6,"type":"type","text":"4"}},{{"t":1.8,"key":"stock-settle-save"}},{{"t":2.2,"type":"mark","name":"settled"}}]"#
        ),
        "settled",
    );
    let stock = read_stock(&path);
    assert_eq!(stock.rolls[0].remaining, 341);
    assert_eq!(stock.ribbons[0].remaining_mm, 26_000 - 4 * 23);
    assert_eq!(stock.reservations(roll).count(), 0);
    assert_eq!(stock.reservations(ribbon).count(), 0);
    // The rows are free again, with the settle action gone and the stock count shown.
    assert!(element(&tree, &format!("stock-settle-{roll}")).is_none());
    assert_eq!(
        text_at(&tree, &format!("roll-{roll}/remaining/value")),
        "341 / 345"
    );
    // Nothing is left to settle a second time.
    let again = sandbox.run(
        r#"[{"t":0.4,"key":"nav-stock"},{"t":0.8,"type":"mark","name":"stock"}]"#,
        "stock",
    );
    assert!(element(&again, &format!("stock-settle-{roll}")).is_none());
    assert_eq!(read_stock(&path).rolls[0].remaining, 341);
}

#[test]
fn discarding_a_run_asks_first_with_cancel_focused() {
    let sandbox = Sandbox::new();
    let (path, roll, _) = orphaned_run(&sandbox);
    let ask = format!(
        r#"{{"t":0.4,"key":"nav-stock"}},{{"t":0.8,"key":"stock-settle-{roll}"}},{{"t":1.2,"key":"stock-discard"}},{{"t":1.5,"type":"mark","name":"asked"}}"#
    );
    let tree = sandbox.run(&format!("[{ask}]"), "asked");
    assert_eq!(super::focused(&tree).as_deref(), Some("stock-back"));
    assert_eq!(element(&tree, "stock-back").unwrap()["label"], "Cancel");
    // Enter on the focused Cancel keeps the run.
    sandbox.run(
        &format!(r#"[{ask},{{"t":1.7,"type":"key","name":"Enter"}},{{"t":2.0,"type":"mark","name":"kept"}}]"#),
        "kept",
    );
    assert_eq!(read_stock(&path).reservations(roll).count(), 1);
    sandbox.run(
        &format!(r#"[{ask},{{"t":1.7,"key":"stock-confirm-discard"}},{{"t":2.0,"type":"mark","name":"gone"}}]"#),
        "gone",
    );
    let stock = read_stock(&path);
    assert_eq!(stock.reservations(roll).count(), 0);
    assert_eq!(stock.rolls[0].remaining, 345);
    assert_eq!(stock.ribbons[0].remaining_mm, 26_000);
}

#[test]
fn a_low_stock_count_for_an_untagged_roll_is_corrected_from_press() {
    let sandbox = Sandbox::new();
    let mut stock = Stock::default();
    let roll = stock.add_rolls("m2-laser-silver-40x20", 1, "").unwrap()[0];
    stock.adjust_roll(roll, 2).unwrap();
    stock.set_loaded_roll("simulated-m3", Some(roll)).unwrap();
    let path = save_test_stock(&sandbox, &stock);
    let mut project = peelwell::Project::demo();
    project.variants[0].choose_product(stock.loaded_roll("simulated-m3").unwrap().0);
    project.variants[0].quantity = 5;
    project.approve(0).unwrap();
    let design = sandbox.save("jars.peelwell", &project);
    let press = format!(
        r#"{},{{"t":3.1,"type":"key","name":"Escape"}},{{"t":3.4,"type":"mark","name":"refused"}}"#,
        super::verify_in_press(&design, false)
    );
    let tree = sandbox.run_mode(
        &format!("[{press}]"),
        "refused",
        "1100x720",
        "counted-untagged",
    );
    assert_eq!(
        text_at(&tree, "batch-body/blocker"),
        "Stock counts only 2 labels on this roll, and the printer doesn’t report its own count. If the roll holds more, adjust the count."
    );
    assert_eq!(
        text_at(&tree, "roll-balance/text/body"),
        text_at(&tree, "batch-body/blocker")
    );
    assert_eq!(element(&tree, "review-run").unwrap()["focusable"], false);
    let tree = sandbox.run_mode(
        &format!(
            r#"[{press},{{"t":3.6,"key":"adjust-stock-count"}},{{"t":3.9,"type":"mark","name":"count"}},{{"t":4.0,"type":"key","name":"a","cmd":true}},{{"t":4.2,"paste":"300"}},{{"t":4.4,"key":"stock-save"}},{{"t":4.8,"type":"mark","name":"back"}}]"#
        ),
        "back",
        "1100x720",
        "counted-untagged",
    );
    assert_eq!(read_stock(&path).rolls[0].remaining, 300);
    assert!(element(&tree, "batch-body/blocker").is_none());
    assert_eq!(super::focused(&tree).as_deref(), Some("review-run"));
}
