use super::*;

#[test]
fn a_run_crosses_two_rolls_with_separate_durable_counts() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.imported = Some(Vec::new());
    project.master.layers = vec![peelwell::Layer::placed(
        "Inset mark".into(),
        [8., 8., 16., 8.],
        peelwell::LayerKind::Shape {
            shape: "rect".into(),
            filled: true,
            options: Default::default(),
            stroke: 1.,
        },
    )];
    project.variants[0].quantity = 5;
    project.approve(0).unwrap();
    let path = sandbox.save("rolls.peelwell", &project);
    let config = sandbox.config_dir();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"density":4,"offsets":{"M3":{"x":2,"y":-1}}}"#,
    )
    .unwrap();
    let events = format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.1,"key":"verify"}},{{"t":2.4,"type":"key","name":"Escape"}},{{"t":2.7,"key":"split-roll"}},{{"t":3.0,"key":"confirm"}},{{"t":3.4,"key":"verify-roll"}},{{"t":3.8,"key":"review-run"}},{{"t":4.1,"key":"confirm"}},{{"t":4.5,"type":"mark","name":"done"}}]"#,
        open(&path)
    );
    let tree = sandbox.run_mode(&events, "done", "1440x1100", "short-roll");
    let saved = Project::load(&path).unwrap();
    let proof = &saved.approvals[0];
    assert!(
        shows_text(&tree, "Print offset") && shows_text(&tree, "X +2") && shows_text(&tree, "Y -1")
    );
    assert!(shows_text(&tree, "Run complete"));
    assert_eq!(proof.confirmed, 5);
    for segment in &proof.segments {
        assert_eq!(segment.settings.density, 4);
        assert_eq!(
            segment.settings.offset,
            peelwell::profiles::Offset { x: 2, y: -1 }
        );
    }
    assert_eq!(
        proof
            .segments
            .iter()
            .map(|s| s.confirmed)
            .collect::<Vec<_>>(),
        [3, 2]
    );
    assert_ne!(
        proof.segments[0].roll.unwrap().tag,
        proof.segments[1].roll.unwrap().tag
    );
    assert_eq!(proof.mask, project.approvals[0].mask);
}

#[test]
fn collated_queue_loads_each_saved_design_and_stops_after_interruption() {
    for mode in ["counted", "interrupted", "worker-panic"] {
        let sandbox = Sandbox::new();
        let mut p = Project::demo();
        p.title = "Spring".into();
        p.variants[0].quantity = 2;
        p.approve(0).unwrap();
        let first = sandbox.save("spring.peelwell", &p);
        let mut second_project = Project::demo();
        second_project.title = "Summer".into();
        second_project.variants[0].quantity = 1;
        second_project.approve(0).unwrap();
        let second = sandbox.save("summer.peelwell", &second_project);
        let after = if mode == "counted" {
            r#",{"t":4.9,"key":"confirm"},{"t":5.2,"key":"confirm"}"#
        } else {
            r#",{"t":4.9,"key":"queue-next"}"#
        };
        let events = format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"show-queue"}},{{"t":1.6,"key":"queue-selected"}},{{"t":1.8,"key":"library"}},{{"t":2.0,"key":"open"}},{{"t":2.2,"type":"file-dialog","path":{:?}}},{{"t":2.5,"key":"press"}},{{"t":2.7,"key":"queue-selected"}},{{"t":2.9,"key":"queue-collated"}},{{"t":3.1,"key":"printer-chip"}},{{"t":3.3,"key":"scan"}},{{"t":3.7,"key":"verify"}},{{"t":4.0,"type":"key","name":"Escape"}},{{"t":4.2,"key":"queue-next"}},{{"t":4.6,"key":"confirm"}}{},{{"t":5.7,"type":"mark","name":"end"}}]"#,
            open(&first),
            second.to_str().unwrap(),
            after
        );
        let tree = sandbox.run_mode(&events, "end", "1440x900", mode);
        let p = Project::load(&first).unwrap();
        let a = &p.approvals[0];
        let other = Project::load(&second).unwrap();
        if mode == "counted" {
            assert_eq!((a.sent, a.confirmed, a.segments.len()), (2, 2, 2));
            assert_eq!(other.approvals[0].confirmed, 1);
            assert!(element(&tree, "print-queue").is_some());
            assert!(element(&tree, "entry-0").is_none());
        } else {
            assert_eq!((a.sent, a.confirmed), (1, 0));
            assert_eq!(other.approvals[0].sent, 0);
            assert!(shows_text(&tree, "Count the interrupted job in Spring"));
            if mode == "worker-panic" {
                let action =
                    element(&tree, "open-last-print-log").expect("interrupted print log action");
                assert_eq!(action["focusable"], true);
                assert!(text_at(&tree, "run-stamp").contains("Run started"));
                assert!(element(&tree, "approved-at").is_some());
                let report =
                    std::fs::read_to_string(sandbox.state_dir().join("logs/last-panic.log"))
                        .unwrap();
                assert!(report.contains("simulated print worker failure"));
                assert!(report.len() < 128 * 1024);
            }
        }
    }
}

