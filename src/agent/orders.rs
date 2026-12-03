//! Saved-order operations shared with the order workspace and Press.
use super::args::{Args, chosen_variant};
use super::{EDIT, Output, READ, REMOVE, SET, design, path, production, tool};
use crate::{ApprovalOrigin, Project, control};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

/// The caller checked the permitted roots and the window matched its open file.
/// Recheck that exact canonical target under the document lock, even when the
/// two processes use different working directories.
pub fn save_window_order(project: &Project, path: &Path) -> Result<(), String> {
    project.save_checked(path, |resolved| {
        super::paths::checked_destination(path, resolved, true)
    })
}

pub(super) fn schemas() -> Vec<Value> {
    let rows = json!({"type":"array","minItems":1,"items":{"type":"integer","minimum":0},"description":"Zero-based variant indices."});
    let approval = json!({"type":"integer","minimum":1,"description":"Frozen approval number."});
    vec![
        tool(
            "prepare_numbered_reprint",
            "Prepare a serial reprint",
            "Create a frozen one-copy proof of a serial already reserved on this approval.",
            json!({"path":path(),"approval":approval,"number":{"type":"integer","minimum":0}}),
            &["path", "approval", "number"],
            EDIT,
        ),
        tool(
            "prepare_repeat",
            "Prepare a repeat run",
            "Prepare a new run from a current completed approval with its own copy counts.",
            json!({"path":path(),"approval":approval}),
            &["path", "approval"],
            EDIT,
        ),
        tool(
            "create_calibration_chart",
            "Create a calibration chart",
            "Save a separate alignment ruler or a Best-mode density comparison for this printer and label. For a density comparison choose a variant and optionally its reversed text layer.",
            json!({"path":path(),"to":path(),"variant":super::variant(),"approval":approval,"kind":{"enum":["alignment","density"]},"layer":{"type":"integer","minimum":0}}),
            &["path", "to"],
            EDIT,
        ),
        tool(
            "move_variant",
            "Reorder a variant",
            "Move a variant to a zero-based position while preserving its approvals.",
            json!({"path":path(),"variant":super::variant(),"position":{"type":"integer","minimum":0}}),
            &["path", "variant", "position"],
            SET,
        ),
        tool(
            "queue_remove",
            "Remove a queued proof",
            "Remove the selected row of the open Press queue after checking its design path and approval.",
            json!({"index":{"type":"integer","minimum":0},"path":path(),"approval":approval,"confirm":{"const":true}}),
            &["index", "path", "approval", "confirm"],
            REMOVE,
        ),
        tool(
            "version_copy",
            "Copy a saved version",
            "Open a saved artwork version as an independent design with its serial protections.",
            json!({"path":path(),"to":path(),"version":{"type":"integer","description":"Zero-based saved version index.","minimum":0}}),
            &["path", "to", "version"],
            EDIT,
        ),
        tool(
            "approve_all",
            "Approve the order",
            "Freeze every variant in one save. For dated artwork pass each rendered preview timestamp in row order.",
            json!({"path":path(),"allow_hidden":{"type":"boolean"},"preview_stamps":{"type":"array","items":{"type":["string","null"]}}}),
            &["path"],
            SET,
        ),
        tool(
            "queue_all_approved",
            "Queue approved labels",
            "Append remaining current proofs from the saved open design in stock order.",
            json!({}),
            &[],
            EDIT,
        ),
        tool(
            "read_job_card",
            "Read job details",
            "Read the saved job details and current order status.",
            json!({"path":path()}),
            &["path"],
            READ,
        ),
        tool(
            "bulk_update_variants",
            "Update order variants",
            "Apply the quantity or finish to all selected rows in one save.",
            json!({"path":path(),"rows":rows,"quantity":{"type":"integer","minimum":1,"maximum":crate::units::QUANTITY.end()},"stock":{"type":"string","enum":crate::Stock::ALL.map(|s| s.name().to_ascii_lowercase())},"ribbon":{"type":"string","enum":crate::Ribbon::ALL.map(|r|r.name().to_ascii_lowercase())},"stock_product":{"type":"string"}}),
            &["path", "rows"],
            SET,
        ),
        tool(
            "find_replace",
            "Find and replace order text",
            "Preview changed rows in names, details and custom fields. Set apply to save them together as one edit.",
            json!({"path":path(),"find":{"type":"string","minLength":1},"replacement":{"type":"string"},"rows":rows,"apply":{"type":"boolean","default":false}}),
            &["path", "find", "replacement"],
            EDIT,
        ),
        tool(
            "read_history",
            "Read production history",
            "List each frozen revision with approval time, quantities and recorded job segments.",
            json!({"path":path()}),
            &["path"],
            READ,
        ),
        tool(
            "reconcile_count",
            "Count an interrupted run",
            "Record the physically counted labels from the outstanding dispatch. Release its unprinted balance.",
            json!({"path":path(),"approval":approval,"printed":{"type":"integer","minimum":0},"confirm":{"const":true}}),
            &["path", "approval", "printed", "confirm"],
            REMOVE,
        ),
        tool(
            "print_extra",
            "Preview extra copies",
            "Run extra copies of the current original approval through the virtual printer. Leaves production counts intact.",
            json!({"path":path(),"approval":approval,"copies":{"type":"integer","minimum":1,"maximum":crate::units::COPIES.end()}}),
            &["path", "approval", "copies"],
            EDIT,
        ),
        tool(
            "duplicate_variant",
            "Duplicate a variant",
            "Insert a copy with its own row identity immediately after the original.",
            json!({"path":path(),"variant":super::variant()}),
            &["path", "variant"],
            EDIT,
        ),
    ]
}

