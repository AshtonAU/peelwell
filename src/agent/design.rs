//! Reading, drawing and changing designs.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::Output;
use super::args::{Args, absolute, chosen_variant, layer_index, variant_index};
use super::convert::{
    VARIANT_FIELDS, apply_variant, family_name, font_family, layer_json, layout, media, mm,
    new_layer, object, round2, size_json, variant_json,
};
use super::prefs::Prefs;
use crate::printers::Model;
use crate::{Identity, Mask, Project, Variant};

/// Large designs are summarised rather than listed in full after every change.
const LIST_LIMIT: usize = 100;

// ---- Shared ---------------------------------------------------------------------------------

/// Refuses to change a file the app has open with unsaved edits or is printing from, so an
/// agent never overwrites a person's work in progress.
#[cfg(unix)]
pub(super) fn guard(path: &Path) -> Result<(), String> {
    for status in crate::control::window_statuses()? {
        if status.path.as_deref().map(absolute).as_deref() != Some(path) {
            continue;
        }
        if status.printing {
            return Err(
                "Peelwell is printing from this design. Wait for the run to finish.".into(),
            );
        }
        if status.unsaved {
            return Err("This design is open in Peelwell with unsaved edits. Ask the person to save or discard them first, or work on a copy (duplicate_design).".into());
        }
    }
    Ok(())
}

pub fn save(project: &Project, path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    guard(path)?;
    #[cfg(windows)]
    let _locks = crate::control::guard_external_save()?;
    project.save_checked(path, |resolved| {
        super::paths::recheck_resolved(path, resolved)
    })
}

pub fn model_of(project: &Project) -> Result<Model, String> {
    project.master.printer_model().ok_or_else(|| {
        format!(
            "The design names a printer Peelwell doesn't know: {}.",
            project.master.printer_name()
        )
    })
}

/// How a rendered proof sits on its printer, with plain warnings. `edges` warns about ink
/// near the label's edge, which the built-in layout's header band reaches on purpose.
pub fn fit_json(model: &Model, mask: &Mask, edges: bool) -> Value {
    let fit = crate::device::fit(model, mask);
    let dpi = mask.dpi;
    let mut warnings = Vec::new();
    if fit.ink.is_none() {
        warnings.push("The label is blank: nothing would print.".to_string());
    }
    if fit.head_excess > 0 {
        warnings.push(format!(
            "The label is {} mm wider than the {}'s printhead; it can't be printed. Make it narrower or choose another printer.",
            mm(fit.head_excess as f32, dpi),
            model.name
        ));
    }
    if fit.feed_excess > 0 {
        warnings.push(format!(
            "The label is {} mm longer than the {} feeds.",
            mm(fit.feed_excess as f32, dpi),
            model.name
        ));
    }
    if let Some(m) = fit.margin_dots.filter(|_| edges)
        && mm(m as f32, dpi) < 1.0
    {
        warnings.push(format!(
            "Ink comes within {} mm of the label's edge; keep about 1 mm clear, as labels shift slightly as they feed.",
            mm(m as f32, dpi)
        ));
    }
    json!({
        "printable": fit.ink.is_some() && fit.head_excess == 0 && fit.feed_excess == 0,
        "ink_mm": fit.ink.map(|[l, t, r, b]| [mm(l as f32, dpi), mm(t as f32, dpi), mm((r + 1) as f32, dpi), mm((b + 1) as f32, dpi)]),
        "closest_ink_to_edge_mm": fit.margin_dots.map(|m| mm(m as f32, dpi)),
        "warnings": warnings,
    })
}

/// How a design's proof sits on its printer, with a warning when a font it names is missing.
fn design_fit(project: &Project, index: usize, model: &Model, mask: &Mask) -> Value {
    let mut fit = fit_json(model, mask, !project.master.built_in_layout());
    if let Some(warning) = project.master.missing_fonts_warning()
        && let Some(list) = fit["warnings"].as_array_mut()
    {
        list.push(json!(format!(
            "{warning} Approval is refused until the font is available or another is chosen; list_fonts lists the families here."
        )));
    }
    if let Some(list) = fit["warnings"].as_array_mut() {
        for layer in project.master.layers.iter().filter(|l| !l.hidden) {
            if let Some(warning) = layer.kind.glyph_warning(
                &project.master,
                &project.variants[index],
                &crate::fields::Context::now(&project.variants[index]),
            ) {
                list.push(json!(format!("{}: {warning}", layer.name)));
            }
        }
    }
    fit
}

/// The proof of one variant, or why it can't be drawn.
pub fn proof_check(project: &Project, index: usize) -> Value {
    proof_report(project, index, &project.render(index))
}

fn proof_report(project: &Project, index: usize, mask: &Result<Mask, String>) -> Value {
    let name = project
        .variants
        .get(index)
        .map(|v| v.name.clone())
        .unwrap_or_default();
    match (
        mask.as_ref().map_err(String::as_str),
        model_of(project).as_ref().map_err(String::as_str),
    ) {
        (Ok(mask), Ok(model)) => {
            json!({"variant": index, "name": name, "ok": true, "fit": design_fit(project, index, model, mask)})
        }
        (Err(e), _) | (_, Err(e)) => {
            json!({"variant": index, "name": name, "ok": false, "error": e})
        }
    }
}

