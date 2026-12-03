use super::*;

#[test]
fn inserting_a_field_saves_the_template_and_shows_the_variant_value() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants[0]
        .fields
        .insert("lot".into(), "C24".into());
    project.master.layers = vec![peelwell::Layer::placed(
        "Packing line".into(),
        [20., 20., 200., 48.],
        peelwell::LayerKind::text("Lot ", 24., false, "left"),
    )];
    let path = sandbox.save("packing.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.1,"key":"show-layers"}},{{"t":1.3,"key":"layer-0"}},
        {{"t":1.6,"key":"field-menu"}},{{"t":1.9,"key":"insert-field-2"}},
        {{"t":2.3,"type":"key","name":"s","cmd":true}},{{"t":2.8,"type":"mark","name":"saved"}}]"#,
            open(&path)
        ),
        "saved",
    );
    assert_eq!(text_at(&tree, "resolved-value"), "Lot C24");
    assert!(
        matches!(&Project::load(path).unwrap().master.layers[0].kind,peelwell::LayerKind::Text{value,..} if value=="Lot {lot}")
    );
}

#[test]
fn map_replace_and_edit_an_order_field_inline() {
    let sandbox = Sandbox::new();
    let mut p = Project::demo();
    p.approve(0).unwrap();
    let path = sandbox.save("lot.peelwell", &p);
    let csv = sandbox.path("order.csv");
    std::fs::write(&csv, "Product,Lot\nCardamom,LA-10\n").unwrap();
    let tree = sandbox.run_sized(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"import-csv"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},
        {{"t":1.8,"key":"map-0"}},{{"t":1.9,"key":"map-option-name"}},
        {{"t":2.0,"type":"mark","name":"mapped"}},{{"t":2.3,"key":"replace-mode"}},
        {{"t":2.6,"key":"commit-import"}},{{"t":3.0,"key":"order-field-0-0"}},
        {{"t":3.2,"type":"key","name":"End"}},{{"t":3.3,"type":"type","text":"B"}},
        {{"t":3.5,"type":"key","name":"s","cmd":true}},{{"t":4.0,"type":"mark","name":"end"}}]"#,
            open(&path),
            csv.to_str().unwrap()
        ),
        "end",
        "1440x900",
    );
    assert!(element(&tree, "order-field-0-0").is_some());
    let saved = Project::load(path).unwrap();
    assert_eq!(saved.variants.len(), 1);
    assert_eq!(saved.variants[0].fields["Lot"], "LA-10B");
    assert_eq!(
        serde_json::to_value(saved.approvals).unwrap(),
        serde_json::to_value(p.approvals).unwrap()
    );
}

