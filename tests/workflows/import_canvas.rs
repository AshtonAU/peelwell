use super::*;

#[test]
fn imported_line_can_be_moved_on_the_canvas_saved_and_reopened() {
    let sandbox = Sandbox::new();
    let source = sandbox.path("spools.glabels");
    let saved = sandbox.path("Edited spools.peelwell");
    std::fs::write(&source, include_bytes!("../fixtures/import/spools.glabels")).unwrap();
    let original = peelwell::import::read(&source).unwrap();
    let events = serde_json::json!([
        {"t":0.4,"key":"import-design"},
        {"t":0.7,"type":"file-dialog","path":source},
        {"t":1.5,"hold":"alt"},
        {"t":1.7,"type":"drag","key":"canvas-layer-2","dx":24,"dy":12,"dur":0.12},
        {"t":2.1,"hold":""},
        {"t":2.4,"type":"key","name":"s","cmd":true},
        {"t":2.8,"type":"file-dialog","path":saved},
        {"t":3.2,"type":"mark","name":"saved"}
    ]);
    sandbox.run(&events.to_string(), "saved");
    let reopened = Project::load(&saved).unwrap();
    assert_eq!(reopened.version, 11);
    assert_eq!(reopened.master.renderer, peelwell::RendererRevision::Crisp);
    let mut expected = original.master.layers.clone();
    let line = &reopened.master.layers[2];
    assert!(line.x > expected[2].x && line.y > expected[2].y);
    expected[2].x = line.x;
    expected[2].y = line.y;
    assert_eq!(reopened.master.layers, expected);
    assert_eq!(reopened.master.imported, original.master.imported);

    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"key":"show-layers"}},{{"t":1.6,"type":"mark","name":"reopened"}}]"#,
            open(&saved)
        ),
        "reopened",
    );
    assert!(element(&tree, "layer-2").is_some());
    assert_eq!(
        element(&tree, "canvas-layer-2").unwrap()["label"],
        format!("{}, shape", line.name)
    );
}
