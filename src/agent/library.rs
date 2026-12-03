//! What's around a design: the library of saved designs, reusable assets, printer models,
//! label sizes and nearby printers.

use serde_json::{Value, json};

use super::Output;
use super::args::Args;
use super::convert::{dots, layer_json, round2};
use super::design::{model_of, save};
use crate::assets::Kind;
use crate::printers::{Direction, Model, Tier, Vendor};
use crate::{CodeKind, labels};

// ---- Saved designs --------------------------------------------------------------------------

pub fn list_designs(a: &Args) -> Result<Output, String> {
    let lib = super::catalogue::library()?;
    let query = a.opt_str("query")?.unwrap_or("").trim().to_lowercase();
    let project = super::catalogue::filing(a, &lib)?;
    let status = a.opt_str("status")?;
    let job = status
        .filter(|s| *s != "missing")
        .map(|s| serde_json::from_value::<crate::order::JobStatus>(json!(s)))
        .transpose()
        .map_err(|_| "Choose designed, approved, printing, printed, posted or missing.")?;
    let limit = a.opt_u32("limit")?.unwrap_or(50).clamp(1, 500) as usize;
    let mut total = 0;
    let mut designs = Vec::new();
    let mut unreadable = Vec::new();
    for row in &lib.designs {
        if project.as_ref().is_some_and(|group| *group != row.group) || !lib.matches(row, &query) {
            continue;
        }
        let missing = !row.path.is_file();
        if status == Some("missing") && !missing {
            continue;
        }
        let mut saved = row.job.as_ref().map(|(_, state)| *state);
        if let Some(expected) = job {
            if !missing {
                match super::args::design_file(row.path.clone()).and_then(crate::Project::load) {
                    Ok(project) => saved = Some(project.job_status()),
                    Err(error) => {
                        unreadable.push(json!({"path": row.path, "error": error}));
                        continue;
                    }
                }
            }
            if saved != Some(expected) {
                continue;
            }
        }
        total += 1;
        if designs.len() < limit {
            designs.push(json!({
                "id": row.id, "path": row.path.to_string_lossy(), "title": row.title,
                "project": lib.group_of(row).map(|g| &g.name), "project_id": row.group,
                "size_mm":[row.width_mm, row.height_mm], "variant_count": row.variant_count,
                "pinned":row.pinned, "missing":missing, "status":saved
            }));
        }
    }
    Ok(Output::json(
        json!({"designs":designs,"unreadable":unreadable,"total":total,"projects":lib.projects.iter().map(|g| &g.name).collect::<Vec<_>>()}),
    ))
}

// ---- Assets ---------------------------------------------------------------------------------

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Logo => "logo",
        Kind::Text => "text",
        Kind::Code => "code",
        Kind::Template => "template",
    }
}

pub fn list_assets(a: &Args) -> Result<Output, String> {
    let query = a.opt_str("query")?.unwrap_or("").trim().to_lowercase();
    let kind = a.opt_str("kind")?;
    let library = crate::assets::Library::load();
    let items: Vec<Value> = library
        .items
        .iter()
        .filter(|x| x.matches(&query))
        .filter(|x| kind.is_none_or(|k| kind_name(x.kind()) == k))
        .map(|x| {
            json!({
                "id": x.id,
                "name": x.name,
                "kind": kind_name(x.kind()),
                "summary": x.summary(),
            })
        })
        .collect();
    Ok(Output::json(json!({
        "assets": items,
        "unreadable": library.skipped,
        "note": "place_asset adds a logo, text or code to a design; create_design with from_asset starts from a template.",
    })))
}

pub fn place_asset(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let library = crate::assets::Library::load();
    let id = a.str("asset")?;
    let asset = library
        .get(id)
        .ok_or_else(|| format!("There is no asset {id}. list_assets shows them."))?;
    if asset.kind() == Kind::Template {
        return Err("A template is a whole design: use create_design with from_asset.".into());
    }
    let index = crate::assets::place(&mut project.master, asset)?;
    let dpi = project.master.dpi;
    let layer = &mut project.master.layers[index];
    for (key, field) in [
        ("x_mm", &mut layer.x),
        ("y_mm", &mut layer.y),
        ("width_mm", &mut layer.width),
        ("height_mm", &mut layer.height),
    ] {
        if let Some(v) = a.opt_f32(key)? {
            *field = dots(v, dpi);
        }
    }
    layer.validate()?;
    crate::image_prep::refresh_layer(layer)?;
    project.validate()?;
    save(&project, &path)?;
    Ok(Output::json(json!({
        "saved": path,
        "layer": layer_json(index, &project.master.layers[index], dpi),
        "proof": super::design::proof_check(&project, 0),
    })))
}

