//! Project filing uses the same locked catalogue transactions as the Library window.
use super::{Args, EDIT, Output, READ, REMOVE, SET, path, tool};
use crate::Project;
use crate::library::{Library, Link};
use serde_json::{Value, json};
use std::path::Path;

const CONFIRM_REQUIRED: &str = "Set confirm to true to apply this change.";
const PIN_REQUIRED: &str = "Set pinned to true or false.";
const PROJECT_REQUIRED: &str = "Provide a project ID, or null for Quick labels.";
const PROJECT_UNKNOWN: &str = "Choose an existing project ID from list_projects.";

pub(super) fn tools() -> Vec<Value> {
    let operations: &[(&str, &str, &[&str])] = &[
        (
            "undo_filing",
            "Undo a move using its returned id, from and to. Refuses if the design has moved again.",
            &["id", "from", "to"],
        ),
        (
            "rebuild_catalogue",
            "Rebuild an unreadable catalogue from its previous snapshot after retaining the corrupt file.",
            &["confirm"],
        ),
        (
            "app_show_project",
            "Show a project's Library page in the window. Pass null for Quick labels.",
            &["project", "collapsed"],
        ),
        (
            "resolve_design_conflict",
            "Resolve the open window's identity conflict between the specified file and original. Choose how the library should link the file.",
            &["path", "original", "choice", "confirm"],
        ),
        (
            "list_projects",
            "List named projects with their identities, pin state and design counts.",
            &[],
        ),
        (
            "create_project",
            "Create a named project and return its identity for filing designs.",
            &["name"],
        ),
        (
            "rename_project",
            "Change the display name of an existing project.",
            &["id", "name"],
        ),
        (
            "pin_project",
            "Pin or unpin a project in the library sidebar.",
            &["id", "pinned"],
        ),
        (
            "delete_project",
            "Remove a project and return all of its designs to Quick labels. Keeps every file.",
            &["id", "confirm"],
        ),
        (
            "add_to_library",
            "Register an existing design in the library, optionally filing it in a project.",
            &["path", "project"],
        ),
        (
            "move_design",
            "File a registered design in a project or in Quick labels. Keeps its file in place.",
            &["id", "project"],
        ),
        (
            "pin_design",
            "Pin or unpin a registered design in the library.",
            &["id", "pinned"],
        ),
        (
            "rename_design",
            "Save a new design title in the file and refresh the library entry.",
            &["id", "name"],
        ),
        (
            "locate_design",
            "Link a library entry to the selected design file using the window's Locate rules.",
            &["id", "path"],
        ),
        (
            "remove_from_library",
            "Forget the design in the library and keep its file on disk.",
            &["id", "confirm"],
        ),
    ];
    operations.iter().map(|&(name, description, fields)| {
        let mut properties = serde_json::Map::new();
        for &field in fields {
            let schema = match field {
                "path" | "original" => path(),
                "from" | "to" => json!({"type":["string","null"],"description":"Project ID or null from the move receipt."}),
                "collapsed" => json!({"type":"boolean","description":"Collapse this project in the sidebar. Defaults to false."}),
                "choice" => json!({"type":"string","enum":["register_copy","claim_original","leave_unlinked"],"description":"Register this file independently, move the original link here, or leave this file unlinked."}),
                "id" => json!({"type":"string","description":"Stable ID returned by list_designs or list_projects."}),
                "name" => json!({"type":"string","description":"New display name."}),
                "pinned" => json!({"type":"boolean","description":"True to pin, false to unpin."}),
                "project" => json!({"type":["string","null"],"description":"Project ID, or null for Quick labels."}),
                "confirm" => json!({"const":true,"type":"boolean","description":"Set true to confirm this change."}),
                _ => unreachable!()
            };
            properties.insert(field.into(), schema);
        }
        let required: Vec<_> = fields.iter().copied().filter(|f| !(name == "add_to_library" && *f == "project" || *f == "collapsed")).collect();
        let hints = match name {
            "list_projects" => READ,
            "delete_project" | "remove_from_library" | "resolve_design_conflict" | "rebuild_catalogue" => REMOVE,
            "create_project" => EDIT,
            _ => SET,
        };
        tool(name, &name.replace('_', " "), description, Value::Object(properties), &required, hints)
    }).collect()
}

pub(super) fn library() -> Result<Library, String> {
    Library::catalogue(crate::dirs::state_dir().ok_or("The library needs a state folder.")?)
}