fn layers_json(project: &Project) -> Value {
    let dpi = project.master.dpi;
    let layers = &project.master.layers;
    if layers.len() > LIST_LIMIT {
        return json!(format!(
            "{} layers; use read_design for the full list.",
            layers.len()
        ));
    }
    Value::Array(
        layers
            .iter()
            .enumerate()
            .map(|(i, l)| layer_json(i, l, dpi))
            .collect(),
    )
}

fn variants_json(project: &Project) -> Value {
    let variants = &project.variants;
    let mut list: Vec<Value> = variants
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(i, v)| variant_json(i, v))
        .collect();
    if variants.len() > LIST_LIMIT {
        list.push(json!(format!(
            "…and {} more; use read_design with offset to page through them.",
            variants.len() - LIST_LIMIT
        )));
    }
    Value::Array(list)
}

/// What an edit tool reports: where it saved, the design's shape and whether the proof of
/// the variant it touched still draws.
fn changed(
    project: &Project,
    path: &Path,
    focus: usize,
    preview: bool,
    mut extra: Map<String, Value>,
) -> Output {
    extra.insert("saved".into(), json!(path));
    extra.insert("title".into(), json!(project.title));
    extra.insert("size".into(), size_json(&project.master));
    extra.insert("printer".into(), json!(project.master.printer_name()));
    extra.insert("variant_count".into(), json!(project.variants.len()));
    extra.insert("layers".into(), layers_json(project));
    let focus = focus.min(project.variants.len().saturating_sub(1));
    let rendered = project.render(focus);
    extra.insert("proof".into(), proof_report(project, focus, &rendered));
    let image = if preview {
        match rendered.and_then(|mask| proof_png(&mask, None)) {
            Ok(image) => Some(image),
            Err(error) => {
                extra.insert("preview_error".into(), json!(error));
                None
            }
        }
    } else {
        None
    };
    Output::json(Value::Object(extra)).with_image(image)
}

/// A proof as an RGB PNG, upscaled so small labels stay legible, inside a thin grey frame
/// that marks the label's edge. `colours` is `(paper, ink)`; black on white when `None`.
pub fn proof_png(mask: &Mask, colours: Option<([u8; 3], [u8; 3])>) -> Result<Vec<u8>, String> {
    let (paper, ink) = colours.unwrap_or(([255, 255, 255], [0, 0, 0]));
    let long = mask.width.max(mask.height).max(1);
    let mut scale = 900u32.div_ceil(long).clamp(1, 8);
    while scale > 1 && (mask.width * scale) as u64 * (mask.height * scale) as u64 > 6_000_000 {
        scale -= 1;
    }
    let frame = 2u32;
    let (w, h) = (
        mask.width * scale + 2 * frame,
        mask.height * scale + 2 * frame,
    );
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let inside = x >= frame && y >= frame && x < w - frame && y < h - frame;
            let px = if !inside {
                [150, 150, 150]
            } else if mask.ink((x - frame) / scale, (y - frame) / scale) {
                ink
            } else {
                paper
            };
            rgb.extend(px);
        }
    }
    crate::raster::artwork::encode_rgb(w, h, &rgb)
}

fn check_printer(name: &str, prefs: &Prefs) -> Result<Model, String> {
    let model = crate::printers::named(name).ok_or_else(|| {
        format!(
            "Peelwell doesn't know a printer called \"{name}\". list_printers shows the models."
        )
    })?;
    if !model.printable(prefs.experimental) {
        return Err(format!(
            "The {}: {}. Choose an implemented model from list_printers{}.",
            model.name,
            model.tier_words(),
            if prefs.experimental {
                ""
            } else {
                ", or turn on experimental printers in Peelwell's Settings ▸ Printer models"
            }
        ));
    }
    Ok(model)
}

fn set_size(project: &mut Project, a: &Args) -> Result<(), String> {
    let m = &mut project.master;
    let w = a.opt_f32("width_mm")?.unwrap_or(m.width_mm);
    let h = a.opt_f32("height_mm")?.unwrap_or(m.height_mm);
    m.set_size(w, h)
}

fn set_design_fields(project: &mut Project, a: &Args) -> Result<(), String> {
    if let Some(t) = a.opt_str("title")? {
        project.title = t.to_string();
    }
    let m = &mut project.master;
    if let Some(b) = a.opt_str("brand")? {
        m.brand = b.to_string();
    }
    if let Some(f) = a.opt_str("footer")? {
        m.footer = f.to_string();
    }
    if let Some(family) = a.opt_str("label_font")? {
        m.label_font = font_family("label_font", family)?;
    }
    if let Some(l) = a.opt_str("layout")? {
        m.layout = layout(l)?;
    }
    if let Some(shown) = a.opt_bool("built_in_layout")? {
        m.set_built_in_layout(shown)?;
    }
    if let Some(md) = a.opt_str("media")? {
        m.media = Some(media(md)?);
    }
    if let Some(p) = a.opt_typed_path("logo_png", super::paths::PICTURES)? {
        m.import_logo(p)?;
    }
    if let Some(d) = a.opt_str("logo_dither")? {
        let dither = crate::Dither::parse(d).ok_or_else(|| {
            format!(
                "\"logo_dither\" must be one of: {}.",
                crate::Dither::ALL.map(crate::Dither::key).join(", ")
            )
        })?;
        let mut source = m.logo_source.clone().ok_or(
            "\"logo_dither\" needs a logo imported with its picture. Give \"logo_png\" too.",
        )?;
        source.adjust.dither = dither;
        m.set_logo_source(source)?;
    }
    if a.bool_or("remove_logo", false)? {
        m.remove_logo();
    }
    Ok(())
}

