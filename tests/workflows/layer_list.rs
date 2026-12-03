use super::*;

fn stack() -> Project {
    let mut project = Project::demo();
    for name in ["Base", "Caption", "Stamp"] {
        project.master.layers.push(peelwell::Layer::placed(
            name.into(),
            [8., 8., 80., 24.],
            peelwell::LayerKind::text(name, 14., false, "left"),
        ));
    }
    project
}

#[test]
fn reorder_and_rename_from_the_layer_stack() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("stack.peelwell", &stack());
    let tree = sandbox.run(
        &format!(
            r#"[{},
            {{"t":1,"key":"show-layers"}},
            {{"t":1.2,"type":"drag","key":"layer-0","dx":0,"dy":-36,"dur":0.12}},
            {{"t":1.5,"key":"layer-1"}},
            {{"t":1.7,"type":"key","name":"Up","alt":true}},
            {{"t":1.9,"type":"double-click","key":"layer-2"}},
            {{"t":2.2,"type":"type","text":"Discarded"}},
            {{"t":2.4,"type":"key","name":"Escape"}},
            {{"t":2.6,"key":"layer-menu-2"}},
            {{"t":2.8,"key":"layer-rename"}},
            {{"t":3,"type":"type","text":"Overprint"}},
            {{"t":3.6,"type":"key","name":"Enter"}},
            {{"t":3.8,"type":"key","name":"s","cmd":true}},
            {{"t":4.2,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    assert!(element(&tree, "rename-layer-input").is_none());
    let saved = Project::load(&path).unwrap();
    let layers = &saved.master.layers;
    assert_eq!(
        layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["Caption", "Stamp", "Overprint"]
    );
    assert!(matches!(&layers[2].kind, peelwell::LayerKind::Text{value,..} if value == "Base"));
}

#[test]
fn group_children_collapse_without_hiding_artwork() {
    let sandbox = Sandbox::new();
    let mut project = stack();
    for l in &mut project.master.layers[1..] {
        l.group = Some(7);
    }
    let path = sandbox.save("group.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},
            {{"t":1,"key":"show-layers"}},
            {{"t":1.6,"key":"group-7"}},
            {{"t":2.1,"type":"mark","name":"folded"}}]"#,
            open(&path)
        ),
        "folded",
    );
    assert_eq!(focused(&tree).as_deref(), Some("group-7"));
    assert!(
        element(&tree, "layer-2").is_none(),
        "heading {:?}, layer {:?}",
        element(&tree, "group-7"),
        element(&tree, "layer-2")
    );
    assert!(element(&tree, "canvas-layer-2").is_some());
    assert!(element(&tree, "layer-0").is_some());
}

#[test]
fn moving_a_disjoint_selection_to_each_edge_preserves_its_order() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("ordering.peelwell", &stack());
    sandbox.run(
        &format!(
            r#"[{},
            {{"t":1,"key":"show-layers"}},
            {{"t":1.4,"key":"layer-2"}},
            {{"t":1.6,"hold":"shift"}},
            {{"t":1.8,"key":"layer-0"}},
            {{"t":2,"hold":""}},
            {{"t":2.2,"key":"layer-menu-0"}},
            {{"t":2.4,"key":"layer-front"}},
            {{"t":2.8,"key":"layer-menu-1"}},
            {{"t":3,"key":"layer-back"}},
            {{"t":3.4,"type":"key","name":"s","cmd":true}},
            {{"t":3.8,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    let saved = Project::load(&path).unwrap();
    let names: Vec<_> = saved
        .master
        .layers
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(names, ["Base", "Stamp", "Caption"]);
}

#[test]
fn the_first_text_layer_receives_keyboard_focus() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("empty.peelwell", &Project::demo());
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1,"key":"show-layers"}},
        {{"t":1.5,"key":"add-text"}},
        {{"t":2,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    assert_eq!(focused(&tree).as_deref(), Some("layer-0"));
}
