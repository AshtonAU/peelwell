//! The density chart, made exactly as the window's Calibrate ▸ Density chart makes it.
use super::args::{Args, layer_index, variant_index};
use super::{EDIT, Output, design, layer, path, tool, variant};
use crate::LayerKind;
use serde_json::{Value, json};

pub(super) fn schemas() -> Vec<Value> {
    vec![tool(
        "create_density_chart",
        "Create a density chart",
        "Save a separate density chart for this design's printer, label and the chosen variant's stock and ribbon: one single-copy variant per density the printer supports (for example D1–D5), each printed in Best mode at its own density. Optionally use one of the design's reversed (inverted) text layers as the specimen, as the window does when that layer is selected. Creates a design only; nothing is printed.",
        json!({"path":path(),"to":path(),"variant":variant(),"layer":layer()}),
        &["path", "to"],
        EDIT,
    )]
}

pub(super) fn call(_: &str, a: &Args) -> Result<Output, String> {
    let (_, source) = a.design()?;
    let to = a.design_path("to")?;
    let variant = variant_index(&source, a.get("variant"))?;
    let layer = match a.get("layer") {
        None => None,
        Some(value) => {
            let index = layer_index(&source, Some(value))?;
            if !matches!(
                source.master.layers[index].kind,
                LayerKind::Text { invert: true, .. }
            ) {
                return Err("Choose a reversed (inverted) text layer as the specimen, or leave layer out for the standard specimens.".into());
            }
            Some(index)
        }
    };
    let chart =
        crate::calibration::density_sweep(&source, variant, layer, crate::PrintMode::Quality)?;
    design::save(&chart, &to)?;
    Ok(Output::json(json!({
        "saved": to,
        "title": chart.title,
        "variants": chart.variants.iter().map(|v| json!({
            "name": v.name,
            "density": v.calibration.as_ref().map(|c| c.density),
        })).collect::<Vec<_>>(),
        "next": "Approve the chart's variants and print them from Press, then record the best density with save_media_profile.",
    })))
}