#[test]
fn press_renews_an_earlier_dated_proof_and_keeps_its_numbered_history() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.dynamic_fields = true;
    project.master.layers = vec![peelwell::Layer::placed(
        "Batch stamp".into(),
        [8., 8., 245., 44.],
        peelwell::LayerKind::text("{date} · {serial:0001}", 20., true, "left"),
    )];
    // Freeze yesterday's actual artwork and retain the two counted labels in its ledger.
    let mut earlier = project.clone();
    let yesterday = chrono::Local::now().fixed_offset() - chrono::Days::new(1);
    let context = peelwell::fields::Context::at(&earlier.variants[0], yesterday);
    earlier.approve_at(0, context).unwrap();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 2).unwrap();
    project.record_confirmed(id, 2).unwrap();
    let previous = earlier.approvals.remove(0);
    project.approvals[0].date = previous.date;
    project.approvals[0].mask = previous.mask;
    let numbered = project.approvals[0].numbered.as_mut().unwrap();
    numbered.stamp = yesterday.to_rfc3339();
    let path = sandbox.save("numbered.peelwell", &project);
    let events = format!(r#"{},{{"t":1.4,"key":"press"}}"#, open(&path));
    let tree = sandbox.run_sized(
        &format!(r#"[{events},{{"t":2.1,"type":"mark","name":"end"}}]"#),
        "end",
        "1440x900",
    );
    assert!(shows_text(
        &tree,
        peelwell::t!("press.run.stale_date_title")
    ));
    assert!(element(&tree, "renew-date").is_some());
    assert!(element(&tree, "review-run").is_none());
    let tree = sandbox.run_sized(
        &format!(
            r#"[{events},{{"t":1.8,"key":"renew-date"}},{{"t":2.1,"key":"approve"}},{{"t":2.4,"key":"press"}},{{"t":2.9,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
    );
    let reopened = Project::load(path).unwrap();
    let renewed = &reopened.approvals[1];
    let copies = renewed.remaining();
    let range = reopened.next_range(renewed, copies).unwrap().unwrap();
    assert_eq!(range.first, 3);
    assert_eq!(
        text_at(&tree, "next-serials"),
        peelwell::t!(
            "press.load.next_serials",
            first = range.first,
            last = range.at(copies - 1).unwrap(),
            step = range.step
        )
    );
    assert_eq!(reopened.approvals[0], project.approvals[0]);
    assert_eq!(reopened.approvals.len(), 2);
    assert!(reopened.approvals[1].date_blocker().is_none());
}

#[test]
fn the_field_menu_sets_a_serial_counter_and_inserts_a_calendar_field() {
    let sandbox = Sandbox::new();
    let project = Project::demo();
    let path = sandbox.save("numbered.peelwell", &project);
    let tree = sandbox.run_sized(
        &format!(
            r#"[{},
            {{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"add-text"}},
            {{"t":1.4,"key":"field-menu"}},{{"t":1.6,"key":"serial-tab"}},
            {{"t":1.8,"key":"value-15"}},{{"t":2.0,"type":"type","text":"JAR-"}},
            {{"t":2.2,"key":"insert-counter"}},{{"t":2.4,"key":"field-menu"}},
            {{"t":2.6,"key":"date-tab"}},{{"t":2.8,"key":"date-month"}},
            {{"t":3.1,"type":"key","name":"s","cmd":true}},{{"t":3.5,"type":"mark","name":"saved"}}]"#,
            open(&path)
        ), "saved","1440x900");
    let saved = Project::load(path).unwrap();
    assert!(saved.master.dynamic_fields);
    assert_eq!(saved.variants[0].counter.prefix, "JAR-");
    assert!(text_at(&tree, "resolved-value").contains("JAR-1"));
    assert!(
        matches!(&saved.master.layers.last().unwrap().kind,peelwell::LayerKind::Text{value,..} if value.contains("{serial}") && value.contains("{date:%d %b %Y}"))
    );
}

#[test]
fn a_new_field_is_created_and_inserted_without_importing_an_order() {
    let sandbox = Sandbox::new();
    let project = Project::demo();
    let path = sandbox.save("fresh.peelwell", &project);
    let tree = sandbox.run_sized(
        &format!(
            r#"[{},
        {{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"add-text"}},
        {{"t":1.4,"key":"field-menu"}},{{"t":1.6,"key":"new-field"}},
        {{"t":1.8,"type":"type","text":"lot"}},{{"t":2.0,"key":"value-18"}},
        {{"t":2.2,"type":"type","text":"A13"}},{{"t":2.4,"key":"create-field"}},
        {{"t":2.6,"type":"key","name":"s","cmd":true}},{{"t":3.0,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
        "1440x900",
    );
    let saved = Project::load(path).unwrap();
    assert_eq!(saved.variants[0].fields["lot"], "A13");
    assert!(
        saved
            .variants
            .iter()
            .skip(1)
            .all(|v| v.fields["lot"].is_empty())
    );
    assert!(text_at(&tree, "resolved-value").ends_with("A13"));
    assert!(
        matches!(&saved.master.layers.last().unwrap().kind,peelwell::LayerKind::Text{value,..} if value.ends_with("{lot}"))
    );
}

#[test]
fn order_actions_share_one_lane_and_advance_to_queue_after_approval() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("order.peelwell", &project);
    for all_approved in [false, true] {
        let steps = if all_approved {
            r#",{"t":1.5,"key":"approve-order"},{"t":2.0,"key":"confirm"}"#
        } else {
            ""
        };
        let tree = sandbox.run_sized(
            &format!(
                r#"[{},{{"t":1.2,"key":"order"}}{},{{"t":2.6,"type":"mark","name":"ready"}}]"#,
                open(&path),
                steps
            ),
            "ready",
            "1100x720",
        );
        let action = |key: &str| element(&tree, &format!("order-production/{key}"));
        let queue = action("queue-order-all").unwrap();
        assert_eq!(action("approve-order").is_none(), all_approved);
        let primary = if all_approved {
            queue.clone()
        } else {
            action("approve-order").unwrap()
        };
        assert_ne!(primary["fill"], action("job-card").unwrap()["fill"]);
        for key in ["queue-order-all", "job-card", "bulk-edit"] {
            assert_eq!(action(key).unwrap()["rect"][1], primary["rect"][1]);
        }
        if !all_approved {
            assert_eq!(queue["fill"], action("bulk-edit").unwrap()["fill"]);
        }
    }
}

#[test]
fn escaping_material_choices_keeps_the_pending_bulk_edit() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("order.peelwell", &Project::demo());
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"order"}},{{"t":1.4,"key":"bulk-edit"}},
        {{"t":1.7,"key":"field-bulk-quantity"}},{{"t":1.9,"type":"type","text":"85"}},
        {{"t":2.2,"key":"bulk-stock"}},{{"t":2.4,"type":"key","name":"Escape"}},
        {{"t":2.7,"key":"bulk-ribbon"}},{{"t":2.9,"type":"key","name":"Escape"}},
        {{"t":3.2,"key":"apply"}},{{"t":3.4,"type":"key","name":"s","cmd":true}},
        {{"t":4.0,"type":"mark","name":"saved"}}]"#,
            open(&path)
        ),
        "saved",
    );
    assert!(element(&tree, "dialog").is_none());
    assert_eq!(Project::load(path).unwrap().variants[0].quantity, 85);
}