// ---- Reading --------------------------------------------------------------------------------

pub fn read_design(a: &Args) -> Result<Output, String> {
    let (path, project) = a.design()?;
    let offset = a.opt_u32("offset")?.unwrap_or(0) as usize;
    let m = &project.master;
    let current = project.current_approvals();
    let variants: Vec<Value> = project
        .variants
        .iter()
        .enumerate()
        .skip(offset)
        .take(LIST_LIMIT)
        .map(|(i, v)| {
            let mut j = variant_json(i, v);
            match project.numbering_choice_required(i) {
                Ok(true) => j["series_choice_required"] = json!(true),
                Err(error) => j["numbering_problem"] = json!(error),
                Ok(false) => {}
            }
            j["last_reserved"] = json!(project.counter_high(i));
            j["approved_as"] = json!(current.get(i).copied().flatten());
            j
        })
        .collect();
    let approvals: Vec<Value> = project
        .approvals
        .iter()
        .map(|a| {
            let index = project.variant_of(a);
            json!({
                "id": a.id,
                "variant": index,
                "name": a.name,
                "printer": a.printer_name(),
                "print_mode": a.print_mode,
                "media": a.media(),
                "stock_product": a.stock_product.as_ref().map(|p| &p.id),
                "size_mm": [round2(a.width_mm), round2(a.height_mm)],
                "quantity": a.quantity,
                "sent": a.sent,
                "confirmed": a.confirmed,
                "unconfirmed": a.unconfirmed(),
                "misprints": a.misprinted(),
                "test_labels": a.test_labels(),
                "replacements": a.replaced(),
                "segments": a.segments,
                "approved_at": a.approved_at,
                "approved_by": a.approved_by,
                "date": a.date,
                "date_warning": a.date_blocker(),
                "numbered": a.numbered.is_some(),
                "reprint": a.reprint,
                "extra_of": a.extra_of,
                "remaining": a.remaining(),
                "current": index.is_some_and(|i| current.get(i) == Some(&Some(a.original_id()))),
            })
        })
        .collect();
    let model = project.master.printer_model();
    Ok(Output::json(json!({
        "path": path,
        "job_card": project.job_card,
        "job_status": project.job_status_for(&current),
        "title": project.title,
        "printer": model.map(|m| json!({"name": m.name, "dpi": m.dpi, "support": m.tier_words(), "printhead_mm": round2(m.head_mm())})),
        "size": size_json(m),
        "media": m.media(),
        "built_in_layout": m.built_in_layout(),
        "layout": m.layout,
        "renderer": m.renderer,
        "brand": m.brand,
        "footer": m.footer,
        "label_font": family_name(&m.label_font),
        "missing_fonts": m.missing_fonts(),
        "logo": m.logo.as_ref().map(|l| json!({"width_dots": l.width, "height_dots": l.height})),
        "logo_dither": m.logo_source.as_ref().map(|s| s.adjust.dither.key()),
        "variant_count": project.variants.len(),
        "variants_from": offset,
        "variants": variants,
        "layers": project.master.layers.iter().enumerate().map(|(i, l)| layer_json(i, l, m.dpi)).collect::<Vec<_>>(),
        "approvals": approvals,
        "saved_versions": project.versions.len(),
        "unconverted_items": m.unconverted().iter().enumerate().take(LIST_LIMIT).map(|(index,object)| json!({"index":index,"type":object.get("type"),"reason":object.get("reason")})).collect::<Vec<_>>(),
        "unconverted_objects": m.unconverted().len(),
        "proof": proof_check(&project, offset.min(project.variants.len() - 1)),
    })))
}

pub fn render_proof(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let index = variant_index(&project, a.get("variant"))?;
    let context = crate::fields::Context::now(&project.variants[index]);
    let mask = project.render_at(index, &context)?;
    let model = model_of(&project)?;
    let v = &project.variants[index];
    let colours = a
        .bool_or("finish", false)?
        .then(|| (v.paper_rgb(), v.ribbon.rgb()));
    let png = proof_png(&mask, colours)?;
    Ok(Output::json(json!({
        "preview_stamp": context.stamp.to_rfc3339(),
        "variant": index,
        "name": v.name,
        "size": size_json(&project.master),
        "printer": model.name,
        "fit": design_fit(&project, index, &model, &mask),
        "dot_check": dot_check_summary(&project.dot_check(index, &context)?),
        "image": "Each dot is drawn as a square; the grey frame marks the label's edge.",
    }))
    .with_image(Some(png)))
}