pub fn save_asset(a: &Args) -> Result<Output, String> {
    let name = a.str("name")?;
    let mut library = crate::assets::Library::load();
    let id = match a.str("kind")? {
        "text" => library.add_text(name, a.str("text")?)?,
        "logo" => library.add_logo(name, &a.typed_path("png_path", super::paths::PICTURES)?)?,
        "template" => {
            let project = crate::Project::load(a.design_path("design_path")?)?;
            save_template(&mut library, name, &project)?
        }
        other => match CodeKind::parse(other) {
            Some(code) => library.add_code(name, a.str("value")?, code)?,
            None => {
                return Err(format!(
                    "Unknown asset kind \"{other}\". Use text, logo, template or a code: {}.",
                    super::elements::code_types().join(", ")
                ));
            }
        },
    };
    Ok(Output::json(json!({"asset": id, "name": name})))
}

fn save_template(
    library: &mut crate::assets::Library,
    name: &str,
    project: &crate::Project,
) -> Result<String, String> {
    model_of(project)?;
    library.add_template(name, project)
}

pub(super) fn manage_asset(name: &str, a: &Args) -> Result<Output, String> {
    let mut library = crate::assets::Library::load();
    match name {
        "save_as_template" => {
            let (_, project) = a.design()?;
            let name = a.opt_str("name")?.unwrap_or(&project.title);
            let asset = save_template(&mut library, name, &project)?;
            Ok(Output::json(json!({"asset":asset,"name":name})))
        }
        "rename_asset" => {
            let id = a.str("asset")?;
            library.rename(id, a.str("name")?)?;
            Ok(Output::json(json!({"asset":id,"name":a.str("name")?})))
        }
        _ => {
            a.confirm_item()?;
            let id = a.str("asset")?;
            let name = library.delete(id)?;
            Ok(Output::json(json!({"deleted":id,"name":name})))
        }
    }
}

// ---- Printers and label sizes ---------------------------------------------------------------

fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Supported => "implemented",
        Tier::Experimental => "experimental",
        Tier::Unsupported => "not_supported",
        Tier::Ambiguous => "ambiguous",
    }
}

fn model_json(m: &Model, experimental: bool) -> Value {
    let known = m.has_geometry();
    json!({
        "name": m.name,
        "vendor": m.vendor,
        "support": tier_name(m.tier),
        "support_detail": m.tier_words(),
        "can_design_for": m.printable(experimental),
        "dpi": known.then_some(m.dpi),
        "printhead_mm": known.then(|| round2(m.head_mm())),
        "feed": known.then_some(match m.direction {
            Direction::Top => "top: the label's width runs across the printhead",
            Direction::Left => "left: the label's height runs across the printhead (printed sideways)",
            Direction::Right => "right: the label's height runs across the printhead (printed sideways, turned the other way)",
        }),
        "longest_label_mm": m.max_feed_dots.map(|d| round2(crate::units::dots_to_mm(d, m.dpi))),
        "media": m.media(),
        "density": known.then_some([m.density_min, m.density_max]),
    })
}

// ---- Fonts ----------------------------------------------------------------------------------

pub fn list_fonts(a: &Args) -> Result<Output, String> {
    let query = a.opt_str("query")?.unwrap_or("").trim().to_lowercase();
    let limit = a.opt_u32("limit")?.unwrap_or(200).clamp(1, 2000) as usize;
    let matches =
        |f: &crate::fonts::FamilyInfo| query.is_empty() || f.name.to_lowercase().contains(&query);
    let bundled: Vec<_> = crate::fonts::bundled()
        .into_iter()
        .filter(matches)
        .collect();
    let installed = a.bool_or("installed", true)?.then(|| {
        let all: Vec<_> = crate::fonts::installed()
            .into_iter()
            .filter(matches)
            .collect();
        (all.len(), all.into_iter().take(limit).collect::<Vec<_>>())
    });
    Ok(Output::json(json!({
        "default": crate::fonts::DEFAULT_FAMILY,
        "bundled": bundled,
        "installed": installed.as_ref().map(|(_, list)| list),
        "installed_count": installed.as_ref().map(|(count, _)| count),
        "note": "Bundled families draw the same on every computer. Installed families are on this computer only; a design that uses one draws in the default family where it's missing, and can't be approved there. Weights are the ones each family has faces for; others draw at the nearest.",
    })))
}

