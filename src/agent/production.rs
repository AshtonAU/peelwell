//! Approving proofs and everything up to the printer: offline print checks, the virtual
//! printer, exports and CSV. Nothing here talks to a printer.

use serde_json::json;

use super::Output;
use std::path::PathBuf;

use super::args::{Args, absolute, chosen_variant, variant_index};
use super::design::{fit_json, model_of, proof_png, save};
use super::prefs::Prefs;
use crate::device::Job;
use crate::{Approval, PrintMode, Project};

fn approval<'a>(project: &'a Project, a: &Args) -> Result<&'a Approval, String> {
    let id = a.u64("approval")?;
    project
        .approvals
        .iter()
        .find(|x| x.id == id)
        .ok_or_else(|| {
            let ids: Vec<String> = project.approvals.iter().map(|x| x.id.to_string()).collect();
            if ids.is_empty() {
                "This design has no approvals yet. Approve a variant first.".into()
            } else {
                format!("There is no approval {id}. Approvals: {}.", ids.join(", "))
            }
        })
}

fn job<'a>(approval: &'a Approval, a: &Args, prefs: &Prefs) -> Result<Job<'a>, String> {
    let model = approval
        .target_model()
        .map_err(|e| format!("Approval {}: {e}", approval.id))?;
    let mode = print_mode(a)?.unwrap_or(approval.print_mode);
    if mode != approval.print_mode {
        return Err(format!(
            "Proof #{} was approved for {}. Approve the variant for {} first.",
            approval.id,
            approval.print_mode.name(),
            mode.name()
        ));
    }
    let remaining = approval.remaining();
    let copies = a.opt_u32("copies")?.unwrap_or(remaining.max(1));
    let profile = if a.bool_or("use_profile", false)? {
        Some(
            crate::profiles::MediaProfile::load(
                &crate::profiles::directory()?,
                model.name,
                approval.stock,
                approval.ribbon,
            )?
            .ok_or("No saved profile matches this printer, stock and ribbon.")?,
        )
    } else {
        None
    };
    let applied =
        crate::profiles::AppliedProfile::for_printer(&model, prefs, profile.as_ref(), None);
    let density = a
        .opt_u32("density")?
        .map(|d| {
            u8::try_from(d).map_err(|_| {
                format!(
                    "Density {d} is outside {}–{} for {}.",
                    model.density_min, model.density_max, model.name
                )
            })
        })
        .transpose()?
        .unwrap_or(applied.density);
    approval.job(copies, Some(density), applied.offset, prefs.experimental)
}

fn ledger_problems(project: &Project, approval: &Approval, copies: u32) -> Vec<String> {
    crate::device::ready(project, approval, project.is_current(approval), copies)
        .err()
        .into_iter()
        .map(|reason| reason.to_string())
        .collect()
}

/// Render into a private temporary folder, then install the finished file exclusively.
struct ExportTarget {
    _scratch: tempfile::TempDir,
    path: PathBuf,
    destination: PathBuf,
}

impl ExportTarget {
    fn keep(self) -> Result<PathBuf, String> {
        super::paths::recheck(&self.destination)?;
        crate::dirs::atomic_create_new(&self.destination, |file| {
            std::io::copy(&mut std::fs::File::open(&self.path)?, file).map(|_| ())
        })
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "The destination already exists. Choose a new filename.".to_owned()
            } else {
                e.to_string()
            }
        })?;
        Ok(self.destination)
    }
}

fn export_target(a: &Args, ext: &str) -> Result<ExportTarget, String> {
    let destination = super::paths::typed(a.path("to")?, &[ext])?;
    if destination.try_exists().map_err(|e| e.to_string())? {
        return Err("The destination already exists. Choose a new filename.".into());
    }
    let scratch = tempfile::tempdir_in(destination.parent().ok_or("Missing output folder.")?)
        .map_err(|e| e.to_string())?;
    let path = scratch.path().join("output").with_extension(ext);
    Ok(ExportTarget {
        path,
        destination,
        _scratch: scratch,
    })
}

fn print_mode(a: &Args) -> Result<Option<PrintMode>, String> {
    a.opt_str("print_mode")?
        .map(|s| match s {
            "quality" => Ok(PrintMode::Quality),
            "speed" => Ok(PrintMode::Speed),
            _ => Err("Choose quality or speed for print_mode.".into()),
        })
        .transpose()
}

