//! Line-up labels: the owner's own design printed to line up a new roll before a run. The label
//! is counted on the line-up design's approval, never on the job's, and Press then asks
//! whether it printed straight, as it does after a test label.
use super::{Sandbox, element, save_test_stock, text_at, verify_in_press};
use peelwell::stock::Stock;

const LASER: &str = "m2-laser-silver-40x20";

/// An approved run for the M3 on laser silver labels, `width` × `height` mm.
fn approved(title: &str, width: f32, height: f32, quantity: u32) -> peelwell::Project {
    let mut project = peelwell::Project::demo();
    project.title = title.into();
    let model = project.master.printer_model().unwrap();
    (project.master.width_mm, project.master.height_mm) =
        peelwell::labels::design_size(&model, width, height);
    project.variants.truncate(1);
    project.variants[0].name = title.into();
    project.variants[0].stock = peelwell::Stock::Silver;
    project.variants[0].ribbon = peelwell::Ribbon::Black;
    project.variants[0].quantity = quantity;
    let product = Stock::default()
        .products
        .into_iter()
        .find(|p| p.id == LASER)
        .unwrap();
    project.variants[0].choose_product(&product);
    project.approve(0).unwrap();
    project
}

/// A sandbox with the laser silver roll loaded in the simulated M3, the ten-label job, and a
/// line-up design `lineup` listed in Settings. Returns the job's and the line-up's paths.
fn setup(lineup: &peelwell::Project) -> (Sandbox, std::path::PathBuf, std::path::PathBuf) {
    let sandbox = Sandbox::new();
    let mut stock = Stock::default();
    let roll = stock.add_rolls(LASER, 1, "").unwrap()[0];
    stock.rolls[0].tag = Some("0101010101010101".into());
    stock.set_loaded_roll("simulated-m3", Some(roll)).unwrap();
    save_test_stock(&sandbox, &stock);
    let job = sandbox.save("relish.peelwell", &approved("Relish", 40., 20., 10));
    let design = sandbox.save("thank-you.peelwell", lineup);
    let settings = serde_json::json!({
        "version": 1,
        "welcome_seen": true,
        "lineup_designs": [design],
    });
    std::fs::write(
        sandbox.config_dir().join("settings.json"),
        settings.to_string(),
    )
    .unwrap();
    (sandbox, job, design)
}

fn proof(path: &std::path::Path) -> peelwell::Approval {
    peelwell::Project::load(path).unwrap().approvals.remove(0)
}

