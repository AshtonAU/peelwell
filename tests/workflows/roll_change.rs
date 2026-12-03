//! A run that runs out of labels carries on across a roll change. The `runs-out` printer's
//! first roll ends three labels into a ten-label run, holding a fourth for checking, and a new
//! roll is in the printer when it's checked again.
use super::{Sandbox, element, save_test_stock, text_at, verify_in_press};
use peelwell::stock::Stock;

const LASER: &str = "m2-laser-silver-40x20";
const FIRST_TAG: &str = "0101010101010101";
const NEW_TAG: &str = "0303030303030303";

/// A ten-label 40 × 20 mm run for the M3, approved for laser silver stock.
fn approved() -> peelwell::Project {
    let mut project = peelwell::Project::demo();
    let model = project.master.printer_model().unwrap();
    (project.master.width_mm, project.master.height_mm) =
        peelwell::labels::design_size(&model, 40., 20.);
    project.variants[0].stock = peelwell::Stock::Silver;
    project.variants[0].ribbon = peelwell::Ribbon::Black;
    project.variants[0].quantity = 10;
    let product = Stock::default()
        .products
        .into_iter()
        .find(|p| p.id == LASER)
        .unwrap();
    project.variants[0].choose_product(&product);
    project.approve(0).unwrap();
    project
}

/// Stock with the first roll recorded as loaded in the simulated M3.
fn first_roll(sandbox: &Sandbox) -> std::path::PathBuf {
    let mut stock = Stock::default();
    let roll = stock.add_rolls(LASER, 1, "").unwrap()[0];
    stock.rolls[0].tag = Some(FIRST_TAG.into());
    stock.set_loaded_roll("simulated-m3", Some(roll)).unwrap();
    save_test_stock(sandbox, &stock)
}

/// The whole roll change, a mark after each step. Each run starts again from the approved
/// design and the first roll.
const STEPS: &str = r#"{"t":3.1,"type":"key","name":"Escape"},{"t":3.4,"key":"review-run"},{"t":3.8,"key":"confirm"},{"t":4.2,"type":"mark","name":"ran-out"},{"t":4.4,"key":"reconcile"},{"t":4.7,"key":"field-reconcile"},{"t":4.8,"type":"type","text":"0"},{"t":5.1,"key":"confirm"},{"t":5.7,"type":"mark","name":"counted"},{"t":5.9,"key":"check-roll"},{"t":6.6,"type":"mark","name":"new-roll"},{"t":6.8,"key":"use-reported-roll"},{"t":7.4,"type":"mark","name":"test-offer"},{"t":7.6,"key":"print-test-label"},{"t":7.9,"type":"mark","name":"test-review"},{"t":8.0,"key":"confirm"},{"t":8.6,"type":"mark","name":"straight"},{"t":8.8,"key":"straight-yes"},{"t":9.1,"key":"confirm"},{"t":9.7,"type":"mark","name":"resumed"},{"t":9.9,"key":"crooked"},{"t":10.2,"key":"field-misprints"},{"t":10.3,"type":"type","text":"2"},{"t":10.5,"type":"mark","name":"crooked-entry"},{"t":10.6,"key":"confirm-misprints"},{"t":11.2,"type":"mark","name":"misprinted"},{"t":11.4,"key":"print-replacements"},{"t":11.7,"key":"confirm"},{"t":12.3,"type":"mark","name":"replaced"}"#;

/// The tree at `mark`, from a fresh sandbox with the approved design and the first roll.
/// Returns the sandbox and the design's path too.
fn run_to(mark: &str) -> (String, std::path::PathBuf, Sandbox) {
    let sandbox = Sandbox::new();
    first_roll(&sandbox);
    let design = sandbox.save("relish.peelwell", &approved());
    let steps = format!("[{},{STEPS}]", verify_in_press(&design, false));
    let tree = sandbox.run_mode(&steps, mark, "1240x820", "runs-out");
    (tree, design, sandbox)
}