pub fn prepare_extra_run(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let original = a.u64("approval")?;
    let copies = a
        .opt_u32("copies")?
        .ok_or("Provide the extra copy count.")?;
    let id = project.extra_run_as(
        original,
        copies,
        super::prefs::load()?.experimental,
        crate::ApprovalOrigin::Automation,
    )?;
    save(&project, &path)?;
    let proof = project
        .approvals
        .iter()
        .find(|p| p.id == id)
        .ok_or("The extra copies were not recorded.")?;
    Ok(Output::json(json!({
        "approval": id,
        "copies": copies,
        "quantity": proof.quantity,
        "ordered": proof.ordered(),
        "extras": proof.extras(),
        "remaining": proof.remaining(),
        "note": "Extra copies are added to the same approval's row with the same frozen dots.",
    })))
}

pub fn approve_variant(a: &Args) -> Result<Output, String> {
    approve_variant_at(a, crate::fields::Context::now)
}

pub(super) fn approve_variant_at(
    a: &Args,
    clock: impl FnOnce(&crate::Variant) -> crate::fields::Context,
) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    if project.master.layers.iter().any(|l| l.hidden) && !a.bool_or("allow_hidden", false)? {
        return Err("Hidden layers are omitted from this proof. Set allow_hidden to true to approve the visible artwork.".into());
    }
    let index = chosen_variant(&project, a.get("variant"))?;
    let v = &project.variants[index];
    let now = clock(v);
    let stamp = match a.opt_str("preview_stamp")? {
        Some(stamp) => stamp.parse().map_err(|_| "Invalid preview timestamp.")?,
        None if !crate::fields::usage(&project.master, v, &now)?
            .dates
            .is_empty() =>
        {
            return Err("Render the dated proof and pass its preview_stamp to approve it.".into());
        }
        None => now.stamp,
    };
    let shown = crate::fields::Context { stamp, ..now };
    if !project.preview_date_matches(index, &shown, &now)? {
        return Err("Date or time changed. Render the updated proof and confirm it again.".into());
    }
    let mask = project.render_at(index, &shown)?;
    // Without a choice, keep the mode the variant's current proof was approved in.
    let current = project.current_approval(index);
    let mode = print_mode(a)?
        .or(current.map(|c| c.print_mode))
        .unwrap_or_default();
    let experimental = super::prefs::load()?.experimental;
    let model = model_of(&project)?;
    mode.check(&model, experimental)?;
    if let Some(existing) = project.matching_preview(index, &shown, &mask)
        && existing.print_mode == mode
    {
        return Ok(Output::json(json!({
            "approval": existing.id,
            "already_approved": true,
            "print_mode": mode,
            "note": "This exact proof was already approved; nothing changed.",
        })));
    }
    let fit = fit_json(&model, &mask, !project.master.built_in_layout());
    let before = project.next_approval_id()?;
    let id = project.approve_as(
        index,
        shown,
        mode,
        experimental,
        crate::ApprovalOrigin::Automation,
    )?;
    let quantity = project
        .approvals
        .iter()
        .find(|a| a.id == id)
        .ok_or("The proof was not recorded.")?
        .quantity;
    save(&project, &path)?;
    Ok(Output::json(json!({
        "approval": id,
        "updated_in_place": id < before,
        "print_mode": mode,
        "variant": index,
        "name": project.variants[index].name,
        "quantity": quantity,
        "printer": model.name,
        "fit": fit,
        "note": "The proof's dots are frozen. Later edits make a new revision to approve. A person prints it from Press in Peelwell; virtual_print shows exactly what the printer would receive.",
    })))
}

pub fn check_print(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let approval = approval(&project, a)?;
    let prefs = super::prefs::load()?;
    let job = job(approval, a, &prefs)?;
    let problem = crate::device::validate(&job).err();
    let inventory = crate::stock::Stock::load()?;
    let window = super::app::optional_status()?;
    let selected = window.as_ref().and_then(|s| s.printer_id.as_deref());
    let endpoint = a
        .opt_str("printer_id")?
        .or(selected)
        .or(prefs.last_printer.as_deref())
        .unwrap_or_default();
    let verified = window
        .as_ref()
        .filter(|s| s.printer_id.as_deref() == Some(endpoint))
        .and_then(|s| s.verified_printer.as_ref());
    let supplies = (endpoint != "virtual").then_some(crate::device::Supplies {
        inventory: &inventory,
        endpoint,
        verified,
    });
    let current = project.is_current(approval);
    let result = crate::device::plan_run(&project, approval, current, job.copies, supplies, true);
    let mut notes = Vec::new();
    let mut segment_copies = None;
    match result {
        Ok(plan) if problem.is_none() => {
            let settings = crate::profiles::AppliedProfile {
                offset: job.offset,
                density: job.density,
                profile: None,
            };
            match project.prepare_numbered_segment(
                approval.id,
                plan.copies,
                &settings,
                job.experimental,
            ) {
                Err(error) => notes.push(error),
                Ok(_) => {
                    segment_copies = Some(plan.copies);
                    if plan.copies < job.copies {
                        notes.push(format!("Only {} labels fit on the loaded roll. Review the first segment before changing rolls.", plan.copies));
                    }
                }
            }
        }
        Err(reason) => notes.push(reason.to_string()),
        Ok(_) => (),
    }
    Ok(Output::json(json!({
        "approval": approval.id,
        "segment_copies": segment_copies,
        "printer": job.model.name,
        "copies": job.copies,
        "density": job.density,
        "print_mode": job.print_mode,
        "offset": job.offset,
        "media": job.media,
        "ready": problem.is_none() && notes.is_empty(),
        "problem": problem,
        "notes": notes,
        "fit": fit_json(&job.model, &approval.mask, false),
    })))
}