/// Press offers a line-up label beside the test label; it prints from the line-up design, the
/// job keeps every label, and yes prints exactly the job's labels.
#[test]
fn a_line_up_label_prints_from_its_own_design_and_leaves_the_job_count() {
    const STEPS: &str = r#"{"t":3.1,"type":"key","name":"Escape"},{"t":3.3,"type":"mark","name":"offer"},{"t":3.4,"key":"print-lineup"},{"t":3.7,"type":"mark","name":"review"},{"t":3.8,"key":"confirm"},{"t":4.4,"type":"mark","name":"lined-up"},{"t":4.6,"key":"lineup-again"},{"t":4.9,"key":"confirm"},{"t":5.5,"type":"mark","name":"again"},{"t":5.7,"key":"test-straight"},{"t":6.0,"key":"confirm"},{"t":6.9,"type":"mark","name":"done"}"#;
    let run = |mark: &str| {
        let (sandbox, job, design) = setup(&approved("Thank you", 40., 20., 1));
        let steps = format!("[{},{STEPS}]", verify_in_press(&job, false));
        let tree = sandbox.run_mode(&steps, mark, "1240x820", "counted");
        (tree, proof(&job), proof(&design))
    };

    // Step 1 offers the line-up label beside the test label.
    let (tree, job, _) = run("offer");
    assert_eq!(
        element(&tree, "print-lineup").unwrap()["label"],
        "Print a line-up label…"
    );
    assert_eq!(element(&tree, "print-lineup").unwrap()["focusable"], true);
    assert!(element(&tree, "print-sample").is_some());
    assert_eq!((job.confirmed, job.remaining()), (0, 10));

    // Its confirmation is the line-up design's, for one label.
    let (tree, _, _) = run("review");
    assert_eq!(text_at(&tree, "dialog/title"), "Print one line-up label");
    assert!(text_at(&tree, "kv-proof/v").contains("Thank you"), "{tree}");

    // Printed: counted on the line-up design, the job untouched, and back on the job.
    let (tree, job, lineup) = run("lined-up");
    assert_eq!(
        text_at(&tree, "test-check/text/title"),
        "Did it print straight?"
    );
    assert_eq!(
        element(&tree, "test-straight").unwrap()["label"],
        "Yes, print the 10 labels"
    );
    assert_eq!(
        element(&tree, "lineup-again").unwrap()["label"],
        "No, print another line-up label"
    );
    assert_eq!(
        element(&tree, "test-again").unwrap()["label"],
        "Print a test label…"
    );
    assert_eq!(
        (job.sent, job.confirmed, job.test_labels(), job.remaining()),
        (0, 0, 0, 10)
    );
    assert_eq!((lineup.confirmed, lineup.remaining()), (1, 0));

    // Another one: the line-up design's run of one is used up, so it gets one extra copy.
    let (tree, job, lineup) = run("again");
    assert!(element(&tree, "test-check").is_some());
    assert_eq!((job.confirmed, job.remaining()), (0, 10));
    assert_eq!(
        (lineup.confirmed, lineup.quantity, lineup.remaining()),
        (2, 2, 0)
    );

    // Straight: exactly the job's ten labels print, and the check goes away.
    let (tree, job, lineup) = run("done");
    assert!(element(&tree, "test-check").is_none());
    assert_eq!((job.confirmed, job.good(), job.remaining()), (10, 10, 0));
    assert_eq!(lineup.confirmed, 2);
}

/// A line-up design for another label size isn't offered, and Step 1 looks as it always has.
#[test]
fn a_line_up_design_for_another_size_is_not_offered() {
    const STEPS: &str =
        r#"{"t":3.1,"type":"key","name":"Escape"},{"t":3.3,"type":"mark","name":"offer"}"#;
    let (sandbox, job, _) = setup(&approved("Thank you", 50., 30., 5));
    let steps = format!("[{},{STEPS}]", verify_in_press(&job, false));
    let tree = sandbox.run_mode(&steps, "offer", "1240x820", "counted");
    assert!(element(&tree, "print-sample").is_some());
    assert!(element(&tree, "print-lineup").is_none());
}