/// The pixels to the dot that give an artwork preview about this many pixels on its long side.
const ARTWORK_PREVIEW_PX: u32 = 1200;

pub fn render_artwork(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let index = variant_index(&project, a.get("variant"))?;
    let (w, h) = project.master.size_dots()?;
    let scale = super::production::artwork_scale(
        a,
        ARTWORK_PREVIEW_PX.div_ceil(w.max(h).max(1)).clamp(1, 4),
    )?;
    let v = &project.variants[index];
    let context = crate::fields::Context::now(v);
    let master = project.fitted_master(&context)?;
    let art = crate::artwork::export_variant(&project.title, &master, v, &context, scale)?;
    let png = art.png(v.paper_rgb(), v.ribbon.rgb())?;
    Ok(Output::json(json!({
        "variant": index,
        "name": v.name,
        "size": size_json(&project.master),
        "pixels": [art.width, art.height],
        "scale": art.scale,
        "image": "The design drawn smooth from its artwork, in the variant's stock and ribbon colours. The label prints the 1-bit dots render_proof shows; compare the two to see what fine detail survives.",
    }))
    .with_image(Some(png)))
}

/// The dot check in brief, for a proof: the counts and the first few findings in words.
fn dot_check_summary(report: &crate::dotcheck::Report) -> Value {
    const LISTED: usize = 5;
    let mut brief = json!({
        "summary": report.summary(),
        "warnings": report.warnings(),
        "notes": report.notes(),
        "advisories": report.advisories(),
        "findings": report.findings.iter().take(LISTED).map(|f| {
            format!("{} ({}): {}", f.layer_name, f.severity.key(), f.describe())
        }).collect::<Vec<_>>(),
    });
    if !report.findings.is_empty() {
        brief["more"] = json!("check_dots lists every finding with its place in dots and mm.");
    }
    brief
}

fn saved_profiles(
    a: &Args,
    project: &Project,
    variants: &[Variant],
) -> Result<Vec<crate::profiles::MediaProfile>, String> {
    if !a.bool_or("use_profile", false)? {
        return Ok(Vec::new());
    }
    let model = model_of(project)?;
    let dir = crate::profiles::directory()?;
    let mut profiles = Vec::new();
    let mut seen = Vec::new();
    for v in variants {
        if !seen.contains(&(v.stock, v.ribbon)) {
            seen.push((v.stock, v.ribbon));
            if let Some(p) =
                crate::profiles::MediaProfile::load(&dir, model.name, v.stock, v.ribbon)?
            {
                profiles.push(p);
            }
        }
    }
    Ok(profiles)
}

pub fn check_dots(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let index = variant_index(&project, a.get("variant"))?;
    let context = crate::fields::Context::now(&project.variants[index]);
    let v = &project.variants[index];
    let profiles = saved_profiles(a, &project, std::slice::from_ref(v))?;
    let report = crate::dotcheck::check_with_profile(
        project.fitted_master(&context)?.as_ref(),
        v,
        &context,
        profiles
            .iter()
            .find(|p| p.quality_for(&project, index).is_some()),
    )?;
    let mut out = report.to_json();
    out["variant"] = json!(index);
    out["name"] = json!(project.variants[index].name);
    out["about"] = json!(
        "Places are boxes from the label's top-left corner. Warnings are likely to show on the printed label; notes are often fine. Barcode sizing and clear-space advisories are listed separately. Dithered pictures are excluded. None of this blocks approval."
    );
    Ok(Output::json(out))
}

// ---- Creating and editing -------------------------------------------------------------------

pub fn import_design(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let dest = a.design_path("path")?;
    if dest
        .extension()
        .is_none_or(|v| !v.eq_ignore_ascii_case("peelwell"))
    {
        return Err("Save imported artwork in a new .peelwell file.".into());
    }
    let mut project =
        crate::import::read(&a.typed_path("source", &["glabels", "label", "dymo", "lbx"])?)?;
    project.identity = Some(Identity::new(None));
    save(&project, &dest)?;
    let mut extra = Map::new();
    extra.insert("warning".into(), json!(crate::import::warning(&project)));
    Ok(changed(&project, &dest, 0, preview, extra))
}

pub fn list_templates(a: &Args) -> Result<Output, String> {
    let prefs = super::prefs::load()?;
    let printer = check_printer(
        a.opt_str("printer")?.unwrap_or(&prefs.printer_model),
        &prefs,
    )?;
    let query = a.opt_str("query")?.unwrap_or("");
    let category = a.opt_str("category")?;
    let fits = a.bool_or("fits_only", false)?;
    let entries=crate::templates::entries(&crate::assets::Library::load()).into_iter()
        .filter(|e| e.matches(query) && category.is_none_or(|c| e.category.eq_ignore_ascii_case(c)))
        .filter_map(|e| {
            let reason=e.mismatch(&printer);
            if fits && reason.is_some() { return None; }
            Some(json!({"id":e.id,"name":e.name,"category":e.category,"width_mm":e.width_mm,"height_mm":e.height_mm,"fits":reason.is_none(),"reason":reason}))
        }).collect::<Vec<_>>();
    Ok(Output::json(
        json!({"printer":printer.name,"templates":entries}),
    ))
}