pub fn virtual_print(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let id = approval(&project, a)?.id;
    render_virtual(&project, id, a)
}

pub(super) fn render_virtual(project: &Project, id: u64, a: &Args) -> Result<Output, String> {
    let approval = project
        .approvals
        .iter()
        .find(|proof| proof.id == id)
        .ok_or("Select a saved approval.")?;
    let prefs = super::prefs::load()?;
    let job = job(approval, a, &prefs)?;
    if let Some(problem) = ledger_problems(project, approval, job.copies)
        .into_iter()
        .next()
    {
        return Err(problem);
    }
    let dir = crate::dirs::data_dir()
        .map(|d| d.join("virtual-prints"))
        .ok_or("There is no data folder for virtual prints.")?;
    let range = project.next_range(approval, job.copies)?;
    let numbered = approval.numbered.as_ref().zip(range);
    let files = crate::device::virtual_run(&job, &dir, &approval.name, numbered)?;
    let image = if let Some((t, r)) = numbered {
        crate::device::Job {
            mask: &t.mask(r.first)?,
            copies: 1,
            ..job
        }
        .image()?
    } else {
        job.image()?
    };
    Ok(Output::json(json!({
        "saved": files[0],
        "files": files,
        "printer": job.model.name,
        "copies": job.copies,
        "density": job.density,
        "print_mode": job.print_mode,
        "offset": job.offset,
        "image_dots": [image.width, image.height],
        "note": "Checked exactly as for a real printer, then saved as the image the printer would receive (turned for sideways printers). Nothing was sent anywhere and no counts changed.",
    }))
    .with_image(proof_png(&image, None).ok()))
}

pub fn export_pages(a: &Args, format: crate::export::Format) -> Result<Output, String> {
    use crate::export::{Options, Paper, Selection};
    let (_, project) = a.design()?;
    let selection = match a.opt_str("selection")?.unwrap_or(if a.has("variant") {
        "variant"
    } else {
        "all"
    }) {
        "variant" => Selection::Variant(variant_index(&project, a.get("variant"))?),
        "all" if !a.has("variant") => Selection::All,
        "approved" if !a.has("variant") => Selection::Approved,
        _ => return Err(
            "Choose variant, all or approved. A variant selector applies only to variant output."
                .into(),
        ),
    };
    let paper = match a.opt_str("paper")?.unwrap_or("label") {
        "label" => Paper::Label,
        "a4" => Paper::A4,
        "letter" => Paper::Letter,
        _ => return Err("Choose label, a4 or letter paper.".into()),
    };
    let to = export_target(a, format.extension())?;
    let options = Options {
        format,
        selection,
        paper,
        margin_mm: a.opt_f32("margin_mm")?.unwrap_or(10.),
        cut_marks: a.bool_or("cut_marks", false)?,
    };
    let pages = crate::export::save(&project, options, &to.path)?;
    let to = to.keep()?;
    Ok(Output::json(json!({"saved":absolute(&to),"pages":pages})))
}

pub fn export_png(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let rendered;
    let mask = if a.has("approval") {
        if a.has("variant") {
            return Err("Choose either a variant or a saved approval for this PNG.".into());
        }
        &approval(&project, a)?.mask
    } else {
        rendered = project.render(variant_index(&project, a.get("variant"))?)?;
        &rendered
    };
    let to = export_target(a, "png")?;
    mask.save_png(&to.path)?;
    let to = to.keep()?;
    Ok(Output::json(json!({
        "saved": absolute(&to),
        "dots": [mask.width, mask.height],
        "dpi": mask.dpi,
    })))
}

/// `scale` from the arguments, pixels to the printer's dot, or `default`.
pub(super) fn artwork_scale(a: &Args, default: u32) -> Result<u32, String> {
    match a.opt_u32("scale")? {
        None => Ok(default),
        Some(scale) if (1..=crate::artwork::MAX_SCALE).contains(&scale) => Ok(scale),
        Some(_) => Err(format!(
            "scale is pixels to the printer's dot, 1–{}.",
            crate::artwork::MAX_SCALE
        )),
    }
}

