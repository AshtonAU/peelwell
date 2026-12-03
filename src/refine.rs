//! Measurements use half-open bounds in label coordinates. A layer is measured
//! before subsequent artwork covers it, using the same rotation and clipping as a proof.
pub use crate::raster::TextMetrics;
use crate::{
    Layer, LayerKind, Mask, Master, Project, Variant, arrange, dotcheck, fields::Context, raster,
};
use serde::Serialize;
use serde_json::{Value, json};

mod checks;
#[cfg(test)]
mod tests;

pub const DEFAULT_CLEARANCE: u32 = 2;
#[derive(Clone, Debug, Serialize)]
pub struct LayerMeasure {
    pub layer: usize,
    pub name: String,
    pub hidden: bool,
    /// Top-left, width and height, in the label coordinate system.
    pub ink_dots: Option<[u32; 4]>,
    pub ink_mm: Option<[f32; 4]>,
    pub text: Option<TextMetrics>,
    pub box_center: [f32; 2],
    pub visual_center: Option<[f32; 2]>,
    /// Clearances in dots, left, top, right, bottom.
    pub edge_gaps: Option<[f32; 4]>,
    pub frame_gaps: Option<[f32; 4]>,
    pub box_gaps: Option<[f32; 4]>,
    /// Ink already on the label beneath this layer's inverted glyphs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backing: Option<Backing>,
    /// How far an inverted box on a backing prints black past it, in dots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overhang_dots: Option<u32>,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Backing {
    pub clearance_dots: i32,
    /// Covered glyph dots by the index of the layer that last painted them.
    pub contributors: std::collections::BTreeMap<usize, u32>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Gap {
    pub layers: [usize; 2],
    pub horizontal: f32,
    pub vertical: f32,
    pub overlap_dots: u32,
    /// Complete rings of backing dots around the glyphs, or -1 when some spill outside.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backing_clearance_dots: Option<i32>,
}
#[derive(Clone, Debug, Serialize)]
pub struct VariantMeasure {
    pub variant: usize,
    pub name: String,
    pub layers: Vec<LayerMeasure>,
    pub gaps: Vec<Gap>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub kind: &'static str,
    pub variant: usize,
    pub layers: Vec<usize>,
    pub names: Vec<String>,
    pub actual_dots: Vec<f32>,
    pub advice: &'static str,
    pub fix: Option<Fix>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fix {
    Uniform(usize),
    FitText(usize),
    Center(Vec<usize>),
    Middle(Vec<usize>),
    Even { layers: Vec<usize>, vertical: bool },
    ClipToBacking(usize),
}
impl Fix {
    pub fn apply(&self, project: &mut Project) -> Result<(), String> {
        match self {
            Self::Uniform(i) | Self::FitText(i) | Self::ClipToBacking(i) => {
                let layer = project.master.layers.get_mut(*i).ok_or("Unknown layer.")?;
                if layer.locked {
                    return Err("Unlock the text layer first.".into());
                }
                let LayerKind::Text {
                    uniform_size,
                    wrap,
                    exact_fit,
                    clip_to_backing,
                    ..
                } = &mut layer.kind
                else {
                    return Err("Select a text layer.".into());
                };
                match self {
                    Self::FitText(_) => {
                        *wrap = crate::Wrap::Fit;
                        *exact_fit = true;
                    }
                    Self::ClipToBacking(_) => *clip_to_backing = true,
                    _ => *uniform_size = true,
                }
                Ok(())
            }
            Self::Center(ids) | Self::Middle(ids) => arrange::arrange_project(
                project,
                ids,
                if matches!(self, Self::Center(_)) {
                    arrange::Operation::Center
                } else {
                    arrange::Operation::Middle
                },
                arrange::Target::Label,
                false,
                0,
            ),
            Self::Even { layers, vertical } => arrange::arrange_project(
                project,
                layers,
                if *vertical {
                    arrange::Operation::Vertical
                } else {
                    arrange::Operation::Horizontal
                },
                arrange::Target::Selection,
                false,
                0,
            ),
        }
    }
    pub fn call(&self, path: &str) -> Value {
        match self {
            Self::Uniform(i) => {
                json!({"name":"update_layer","arguments":{"path":path,"layer":i,"uniform_size":true}})
            }
            Self::FitText(i) => {
                json!({"name":"update_layer","arguments":{"path":path,"layer":i,"wrap":"fit","exact_fit":true}})
            }
            Self::ClipToBacking(i) => {
                json!({"name":"update_layer","arguments":{"path":path,"layer":i,"clip_to_backing":true}})
            }
            Self::Center(ids) | Self::Middle(ids) => {
                json!({"name":"arrange_layers","arguments":{"path":path,"layers":ids,"operation":if matches!(self,Self::Center(_)){"center"}else{"middle"},"target":"label"}})
            }
            Self::Even { layers, vertical } => {
                json!({"name":"arrange_layers","arguments":{"path":path,"layers":layers,"operation":if *vertical{"vertical"}else{"horizontal"},"target":"selection"}})
            }
        }
    }
}
#[derive(Clone, Debug)]
pub struct Edit {
    pub variant: usize,
    pub reason: &'static str,
    pub safe: bool,
    pub name: &'static str,
    pub arguments: Value,
}
impl Edit {
    pub fn call(&self, path: &str) -> Value {
        let mut args = self.arguments.clone();
        args["path"] = json!(path);
        json!({"name":self.name,"arguments":args})
    }
}
pub struct Report {
    pub measurements: Vec<VariantMeasure>,
    pub issues: Vec<Issue>,
    pub dots: Vec<dotcheck::Report>,
    pub edits: Vec<Edit>,
}

fn edges([x, y, w, h]: [u32; 4]) -> [f32; 4] {
    [x as f32, y as f32, (x + w) as f32, (y + h) as f32]
}
fn center([l, t, r, b]: [f32; 4]) -> [f32; 2] {
    [(l + r) * 0.5, (t + b) * 0.5]
}
fn clearance(outer: [f32; 4], inner: [f32; 4]) -> [f32; 4] {
    [
        inner[0] - outer[0],
        inner[1] - outer[1],
        outer[2] - inner[2],
        outer[3] - inner[3],
    ]
}

/// The largest visible upright outline enclosing the label centre and at least
/// half of both label dimensions. Small boxes within the artwork are not frames.
fn frame(master: &Master) -> Option<(usize, [f32; 4])> {
    let (w, h) = master.size_dots().ok()?;
    let (w, h) = (w as f32, h as f32);
    master
        .layers
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let LayerKind::Shape {
                shape,
                filled: false,
                stroke,
                ..
            } = &l.kind
            else {
                return None;
            };
            if l.hidden
                || l.rotation.rem_euclid(180.) != 0.
                || shape != "rect"
                || l.width < w / 2.
                || l.height < h / 2.
            {
                return None;
            }
            let [x, y, r, b] = crate::layers::Placement::of(l).bounds();
            let s = stroke.round().max(1.);
            let inside = [x + s, y + s, r - s, b - s];
            (inside[0] < w / 2. && inside[1] < h / 2. && inside[2] > w / 2. && inside[3] > h / 2.)
                .then_some((i, inside, l.width * l.height))
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(i, b, _)| (i, b))
}
pub fn frame_bounds(master: &Master) -> Option<[f32; 4]> {
    frame(master).map(|(_, b)| b)
}

fn isolated(master: &Master) -> Master {
    let mut drawing = master.clone();
    drawing.imported = Some(Vec::new());
    drawing.layers.clear();
    drawing
}
fn draw(
    drawing: &mut Master,
    l: &Layer,
    v: &Variant,
    ctx: &Context,
) -> Result<(Mask, Option<String>), String> {
    drawing.layers.clear();
    let mut measured = l.clone();
    if let LayerKind::Text { invert, .. } = &mut measured.kind {
        // Positive glyphs have exactly the footprint of the holes in an inverted text box.
        *invert = false;
    }
    drawing.layers.push(measured);
    let (mask, issue) = raster::preview(drawing, v, ctx)?;
    Ok((mask, issue.map(|(_, e)| e)))
}
fn xywh(mask: &Mask) -> Option<[u32; 4]> {
    mask.ink_bounds()
        .map(|[l, t, r, b]| [l, t, r - l + 1, b - t + 1])
}
pub fn ink_bounds(
    project: &Project,
    variant: usize,
    layer: usize,
) -> Result<Option<[f32; 4]>, String> {
    let v = project.variants.get(variant).ok_or("Unknown variant.")?;
    let ctx = Context::now(v);
    let master = project.fitted_master(&ctx)?;
    let l = master.layers.get(layer).ok_or("Unknown layer.")?;
    let (mask, error) = draw(&mut isolated(&master), l, v, &ctx)?;
    if let Some(e) = error {
        return Err(e);
    }
    Ok(xywh(&mask).map(edges))
}

struct Crop {
    origin: [u32; 2],
    mask: Mask,
}
impl Crop {
    fn new(mask: &Mask, [x, y, w, h]: [u32; 4]) -> Self {
        let mut cropped = Mask::blank(w, h);
        for dy in 0..h {
            for dx in 0..w {
                if mask.ink(x + dx, y + dy) {
                    cropped.set(dx as i32, dy as i32, true)
                }
            }
        }
        Self {
            origin: [x, y],
            mask: cropped,
        }
    }
    fn overlap(&self, other: &Self) -> u32 {
        let mut count = 0;
        let [x, y] = self.origin;
        let [ox, oy] = other.origin;
        for row in y.max(oy)..(y + self.mask.height).min(oy + other.mask.height) {
            for col in x.max(ox)..(x + self.mask.width).min(ox + other.mask.width) {
                count += u32::from(
                    self.mask.ink(col - x, row - y) && other.mask.ink(col - ox, row - oy),
                );
            }
        }
        count
    }
}

/// Distance to the nearest clear dot, counting diagonal neighbours as adjacent. A
/// clear border represents paper beyond the label. The two scans propagate
/// distances from both halves of the neighbourhood, including rounded corners.
fn backing_distances(mask: &Mask) -> Vec<u16> {
    let stride = mask.width as usize + 2;
    let mut dist = vec![0u16; stride * (mask.height as usize + 2)];
    for y in 0..mask.height {
        for x in 0..mask.width {
            if mask.ink(x, y) {
                let i = (y as usize + 1) * stride + x as usize + 1;
                dist[i] = 1 + dist[i - 1]
                    .min(dist[i - stride - 1])
                    .min(dist[i - stride])
                    .min(dist[i - stride + 1]);
            }
        }
    }
    for y in (0..mask.height as usize).rev() {
        for x in (0..mask.width as usize).rev() {
            let i = (y + 1) * stride + x + 1;
            dist[i] = dist[i].min(
                1 + dist[i + 1]
                    .min(dist[i + stride - 1])
                    .min(dist[i + stride])
                    .min(dist[i + stride + 1]),
            );
        }
    }
    dist
}

fn measure_backing(ink: &Mask, owners: &[u16], glyphs: &Crop) -> Option<Backing> {
    let [left, top] = glyphs.origin;
    let glyph_dots = || {
        (0..glyphs.mask.height).flat_map(|y| {
            (0..glyphs.mask.width)
                .filter_map(move |x| glyphs.mask.ink(x, y).then_some((left + x, top + y)))
        })
    };
    let mut backed = false;
    let mut crossing = false;
    let mut contributors = std::collections::BTreeMap::new();
    for (x, y) in glyph_dots() {
        if ink.ink(x, y) {
            backed = true;
            let owner = owners[(y * ink.width + x) as usize];
            if owner != 0 && owner != raster::Trace::LOGO {
                *contributors.entry(usize::from(owner - 1)).or_default() += 1;
            }
        } else {
            crossing = true;
        }
    }
    if !backed {
        return None;
    }
    let clearance_dots = if crossing {
        -1
    } else {
        let distances = backing_distances(ink);
        let stride = ink.width as usize + 2;
        let nearest = glyph_dots()
            .map(|(x, y)| distances[(y as usize + 1) * stride + x as usize + 1])
            .min()
            .expect("at least one backed glyph dot");
        i32::from(nearest) - 1
    };
    Some(Backing {
        clearance_dots,
        contributors,
    })
}

fn measures_knockout(layer: &Layer) -> bool {
    matches!(layer.kind, LayerKind::Text { invert: true, .. })
}

fn pair_gaps(
    master: &Master,
    layers: &[LayerMeasure],
    crops: &[(usize, [f32; 4], Crop)],
) -> Vec<Gap> {
    let mut gaps = Vec::new();
    for (index, (b, bounds, crop)) in crops.iter().enumerate() {
        let knockout = measures_knockout(&master.layers[*b]);
        for (a, prior, lower) in &crops[..index] {
            let dx = (bounds[0] - prior[2]).max(prior[0] - bounds[2]);
            let dy = (bounds[1] - prior[3]).max(prior[1] - bounds[3]);
            let backing = layers[*b]
                .backing
                .as_ref()
                .and_then(|back| Some((*back.contributors.get(a)?, back.clearance_dots)));
            let overlap_dots = if knockout {
                backing.map_or(0, |(count, _)| count)
            } else if dx < 0. && dy < 0. {
                crop.overlap(lower)
            } else {
                0
            };
            gaps.push(Gap {
                layers: [*a, *b],
                horizontal: dx,
                vertical: dy,
                overlap_dots,
                backing_clearance_dots: backing.map(|(_, clearance)| clearance),
            });
        }
    }
    gaps
}

fn measure_variant(
    master: &Master,
    v: &Variant,
    ctx: &Context,
    variant: usize,
) -> Result<VariantMeasure, String> {
    let (w, h) = master.size_dots()?;
    let mut drawing = isolated(master);
    let label = [0., 0., w as f32, h as f32];
    let frame = frame(master);
    let mut layers = Vec::with_capacity(master.layers.len());
    let mut crops = Vec::new();
    for (i, l) in master.layers.iter().enumerate() {
        let (mask, error) = if l.hidden {
            (None, None)
        } else {
            let (mask, error) = draw(&mut drawing, l, v, ctx)?;
            (Some(mask), error)
        };
        let ink_dots = if error.is_none() {
            mask.as_ref().and_then(xywh)
        } else {
            None
        };
        let b = ink_dots.map(edges);
        if let (Some(b), Some(mask), Some(rect)) = (b, mask.as_ref(), ink_dots) {
            let crop = Crop::new(mask, rect);
            crops.push((i, b, crop));
        }
        let bb = crate::layers::Placement::of(l).bounds();
        let text = if error.is_some() || l.hidden {
            None
        } else {
            raster::text_metrics(l, v, master, ctx)?
        };
        let box_gaps = match &text {
            Some(metrics) => metrics.box_gaps.map(|gaps| gaps.map(|v| v as f32)),
            None => b.map(|ink| clearance(bb, ink)),
        };
        layers.push(LayerMeasure {
            layer: i,
            name: l.name.clone(),
            hidden: l.hidden,
            ink_dots,
            ink_mm: ink_dots.map(|b| b.map(|n| crate::units::dots_to_mm(n, master.dpi))),
            text,
            box_center: center(bb),
            visual_center: b.map(center),
            edge_gaps: b.map(|b| clearance(label, b)),
            frame_gaps: frame
                .filter(|(id, _)| *id != i)
                .and_then(|(_, f)| b.map(|b| clearance(f, b))),
            box_gaps,
            backing: None,
            overhang_dots: None,
            error,
        });
    }
    let mut knockouts = crops
        .iter()
        .filter(|(i, _, _)| measures_knockout(&master.layers[*i]))
        .peekable();
    if master
        .layers
        .iter()
        .any(|l| !l.hidden && measures_knockout(l))
    {
        let boxes = raster::visit_underlays(master, v, ctx, &mut |i, ink, owners| {
            if let Some((_, _, crop)) = knockouts.next_if(|(id, _, _)| *id == i) {
                layers[i].backing = measure_backing(ink, owners, crop);
            }
        })?;
        for (i, b) in boxes {
            // A box kept to its backing prints nothing past it.
            let kept = matches!(
                master.layers[i].kind,
                LayerKind::Text {
                    clip_to_backing: true,
                    ..
                }
            );
            if b.backed && b.outside > 0 && !kept {
                layers[i].overhang_dots = Some(b.overhang);
            }
        }
    }
    let gaps = pair_gaps(master, &layers, &crops);
    Ok(VariantMeasure {
        variant,
        name: v.name.clone(),
        layers,
        gaps,
    })
}

pub fn measure_layout(
    project: &Project,
    variant: Option<usize>,
) -> Result<Vec<VariantMeasure>, String> {
    let ctx = analysis_context(project)?;
    let master = project.fitted_master(&ctx)?;
    measure_at(&master, &project.variants, ctx, variant)
}

fn analysis_context(project: &Project) -> Result<Context, String> {
    project
        .variants
        .first()
        .map(Context::now)
        .ok_or_else(|| "The design has no variants.".into())
}
fn measure_at(
    master: &Master,
    variants: &[Variant],
    ctx: Context,
    variant: Option<usize>,
) -> Result<Vec<VariantMeasure>, String> {
    let range = if let Some(i) = variant {
        if i >= variants.len() {
            return Err("Unknown variant.".into());
        }
        i..i + 1
    } else {
        0..variants.len()
    };
    let n = master.layers.iter().filter(|l| !l.hidden).count();
    if n * n.saturating_sub(1) / 2 * range.len() > 1_000_000 {
        return Err("This report exceeds one million layer pairs. Measure one variant or hide unrelated layers.".into());
    }
    range
        .map(|i| {
            let v = &variants[i];
            measure_variant(
                master,
                v,
                &Context {
                    number: v.counter.start,
                    ..ctx
                },
                i,
            )
        })
        .collect()
}

pub fn check_layout(project: &Project, min_edge: u32) -> Result<Vec<Issue>, String> {
    Ok(checks::issues(
        project,
        &measure_layout(project, None)?,
        min_edge,
    ))
}
pub fn refine_design(project: &Project, min_edge: u32) -> Result<Report, String> {
    refine_with_profiles(project, min_edge, &[])
}
pub fn refine_with_profiles(
    project: &Project,
    min_edge: u32,
    profiles: &[crate::profiles::MediaProfile],
) -> Result<Report, String> {
    let ctx = analysis_context(project)?;
    let master = project.fitted_master(&ctx)?;
    let measurements = measure_at(&master, &project.variants, ctx, None)?;
    let issues = checks::issues(project, &measurements, min_edge);
    let dots = project
        .variants
        .iter()
        .enumerate()
        .map(|(i, v)| {
            dotcheck::check_with_profile(
                &master,
                v,
                &Context {
                    number: v.counter.start,
                    ..ctx
                },
                profiles
                    .iter()
                    .find(|p| p.quality_for(project, i).is_some()),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let edits = checks::edits(project, &issues, &dots, min_edge);
    Ok(Report {
        measurements,
        issues,
        dots,
        edits,
    })
}