#[test]
fn a_run_out_resumes_on_a_new_roll_after_a_test_label_and_replaces_crooked_labels() {
    // The roll ran out three labels in, with a fourth counted as it ran out.
    let (tree, design, _sandbox) = run_to("ran-out");
    assert_eq!(text_at(&tree, "ran-out/title"), "Printed 3 of 10");
    assert_eq!(
        text_at(&tree, "ran-out/why"),
        "The labels ran out or stopped feeding. 6 labels are still to print on this approval."
    );
    assert!(text_at(&tree, "ran-out/foot/held/text").starts_with("1 more label was counted"));
    assert_eq!(text_at(&tree, "next/title"), "Change the roll");
    assert_eq!(element(&tree, "check-roll").unwrap()["focusable"], true);
    let proof = peelwell::Project::load(&design)
        .unwrap()
        .approvals
        .remove(0);
    assert_eq!((proof.sent, proof.confirmed), (4, 3));
    assert!(proof.segments[0].ran_out);

    // The held label didn't come out whole: counting it as 0 returns it to the run.
    let (tree, _, _) = run_to("counted");
    assert_eq!(
        text_at(&tree, "ran-out/why"),
        "The labels ran out or stopped feeding. 7 labels are still to print on this approval."
    );
    assert!(element(&tree, "ran-out/foot/held").is_none());

    // The printer reports the new roll; stock still has the old one loaded.
    let (tree, _, _) = run_to("new-roll");
    assert_eq!(text_at(&tree, "next/title"), "Record the new roll");
    assert_eq!(
        element(&tree, "use-reported-roll").unwrap()["label"],
        "Use the printer’s roll"
    );

    // Recorded: a test label is offered first, with resuming without one beside it.
    let (tree, _, sandbox) = run_to("test-offer");
    assert_eq!(text_at(&tree, "next/title"), "Print one test label first?");
    assert_eq!(
        element(&tree, "print-test-label").unwrap()["focusable"],
        true
    );
    assert_eq!(element(&tree, "resume-without").unwrap()["focusable"], true);
    let stock: Stock =
        serde_json::from_slice(&std::fs::read(sandbox.state_dir().join("stock.json")).unwrap())
            .unwrap();
    let (_, loaded) = stock.loaded_roll("simulated-m3").unwrap();
    assert_eq!(loaded.tag.as_deref(), Some(NEW_TAG));

    let (tree, _, _) = run_to("test-review");
    assert_eq!(text_at(&tree, "dialog/title"), "Print one test label");

    // The test label printed and is a misprint: still 7 to print.
    let (tree, design, _sandbox) = run_to("straight");
    assert_eq!(text_at(&tree, "next/title"), "Did it print straight?");
    assert_eq!(
        element(&tree, "straight-yes").unwrap()["label"],
        "Yes, resume the remaining 7"
    );
    let proof = peelwell::Project::load(&design)
        .unwrap()
        .approvals
        .remove(0);
    assert_eq!(
        (proof.remaining(), proof.test_labels(), proof.good()),
        (7, 1, 3)
    );

    // Resumed on the same approval; the rest printed on the new roll.
    let (tree, design, _sandbox) = run_to("resumed");
    assert_eq!(text_at(&tree, "resumed/title"), "Printed 10 of 10");
    let saved = peelwell::Project::load(&design).unwrap();
    assert_eq!(saved.approvals.len(), 1, "no new approval row");
    let proof = &saved.approvals[0];
    assert_eq!(
        (proof.remaining(), proof.good(), proof.wanted()),
        (0, 10, 10)
    );
    let tags: Vec<_> = proof
        .segments
        .iter()
        .map(|s| s.roll.map(|r| r.tag[0]))
        .collect();
    assert_eq!(
        tags,
        [Some(1), Some(3), Some(3)],
        "the new roll's own segments"
    );
    assert_eq!(
        proof
            .segments
            .iter()
            .map(|s| s.confirmed)
            .collect::<Vec<_>>(),
        [3, 1, 7]
    );

    let (tree, _, _) = run_to("crooked-entry");
    assert_eq!(text_at(&tree, "dialog/title"), "Misprints of proof #1");

    // Two came out crooked: recorded as misprints, with their replacements offered.
    let (tree, design, _sandbox) = run_to("misprinted");
    assert_eq!(text_at(&tree, "next/title"), "Print 2 replacements");
    assert_eq!(text_at(&tree, "ledger/misprints/n"), "3");
    let proof = peelwell::Project::load(&design)
        .unwrap()
        .approvals
        .remove(0);
    assert_eq!(
        (proof.confirmed, proof.misprinted(), proof.unreplaced()),
        (11, 3, 2)
    );

    // The replacements printed from the same approval.
    let (tree, design, _sandbox) = run_to("replaced");
    assert_eq!(text_at(&tree, "resumed/title"), "Printed 10 of 10");
    let saved = peelwell::Project::load(&design).unwrap();
    assert_eq!(saved.approvals.len(), 1);
    let proof = &saved.approvals[0];
    assert_eq!(
        (
            proof.quantity,
            proof.sent,
            proof.confirmed,
            proof.remaining()
        ),
        (13, 13, 13, 0)
    );
    assert_eq!(
        (proof.misprinted(), proof.replaced(), proof.good()),
        (3, 3, 10)
    );
    assert_eq!(proof.segments.len(), 4);
    assert_eq!(
        proof.mask,
        approved().approvals[0].mask,
        "the same frozen dots"
    );
}