pub fn new_from_template(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let path = a.design_path("path")?;
    if path.exists() {
        return Err(format!(
            "{} already exists. Choose a new file.",
            path.display()
        ));
    }
    let prefs = super::prefs::load()?;
    let printer = check_printer(
        a.opt_str("printer")?.unwrap_or(&prefs.printer_model),
        &prefs,
    )?;
    let lib = crate::assets::Library::load();
    let id = a.str("template")?;
    let entry = crate::templates::entries(&lib)
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("Unknown template. See list_templates.")?;
    if let Some(reason) = entry.mismatch(&printer) {
        return Err(reason);
    }
    let mut project = crate::templates::instantiate(id, &lib, &printer)?;
    if let Some(title) = a.opt_str("title")? {
        project.title = title.to_owned();
    }
    project.validate()?;
    if let Some(dir) = path.parent() {
        super::paths::recheck(&path)?;
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    }
    save(&project, &path)?;
    Ok(changed(&project, &path, 0, preview, Map::new()))
}

pub fn save_sample_design(a: &Args) -> Result<Output, String> {
    let path = a.design_path("path")?;
    let preview = a.bool_or("preview", false)?;
    let mut project = Project::demo();
    project.identity = Some(Identity::new(None));
    project.assign_variant_ids()?;
    save(&project, &path)?;
    Ok(changed(&project, &path, 0, preview, Map::new()))
}

pub fn create_design(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let path = a.design_path("path")?;
    if path.exists() {
        return Err(format!(
            "{} already exists. Choose another path, or change it with the edit tools.",
            path.display()
        ));
    }
    let prefs = super::prefs::load()?;
    let mut project = match a.opt_str("from_asset")? {
        Some(id) => crate::assets::Library::load().instantiate(id)?,
        None => {
            let mut p = Project::demo();
            p.master.layers.clear();
            p.master.width_mm = prefs.label.width_mm;
            p.master.height_mm = prefs.label.height_mm;
            p.master.layout = prefs.label.layout;
            p.master.brand = prefs.label.brand.clone();
            p.master.footer = String::new();
            p.master.printer = None;
            p.master.dpi = 300;
            p.variants = vec![Variant {
                name: a.opt_str("title")?.unwrap_or("Label").to_string(),
                quantity: prefs.label.quantity,
                stock: prefs.label.stock,
                ribbon: prefs.label.ribbon,
                ..Variant::default()
            }];
            p
        }
    };
    project.identity = Some(Identity::new(None));
    project.approvals.clear();
    project.versions.clear();
    let printer = match a.opt_str("printer")? {
        Some(name) => check_printer(name, &prefs)?,
        None if a.has("from_asset") => model_of(&project)?,
        None => check_printer(&prefs.printer_model, &prefs)?,
    };
    project.master.retarget(&printer)?;
    project.title = a
        .opt_str("title")?
        .map(str::to_string)
        .unwrap_or(project.title);
    if !a.has("brand") && a.opt_bool("built_in_layout")? == Some(false) {
        project.master.brand = project.title.clone();
    }
    set_size(&mut project, a)?;
    set_design_fields(&mut project, a)?;
    if let Some(items) = a.get("variants") {
        let items = items.as_array().ok_or("\"variants\" must be an array.")?;
        if items.is_empty() {
            return Err("A design needs at least one variant.".into());
        }
        let inventory = std::cell::OnceCell::new();
        project.variants = items
            .iter()
            .map(|item| {
                let item = Args::of(object(item)?);
                item.only(VARIANT_FIELDS)?;
                let mut v = Variant {
                    quantity: prefs.label.quantity,
                    stock: prefs.label.stock,
                    ribbon: prefs.label.ribbon,
                    ..Variant::default()
                };
                apply_variant(&mut v, &item, &project.master, &inventory)?;
                project.master.dynamic_fields |= item.has("counter");
                Ok(v)
            })
            .collect::<Result<_, String>>()?;
    }
    if let Some(items) = a.get("layers") {
        let items = items.as_array().ok_or("\"layers\" must be an array.")?;
        for item in items {
            let number = project.master.layers.len() + 1;
            let layer = new_layer(
                &Args::of(object(item)?),
                &project.master,
                &project.variants,
                number,
            )?;
            project.master.dynamic_fields |= dynamic_layer(&layer);
            project.master.layers.push(layer);
        }
    }
    project.validate()?;
    if let Some(dir) = path.parent()
        && !dir.is_dir()
    {
        super::paths::recheck(&path)?;
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    }
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert("created".into(), json!(true));
    extra.insert("variants".into(), variants_json(&project));
    let path = absolute(&path);
    Ok(changed(&project, &path, 0, preview, extra))
}

