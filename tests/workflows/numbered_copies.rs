use super::*;

#[test]
fn save_as_and_register_copy_discard_numbered_proofs_and_retain_spent_ranges() {
    let sandbox = Sandbox::new();
    let mut project = with_identity(Project::demo(), "1234567890abcdef");
    project.master.dynamic_fields = true;
    project.master.layers.push(peelwell::Layer::placed(
        "Number".into(),
        [8., 8., 245., 44.],
        peelwell::LayerKind::text("{serial}", 20., true, "left"),
    ));
    let id = project.approve(0).unwrap();
    project.record_sent(id, 2).unwrap();
    project.record_confirmed(id, 2).unwrap();
    project.prepare_reprint(id, 1).unwrap();
    let path = sandbox.save("numbered.peelwell", &project);
    let copy_path = sandbox.path("save-as.peelwell");
    let registered = sandbox.path("registered.peelwell");
    std::fs::copy(&path, &registered).unwrap();
    let claimed = sandbox.path("claimed.peelwell");
    std::fs::copy(&path, &claimed).unwrap();
    sandbox.run(&format!(
        r#"[{},{{"t":1.3,"key":"mast-more"}},{{"t":1.5,"key":"save-as"}},{{"t":1.9,"type":"file-dialog","path":{:?}}},{{"t":2.5,"type":"mark","name":"end"}}]"#,
        open(&path), copy_path.to_str().unwrap()), "end");
    project.record_sent(id, 1).unwrap();
    project.record_confirmed(id, 1).unwrap();
    project.save(&path).unwrap();
    let blocked = sandbox.run(&format!(r#"[{},{{"t":1.4,"key":"cancel"}},{{"t":1.6,"key":"press"}},{{"t":2.2,"type":"mark","name":"end"}}]"#,open(&registered)),"end");
    assert!(
        shows_text(
            &blocked,
            peelwell::t!("workflow.print.blocker.identity_conflict")
        ),
        "dismissed identity conflict still blocks dispatch"
    );
    sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"confirm"}},{{"t":1.9,"type":"mark","name":"end"}}]"#,
            open(&registered)
        ),
        "end",
    );
    for (path, first) in [(copy_path, 3), (registered, 4)] {
        let mut pending = Project::load(&path).unwrap();
        assert_eq!(
            pending.identity.as_ref().unwrap().source.as_deref(),
            Some("1234567890abcdef")
        );
        assert!(pending.approvals.is_empty());
        pending.approve(0).unwrap();
        assert!(pending.next_range(&pending.approvals[0], 1).is_err());
        let (start, expected) = if first == 3 { ("1", 1) } else { ("100", 100) };
        // The dialog offers no way to continue the original's counter.
        let offered = sandbox.run_sized(
            &format!(
                r#"[{},{{"t":1.2,"key":"start-series"}},{{"t":1.6,"type":"mark","name":"end"}}]"#,
                open(&path)
            ),
            "end",
            "1440x900",
        );
        assert!(element(&offered, "continue-series").is_none());
        assert!(shows_text(
            &offered,
            peelwell::t!("dialog.series.forked_help")
        ));
        let tree = sandbox.run_sized(
            &format!(
                r#"[{},{{"t":1.2,"key":"start-series"}},
            {{"t":1.5,"key":"field-series-prefix"}},{{"t":1.6,"type":"type","text":"COPY-"}},
            {{"t":1.8,"key":"field-series-start"}},{{"t":1.9,"type":"key","name":"a","cmd":true}},
            {{"t":2.0,"type":"type","text":"{start}"}},
            {{"t":2.4,"key":"confirm-series"}},{{"t":2.9,"type":"mark","name":"end"}}]"#,
                open(&path)
            ),
            "end",
            "1440x900",
        );
        assert!(shows_text(&tree, "Review the updated proof"), "{tree}");
        let mut copy = Project::load(path).unwrap();
        assert!(!copy.numbering_choice_required(0).unwrap());
        copy.approve(0).unwrap();
        assert_eq!(
            copy.next_range(&copy.approvals[0], 1)
                .unwrap()
                .unwrap()
                .first,
            expected
        );
    }
    sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"claim"}},{{"t":1.9,"type":"mark","name":"end"}}]"#,
            open(&claimed)
        ),
        "end",
    );
    let adopted = Project::load(claimed).unwrap();
    assert_eq!(adopted.identity, project.identity);
    assert_eq!(
        adopted
            .next_range(&adopted.approvals[0], 1)
            .unwrap()
            .unwrap()
            .first,
        4
    );
    assert_eq!(Project::load(path).unwrap().approvals, project.approvals);
}