/// When the queue stops for a roll change, the line-up label is offered beside the test label
/// once the new roll is loaded, and printing one leaves the queued run's labels as they were.
#[test]
fn the_roll_change_offers_a_line_up_label_on_the_new_roll() {
    const GOLD: &str = "m2-gold-40x20";
    let inventory = Stock::default();
    let product = |id: &str| inventory.products.iter().find(|p| p.id == id).unwrap();
    let mut project = peelwell::Project::demo();
    let model = project.master.printer_model().unwrap();
    (project.master.width_mm, project.master.height_mm) =
        peelwell::labels::design_size(&model, 40., 20.);
    project.variants.truncate(2);
    for (i, id) in [LASER, GOLD].into_iter().enumerate() {
        project.variants[i].ribbon = peelwell::Ribbon::Black;
        project.variants[i].quantity = 2;
        project.variants[i].choose_product(product(id));
        project.approve(i).unwrap();
    }
    let mut lineup = approved("Thank you", 40., 20., 5);
    lineup.variants[0].choose_product(product(GOLD));
    lineup.approvals.clear();
    lineup.approve(0).unwrap();
    let mut stock = Stock::default();
    let laser = stock.add_rolls(LASER, 1, "").unwrap()[0];
    stock.add_rolls(GOLD, 1, "").unwrap();
    let black = stock.add_ribbon("M3", "black").unwrap();
    stock.set_loaded_roll("simulated-m3", Some(laser)).unwrap();
    stock
        .set_loaded_ribbon("simulated-m3", Some(black))
        .unwrap();
    const STEPS: &str = r#"{"t":3.1,"type":"key","name":"Escape"},{"t":3.3,"key":"show-queue"},{"t":3.5,"key":"queue-pick"},{"t":3.8,"key":"queue-pick-1"},{"t":4.1,"key":"queue-pick"},{"t":4.4,"key":"queue-pick-0"},{"t":4.8,"key":"queue-next"},{"t":5.2,"key":"confirm"},{"t":7.0,"key":"swap-loaded"},{"t":7.4,"type":"mark","name":"ready"},{"t":7.6,"key":"swap-lineup"},{"t":7.9,"key":"confirm"},{"t":8.6,"type":"mark","name":"lined-up"}"#;
    let run = |mark: &str| {
        let sandbox = Sandbox::new();
        save_test_stock(&sandbox, &stock);
        let path = sandbox.save("two-rolls.peelwell", &project);
        let design = sandbox.save("thank-you.peelwell", &lineup);
        let settings = serde_json::json!({
            "version": 1,
            "welcome_seen": true,
            "lineup_designs": [design],
        });
        std::fs::write(
            sandbox.config_dir().join("settings.json"),
            settings.to_string(),
        )
        .unwrap();
        let steps = format!("[{},{STEPS}]", verify_in_press(&path, false));
        let tree = sandbox.run_mode(&steps, mark, "1240x820", "counted");
        (
            tree,
            peelwell::Project::load(&path).unwrap(),
            proof(&design),
        )
    };

    let (tree, _, _) = run("ready");
    assert_eq!(
        element(&tree, "swap-lineup").unwrap()["label"],
        "Print a line-up label…"
    );
    assert_eq!(element(&tree, "swap-lineup").unwrap()["focusable"], true);

    // On the gold roll: counted on the line-up design; the gold run still has both labels.
    let (tree, saved, lineup) = run("lined-up");
    assert_eq!(
        element(&tree, "test-straight").unwrap()["label"],
        "Yes, print the 2 labels"
    );
    assert_eq!(saved.approvals[0].confirmed, 2);
    assert_eq!(
        (saved.approvals[1].sent, saved.approvals[1].remaining()),
        (0, 2)
    );
    assert_eq!((lineup.confirmed, lineup.remaining()), (1, 4));
}

/// Settings ▸ Printers and connections lists the line-up designs: Add design… chooses a file,
/// Remove takes it off the list and leaves the file.
#[test]
fn settings_add_and_remove_line_up_designs() {
    // Tall enough that the row is on screen without scrolling.
    const TALL: &str = "1240x1600";
    let sandbox = Sandbox::new();
    let design = sandbox.save("thank-you.peelwell", &approved("Thank you", 40., 20., 5));
    let steps = format!(
        r#"[{{"t":0.4,"key":"open-settings"}},{{"t":0.8,"key":"settings-printing"}},{{"t":1.1,"type":"mark","name":"empty"}},{{"t":1.2,"key":"lineup-add"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},{{"t":1.9,"type":"mark","name":"added"}},{{"t":2.1,"key":"lineup-remove-0"}},{{"t":2.5,"type":"mark","name":"removed"}}]"#,
        design.to_str().unwrap()
    );
    let saved = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(sandbox.config_dir().join("settings.json")).unwrap())
            .unwrap()
    };

    let tree = sandbox.run_sized(&steps, "empty", TALL);
    assert_eq!(text_at(&tree, "lineup/words/title"), "Line-up labels");
    assert_eq!(text_at(&tree, "lineup-empty"), "No line-up designs yet.");

    let tree = sandbox.run_sized(&steps, "added", TALL);
    assert_eq!(text_at(&tree, "lineup-0/words/name"), "thank-you");
    assert_eq!(
        element(&tree, "lineup-remove-0").unwrap()["label"],
        "Remove"
    );
    assert_eq!(saved()["lineup_designs"], serde_json::json!([design]));

    let tree = sandbox.run_sized(&steps, "removed", TALL);
    assert!(element(&tree, "lineup-0").is_none());
    assert!(saved().get("lineup_designs").is_none());
    assert!(design.is_file());
}