pub(super) fn call(name: &str, a: &Args) -> Result<Output, String> {
    if matches!(name, "app_show_project" | "resolve_design_conflict") {
        let request = window_request(name, a)?;
        let reply = crate::control::send(&request)?;
        if !reply.ok {
            return Err(reply
                .error
                .unwrap_or_else(|| "The window refused the request.".into()));
        }
        return Ok(Output::json(json!({"app":"running","status":reply.status})));
    }
    if name == "rebuild_catalogue" {
        require_confirmation(a)?;
        let dir = crate::dirs::state_dir().ok_or("The library needs a state folder.")?;
        if !dir
            .join("catalogue.json")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Err("There is no catalogue to rebuild.".into());
        }
        Library::rebuild_in(&dir)?;
        return Ok(Output::json(json!({"rebuilt":true})));
    }
    apply(name, a, &mut library()?)
}

fn require_confirmation(a: &Args) -> Result<(), String> {
    a.confirmed(CONFIRM_REQUIRED)
}

fn window_request(name: &str, a: &Args) -> Result<crate::control::Request, String> {
    use crate::control::Request;
    if name == "app_show_project" {
        if a.raw("project").is_none() {
            return Err("Choose a project ID, or null for Quick labels.".into());
        }
        return Ok(Request::ShowProject {
            project: a.opt_str("project")?.map(str::to_owned),
            collapsed: a.bool_or("collapsed", false)?,
        });
    }
    require_confirmation(a)?;
    Ok(Request::ResolveIdentity {
        path: a.design_path("path")?,
        original: a.design_path("original")?,
        choice: serde_json::from_value(json!(a.str("choice")?))
            .map_err(|_| "Choose register_copy, claim_original or leave_unlinked.")?,
    })
}

pub(super) fn file(
    lib: &mut Library,
    path: &Path,
    document: &Project,
    locate: Option<&str>,
    project: Option<Option<String>>,
) -> Result<String, String> {
    super::paths::recheck(path)?;
    match lib.file_existing(path, document, locate, project)? {
        Link::Linked { id, .. } => Ok(id),
        Link::Conflict { original, .. } => Err(format!(
            "This design's identity is already registered at {}. Open the conflicting file with app_open, then use resolve_design_conflict.",
            original.display()
        )),
        Link::Unavailable => Err(lib
            .warning
            .clone()
            .unwrap_or_else(|| "The library could not register this file.".into())),
    }
}

pub(super) fn filing(a: &Args, lib: &Library) -> Result<Option<Option<String>>, String> {
    let group = a.opt_str("project")?;
    if let Some(id) = group
        && lib.group(id).is_none()
    {
        return Err(PROJECT_UNKNOWN.into());
    }
    Ok(a.raw("project").map(|_| group.map(str::to_owned)))
}