pub fn update_design(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let (path, mut project) = a.design()?;
    match a.get("remove_unconverted") {
        None | Some(Value::Bool(false)) => (),
        Some(value) => {
            let index = if value == &Value::Bool(true) {
                None
            } else {
                Some(value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or(
                    "Choose a zero-based object index or true to remove every unsupported object.",
                )?)
            };
            a.confirmed(
                "Inspect unconverted_items and pass confirm: true to remove unsupported objects.",
            )?;
            project.master.remove_unconverted(index)?;
        }
    }
    if let Some(name) = a.opt_str("printer")? {
        let model = check_printer(name, &super::prefs::load()?)?;
        project.master.retarget(&model)?;
    }
    set_size(&mut project, a)?;
    set_design_fields(&mut project, a)?;
    if a.bool_or("upgrade_renderer", false)? {
        project.master.renderer = crate::RendererRevision::Crisp;
    }
    if a.bool_or("convert_template", false)? {
        project.master.convert_template()?;
    }
    save(&project, &path)?;
    Ok(changed(&project, &path, 0, preview, Map::new()))
}

pub fn duplicate_design(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let to = a.design_path("to")?;
    if to.exists() {
        return Err(format!("{} already exists.", to.display()));
    }
    let source = project.identity.as_ref().map(|i| i.id.clone());
    let mut copy = project.duplicate(source);
    if let Some(t) = a.opt_str("title")? {
        copy.title = t.to_string();
    }
    let mut filing = if a.raw("project").is_some() {
        let lib = super::catalogue::library()?;
        let group = super::catalogue::filing(a, &lib)?;
        Some((lib, group))
    } else {
        None
    };
    save(&copy, &to)?;
    if let Some((lib, group)) = &mut filing {
        super::catalogue::file(lib, &to, &copy, None, group.take()).map_err(|error| {
            format!(
                "The copy was saved at {}. File it with add_to_library: {error}",
                to.display()
            )
        })?;
    }
    let to = absolute(&to);
    Ok(changed(&copy, &to, 0, false, Map::new()))
}

pub fn save_version(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    project.capture_version()?;
    save(&project, &path)?;
    Ok(Output::json(json!({
        "saved": path,
        "saved_versions": project.versions.len(),
    })))
}

// ---- Variants -------------------------------------------------------------------------------

pub fn list_fields(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    Ok(Output::json(
        json!({"fields": crate::fields::list_fields(&project.variants), "computed": ["date", "time", "serial"]}),
    ))
}

pub fn add_variants(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let (path, mut project) = a.design()?;
    let items = a.array("variants")?;
    if items.is_empty() {
        return Err("\"variants\" is empty.".into());
    }
    let prefs = super::prefs::load()?;
    let at = a
        .opt_u32("at")?
        .map_or(project.variants.len(), |i| i as usize)
        .min(project.variants.len());
    let template = project.variants.get(at.saturating_sub(1)).cloned();
    let mut added = Vec::new();
    let inventory = std::cell::OnceCell::new();
    for item in items {
        let item = Args::of(object(item)?);
        item.only(VARIANT_FIELDS)?;
        item.str("name")?;
        let mut v = Variant {
            quantity: prefs.label.quantity,
            stock: template.as_ref().map_or(prefs.label.stock, |t| t.stock),
            stock_product: template.as_ref().and_then(|t| t.stock_product.clone()),
            ribbon: template.as_ref().map_or(prefs.label.ribbon, |t| t.ribbon),
            ..Variant::default()
        };
        apply_variant(&mut v, &item, &project.master, &inventory)?;
        project.master.dynamic_fields |= item.has("counter");
        added.push(v);
    }
    let count = added.len();
    project.variants.splice(at..at, added);
    project.validate()?;
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert("added".into(), json!((at..at + count).collect::<Vec<_>>()));
    extra.insert("variants".into(), variants_json(&project));
    Ok(changed(&project, &path, at, preview, extra))
}

pub fn set_job_card(a: &Args) -> Result<Output, String> {
    let card: crate::order::JobCard =
        serde_json::from_value(a.get("card").ok_or("A card object is required.")?.clone())
            .map_err(|e| e.to_string())?;
    card.validate()?;
    let (path, mut project) = a.design()?;
    project.job_card = (card != Default::default()).then_some(card);
    save(&project, &path)?;
    Ok(Output::json(
        json!({"saved":path,"job_card":project.job_card,"job_status":project.job_status()}),
    ))
}

pub fn edit_order_rows(a: &Args) -> Result<Output, String> {
    let rows = serde_json::from_value(a.get("rows").ok_or("Select at least one row.")?.clone())
        .map_err(|e| e.to_string())?;
    let edit = crate::order::BulkEdit {
        product: if let Some(id) = a.opt_str("stock_product")? {
            Some(
                crate::stock::Stock::load()?
                    .products
                    .into_iter()
                    .find(|p| p.id == id)
                    .ok_or("Unknown stock product.")?,
            )
        } else {
            None
        },
        quantity: a.opt_u32("quantity")?,
        stock: a.opt_str("stock")?.map(super::convert::stock).transpose()?,
        ribbon: a
            .opt_str("ribbon")?
            .map(super::convert::ribbon)
            .transpose()?,
        replace: a
            .get("replace")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| e.to_string())?,
    };
    let (path, mut project) = a.design()?;
    project.edit_order_rows(&rows, &edit)?;
    save(&project, &path)?;
    Ok(Output::json(json!({"saved":path, "rows":rows})))
}