/// A test label before a run: it prints, is recorded as a test, and the run keeps every label.
/// Press asks whether it printed straight; another test label doesn't count either, and yes
/// prints exactly the labels the order needs.
#[test]
fn a_test_label_before_a_run_leaves_the_count_and_then_prints_the_rest() {
    const TEST: &str = r#"{"t":3.1,"type":"key","name":"Escape"},{"t":3.4,"key":"print-sample"},{"t":3.7,"type":"mark","name":"review"},{"t":3.8,"key":"confirm"},{"t":4.4,"type":"mark","name":"tested"},{"t":4.6,"key":"test-again"},{"t":4.9,"key":"confirm"},{"t":5.5,"type":"mark","name":"again"},{"t":5.7,"key":"test-straight"},{"t":6.0,"key":"confirm"},{"t":6.9,"type":"mark","name":"done"}"#;
    let run = |mark: &str| {
        let sandbox = Sandbox::new();
        first_roll(&sandbox);
        let design = sandbox.save("relish.peelwell", &approved());
        let steps = format!("[{},{TEST}]", verify_in_press(&design, false));
        let tree = sandbox.run_mode(&steps, mark, "1240x820", "counted");
        let proof = peelwell::Project::load(&design)
            .unwrap()
            .approvals
            .remove(0);
        (tree, proof)
    };

    // The one-label button says it's a test label that doesn't count.
    let (tree, _) = run("review");
    assert_eq!(text_at(&tree, "dialog/title"), "Print one test label");

    // Printed: counted off the roll, recorded as a test, and the run still has all ten.
    let (tree, proof) = run("tested");
    assert_eq!(
        text_at(&tree, "test-check/text/title"),
        "Did it print straight?"
    );
    assert_eq!(
        element(&tree, "test-straight").unwrap()["label"],
        "Yes, print the 10 labels"
    );
    assert_eq!(
        element(&tree, "test-again").unwrap()["label"],
        "No, print another"
    );
    assert_eq!(
        (
            proof.confirmed,
            proof.test_labels(),
            proof.good(),
            proof.remaining()
        ),
        (1, 1, 0, 10)
    );

    // Another test label doesn't count either.
    let (tree, proof) = run("again");
    assert!(element(&tree, "test-check").is_some());
    assert_eq!(
        (proof.confirmed, proof.test_labels(), proof.remaining()),
        (2, 2, 10)
    );

    // Straight: the whole order prints, and the check goes away.
    let (tree, proof) = run("done");
    assert!(element(&tree, "test-check").is_none());
    assert_eq!(
        (
            proof.confirmed,
            proof.good(),
            proof.wanted(),
            proof.remaining()
        ),
        (12, 10, 10, 0)
    );
}