fn apply(name: &str, a: &Args, lib: &mut Library) -> Result<Output, String> {
    let id = || a.str("id");
    let pinned = || a.opt_bool("pinned")?.ok_or_else(|| PIN_REQUIRED.to_owned());
    match name {
        "list_projects" => {
            let mut counts = std::collections::HashMap::new();
            for row in &lib.designs {
                *counts.entry(row.group.as_deref()).or_insert(0usize) += 1;
            }
            let projects: Vec<_> = lib
                .projects
                .iter()
                .map(|g| {
                    json!({
                        "id":g.id,"name":g.name,"pinned":g.pinned,
                        "designs":counts.get(&Some(g.id.as_str())).copied().unwrap_or(0)
                    })
                })
                .collect();
            return Ok(Output::json(
                json!({"projects":projects,"quick_labels":lib.unfiled_count()}),
            ));
        }
        "create_project" => {
            return Ok(Output::json(
                json!({"id":lib.create_group(a.str("name")?)?}),
            ));
        }
        "rename_project" => lib.rename_group(id()?, a.str("name")?)?,
        "pin_project" => lib.pin_group(id()?, pinned()?)?,
        "delete_project" => {
            require_confirmation(a)?;
            lib.delete_group(id()?)?;
        }
        "pin_design" => lib.pin(id()?, pinned()?)?,
        "move_design" => {
            let target = filing(a, lib)?.ok_or(PROJECT_REQUIRED)?;
            let moved = lib.move_design(id()?, target.as_deref())?;
            return Ok(Output::json(match moved {
                Some(change) => {
                    json!({"id":change.design,"from":change.from,"to":change.to,"changed":true})
                }
                None => json!({"id":id()?,"changed":false}),
            }));
        }
        "undo_filing" => {
            if a.raw("from").is_none() || a.raw("to").is_none() {
                return Err("Supply the from and to values returned by move_design.".into());
            }
            lib.undo_filing(&crate::library::FilingMove {
                design: id()?.into(),
                from: a.opt_str("from")?.map(str::to_owned),
                to: a.opt_str("to")?.map(str::to_owned),
            })?;
        }
        "remove_from_library" => {
            require_confirmation(a)?;
            lib.remove(id()?)?;
        }
        "add_to_library" | "locate_design" => {
            let locate = if name == "locate_design" {
                Some(id()?)
            } else {
                None
            };
            if let Some(id) = locate
                && lib.record(id).is_none()
            {
                return Err("Choose an existing design ID from list_designs.".into());
            }
            let (path, doc) = a.design()?;
            let group = filing(a, lib)?;
            let id = file(lib, &path, &doc, locate, group)?;
            return Ok(Output::json(json!({"id":id,"path":path})));
        }
        "rename_design" => {
            let id = id()?;
            let row = lib
                .record(id)
                .ok_or("Choose an existing design ID from list_designs.")?;
            let path = super::args::design_file(row.path.clone())?;
            let mut doc = Project::load(&path)?;
            if doc.identity.as_ref().is_some_and(|i| i.id != id) {
                return Err("The file has a different identity. Locate the design again.".into());
            }
            doc.title = a.str("name")?.trim().to_owned();
            super::design::save(&doc, &path)?;
            file(lib, &path, &doc, None, None)?;
        }
        _ => return Err(format!("Unknown catalogue operation: {name}")),
    }
    Ok(Output::json(json!({"id":id()?})))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _state: tempfile::TempDir,
        files: tempfile::TempDir,
        library: Library,
    }

    impl Fixture {
        fn new() -> Self {
            let state = tempfile::tempdir().unwrap();
            let library = Library::catalogue(state.path().to_owned()).unwrap();
            let files = crate::agent::paths::fixture_folder();
            Project::demo()
                .save(files.path().join("label.peelwell"))
                .unwrap();
            Self {
                _state: state,
                files,
                library,
            }
        }

        fn run(&mut self, name: &str, args: Value) -> Result<Value, String> {
            let result = apply(name, &Args::new(&args)?, &mut self.library)?;
            serde_json::from_str(&result.text).map_err(|e| e.to_string())
        }

        fn add_project(&mut self) -> Value {
            self.run("create_project", json!({"name":"Shelf"})).unwrap()["id"].clone()
        }

        fn add_design(&mut self) -> Value {
            let path = self.files.path().join("label.peelwell");
            self.run("add_to_library", json!({"path":path})).unwrap()["id"].clone()
        }
    }

    #[test]
    fn undo_filing_refuses_to_overwrite_a_subsequent_move() {
        let mut f = Fixture::new();
        let one = f.add_project();
        let two = f.add_project();
        let id = f.add_design();
        let first = f
            .run("move_design", json!({"id":id,"project":one}))
            .unwrap();
        f.run("move_design", json!({"id":id,"project":two}))
            .unwrap();
        assert_eq!(
            f.run(
                "undo_filing",
                json!({"id":id,"from":first["from"],"to":first["to"]})
            )
            .unwrap_err(),
            crate::t!("catalogue.moved_again")
        );
        assert_eq!(f.library.designs[0].group.as_deref(), two.as_str());
        f.run("undo_filing", json!({"id":id,"from":null,"to":two}))
            .unwrap();
        assert!(f.library.designs[0].group.is_none());
    }

    #[test]
    fn rebuilding_needs_confirmation_and_preserves_the_original() {
        assert_eq!(
            call(
                "rebuild_catalogue",
                &Args::new(&json!({"confirm":false})).unwrap()
            )
            .unwrap_err(),
            CONFIRM_REQUIRED
        );
        let f = Fixture::new();
        let dir = f._state.path();
        std::fs::write(dir.join("catalogue.json"), b"incomplete").unwrap();
        Library::rebuild_in(dir).unwrap();
        assert!(Library::catalogue(dir.to_owned()).is_ok());
        assert!(dir.read_dir().unwrap().flatten().any(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("catalogue-unreadable-")
                && std::fs::read(f.path()).unwrap() == b"incomplete"
        }));
    }

    #[test]
    fn show_project_accepts_quick_labels_and_a_collapsed_project() {
        use crate::control::Request;
        for (project, collapsed) in [(None, false), (Some("shelf"), true)] {
            let args = json!({"project":project,"collapsed":collapsed});
            assert_eq!(
                window_request("app_show_project", &Args::new(&args).unwrap()).unwrap(),
                Request::ShowProject {
                    project: project.map(str::to_owned),
                    collapsed
                }
            );
        }
    }

    #[test]
    fn identity_resolution_requires_both_allowed_paths_and_a_confirmed_choice() {
        let f = Fixture::new();
        let path = f.files.path().join("copy.peelwell");
        let original = f.files.path().join("label.peelwell");
        let mut args = json!({"path":path,"original":original,"choice":"register_copy"});
        assert_eq!(
            window_request("resolve_design_conflict", &Args::new(&args).unwrap()).unwrap_err(),
            CONFIRM_REQUIRED
        );
        args["confirm"] = true.into();
        assert_eq!(
            window_request("resolve_design_conflict", &Args::new(&args).unwrap()).unwrap(),
            crate::control::Request::ResolveIdentity {
                path,
                original,
                choice: crate::control::IdentityChoice::RegisterCopy
            }
        );
    }

    #[test]
    fn list_projects_counts_quick_labels() {
        let mut f = Fixture::new();
        f.add_design();
        assert_eq!(
            f.run("list_projects", json!({})).unwrap(),
            json!({"projects":[],"quick_labels":1})
        );
    }

    #[test]
    fn create_project_requires_a_display_name() {
        let mut f = Fixture::new();
        assert_eq!(
            f.run("create_project", json!({"name":" "})).unwrap_err(),
            crate::t!("catalogue.project_name.empty")
        );
        assert!(f.library.projects.is_empty());
    }

    #[test]
    fn rename_project_keeps_its_id() {
        let mut f = Fixture::new();
        let id = f.add_project();
        f.run("rename_project", json!({"id":id,"name":"Case"}))
            .unwrap();
        assert_eq!(f.library.group(id.as_str().unwrap()).unwrap().name, "Case");
    }

    #[test]
    fn pin_project_needs_an_explicit_state() {
        let mut f = Fixture::new();
        let id = f.add_project();
        assert_eq!(
            f.run("pin_project", json!({"id":id})).unwrap_err(),
            PIN_REQUIRED
        );
        assert!(!f.library.projects[0].pinned);
        f.run("pin_project", json!({"id":id,"pinned":true}))
            .unwrap();
        assert!(f.library.projects[0].pinned);
    }

    #[test]
    fn delete_project_keeps_designs() {
        let mut f = Fixture::new();
        let id = f.add_project();
        let design = f.add_design();
        f.run("move_design", json!({"id":design,"project":id}))
            .unwrap();
        assert_eq!(
            f.run("delete_project", json!({"id":id,"confirm":false}))
                .unwrap_err(),
            CONFIRM_REQUIRED
        );
        f.run("delete_project", json!({"id":id,"confirm":true}))
            .unwrap();
        assert!(f.library.designs[0].group.is_none());
        assert!(f.library.designs[0].path.is_file());
    }

    #[test]
    fn add_to_library_retains_filing_on_repeat() {
        let mut f = Fixture::new();
        let id = f.add_project();
        let path = f.files.path().join("label.peelwell");
        let first = f
            .run("add_to_library", json!({"project":id,"path":path}))
            .unwrap();
        assert_eq!(first["id"], f.add_design());
        assert_eq!(f.library.designs.len(), 1);
        assert_eq!(f.library.designs[0].group.as_deref(), id.as_str());
    }

    #[test]
    fn move_design_requires_a_known_project_or_explicit_null() {
        let mut f = Fixture::new();
        let id = f.add_design();
        assert_eq!(
            f.run("move_design", json!({"id":id})).unwrap_err(),
            PROJECT_REQUIRED
        );
        assert_eq!(
            f.run("move_design", json!({"id":id,"project":"missing"}))
                .unwrap_err(),
            PROJECT_UNKNOWN
        );
        f.run("move_design", json!({"id":id,"project":null}))
            .unwrap();
    }

    #[test]
    fn pin_design_sets_the_requested_state() {
        let mut f = Fixture::new();
        let id = f.add_design();
        f.run("pin_design", json!({"id":id,"pinned":true})).unwrap();
        assert!(f.library.designs[0].pinned);
    }

    #[test]
    fn rename_design_updates_file_and_record() {
        let mut f = Fixture::new();
        let id = f.add_design();
        f.run("rename_design", json!({"id":id,"name":" White loaf "}))
            .unwrap();
        let record = &f.library.designs[0];
        assert_eq!(record.title, "White loaf");
        assert_eq!(Project::load(&record.path).unwrap().title, record.title);
    }

    #[test]
    fn locate_design_remembers_the_relocated_legacy_entry() {
        let mut f = Fixture::new();
        let id = f.add_design();
        let to = f.files.path().join("new.peelwell");
        std::fs::rename(&f.library.designs[0].path, &to).unwrap();
        assert_eq!(
            f.run("locate_design", json!({"id":id,"path":to})).unwrap()["id"],
            id
        );
        assert_eq!(f.library.designs[0].path, to);
    }

    #[test]
    fn remove_from_library_requires_confirmation_and_preserves_the_file() {
        let mut f = Fixture::new();
        let id = f.add_design();
        assert_eq!(
            f.run("remove_from_library", json!({"id":id})).unwrap_err(),
            CONFIRM_REQUIRED
        );
        let file = f.library.designs[0].path.clone();
        f.run("remove_from_library", json!({"id":id,"confirm":true}))
            .unwrap();
        assert!(file.exists() && f.library.designs.is_empty());
    }
}