pub fn update_variant(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let (path, mut project) = a.design()?;
    let index = chosen_variant(&project, a.get("variant"))?;
    let previous = project.variants[index].counter.clone();
    apply_variant(
        &mut project.variants[index],
        a,
        &project.master,
        &std::cell::OnceCell::new(),
    )?;
    project.master.dynamic_fields |= a.has("counter");
    match a.opt_str("series_choice")? {
        Some("new") => {
            let counter = &mut project.variants[index].counter;
            let prefix = std::mem::replace(&mut counter.prefix, previous.prefix);
            let suffix = std::mem::replace(&mut counter.suffix, previous.suffix);
            let start = if a.get("counter").and_then(|c| c.get("start")).is_some() {
                counter.start
            } else {
                1
            };
            counter.start = previous.start;
            project.start_numbering_series(index, prefix, suffix, start)?;
        }
        Some("continue") => {
            return Err("A copy can't continue the original's numbering, because neither file sees the other's runs. Use series_choice \"new\" with a distinct counter.prefix or counter.suffix.".into());
        }
        Some(_) => return Err("series_choice must be \"new\".".into()),
        None => {}
    }
    project.validate()?;
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert(
        "variant".into(),
        variant_json(index, &project.variants[index]),
    );
    Ok(changed(&project, &path, index, preview, extra))
}

pub fn remove_variant(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let index = chosen_variant(&project, a.get("variant"))?;
    a.confirmed("Set confirm to true to remove this variant.")?;
    let name = project.variants[index].name.clone();
    project.remove_variant(index)?;
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert("removed".into(), json!(name));
    extra.insert(
        "note".into(),
        json!("Approvals already made for it stay in the design's history."),
    );
    extra.insert("variants".into(), variants_json(&project));
    Ok(changed(&project, &path, index, false, extra))
}

// ---- Layers ---------------------------------------------------------------------------------

pub fn add_svg(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let (path, mut project) = a.design()?;
    let layer = match (
        a.opt_typed_path("svg_path", &["svg", "svgz"])?,
        a.opt_str("svg_text")?,
    ) {
        (Some(file), None) => crate::svg_artwork::from_file(&project.master, &file)?,
        (None, Some(xml)) => {
            crate::svg_artwork::from_text(&project.master, "SVG artwork".into(), xml.to_owned())?
        }
        _ => return Err("Supply exactly one of svg_path or svg_text.".into()),
    };
    let index = project.master.layers.len();
    project.master.layers.push(layer);
    project.validate()?;
    save(&project, &path)?;
    Ok(changed(
        &project,
        &path,
        0,
        preview,
        Map::from_iter([("added".into(), json!([index]))]),
    ))
}

fn dynamic_layer(layer: &crate::Layer) -> bool {
    crate::fields::templates(&layer.kind)
        .into_iter()
        .any(crate::fields::uses_dynamic)
}

pub fn add_layers(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let (path, mut project) = a.design()?;
    let focus = variant_index(&project, a.get("variant"))?;
    let items = a.array("layers")?;
    if items.is_empty() {
        return Err("\"layers\" is empty.".into());
    }
    let first = project.master.layers.len();
    for (i, item) in items.iter().enumerate() {
        let layer = new_layer(
            &Args::of(object(item)?),
            &project.master,
            &project.variants,
            first + i + 1,
        )
        .map_err(|e| format!("Layer {} of {}: {e}", i + 1, items.len()))?;
        project.master.dynamic_fields |= dynamic_layer(&layer);
        project.master.layers.push(layer);
    }
    project.validate()?;
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert(
        "added".into(),
        json!((first..project.master.layers.len()).collect::<Vec<_>>()),
    );
    Ok(changed(&project, &path, focus, preview, extra))
}

pub fn update_layer(a: &Args) -> Result<Output, String> {
    let preview = a.bool_or("preview", false)?;
    let (path, mut project) = a.design()?;
    let focus = variant_index(&project, a.get("variant"))?;
    let index = layer_index(&project, a.get("layer"))?;
    let dpi = project.master.dpi;
    super::convert::update_layer(
        &mut project.master.layers[index],
        a,
        &project.variants,
        dpi,
        project.master.dynamic_fields,
        false,
    )?;
    if a.has("text") || a.has("value") || a.has("qr") || a.has("cells") {
        project.master.dynamic_fields |= dynamic_layer(&project.master.layers[index]);
    }
    project.validate()?;
    save(&project, &path)?;
    Ok(changed(&project, &path, focus, preview, Map::new()))
}

pub fn remove_layer(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let index = layer_index(&project, a.get("layer"))?;
    a.confirmed("Set confirm to true to remove this layer.")?;
    if project.master.layers[index].locked {
        return Err("Unlock this layer before removing it.".into());
    }
    let removed = project.master.layers[index].name.clone();
    crate::arrange::remove_layers(&mut project.master.layers, &[index]);
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert("removed".into(), json!(removed));
    Ok(changed(&project, &path, 0, false, extra))
}