pub(super) fn call(name: &str, a: &Args) -> Result<Output, String> {
    match name {
        "create_calibration_chart" => {
            let (_, p) = a.design()?;
            let to = a.design_path("to")?;
            match a.opt_str("kind")?.unwrap_or("alignment") {
                "density" => {
                    if a.has("approval") {
                        return Err("Choose a design variant for the density comparison.".into());
                    }
                    let i = super::args::variant_index(&p, a.get("variant"))?;
                    let layer = a.opt_u32("layer")?.map(|n| n as usize);
                    let chart =
                        crate::calibration::density_sweep(&p, i, layer, crate::PrintMode::Quality)?;
                    design::save(&chart, &to)?;
                    return Ok(Output::json(
                        json!({"saved":to,"title":chart.title,"levels":chart.variants.len()}),
                    ));
                }
                "alignment" if !a.has("layer") => {}
                _ => {
                    return Err(
                        "Choose alignment or density. Only a density chart takes a layer.".into(),
                    );
                }
            }
            let (stock, ribbon) = if let Some(id) = a.opt_u64("approval")? {
                if a.has("variant") {
                    return Err("Select a variant or an approval for the chart.".into());
                }
                let proof = p
                    .approvals
                    .iter()
                    .find(|a| a.id == id)
                    .ok_or("Choose a saved approval.")?;
                (proof.stock, proof.ribbon)
            } else {
                let v = &p.variants[super::args::variant_index(&p, a.get("variant"))?];
                (v.stock, v.ribbon)
            };
            let chart = crate::profiles::alignment_design(&p.master, stock, ribbon)?;
            design::save(&chart, &to)?;
            Ok(Output::json(json!({"saved":to,"title":chart.title})))
        }
        "prepare_numbered_reprint" | "prepare_repeat" => {
            let reprint = name == "prepare_numbered_reprint";
            let (path, mut p) = a.design()?;
            let original = a.u64("approval")?;
            let proof = p
                .approvals
                .iter()
                .find(|a| a.id == original)
                .ok_or("Choose a saved approval.")?;
            if !p.is_current(proof) || proof.date_blocker().is_some() {
                return Err("Select a current proof.".into());
            }
            let experimental = super::prefs::load()?.experimental;
            proof
                .print_mode
                .check(&proof.target_model()?, experimental)?;
            let id = if reprint {
                p.prepare_reprint(original, a.u64("number")?)?
            } else {
                p.repeat_approval(original, experimental)?
            };
            p.attribute_approval(id, ApprovalOrigin::Automation)?;
            design::save(&p, &path)?;
            Ok(Output::json(json!({"approval":id,"original":original})))
        }
        "move_variant" => {
            let (path, mut project) = a.design()?;
            let from = chosen_variant(&project, a.get("variant"))?;
            let to = a
                .opt_u32("position")?
                .ok_or("Enter the destination position.")? as usize;
            project.move_variant(from, to)?;
            design::save(&project, &path)?;
            Ok(Output::json(
                json!({"variant":to,"name":project.variants[to].name}),
            ))
        }
        "version_copy" => {
            let (_, project) = a.design()?;
            let index = a.opt_u32("version")?.ok_or("Choose a saved version.")? as usize;
            let to = a.design_path("to")?;
            let copy = project.version_copy(index)?;
            if to.try_exists().map_err(|e| e.to_string())? {
                return Err("Choose a new design filename.".into());
            }
            design::save(&copy, &to)?;
            Ok(Output::json(json!({"saved":to,"version":index})))
        }
        "queue_remove" => {
            a.confirmed("Set confirm to true to remove this row from the queue.")?;
            let path = a.design_path("path")?;
            let index = a
                .opt_u32("index")?
                .ok_or("Select a zero-based queue row.")? as usize;
            let approval = a.u64("approval")?;
            let reply = control::send(&control::Request::Status)?;
            let expected = reply
                .status
                .filter(|_| reply.ok)
                .and_then(|s| s.queue.get(index).cloned())
                .filter(|row| row.path == path && row.approval == approval)
                .ok_or(
                    "Inspect the current queue and provide the row's index, path and approval.",
                )?;
            let reply = control::send(&control::Request::QueueRemove { index, expected })?;
            if !reply.ok {
                return Err(reply
                    .error
                    .unwrap_or_else(|| "The queue could not be updated.".into()));
            }
            Ok(Output::json(json!({"status":reply.status})))
        }
        "approve_all" => approve_all(a),
        "queue_all_approved" => {
            super::app::order_action(|path| control::Request::QueueAll { path })
        }
        "bulk_update_variants" => {
            if !["quantity", "stock", "stock_product", "ribbon"]
                .iter()
                .any(|key| a.has(key))
            {
                return Err("Choose a quantity, stock or ribbon to update.".into());
            }
            design::edit_order_rows(a)
        }
        "find_replace" => find_replace(a),
        "read_job_card" => {
            let (_, project) = a.design()?;
            Ok(Output::json(
                json!({"job_card":project.job_card,"job_status":project.job_status()}),
            ))
        }
        "read_history" => {
            let (_, p) = a.design()?;
            let approvals:Vec<_> = p.approvals.iter().map(|a| json!({"id":a.id,"name":a.name,"variant":p.variant_of(a),"approved_at":a.approved_at,"approved_by":a.approved_by,"extra_of":a.extra_of,"quantity":a.quantity,"ordered":a.ordered(),"extras":a.extras(),"quantity_changes":a.changes,"sent":a.sent,"confirmed":a.confirmed,"unconfirmed":a.unconfirmed(),"misprints":a.misprinted(),"test_labels":a.test_labels(),"replacements":a.replaced(),"misprint_records":a.misprints,"segments":a.segments})).collect();
            Ok(Output::json(json!({"approvals":approvals})))
        }
        "reconcile_count" => {
            a.confirmed("Set confirm to true after counting the labels.")?;
            let (path, mut project) = a.design()?;
            let id = a.u64("approval")?;
            let printed = a
                .opt_u32("printed")?
                .ok_or("Enter the number actually printed.")?;
            {
                let _activity = crate::stock::Stock::hold_reconciliation()?;
                project.reconcile_count(id, printed)?;
                design::save(&project, &path)?;
            }
            let stock = crate::stock::Stock::load().and_then(|s| {
                if s.needs_settlement(&project) {
                    crate::stock::Stock::update(|s| s.apply_confirmed(&project))
                } else {
                    Ok(())
                }
            });
            Ok(Output::json(
                json!({"approval":id,"counted":printed,"stock_warning":stock.err()}),
            ))
        }
        "print_extra" => {
            let (_, mut project) = a.design()?;
            let original = a.u64("approval")?;
            let copies = a.opt_u32("copies")?.ok_or("Enter the extra copy count.")?;
            let id = project.extra_run(original, copies, super::prefs::load()?.experimental)?;
            production::render_virtual(&project, id, a)
        }
        "duplicate_variant" => {
            let (path, mut project) = a.design()?;
            let index = chosen_variant(&project, a.get("variant"))?;
            let added = project.duplicate_variant(index)?;
            design::save(&project, &path)?;
            Ok(Output::json(
                json!({"variant":added,"name":project.variants[added].name}),
            ))
        }
        _ => Err(format!("Unknown order operation {name}.")),
    }
}

