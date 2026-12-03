//! Press says why a run can't print, offers the fix beside the reason, and shows what's
//! probably left on the roll and ribbon. The simulated M3 reports a tagged 40 × 20 mm roll
//! with 14 of 200 labels used.
use super::{Sandbox, element, save_test_stock, text_at, verify_in_press};
use peelwell::stock::Stock;

const LASER: &str = "m2-laser-silver-40x20";
const TAG: &str = "0101010101010101";

/// A 40 × 20 mm design for the M3, approved for laser silver stock and a black ribbon.
fn approved(quantity: u32) -> peelwell::Project {
    let mut project = peelwell::Project::demo();
    let model = project.master.printer_model().unwrap();
    (project.master.width_mm, project.master.height_mm) =
        peelwell::labels::design_size(&model, 40., 20.);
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

fn read_stock(path: &std::path::Path) -> Stock {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Verify the simulated M3 in Press and close its panel; `scroll` then brings the print steps
/// into view.
fn press(sandbox: &Sandbox, project: &peelwell::Project, scroll: bool) -> String {
    let design = sandbox.save("jars.peelwell", project);
    let scroll = if scroll {
        r#",{"t":3.3,"type":"wheel","key":"run-scroll","dx":0,"dy":-600}"#
    } else {
        ""
    };
    format!(
        r#"{},{{"t":3.1,"type":"key","name":"Escape"}}{scroll}"#,
        verify_in_press(&design, false)
    )
}

#[test]
fn a_blocked_sample_says_why_and_records_the_roll_the_printer_reports() {
    for missing_product in [false, true] {
        let sandbox = Sandbox::new();
        let mut stock = Stock::default();
        if missing_product {
            stock.remove_product(LASER).unwrap();
        }
        let path = save_test_stock(&sandbox, &stock);
        let steps = press(&sandbox, &approved(5), true);
        let tree = sandbox.run(
            &format!(r#"[{steps},{{"t":3.6,"type":"mark","name":"blocked"}}]"#),
            "blocked",
        );
        // The reason sits under the sample button it disables, with the fix beside it.
        assert_eq!(
            text_at(&tree, "sample-body/blocker"),
            "Load the roll approved for this proof."
        );
        assert_eq!(element(&tree, "print-sample").unwrap()["focusable"], false);
        let (label, detail) = if missing_product {
            (
                "Add to stock and load",
                "Roll in the printer: Laser Silver, 40 × 20 mm, about 186 labels left. Not in stock yet.",
            )
        } else {
            (
                "Use the printer’s roll",
                "Roll in the printer: Laser Silver, 40 × 20 mm, about 186 labels left.",
            )
        };
        assert_eq!(element(&tree, "use-reported-roll").unwrap()["label"], label);
        assert_eq!(text_at(&tree, "sample-body/fix/detail"), detail);
        // The batch gives the same reason without repeating the fix.
        assert_eq!(
            text_at(&tree, "batch-body/blocker"),
            "Load the roll approved for this proof."
        );
        assert!(element(&tree, "batch-body/fix").is_none());

        let tree = sandbox.run(
            &format!(
                r#"[{steps},{{"t":3.6,"key":"use-reported-roll"}},{{"t":4.0,"type":"mark","name":"loaded"}}]"#
            ),
            "loaded",
        );
        let stock = read_stock(&path);
        let (product, roll) = stock.loaded_roll("simulated-m3").unwrap();
        assert_eq!(product.id, LASER);
        assert_eq!((roll.remaining, roll.tag.as_deref()), (186, Some(TAG)));
        // The roll's full count is its tag's 200, not the catalogue's 345.
        assert_eq!(roll.full(product), 200);
        if missing_product {
            assert_eq!(product.labels_per_roll, 200, "the tag's full roll");
            assert_eq!(product.families, ["M3"]);
        }
        assert!(element(&tree, "sample-body/blocker").is_none());
        assert_eq!(element(&tree, "print-sample").unwrap()["focusable"], true);
        assert_eq!(
            text_at(&tree, "loaded-roll/inventory-balance/value"),
            "About 186 of 200 left"
        );
    }
}

#[test]
fn a_hand_count_lowers_the_roll_estimate_and_warns_before_a_longer_batch() {
    let sandbox = Sandbox::new();
    let mut stock = Stock::default();
    let roll = stock.add_rolls(LASER, 1, "").unwrap()[0];
    stock.rolls[0].tag = Some(TAG.into());
    stock.set_loaded_roll("simulated-m3", Some(roll)).unwrap();
    let path = save_test_stock(&sandbox, &stock);
    let steps = press(&sandbox, &approved(50), false);
    let tree = sandbox.run(
        &format!(r#"[{steps},{{"t":3.6,"type":"mark","name":"tag"}}]"#),
        "tag",
    );
    assert_eq!(
        text_at(&tree, "roll-balance/text/title"),
        "About 186 labels left on this roll"
    );
    assert_eq!(
        text_at(&tree, "loaded-roll/inventory-balance/source"),
        "Printer tag"
    );
    let count = r#"{"t":3.6,"key":"correct-roll-count"},{"t":3.8,"type":"key","name":"a","cmd":true},{"t":4.0,"type":"type","text":"37"},{"t":4.2,"type":"key","name":"Enter"}"#;
    let tree = sandbox.run(
        &format!(r#"[{steps},{count},{{"t":4.6,"type":"mark","name":"counted"}}]"#),
        "counted",
    );
    assert_eq!(
        text_at(&tree, "roll-balance/text/title"),
        "About 37 labels left on this roll"
    );
    assert_eq!(
        text_at(&tree, "roll-balance/text/body"),
        "This batch of 50 labels may run past the end of the roll. Have the next roll ready."
    );
    assert_eq!(
        text_at(&tree, "loaded-roll/inventory-balance/source"),
        "Your count"
    );
    let saved = read_stock(&path);
    assert_eq!(
        saved.rolls[0].remaining, 37,
        "the loaded roll takes the count"
    );
    // The count is kept against the tag and survives a restart.
    let tree = sandbox.run(
        &format!(r#"[{steps},{{"t":3.6,"type":"mark","name":"again"}}]"#),
        "again",
    );
    assert_eq!(
        text_at(&tree, "loaded-roll/inventory-balance/value"),
        "About 37 of 200 left"
    );
    // More than the printer's own count is refused.
    let over = r#"{"t":3.6,"key":"correct-roll-count"},{"t":3.8,"type":"key","name":"a","cmd":true},{"t":4.0,"type":"type","text":"190"},{"t":4.2,"key":"save-roll-count"}"#;
    let tree = sandbox.run(
        &format!(r#"[{steps},{over},{{"t":4.6,"type":"mark","name":"over"}}]"#),
        "over",
    );
    assert_eq!(
        text_at(&tree, "roll-balance/text/body"),
        "The printer counts 186 left on this roll. Enter that many or fewer."
    );
    assert_eq!(read_stock(&path).rolls[0].remaining, 37);
}

#[test]
fn the_ribbon_shows_labels_left_is_recorded_from_the_approval_and_blocks_when_short() {
    let sandbox = Sandbox::new();
    let mut stock = Stock::default();
    let roll = stock.add_rolls(LASER, 1, "").unwrap()[0];
    stock.rolls[0].tag = Some(TAG.into());
    stock.set_loaded_roll("simulated-m3", Some(roll)).unwrap();
    let path = save_test_stock(&sandbox, &stock);
    let steps = press(&sandbox, &approved(50), true);
    let tree = sandbox.run(
        &format!(
            r#"[{steps},{{"t":3.6,"key":"record-ribbon"}},{{"t":4.0,"type":"mark","name":"ribbon"}}]"#
        ),
        "ribbon",
    );
    let saved = read_stock(&path);
    let ribbon = saved.loaded_ribbon("simulated-m3").unwrap();
    assert_eq!(
        (ribbon.colour.as_str(), ribbon.printer_family.as_str()),
        ("Black", "M3")
    );
    let value = text_at(&tree, "loaded-ribbon/ribbon-balance/value");
    assert!(
        value.starts_with("About 1,1") && value.ends_with(" labels left"),
        "{value}"
    );
    assert_eq!(
        text_at(&tree, "loaded-ribbon/ribbon-identity/length"),
        "About 26 of 26 m"
    );
    // A ribbon down to under a fifth warns, and one too short for the batch stops it with
    // the way to correct its length.
    let mut short = saved.clone();
    let id = ribbon.id;
    short.adjust_ribbon(id, 900).unwrap();
    save_test_stock(&sandbox, &short);
    let tree = sandbox.run(
        &format!(r#"[{steps},{{"t":3.6,"type":"mark","name":"short"}}]"#),
        "short",
    );
    assert_eq!(
        text_at(&tree, "loaded-ribbon/ribbon-balance/source"),
        "Ribbon nearly used up"
    );
    let blocker = text_at(&tree, "batch-body/blocker");
    assert!(
        blocker.starts_with("The loaded ribbon has about 3")
            && blocker.ends_with("labels left, fewer than this run needs."),
        "{blocker}"
    );
    assert_eq!(element(&tree, "review-run").unwrap()["focusable"], false);
    assert!(element(&tree, "batch-body/fix/correct-ribbon").is_some());
}
