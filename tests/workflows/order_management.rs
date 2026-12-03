use super::*;

#[test]
fn a_csv_review_offers_no_approval_for_the_hidden_variant() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("review.peelwell", &Project::demo());
    let csv = sandbox.path("rows.csv");
    std::fs::write(&csv, "name,quantity\nLot 7,40\n").unwrap();
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"import-csv"}},{{"t":1.7,"type":"file-dialog","path":{:?}}},{{"t":2.2,"type":"key","name":"Enter","cmd":true}},{{"t":2.8,"type":"mark","name":"review"}}]"#,
            open(&path),
            csv.to_str().unwrap()
        ),
        "review",
    );
    assert!(
        element(&tree, "order-import-review").is_some(),
        "the rows are under review"
    );
    for key in ["approve", "mast-to-press"] {
        assert!(
            element(&tree, key).is_none(),
            "the top bar doesn't offer {key} for a variant that isn't shown"
        );
    }
    let saved = Project::load(&path).unwrap();
    assert!(
        saved.approvals.is_empty(),
        "the approval shortcut approved nothing"
    );
}

#[test]
fn order_job_and_bulk_edit_save_together() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("order.peelwell", &Project::demo());
    let events = format!(
        r#"[{},{{"t":1.3,"key":"order"}},{{"t":1.6,"key":"job-card"}},
        {{"t":1.9,"key":"field-job-reference"}},{{"t":2.1,"type":"type","text":"Vial run"}},
        {{"t":2.4,"key":"apply"}},{{"t":2.8,"key":"bulk-edit"}},{{"t":3.0,"key":"bulk-all"}},
        {{"t":3.3,"key":"field-bulk-quantity"}},{{"t":3.5,"type":"type","text":"85"}},
        {{"t":3.8,"key":"bulk-stock"}},{{"t":4.0,"key":"bulk-stock-White"}},
        {{"t":4.2,"key":"bulk-ribbon"}},{{"t":4.4,"key":"bulk-ribbon-Red"}},
        {{"t":4.6,"key":"field-bulk-find"}},{{"t":4.8,"type":"type","text":"SPECIMEN"}},
        {{"t":5.4,"key":"field-bulk-replace"}},{{"t":5.6,"type":"type","text":"LOT"}},
        {{"t":6.0,"key":"apply"}},{{"t":6.4,"type":"key","name":"s","cmd":true}},{{"t":6.8,"type":"mark","name":"saved"}}]"#,
        open(&path)
    );
    let tree = sandbox.run_sized(&events, "saved", "1100x720");
    assert!(shows_text(&tree, "Vial run"));
    let saved = Project::load(path).unwrap();
    assert_eq!(saved.job_card.unwrap().reference, "Vial run");
    assert!(saved.variants.iter().all(|v| v.quantity == 85
        && v.stock == peelwell::Stock::White
        && v.ribbon == peelwell::Ribbon::Red
        && v.detail.starts_with("LOT ")));
}

#[test]
fn ten_variants_are_reviewed_queued_restored_and_counted() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    let base = project.variants[0].clone();
    project.variants = (1..=10)
        .map(|n| {
            let mut variant = base.clone();
            variant.id = 0;
            variant.name = format!("Vial {n:02}");
            variant.quantity = 2;
            variant
        })
        .collect();
    project.assign_variant_ids().unwrap();
    let path = sandbox.save("vials.peelwell", &project);
    let tree = sandbox.run_mode(&format!(r#"[{},{{"t":1.3,"key":"order"}},{{"t":1.6,"key":"approve-order"}},{{"t":2.2,"key":"confirm"}},{{"t":2.6,"key":"queue-order-all"}},{{"t":3.2,"type":"mark","name":"end"}}]"#,open(&path)),"end","1440x900","counted");
    assert!(element(&tree, "entry-9").is_some());
    let approved = Project::load(&path).unwrap();
    assert_eq!(approved.approvals.len(), 10);
    assert!(approved.approvals.iter().all(|a| a.sent == 0));
    let mut events = format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"show-queue"}},{{"t":1.7,"key":"printer-chip"}},{{"t":2.0,"key":"scan"}},{{"t":2.5,"key":"verify"}},{{"t":3.0,"type":"key","name":"Escape"}},{{"t":3.4,"key":"queue-next"}}"#,
        open(&path)
    );
    for n in 0..10 {
        let time = 4.0 + f64::from(n) * 0.4;
        events.push_str(&format!(r#",{{"t":{time},"type":"key","name":"Enter"}}"#));
    }
    events.push_str(r#",{"t":8.3,"type":"mark","name":"end"}]"#);
    let tree = sandbox.run_mode(&events, "end", "1440x900", "counted");
    assert!(element(&tree, "entry-0").is_none());
    let saved = Project::load(&path).unwrap();
    for (proof, original) in saved.approvals.iter().zip(approved.approvals) {
        assert_eq!(proof.segments.len(), 1);
        assert_eq!((proof.sent, proof.confirmed), (2, 2));
        assert_eq!(proof.mask, original.mask);
    }
}