pub fn export_artwork_png(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let index = variant_index(&project, a.get("variant"))?;
    let scale = artwork_scale(a, crate::artwork::EXPORT_SCALE)?;
    let to = export_target(a, "png")?;
    let art = crate::artwork::save_png(&project, index, scale, &to.path)?;
    let to = to.keep()?;
    Ok(Output::json(json!({
        "saved": absolute(&to),
        "pixels": [art.width, art.height],
        "scale": art.scale,
        "dpi": u32::from(art.dpi) * art.scale,
        "note": "A smooth preview for people to look at. It is not a proof: the label prints the 1-bit dots export_png saves.",
    })))
}

pub fn export_artwork_sheet(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let scale = artwork_scale(a, crate::artwork::SHEET_SCALE)?;
    let to = export_target(a, "png")?;
    let sheet = crate::artwork::save_sheet(&project, scale, &to.path)?;
    let to = to.keep()?;
    Ok(Output::json(json!({
        "saved": absolute(&to),
        "pixels": [sheet.width, sheet.height],
        "scale": sheet.scale,
        "variants": project.variants.len(),
        "columns": sheet.columns,
    })))
}

pub fn export_proof_sheet(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let pdf = a
        .path("to")?
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"));
    let to = export_target(a, if pdf { "pdf" } else { "html" })?;
    if a.bool_or("approved_only", false)? {
        crate::batch::export_approvals(&project, &to.path)?;
    } else {
        crate::batch::export_proof(&project, &to.path)?;
    }
    let to = to.keep()?;
    Ok(Output::json(json!({"saved": absolute(&to)})))
}

pub fn import_csv(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let csv = a.typed_path("csv", &["csv", "xlsx", "xlsm", "ods"])?;
    let mut source = crate::batch::OrderFile::open(&csv)?;
    let index = source.sheet_index(a.opt_str("sheet")?)?;
    let table = source.read_sheet(index)?;
    let preview_only = a.bool_or("preview", false)?;
    let replace = a.bool_or("replace", false)?;
    if replace && !preview_only {
        a.confirmed(
            "Set confirm to true to replace the existing variants, or omit replace to append.",
        )?;
    }
    let columns = if let Some(columns) = a.get("columns") {
        if a.has("mapping") {
            return Err("Provide positional columns or a header mapping, not both.".into());
        }
        serde_json::from_value::<Vec<Option<String>>>(columns.clone())
            .map_err(|_| "Pass one destination string or null per source column.")?
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect()
    } else {
        let mapping = a
            .get("mapping")
            .map(|m| serde_json::from_value(m.clone()))
            .transpose()
            .map_err(|_| "Map source headers to a destination string or null.")?
            .unwrap_or_default();
        table.mapped_columns(&mapping)?
    };
    let mut report = json!({"sheets":source.sheets,"sheet":source.sheets.get(index),"headers":table.headers,"columns":columns,"records":table.rows.len()});
    let review = match table.preview(&columns, if replace { 0 } else { project.variants.len() }) {
        Ok(value) => value,
        Err(error) if preview_only => {
            report["errors"] = json!([error]);
            return Ok(Output::json(report));
        }
        Err(error) => return Err(error),
    };
    let token = a.opt_str("review_token")?;
    if preview_only || token.is_some() {
        let mut digest = blake3::Hasher::new();
        let state = project
            .saved_digest()
            .ok_or("Open a saved design before reviewing an import.")?;
        digest.update(state.as_bytes());
        serde_json::to_writer(
            &mut digest,
            &(
                &csv,
                &report,
                replace,
                &review.variants,
                &review.errors,
                &review.numeric_text,
                &review.formulas,
            ),
        )
        .map_err(|e| e.to_string())?;
        let reviewed = digest.finalize().to_string();
        if token.is_some_and(|expected| expected != reviewed) {
            return Err("The design, source or mapping changed. Preview the import again.".into());
        }
        if preview_only {
            report["review_token"] = json!(reviewed);
            report["errors"] = json!(review.errors);
            report["formulas"] = json!(review.formulas);
            report["numeric_text"] = json!(review.numeric_text);
            report["sample"] = json!(review.variants.iter().take(10).collect::<Vec<_>>());
            return Ok(Output::json(report));
        }
    }
    let added = crate::batch::apply_import(&mut project, review, replace)?;
    save(&project, &path)?;
    Ok(Output::json(json!({
        "saved": path,
        "added": added,
        "variant_count": project.variants.len(),
    })))
}

pub fn export_csv(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let to = export_target(a, "csv")?;
    crate::batch::export_csv(&project, &to.path)?;
    let to = to.keep()?;
    Ok(Output::json(
        json!({"saved": absolute(&to), "rows": project.variants.len()}),
    ))
}