/// Two runs on different rolls, queued together. The first prints on the laser silver roll in the
/// printer; the queue then stops at the gold run and asks for the change in two steps before it
/// prints, recording the gold roll as loaded.
#[test]
fn the_queue_stops_for_a_roll_change_and_asks_twice_before_printing() {
    const GOLD: &str = "m2-gold-40x20";
    let sandbox = Sandbox::new();
    let mut project = peelwell::Project::demo();
    let model = project.master.printer_model().unwrap();
    (project.master.width_mm, project.master.height_mm) =
        peelwell::labels::design_size(&model, 40., 20.);
    project.variants.truncate(2);
    let inventory = Stock::default();
    for (i, product) in [LASER, GOLD].into_iter().enumerate() {
        let product = inventory.products.iter().find(|p| p.id == product).unwrap();
        project.variants[i].ribbon = peelwell::Ribbon::Black;
        project.variants[i].quantity = 2;
        project.variants[i].choose_product(product);
        project.approve(i).unwrap();
    }
    let mut stock = Stock::default();
    let laser = stock.add_rolls(LASER, 1, "").unwrap()[0];
    let gold = stock.add_rolls(GOLD, 1, "").unwrap()[0];
    let black = stock.add_ribbon("M3", "black").unwrap();
    stock.set_loaded_roll("simulated-m3", Some(laser)).unwrap();
    stock
        .set_loaded_ribbon("simulated-m3", Some(black))
        .unwrap();
    save_test_stock(&sandbox, &stock);
    let design = sandbox.save("two-rolls.peelwell", &project);
    const STEPS: &str = r#"{"t":3.1,"type":"key","name":"Escape"},{"t":3.3,"key":"show-queue"},{"t":3.5,"key":"queue-pick"},{"t":3.8,"key":"queue-pick-1"},{"t":4.1,"key":"queue-pick"},{"t":4.4,"key":"queue-pick-0"},{"t":4.8,"key":"queue-next"},{"t":5.2,"key":"confirm"},{"t":7.0,"type":"mark","name":"swap"},{"t":7.2,"key":"swap-loaded"},{"t":7.6,"type":"mark","name":"ready"},{"t":7.8,"key":"swap-print"},{"t":8.3,"key":"confirm"},{"t":9.8,"type":"mark","name":"done"}"#;
    let run = |mark: &str| {
        let sandbox = Sandbox::new();
        save_test_stock(&sandbox, &stock);
        let path = sandbox.save("two-rolls.peelwell", &project);
        let steps = format!("[{},{STEPS}]", verify_in_press(&path, false));
        let tree = sandbox.run_mode(&steps, mark, "1240x820", "counted");
        let saved = peelwell::Project::load(&path).unwrap();
        let stock: Stock =
            serde_json::from_slice(&std::fs::read(sandbox.state_dir().join("stock.json")).unwrap())
                .unwrap();
        (tree, saved, stock)
    };
    let _ = design;

    // The laser silver run printed; the queue stopped at the gold run and says what to load.
    let (tree, saved, stock_now) = run("swap");
    assert_eq!(
        (saved.approvals[0].confirmed, saved.approvals[1].sent),
        (2, 0)
    );
    assert!(
        text_at(&tree, "swap/text/title").starts_with("Change the roll or ribbon for"),
        "{tree}"
    );
    assert!(text_at(&tree, "swap/text/body").contains(&format!("(roll {gold})")));
    assert_eq!(stock_now.loaded_roll("simulated-m3").unwrap().1.id, laser);

    // First confirmation: the gold roll is recorded as loaded; the second asks how to start.
    let (tree, _, stock_now) = run("ready");
    assert_eq!(stock_now.loaded_roll("simulated-m3").unwrap().1.id, gold);
    assert!(text_at(&tree, "swap/text/title").starts_with("Ready to print"));
    assert_eq!(
        element(&tree, "swap-test").unwrap()["label"],
        "Print a test label…"
    );
    assert_eq!(
        element(&tree, "swap-print").unwrap()["label"],
        "Yes, print the 2 labels"
    );

    // Second confirmation and the print confirmation: the gold run prints.
    let (tree, saved, _) = run("done");
    assert!(element(&tree, "swap").is_none());
    assert_eq!(
        (saved.approvals[1].sent, saved.approvals[1].confirmed),
        (2, 2)
    );
}