#[test]
fn order_command_forks_only_when_writing_a_separate_numbered_design() {
    let sandbox = Sandbox::new();
    let mut p = with_identity(Project::demo(), "1234567890abcdef");
    p.master.dynamic_fields = true;
    p.master.layers.push(peelwell::Layer::placed(
        "Number".into(),
        [8., 8., 245., 44.],
        peelwell::LayerKind::text("{serial}", 20., true, "left"),
    ));
    let id = p.approve(0).unwrap();
    p.record_sent(id, 1).unwrap();
    p.record_confirmed(id, 1).unwrap();
    p.prepare_reprint(id, 1).unwrap();
    let input = sandbox.save("source.peelwell", &p);
    let other = sandbox.path("output.peelwell");
    let csv = sandbox.path("rows.csv");
    std::fs::write(&csv, "name\nAnother row\n").unwrap();
    for output in [&input, &other] {
        let result = common::command(env!("CARGO_BIN_EXE_peelwell-order"), sandbox.dir.path())
            .arg("import")
            .args([&input, &csv, output])
            .timed_output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let source = Project::load(input).unwrap();
    assert_eq!(source.approvals, p.approvals);
    assert_eq!(source.identity, p.identity);
    let mut copy = Project::load(other).unwrap();
    assert!(copy.approvals.is_empty());
    assert!(copy.numbering_choice_required(0).unwrap());
    copy.start_numbering_series(0, "COPY-".into(), "".into(), 1)
        .unwrap();
    copy.approve(0).unwrap();
    assert_eq!(
        copy.next_range(&copy.approvals[0], 1)
            .unwrap()
            .unwrap()
            .first,
        1
    );
}

#[test]
fn a_printed_counter_shows_its_mark_and_starts_a_new_series_only_on_request() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.dynamic_fields = true;
    project.master.layers.push(peelwell::Layer::placed(
        "Lot".into(),
        [8., 8., 245., 44.],
        peelwell::LayerKind::text("LOT-{serial}", 20., true, "left"),
    ));
    let layer = project.master.layers.len() - 1;
    let id = project.approve(0).unwrap();
    project.record_sent(id, 3).unwrap();
    project.record_confirmed(id, 3).unwrap();
    let path = sandbox.save("lots.peelwell", &project);
    let counter = format!(
        r#"{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-{layer}"}},
        {{"t":1.5,"key":"field-menu"}},{{"t":1.7,"key":"serial-tab"}}"#,
        open(&path)
    );
    let tree = sandbox.run_sized(
        &format!(r#"[{counter},{{"t":2.0,"type":"mark","name":"counter"}}]"#),
        "counter",
        "1440x900",
    );
    assert!(text_at(&tree, "counter-note").starts_with("Last reserved: 3."));
    let tree = sandbox.run_sized(
        &format!(
            r#"[{counter},{{"t":2.0,"key":"counter-new-series"}},
            {{"t":2.3,"key":"field-series-prefix"}},{{"t":2.4,"type":"key","name":"a","cmd":true}},
            {{"t":2.5,"type":"type","text":"B-"}},{{"t":2.9,"key":"confirm-series"}},
            {{"t":3.4,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
    );
    assert!(shows_text(&tree, "Review the updated proof"), "{tree}");
    let mut saved = Project::load(&path).unwrap();
    let counter = &saved.variants[0].counter;
    assert_eq!(counter.prefix, "B-");
    assert_eq!(counter.id.len(), 32);
    saved.approve(0).unwrap();
    let proof = saved.approvals.last().unwrap();
    assert_eq!(saved.next_range(proof, 1).unwrap().unwrap().first, 1);
}