fn approve_all(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    if project.master.layers.iter().any(|l| l.hidden) && !a.bool_or("allow_hidden", false)? {
        return Err("Inspect the visible proof and set allow_hidden to true.".into());
    }
    let stamps: Option<Vec<Option<String>>> = a
        .get("preview_stamps")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| "Pass preview timestamps in variant order.")?;
    if stamps
        .as_ref()
        .is_some_and(|s| s.len() != project.variants.len())
    {
        return Err(
            "Provide one preview timestamp per variant; use null for an undated row.".into(),
        );
    }
    let experimental = super::prefs::load()?.experimental;
    let mut ids = Vec::new();
    let mut contexts = Vec::new();
    let original_count = project.approvals.len();
    for index in 0..project.variants.len() {
        let v = &project.variants[index];
        let now = crate::fields::Context::now(v);
        let mut context = now;
        if let Some(stamp) = stamps.as_ref().and_then(|s| s[index].as_deref()) {
            context.stamp = stamp.parse().map_err(|_| "Invalid preview timestamp.")?;
        } else if !crate::fields::usage(&project.master, v, &now)?
            .dates
            .is_empty()
        {
            return Err(format!(
                "Render variant {index} and supply its preview timestamp."
            ));
        }
        let id = project
            .review_order_row_as(index, context, experimental, ApprovalOrigin::Automation)
            .map_err(|e| format!("Variant {index}: {e}"))?;
        contexts.push(context);
        ids.push(id);
    }
    if !project.order_dates_match(&contexts)? {
        return Err(
            "Date or time changed. Render the updated proofs before approving again.".into(),
        );
    }
    if project.approvals.len() != original_count {
        design::save(&project, &path)?;
    }
    Ok(Output::json(json!({"approvals":ids})))
}