pub fn list_printers(a: &Args) -> Result<Output, String> {
    let prefs = super::prefs::load()?;
    let all = a.bool_or("all", false)?;
    let models: Vec<Value> = crate::printers::all()
        .iter()
        .filter(|m| all || m.printable(prefs.experimental))
        .map(|m| model_json(m, prefs.experimental))
        .collect();
    Ok(Output::json(json!({
        "default": prefs.printer_model,
        "experimental_allowed": prefs.experimental,
        "models": models,
        "note": "No model has been tested on real hardware yet. Pass all: true to include models Peelwell can't print to.",
    })))
}

pub fn list_label_sizes(a: &Args) -> Result<Output, String> {
    let prefs = super::prefs::load()?;
    let name = a.opt_str("printer")?.unwrap_or(&prefs.printer_model);
    let model = crate::printers::named(name)
        .ok_or_else(|| format!("Peelwell doesn't know a printer called \"{name}\"."))?;
    if !model.has_geometry() {
        return Err(format!(
            "{}: {}.",
            crate::printers::display_name(model.name),
            model.tier_words()
        ));
    }
    let size = |label: Option<&str>, across: f32, along: f32| {
        let (w, h) = labels::design_size(&model, across, along);
        json!({
            "name": label.map_or_else(|| labels::describe(across, along), str::to_string),
            "roll_width_mm": across,
            "label_length_mm": along,
            "width_mm": round2(w),
            "height_mm": round2(h),
            "fits": labels::fits(&model, across) && labels::feeds(&model, along),
        })
    };
    let built_in: Vec<Value> = labels::standard_sizes(&model)
        .iter()
        .map(|p| size(None, p.across_mm, p.along_mm))
        .collect();
    let saved: Vec<Value> = prefs
        .labels
        .iter()
        .map(|c| size(Some(&c.name), c.across_mm, c.along_mm))
        .collect();
    Ok(Output::json(json!({
        "printer": model.name,
        "printhead_mm": round2(model.head_mm()),
        "built_in": built_in,
        "other_stock": labels::special_stock(&model).collect::<Vec<_>>(),
        "accepted_media": model.media().iter().map(|m| m.short_name()).collect::<Vec<_>>(),
        "catalogue": labels::catalogue(&model).map(|r| json!({
            "family":r.family, "roll_width_mm":r.size.across_mm,"face_length_mm":r.size.along_mm,
            "tail_mm":r.tail_mm,"description":r.description(),
        })).collect::<Vec<_>>(),
        "saved": saved,
        "note": "width_mm and height_mm are the design's size on this printer; pass them to create_design.",
    })))
}

// ---- Bluetooth (read-only) ------------------------------------------------------------------

pub fn printer_adapter(_: &Args) -> Result<Output, String> {
    use crate::device::Adapter;
    let adapter = crate::device::adapter_status();
    let state = match &adapter {
        Adapter::Ready { .. } => "ready",
        Adapter::Off { blocked: Some(_) } => "blocked",
        Adapter::Off { blocked: None } => "off",
        Adapter::Missing => "missing",
        Adapter::Unavailable(_) => "unavailable",
    };
    let detail = match &adapter {
        Adapter::Ready { name } => name.clone(),
        _ => {
            crate::device::adapter_error(&adapter)
                .expect("unavailable adapter")
                .detail
        }
    };
    Ok(Output::json(json!({"state": state, "detail": detail})))
}

pub fn scan_printers(a: &Args) -> Result<Output, String> {
    let prefs = super::prefs::load()?;
    let name = a.opt_str("printer")?.unwrap_or(&prefs.printer_model);
    let target = crate::printers::named(name)
        .ok_or_else(|| format!("Peelwell doesn't know a printer called \"{name}\"."))?;
    let usb = a.bool_or("usb", target.vendor == Vendor::Brother)?;
    let found = crate::device::discover(
        target.vendor,
        usb,
        prefs.experimental,
        prefs.verified_usb_ids,
    )
    .map_err(|e| e.detail)?;
    Ok(Output::json(json!({
        "printers": found.iter().map(|d| json!({
            "id": d.id,
            "name": d.name,
            "model": d.model,
            "signal_dbm": d.rssi,
        })).collect::<Vec<_>>(),
        "note": "Scanning only listens; nothing connected or paired.",
    })))
}