#[test]
fn the_print_queue_says_why_its_actions_are_unavailable() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("queue.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"show-queue"}},{{"t":1.8,"type":"mark","name":"queue"}}]"#,
            open(&path)
        ),
        "queue",
    );
    assert_eq!(text_at(&tree, "print-queue/head/title"), "Print queue");
    assert_eq!(focused(&tree).as_deref(), Some("back-to-proofs"));
    assert_eq!(
        text_at(&tree, "review-reason"),
        "Add a proof to start a queue."
    );
    assert_eq!(element(&tree, "queue-next").unwrap()["focusable"], false);
    assert!(shows_text(&tree, "Nothing queued yet"));
    assert!(
        element(&tree, "add-reason").is_none(),
        "the proof can be added"
    );
    let added = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"show-queue"}},{{"t":1.6,"key":"queue-collated"}},{{"t":1.8,"key":"queue-selected"}},{{"t":2.2,"type":"mark","name":"queue"}}]"#,
            open(&path)
        ),
        "queue",
    );
    assert!(element(&added, "entry-0").is_some());
    assert!(element(&added, "review-reason").is_none());
    assert_eq!(
        text_at(&added, "order-hint"),
        "One label of each proof, then round again."
    );
}

#[test]
fn a_print_with_a_connection_warning_settles_its_count_and_pauses_the_queue() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants[0].quantity = 2;
    project.approve(0).unwrap();
    let path = sandbox.save("run.peelwell", &project);
    let events = format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"show-queue"}},{{"t":1.6,"key":"queue-selected"}},{{"t":1.8,"key":"queue-collated"}},{{"t":2.1,"key":"printer-chip"}},{{"t":2.4,"key":"scan"}},{{"t":2.8,"key":"verify"}},{{"t":3.1,"type":"key","name":"Escape"}},{{"t":3.3,"key":"queue-next"}},{{"t":3.7,"key":"confirm"}},{{"t":5.0,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    let tree = sandbox.run_mode(&events, "end", "1440x900", "pairing-changed");
    assert!(
        shows_text(&tree, "became paired during the connection"),
        "{tree}"
    );
    assert!(element(&tree, "dialog").is_none(), "the next copy waits");
    let proof = &Project::load(path).unwrap().approvals[0];
    assert_eq!((proof.sent, proof.confirmed), (1, 1));
}

#[test]
fn the_queue_picker_keeps_every_current_proof() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    let variant = project.variants[0].clone();
    project.variants = (1..=15)
        .map(|id| {
            let mut row = variant.clone();
            row.name = format!("Item {id}");
            row.id = id;
            row
        })
        .collect();
    for index in 0..project.variants.len() {
        project.approve(index).unwrap();
    }
    let path = sandbox.save("labels.peelwell", &project);
    let tree = sandbox.run(&format!(r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.6,"key":"show-queue"}},{{"t":2.0,"key":"queue-pick"}},{{"t":2.4,"type":"mark","name":"end"}}]"#,open(&path)), "end");
    assert!(element(&tree, "queue-pick-14").is_some());
    assert!(element(&tree, "queue-pick-15").is_none());
}

#[test]
fn a_proof_joins_the_end_of_the_queue_while_a_run_prints() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants.truncate(2);
    project.variants[0].quantity = 6;
    project.variants[1].quantity = 2;
    project.approve(0).unwrap();
    project.approve(1).unwrap();
    let path = sandbox.save("running.peelwell", &project);
    // Queue the first variant, start it, then add the second while the first prints.
    let events = format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.1,"key":"verify"}},{{"t":2.5,"type":"key","name":"Escape"}},{{"t":2.8,"key":"show-queue"}},{{"t":3.0,"key":"queue-pick"}},{{"t":3.3,"key":"queue-pick-1"}},{{"t":3.8,"key":"queue-next"}},{{"t":4.4,"key":"confirm"}},{{"t":8.0,"key":"queue-pick"}},{{"t":8.4,"key":"queue-pick-0"}},{{"t":9.5,"type":"mark","name":"added"}}]"#,
        open(&path)
    );
    let tree = sandbox.run_mode(&events, "added", "1440x900", "progress");
    assert!(shows_text(&tree, "Printing"), "{tree}");
    assert!(element(&tree, "entry-1").is_some(), "the added row");
    let queue: Value =
        serde_json::from_slice(&std::fs::read(sandbox.state_dir().join("queue.json")).unwrap())
            .unwrap();
    let rows: Vec<_> = queue["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["row"]["name"].as_str().unwrap().to_owned(),
                e["row"]["copies"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (project.variants[0].name.clone(), 6),
            (project.variants[1].name.clone(), 2)
        ],
        "the running row is untouched and the new one is at the end"
    );
    assert_eq!(queue["pending_segment"], 0);
}