pub fn move_layer(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let from = layer_index(&project, a.get("layer"))?;
    if project.master.layers[from].locked {
        return Err("Unlock this layer before moving it.".into());
    }
    let last = project.master.layers.len() - 1;
    let to = match a.get("to") {
        Some(Value::String(s)) => match s.as_str() {
            "front" | "top" => last,
            "back" | "bottom" => 0,
            "forward" | "up" => (from + 1).min(last),
            "backward" | "down" => from.saturating_sub(1),
            _ => return Err("\"to\" must be front, back, forward, backward or an index.".into()),
        },
        Some(Value::Number(n)) => n
            .as_u64()
            .map(|n| (n as usize).min(last))
            .ok_or("\"to\" must be a whole number.")?,
        _ => return Err("\"to\" is required: front, back, forward, backward or an index.".into()),
    };
    crate::arrange::move_layer(&mut project.master.layers, from, to)?;
    project.validate()?;
    save(&project, &path)?;
    Ok(changed(&project, &path, 0, false, Map::new()))
}

pub fn arrange_layers(a: &Args, name: &str) -> Result<Output, String> {
    let grouping = name == "group_layers";
    let (path, mut project) = a.design()?;
    let selected = a
        .array("layers")?
        .iter()
        .map(|layer| layer_index(&project, Some(layer)))
        .collect::<Result<Vec<_>, _>>()?;
    if grouping {
        if a.bool_or("ungroup", false)? {
            crate::arrange::ungroup(&mut project.master.layers, &selected)?;
        } else {
            crate::arrange::group(&mut project.master.layers, &selected)?;
        }
    } else {
        let op = serde_json::from_value(json!(a.str("operation")?)).map_err(|e| e.to_string())?;
        let target = match a.opt_str("target")? {
            Some(_) if a.has("to_label") => return Err("Choose either target or to_label.".into()),
            Some(value) => serde_json::from_value(json!(value)).map_err(|e| e.to_string())?,
            None if a.bool_or("to_label", false)? => crate::arrange::Target::Label,
            None => crate::arrange::Target::Selection,
        };
        let variant = variant_index(&project, a.get("variant"))?;
        crate::arrange::arrange_project(
            &mut project,
            &selected,
            op,
            target,
            a.bool_or("optical", false)?,
            variant,
        )?;
        project.validate()?;
    }
    save(&project, &path)?;
    Ok(changed(&project, &path, 0, false, Map::new()))
}

pub fn layout_report(a: &Args, name: &str) -> Result<Output, String> {
    use crate::refine;
    if name == "measure_layout" {
        let (_, project) = a.design()?;
        let variant = a
            .get("variant")
            .map(|v| variant_index(&project, Some(v)))
            .transpose()?;
        return Ok(Output::json(
            json!({"variants":refine::measure_layout(&project,variant)?}),
        ));
    }
    let (path, project) = a.design()?;
    let margin = a
        .opt_u32("min_edge_dots")?
        .unwrap_or(refine::DEFAULT_CLEARANCE);
    if name == "check_layout" {
        return Ok(Output::json(
            json!({"issues":refine::check_layout(&project,margin)?}),
        ));
    }
    let profiles = saved_profiles(a, &project, &project.variants)?;
    let report = refine::refine_with_profiles(&project, margin, &profiles)?;
    let path = path.to_str().ok_or("The design path needs to be UTF-8.")?;
    let dots = report
        .dots
        .iter()
        .enumerate()
        .map(|(index, dot)| {
            let mut value = dot.to_json();
            value["variant"] = json!(index);
            value["name"] = json!(project.variants[index].name);
            value
        })
        .collect::<Vec<_>>();
    Ok(Output::json(
        json!({"issues":report.issues, "edits":report.edits.iter().map(|edit| { let mut call = edit.call(path); call["reason"] = json!(edit.reason); call["variant"] = json!(edit.variant); call["safe"] = json!(edit.safe); call }).collect::<Vec<_>>(), "dot_checks":dots}),
    ))
}

pub fn compose_line(a: &Args) -> Result<Output, String> {
    let (path, mut project) = a.design()?;
    let dpi = project.master.dpi;
    let parts = a
        .array("parts")?
        .iter()
        .map(|part| {
            let part = Args::of(object(part)?);
            part.only(&["field", "font_size_mm"])?;
            Ok(crate::rich_text::LinePart {
                field: part.str("field")?.to_owned(),
                font_size: super::convert::dots(part.f32("font_size_mm")?, dpi),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let layer = crate::Layer {
        name: a.opt_str("name")?.unwrap_or("Field line").into(),
        x: super::convert::dots(a.f32("x_mm")?, dpi),
        y: super::convert::dots(a.f32("y_mm")?, dpi),
        width: super::convert::dots(a.f32("width_mm")?, dpi),
        height: super::convert::dots(a.f32("height_mm")?, dpi),
        group: None,
        locked: false,
        hidden: false,
        rotation: 0.,
        kind: crate::rich_text::compose_line(&parts, a.opt_str("divider")?.unwrap_or("/"))?,
    };
    let index = project.master.layers.len();
    project.master.layers.push(layer);
    project.master.dynamic_fields = true;
    project.validate()?;
    save(&project, &path)?;
    let mut extra = Map::new();
    extra.insert("layer".into(), json!(index));
    Ok(changed(&project, &path, 0, false, extra))
}