fn find_replace(a: &Args) -> Result<Output, String> {
    let (path, project) = a.design()?;
    let rows: BTreeSet<usize> = a
        .get("rows")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| "Enter zero-based row indices.")?
        .unwrap_or_else(|| (0..project.variants.len()).collect());
    let find = a.str("find")?.to_owned();
    let replacement = a.str("replacement")?.to_owned();
    let apply = a.bool_or("apply", false)?;
    let mut next = project.clone();
    next.edit_order_rows(
        &rows,
        &crate::order::BulkEdit {
            replace: Some([find.clone(), replacement.clone()]),
            ..Default::default()
        },
    )?;
    let changes: Vec<_> = rows
        .iter()
        .filter(|&&i| next.variants[i] != project.variants[i])
        .map(|&i| {
            let v = &next.variants[i];
            json!({"row":i,"name":v.name,"detail":v.detail,"fields":v.fields})
        })
        .collect();
    if apply && !changes.is_empty() {
        // Only the Unix control socket can save into an open window.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut saved_in_window = false;
        #[cfg(unix)]
        match control::send(&control::Request::Status) {
            Ok(reply) => {
                let status = reply
                    .status
                    .filter(|_| reply.ok)
                    .ok_or("The window could not report its open design.")?;
                if status
                    .path
                    .as_deref()
                    .and_then(|p| p.canonicalize().ok())
                    .as_ref()
                    == Some(&path)
                {
                    design::guard(&path)?;
                    let request = control::Request::ReplaceOrder {
                        path: path.clone(),
                        digest: project
                            .saved_digest()
                            .ok_or("Open a saved design.")?
                            .to_string(),
                        rows,
                        find,
                        replacement,
                    };
                    let reply = control::send(&request)?;
                    if !reply.ok {
                        return Err(reply
                            .error
                            .unwrap_or_else(|| "The window declined the replacement.".into()));
                    }
                    saved_in_window = true;
                }
            }
            Err(control::SendError::NotRunning(_)) => (),
            Err(e) => return Err(e.into()),
        }
        if !saved_in_window {
            design::save(&next, &path)?;
        }
    }
    Ok(Output::json(
        json!({"applied":apply && !changes.is_empty(),"changes":changes}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(name: &str, args: Value) -> Value {
        let out = call(name, &Args::new(&args).unwrap())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        serde_json::from_str(&out.text).unwrap()
    }

    #[test]
    fn row_changes_and_archived_copies_preserve_the_original_order() {
        let dir = crate::agent::paths::fixture_folder();
        let path = dir.path().join("order.peelwell");
        let mut project = Project::demo();
        project.variants.truncate(2);
        project.assign_variant_ids().unwrap();
        project.job_card = Some(crate::order::JobCard {
            reference: "Stone".into(),
            ..Default::default()
        });
        project.capture_version().unwrap();
        project.save(&path).unwrap();
        assert_eq!(
            result("read_job_card", json!({"path":path}))["job_card"]["reference"],
            "Stone"
        );
        let copy_path = dir.path().join("earlier.peelwell");
        result(
            "version_copy",
            json!({"path":path,"to":copy_path,"version":0}),
        );
        result("duplicate_variant", json!({"path":path,"variant":0}));
        result(
            "move_variant",
            json!({"path":path,"variant":2,"position":0}),
        );
        result(
            "bulk_update_variants",
            json!({"path":path,"rows":[1,2],"quantity":17,"stock":"white","ribbon":"green"}),
        );
        let before = std::fs::read(&path).unwrap();
        let mut replace = json!({"path":path,"find":"Sandstone","replacement":"Shale"});
        let preview = result("find_replace", replace.clone());
        assert_eq!(preview["changes"].as_array().unwrap().len(), 2);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        replace["apply"] = json!(true);
        assert_eq!(
            result("find_replace", replace)["changes"],
            preview["changes"]
        );
        let order = Project::load(&path).unwrap();
        assert_eq!(order.variants[0], project.variants[1]);
        assert_eq!(order.variants[1].id, project.variants[0].id);
        assert_ne!(order.variants[2].id, order.variants[1].id);
        assert_eq!(order.variants[1].name, "Shale");
        assert_eq!(order.variants[2].quantity, 17);
        assert_eq!(order.variants[2].stock, crate::Stock::White);
        assert_eq!(order.variants[2].ribbon, crate::Ribbon::Green);
        assert_eq!(
            Project::load(copy_path).unwrap().render(0).unwrap(),
            project.render(0).unwrap()
        );
    }

    #[test]
    fn outstanding_counts_protect_extra_copies_until_the_run_is_reconciled() {
        let dir = crate::agent::paths::fixture_folder();
        let path = dir.path().join("counted.peelwell");
        let mut project = Project::demo();
        project.variants.truncate(1);
        let id = project.approve(0).unwrap();
        project.record_sent(id, 4).unwrap();
        project.save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let extra = json!({"path":path,"approval":id,"copies":2});
        assert!(
            call("print_extra", &Args::new(&extra).unwrap())
                .unwrap_err()
                .contains("Count outstanding")
        );
        let mut count = json!({"path":path,"approval":id,"printed":3});
        assert!(
            call("reconcile_count", &Args::new(&count).unwrap())
                .unwrap_err()
                .contains("confirm")
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        count["confirm"] = json!(true);
        result("reconcile_count", count);
        let history = result("read_history", json!({"path":path}));
        let proof = &history["approvals"][0];
        assert_eq!(proof["confirmed"], 3);
        assert_eq!(proof["unconfirmed"], 0);
        assert_eq!(proof["segments"][0]["released"], 1);
        assert!(proof["approved_at"].is_string());
        assert_eq!(
            Project::load(&path).unwrap().approvals[0].mask,
            project.approvals[0].mask
        );
    }

    #[test]
    fn queue_commands_reject_an_unconfirmed_removal_or_unbound_target() {
        let remove = json!({"index":0,"path":"labels.peelwell","approval":1});
        assert!(
            call("queue_remove", &Args::new(&remove).unwrap())
                .unwrap_err()
                .contains("confirm")
        );
        let arbitrary = json!({"path":"other.peelwell"});
        assert!(
            super::super::call("queue_all_approved", &arbitrary)
                .unwrap_err()
                .contains("Unknown argument")
        );
    }

    #[test]
    fn bulk_approval_leaves_no_partial_proofs_when_a_later_row_fails() {
        let dir = crate::agent::paths::fixture_folder();
        let path = dir.path().join("order.peelwell");
        super::super::call("create_design",&json!({
            "path":path,"title":"Containers","printer":"M3","width_mm":50,"height_mm":30,
            "built_in_layout":false,"variants":[{"name":"100","detail":"123456789012"},{"name":"200","detail":"123456789012"}],
            "layers":[{"type":"ean13","value":"{detail}","x_mm":2,"y_mm":2,"width_mm":44,"height_mm":20}]
        })).unwrap();
        let mut project = crate::Project::load(&path).unwrap();
        project.variants[1].detail = "invalid".into();
        project.save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let args = json!({"path":path});
        let error = approve_all(&Args::new(&args).unwrap()).unwrap_err();
        assert!(error.contains("Variant 1"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
