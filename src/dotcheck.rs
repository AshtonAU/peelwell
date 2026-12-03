//! The dot check: print-quality problems in a proof's 1-bit dots that only show dot by dot,
//! found before anyone approves it.
//!
//! It reads the composed dots with a map of which layer drew each one, and finds:
//!
//! - **specks**, loose islands of ink a few dots across;
//! - **pinholes**, islands of paper a few dots across inside ink;
//! - **hairline gaps**, paper one dot wide between ink, which ink spread tends to close;
//! - **hairline strokes**, ink one dot wide, which can print faintly or drop out;
//! - **closed counters**, holes in letters that the type has but its dots lost. Each text
//!   layer is drawn again four times finer and compared with its printed dots.
//!
//! The sustained length scales with the printer's resolution. Code size and quiet zones
//! have separate advisories. Dithered pictures are exempt from speck and stroke checks.
//! Text keeps intended small marks such as full stops. Findings of the same kind in a
//! layer can be grouped. Nothing here blocks approval.

mod barcodes;
pub use barcodes::{CodeFinding, CodeWarning};
mod measured;
pub use measured::{Axis, Feature};

use serde_json::{Value, json};

use crate::raster::{self, GlyphBox, Mask, Trace};
use crate::{Dither, LayerKind, Master, Variant, fields::Context};

/// How many times finer than its dots a text layer is drawn to find the counters it should
/// have.
const REFERENCE_SCALE: u32 = 4;
/// More findings than this of one kind in one layer are reported as one group.
const GROUP_AFTER: usize = 3;
/// The places kept for a grouped finding; its count holds them all.
const MAX_SPOTS: usize = 24;

/// What kind of problem a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A hole in a letter that its dots filled in.
    ClosedCounter,
    /// A loose island of ink a few dots across.
    Speck,
    /// An island of paper a few dots across, enclosed by ink.
    Pinhole,
    /// Paper one dot wide between ink, which ink spread tends to close.
    HairlineGap,
    /// Ink one dot wide, which can print faintly or drop out.
    HairlineStroke,
    Measured(Feature),
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::ClosedCounter,
        Kind::Speck,
        Kind::Pinhole,
        Kind::HairlineGap,
        Kind::HairlineStroke,
    ];

    /// The name files and the agent tools use.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Measured(_) => "measured_width",
            Kind::ClosedCounter => "closed_counter",
            Kind::Speck => "speck",
            Kind::Pinhole => "pinhole",
            Kind::HairlineGap => "hairline_gap",
            Kind::HairlineStroke => "hairline_stroke",
        }
    }

    /// What to do about it, in English for agents. `in_text` when type drew it.
    pub fn advice(self, in_text: bool) -> &'static str {
        match (self, in_text) {
            (Kind::Measured(_), _) => "Compare this feature against the measured material sample.",
            (Kind::ClosedCounter, _) => {
                "Use a larger type size, a lighter weight, an upright face or more letter spacing."
            }
            (Kind::Speck, true) => {
                "Strokes this thin break apart: use a larger size, a heavier weight or a sturdier face."
            }
            (Kind::Speck, false) => "Remove it from the artwork, or lower the picture's threshold.",
            (Kind::Pinhole, true) => {
                "A counter this small fills in as ink spreads: use a larger size or a lighter weight."
            }
            (Kind::Pinhole, false) => "Fill it in the artwork, or raise the picture's threshold.",
            (Kind::HairlineGap, true) => {
                "Strokes this close may run together: add letter spacing or use a larger size."
            }
            (Kind::HairlineGap, false) => {
                "Open the gap to two dots or more, or close it, so ink spread can't fill it unevenly."
            }
            (Kind::HairlineStroke, true) => {
                "Use a heavier weight or a larger size if it must print reliably."
            }
            (Kind::HairlineStroke, false) => {
                "Thicken the stroke to two dots or more if it must print reliably."
            }
        }
    }
}

/// How much a finding matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// Likely to show on the printed label.
    Warning,
    /// Worth a look; often fine.
    Info,
}

impl Severity {
    pub fn key(self) -> &'static str {
        match self {
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// A character in a text layer, counted from 0 through the layer's text after its fields are
/// filled in. Line breaks count as one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Character {
    pub index: usize,
    pub ch: char,
}

/// One place on the label: its box in dots, `[x, y, width, height]` from the top-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub bounds: [u32; 4],
    /// The letter a closed counter belongs to, when it can be traced.
    pub character: Option<Character>,
}

/// One problem, or a group of the same problem in one layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub profile: Option<String>,
    pub kind: Kind,
    pub severity: Severity,
    /// The layer that drew it; `None` for the built-in layout.
    pub layer: Option<usize>,
    pub layer_name: String,
    /// Type drew it: a text layer, a table or the built-in layout's lines.
    pub in_text: bool,
    /// How many places it covers: 1, or more for a group.
    pub count: usize,
    /// Every place together, `[x, y, width, height]` in dots.
    pub bounds: [u32; 4],
    /// The places, in reading order; at most 24 for a group.
    pub spots: Vec<Spot>,
}

impl Finding {
    /// What's wrong, in one English sentence for agents and logs.
    pub fn describe(&self) -> String {
        let n = self.count;
        match (self.kind, n) {
            (Kind::Measured(f), _) => format!(
                "{} {} at most {} dots wide, below {} dots on {}.",
                f.axis.key(),
                f.polarity(),
                f.width,
                f.minimum,
                self.profile.as_deref().unwrap_or_default()
            ),
            (Kind::ClosedCounter, 1) => match self.spots[0].character {
                Some(c) => format!(
                    "The counter of \"{}\" (character {}) doesn't survive in the dots.",
                    c.ch,
                    c.index + 1
                ),
                None => "A letter's counter doesn't survive in the dots.".into(),
            },
            (Kind::ClosedCounter, _) => {
                format!("{n} letters' counters don't survive in the dots.")
            }
            (Kind::Speck, 1) if self.in_text => "A stroke breaks off into a speck.".into(),
            (Kind::Speck, _) if self.in_text => format!("Strokes break off into {n} specks."),
            (Kind::Speck, 1) => "A loose speck of ink.".into(),
            (Kind::Speck, _) => format!("{n} loose specks of ink."),
            (Kind::Pinhole, 1) => "A pinhole in solid ink.".into(),
            (Kind::Pinhole, _) => format!("{n} pinholes in solid ink."),
            (Kind::HairlineGap, 1) => "A one-dot gap that ink spread may close.".into(),
            (Kind::HairlineGap, _) => format!("{n} one-dot gaps that ink spread may close."),
            (Kind::HairlineStroke, 1) => "A one-dot stroke that may print faintly.".into(),
            (Kind::HairlineStroke, _) => format!("{n} one-dot strokes that may print faintly."),
        }
    }
}

/// Everything the dot check found on one proof.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub barcodes: Vec<CodeFinding>,
    pub dpi: u16,
    /// Warnings first, then notes; each in reading order.
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }

    /// Findings that are worth a look but often fine.
    pub fn notes(&self) -> usize {
        self.count(Severity::Info)
    }

    /// Barcode sizing and clear-space advice, counted apart from the dot findings.
    pub fn advisories(&self) -> usize {
        self.barcodes.len()
    }

    /// Nothing found at all: no warnings, notes or barcode advisories.
    pub fn is_clear(&self) -> bool {
        self.findings.is_empty() && self.barcodes.is_empty()
    }

    fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    /// A short English summary, such as "2 warnings, 1 note" or "No problems found".
    pub fn summary(&self) -> String {
        if self.is_clear() {
            return "No problems found".into();
        }
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        [
            (self.warnings(), "warning", "warnings"),
            (self.notes(), "note", "notes"),
            (self.advisories(), "barcode advisory", "barcode advisories"),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| plural(n, one, many))
        .collect::<Vec<_>>()
        .join(", ")
    }

    /// The findings as JSON for agents, with every place in dots and in millimetres.
    pub fn to_json(&self) -> Value {
        let mm = |dots: u32| crate::units::mm_hundredths(f64::from(dots), self.dpi.max(1));
        let place = |[x, y, w, h]: [u32; 4]| {
            json!({
                "x_dots": x, "y_dots": y, "width_dots": w, "height_dots": h,
                "x_mm": mm(x), "y_mm": mm(y), "width_mm": mm(w), "height_mm": mm(h),
            })
        };
        let findings: Vec<Value> = self
            .findings
            .iter()
            .map(|f| {
                let mut value = json!({
                    "kind": f.kind.key(),
                    "severity": f.severity.key(),
                    "layer": f.layer,
                    "layer_name": f.layer_name,
                    "message": f.describe(),
                    "advice": f.kind.advice(f.in_text),
                    "count": f.count,
                    "bounds": place(f.bounds),
                    "spots": f.spots.iter().map(|s| {
                        let mut spot = place(s.bounds);
                        if let Some(c) = s.character {
                            spot["character"] = json!(c.ch.to_string());
                            spot["character_index"] = json!(c.index);
                        }
                        spot
                    }).collect::<Vec<_>>(),
                });
                if let Kind::Measured(m) = f.kind {
                    value["axis"] = json!(m.axis.key());
                    value["polarity"] = json!(m.polarity());
                    value["width_dots"] = json!(m.width);
                    value["minimum_dots"] = json!(m.minimum);
                    value["profile"] = json!(f.profile);
                }
                value
            })
            .collect();
        json!({
            "dpi": self.dpi,
            "barcode_advice": self.barcodes,
            "summary": self.summary(),
            "warnings": self.warnings(),
            "notes": self.notes(),
            "advisories": self.advisories(),
            "findings": findings,
        })
    }
}

/// Finds the problems in `variant`'s editing proof, filled in from `ctx`. The dots checked
/// are exactly the editing preview's.
pub fn check(master: &Master, variant: &Variant, ctx: &Context) -> Result<Report, String> {
    check_with_profile(master, variant, ctx, None)
}

pub fn check_with_profile(
    master: &Master,
    variant: &Variant,
    ctx: &Context,
    profile: Option<&crate::profiles::MediaProfile>,
) -> Result<Report, String> {
    let (mask, trace) = raster::traced(master, variant, ctx)?;
    let barcodes = barcodes::inspect(master, &mask, &trace.codes);
    let drawn = Drawn::from_trace(master, variant, ctx, trace);
    let mut report = analyse(&mask, &drawn);
    report.barcodes = barcodes;
    if let Some(profile) = profile
        && let Some(reading) = &profile.measurement
    {
        let direction = master
            .printer_model()
            .map_or(crate::printers::Direction::Top, |m| m.direction);
        let raw = measured::features(
            &mask,
            &drawn,
            [reading.x_ink, reading.x_gap, reading.y_ink, reading.y_gap],
            direction,
        );
        let mut measured = group(raw, &drawn, mask.dpi);
        let label = profile.reading_label(profile.stock.name(), profile.ribbon.name());
        for f in &mut measured.findings {
            f.profile = Some(label.clone());
        }
        measured.findings.append(&mut report.findings);
        report.findings = measured.findings;
    }
    Ok(report)
}

/// The sizes that count as small at a resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The most dots a speck or pinhole has: 4 at 203 dpi, growing with the dot's area.
    pub island: usize,
    /// The fewest dots a hairline runs: 3 at 203 dpi, growing with the dot's size.
    pub run: usize,
}

impl Limits {
    pub fn at(dpi: u16) -> Limits {
        let r = f32::from(dpi.max(1)) / 203.;
        Limits {
            island: (4. * r * r).round().max(1.) as usize,
            run: (3. * r).round().max(3.) as usize,
        }
    }
}

/// What part a drawing plays, which decides what counts as a problem in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// Shapes, drawings and pictures made with a threshold: any stray dot is a problem.
    Artwork,
    /// Type, where small marks and tight spacing are often intended.
    Text,
    /// Codes, which are decoded from their dots before printing instead.
    Code,
    /// Dithered pictures, made of scattered dots on purpose.
    Dithered,
}

use crate::layers::Placement;

/// The dots covering `[left, top, right, bottom]` (inclusive) after `map`, clamped to
/// `limit` (width, height).
fn mapped_box(
    [l, t, r, b]: [u32; 4],
    map: impl Fn([f32; 2]) -> [f32; 2],
    [w, h]: [u32; 2],
) -> [u32; 4] {
    let corners = [
        [l as f32, t as f32],
        [r as f32 + 1., t as f32],
        [l as f32, b as f32 + 1.],
        [r as f32 + 1., b as f32 + 1.],
    ]
    .map(map);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for [x, y] in corners {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    // A hair of tolerance keeps an unturned box from growing by a dot through rounding.
    let clamp = |v: f32, max: u32| v.clamp(0., max.saturating_sub(1) as f32) as u32;
    [
        clamp((x0 + 0.01).floor(), w),
        clamp((y0 + 0.01).floor(), h),
        clamp((x1 - 0.01).ceil() - 1., w),
        clamp((y1 - 0.01).ceil() - 1., h),
    ]
}

/// Who drew a dot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Source {
    pub layer: Option<usize>,
    pub name: String,
    pub role: Role,
    pub placement: Option<Placement>,
}

/// A text layer's printed box beside a finer drawing of the same box.
pub(crate) struct TextReference {
    pub layer: usize,
    pub printed: Mask,
    pub reference: Mask,
    pub scale: u32,
    /// Letters are ink; false for inverted text, whose letters are paper.
    pub letters_ink: bool,
    pub glyphs: Vec<GlyphBox>,
}

/// What drew a proof's dots.
pub(crate) struct Drawn {
    /// For each dot: 0 for `base`, [`Trace::LOGO`] for `logo`, otherwise the index into
    /// `layers` plus one.
    pub owners: Vec<u16>,
    pub base: Source,
    pub logo: Source,
    pub layers: Vec<Source>,
    pub texts: Vec<TextReference>,
}

impl Drawn {
    /// Every dot drawn by one piece of artwork called `name`, for checking a bare mask.
    #[cfg(test)]
    pub fn plain(mask: &Mask, name: &str, role: Role) -> Drawn {
        let source = Source {
            layer: None,
            name: name.into(),
            role,
            placement: None,
        };
        Drawn {
            owners: vec![0; (mask.width * mask.height) as usize],
            base: source.clone(),
            logo: source,
            layers: Vec::new(),
            texts: Vec::new(),
        }
    }

    fn from_trace(master: &Master, variant: &Variant, ctx: &Context, trace: Trace) -> Drawn {
        let dithered = |source: Option<&crate::ImageSource>| {
            source.is_some_and(|s| s.adjust.dither != Dither::Threshold)
        };
        let layers: Vec<Source> = master
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| Source {
                layer: Some(index),
                name: layer.name.clone(),
                role: match &layer.kind {
                    LayerKind::Code { .. } => Role::Code,
                    LayerKind::Text { .. } | LayerKind::Table { .. } => Role::Text,
                    LayerKind::Image { source, .. } if dithered(source.as_ref()) => Role::Dithered,
                    _ => Role::Artwork,
                },
                placement: Some(Placement::of(layer)),
            })
            .collect();
        let mut texts = Vec::new();
        for (index, printed) in trace.texts {
            let layer = &master.layers[index];
            let LayerKind::Text { invert, .. } = &layer.kind else {
                continue;
            };
            if printed.ink_bounds().is_none() && !invert {
                continue;
            }
            let size = [printed.width, printed.height];
            let pixels = u64::from(printed.width) * u64::from(printed.height);
            let scale = (2..=REFERENCE_SCALE)
                .rev()
                .find(|s| pixels * u64::from(*s).pow(2) <= u64::from(crate::units::MAX_DOTS));
            let Some(scale) = scale else { continue };
            // A layer that can't be drawn finer keeps its other checks.
            let Ok(reference) = raster::reference(&layer.kind, variant, master, ctx, size, scale)
            else {
                continue;
            };
            texts.push(TextReference {
                layer: index,
                glyphs: raster::glyph_boxes(&layer.kind, variant, master, ctx, size),
                printed,
                reference,
                scale,
                letters_ink: !invert,
            });
        }
        let built_in = master.built_in_layout();
        Drawn {
            owners: trace.owners,
            base: Source {
                layer: None,
                name: if built_in { "Built-in layout" } else { "Label" }.into(),
                role: Role::Text,
                placement: None,
            },
            logo: Source {
                layer: None,
                name: "Built-in layout logo".into(),
                role: if dithered(master.logo_source.as_ref()) {
                    Role::Dithered
                } else {
                    Role::Artwork
                },
                placement: None,
            },
            layers,
            texts,
        }
    }

    fn source(&self, owner: u16) -> &Source {
        match owner {
            0 => &self.base,
            Trace::LOGO => &self.logo,
            n => self.layers.get(usize::from(n) - 1).unwrap_or(&self.base),
        }
    }
}

/// A connected piece of one colour.
pub(crate) struct Piece {
    /// Its dots, as indices into the grid; only the first `keep` were recorded.
    pub(crate) dots: Vec<usize>,
    size: usize,
    /// `[left, top, right, bottom]`, inclusive.
    pub(crate) bounds: [u32; 4],
    /// Reaches the grid's edge.
    edge: bool,
}

/// The pieces of `colour` in a `w` × `h` grid, joined across corners when `diagonal`. Only
/// the first `keep` dots of each piece are recorded.
pub(crate) fn pieces(
    cells: &[bool],
    [w, h]: [usize; 2],
    colour: bool,
    diagonal: bool,
    keep: usize,
) -> Vec<Piece> {
    let mut seen = vec![false; cells.len()];
    let mut found = Vec::new();
    let mut stack = Vec::new();
    for start in 0..cells.len() {
        if cells[start] != colour || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut piece = Piece {
            dots: Vec::new(),
            size: 0,
            bounds: [u32::MAX, u32::MAX, 0, 0],
            edge: false,
        };
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            piece.size += 1;
            if piece.dots.len() < keep {
                piece.dots.push(i);
            }
            let b = &mut piece.bounds;
            b[0] = b[0].min(x as u32);
            b[1] = b[1].min(y as u32);
            b[2] = b[2].max(x as u32);
            b[3] = b[3].max(y as u32);
            piece.edge |= x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            let mut visit = |n: usize| {
                if cells[n] == colour && !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            };
            let (left, right, up, down) = (x > 0, x + 1 < w, y > 0, y + 1 < h);
            if left {
                visit(i - 1);
            }
            if right {
                visit(i + 1);
            }
            if up {
                visit(i - w);
            }
            if down {
                visit(i + w);
            }
            if diagonal {
                if left && up {
                    visit(i - w - 1);
                }
                if right && up {
                    visit(i - w + 1);
                }
                if left && down {
                    visit(i + w - 1);
                }
                if right && down {
                    visit(i + w + 1);
                }
            }
        }
        found.push(piece);
    }
    found
}

/// Connected strokes and enclosed counters on a printer grid. Diagonally touching ink
/// belongs to one stroke; counters close only across edge-connected paper.
pub(crate) fn glyph_topology(cells: &[bool], size: [usize; 2]) -> (usize, usize) {
    let strokes = pieces(cells, size, true, true, 0).len();
    let counters = pieces(cells, size, false, false, 0)
        .into_iter()
        .filter(|p| !p.edge)
        .count();
    (strokes, counters)
}

/// Every original island is checked individually: a different island can split as one disappears.
pub(crate) fn spread_losses(before: &Mask, after: &Mask) -> (bool, Option<[u32; 2]>) {
    let size = [before.width as usize, before.height as usize];
    let original = unpack(before);
    let changed = unpack(after);
    let merged =
        pieces(&changed, size, true, true, 0).len() < pieces(&original, size, true, true, 0).len();
    let lost = pieces(&original, size, false, false, usize::MAX)
        .into_iter()
        .find(|piece| !piece.edge && piece.dots.iter().all(|&i| changed[i]))
        .map(|piece| {
            [
                (piece.bounds[0] + piece.bounds[2]) / 2,
                (piece.bounds[1] + piece.bounds[3]) / 2,
            ]
        });
    (merged, lost)
}

pub(crate) fn unpack(mask: &Mask) -> Vec<bool> {
    let mut cells = Vec::with_capacity((mask.width * mask.height) as usize);
    for y in 0..mask.height {
        for x in 0..mask.width {
            cells.push(mask.ink(x, y));
        }
    }
    cells
}

/// One problem before grouping. `bounds` is `[left, top, right, bottom]`, inclusive.
struct Raw {
    kind: Kind,
    severity: Severity,
    owner: u16,
    bounds: [u32; 4],
    character: Option<Character>,
}

/// The owner most of `dots` have.
fn majority(owners: &[u16], dots: impl Iterator<Item = usize>) -> u16 {
    let mut counts: Vec<(u16, usize)> = Vec::new();
    for i in dots {
        match counts.iter_mut().find(|(o, _)| *o == owners[i]) {
            Some((_, n)) => *n += 1,
            None => counts.push((owners[i], 1)),
        }
    }
    // Ties go to the layer drawn last, which is the one on top.
    counts
        .into_iter()
        .max_by_key(|&(o, n)| (n, o))
        .map_or(0, |(o, _)| o)
}

/// Checks `mask`, drawn as `drawn` says.
pub(crate) fn analyse(mask: &Mask, drawn: &Drawn) -> Report {
    let limits = Limits::at(mask.dpi);
    let (w, h) = (mask.width as usize, mask.height as usize);
    let ink = unpack(mask);
    let mut raw = Vec::new();

    // Paper that ink encloses, and the owner of the ink around it.
    let paper_owner = |dots: &[usize]| {
        let around = dots.iter().flat_map(|&i| {
            let (x, y) = (i % w, i / w);
            [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then(|| i + 1),
                (y > 0).then(|| i - w),
                (y + 1 < h).then(|| i + w),
            ]
            .into_iter()
            .flatten()
            .filter(|&n| ink[n])
        });
        let own = dots.iter().copied().filter(|&i| drawn.owners[i] != 0);
        majority(&drawn.owners, around.chain(own))
    };

    let mut in_pinhole = vec![false; ink.len()];
    for piece in pieces(&ink, [w, h], false, false, limits.island + 1) {
        if piece.edge || piece.size > limits.island {
            continue;
        }
        for &i in &piece.dots {
            in_pinhole[i] = true;
        }
        let owner = paper_owner(&piece.dots);
        let severity = match drawn.source(owner).role {
            Role::Artwork => Severity::Warning,
            Role::Text => Severity::Info,
            Role::Code | Role::Dithered => continue,
        };
        raw.push(Raw {
            kind: Kind::Pinhole,
            severity,
            owner,
            bounds: piece.bounds,
            character: None,
        });
    }

    let mut in_speck = vec![false; ink.len()];
    for piece in pieces(&ink, [w, h], true, true, limits.island + 1) {
        if piece.size > limits.island {
            continue;
        }
        for &i in &piece.dots {
            in_speck[i] = true;
        }
        let owner = majority(&drawn.owners, piece.dots.iter().copied());
        let source = drawn.source(owner);
        match source.role {
            Role::Artwork => {}
            // Type's own small marks, such as full stops, are meant; a speck the finer
            // drawing doesn't explain is a stroke that broke apart.
            Role::Text if !intended_mark(drawn, source, piece.bounds) => {}
            _ => continue,
        }
        raw.push(Raw {
            kind: Kind::Speck,
            severity: Severity::Warning,
            owner,
            bounds: piece.bounds,
            character: None,
        });
    }

    // Hairlines: a dot whose neighbours on both sides, across or down, are the other colour.
    let mut gaps = vec![false; ink.len()];
    let mut strokes = vec![false; ink.len()];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let at = |dx: isize, dy: isize| {
                let (nx, ny) = (x as isize + dx, y as isize + dy);
                nx >= 0
                    && ny >= 0
                    && (nx as usize) < w
                    && (ny as usize) < h
                    && ink[ny as usize * w + nx as usize]
            };
            let (l, r, u, d) = (at(-1, 0), at(1, 0), at(0, -1), at(0, 1));
            if ink[i] {
                strokes[i] = !in_speck[i] && ((!l && !r) || (!u && !d));
            } else {
                gaps[i] = !in_pinhole[i] && ((l && r) || (u && d));
            }
        }
    }
    for (marks, kind) in [(&gaps, Kind::HairlineGap), (&strokes, Kind::HairlineStroke)] {
        for piece in pieces(marks, [w, h], true, true, usize::MAX) {
            let [l, t, r, b] = piece.bounds;
            if piece.size < limits.run
                || ((r - l) as usize + 1).max((b - t) as usize + 1) < limits.run
            {
                continue;
            }
            let owner = if kind == Kind::HairlineGap {
                paper_owner(&piece.dots)
            } else {
                majority(&drawn.owners, piece.dots.iter().copied())
            };
            let severity = match (kind, drawn.source(owner).role) {
                (_, Role::Code | Role::Dithered) => continue,
                (Kind::HairlineGap, Role::Artwork) => Severity::Warning,
                _ => Severity::Info,
            };
            raw.push(Raw {
                kind,
                severity,
                owner,
                bounds: piece.bounds,
                character: None,
            });
        }
    }

    for text in &drawn.texts {
        closed_counters(text, drawn, [mask.width, mask.height], &mut raw);
    }

    group(raw, drawn, mask.dpi)
}

/// Whether a speck at `bounds` on the label is one of the type's own small marks: the finer
/// drawing has a mark there that stays within a dot of it.
fn intended_mark(drawn: &Drawn, source: &Source, bounds: [u32; 4]) -> bool {
    let (Some(layer), Some(placement)) = (source.layer, source.placement) else {
        // The built-in layout's lines and tables have no finer drawing: trust their marks.
        return true;
    };
    let Some(text) = drawn.texts.iter().find(|t| t.layer == layer) else {
        return true;
    };
    let local = mapped_box(
        bounds,
        |p| placement.to_local(p),
        [text.printed.width, text.printed.height],
    );
    let k = text.scale;
    let fine = &text.reference;
    let [l, t, r, b] = local.map(|v| v * k);
    let (r, b) = (r + k - 1, b + k - 1);
    // The finer drawing may stray a dot beyond the speck.
    let [el, et] = [l.saturating_sub(k), t.saturating_sub(k)];
    let [er, eb] = [(r + k).min(fine.width - 1), (b + k).min(fine.height - 1)];
    let ew = (er - el + 1) as usize;
    let mut seen = vec![false; ew * (eb - et + 1) as usize];
    let slot = |x: u32, y: u32| (y - et) as usize * ew + (x - el) as usize;
    for y in t..=b.min(fine.height - 1) {
        for x in l..=r.min(fine.width - 1) {
            if !fine.ink(x, y) || seen[slot(x, y)] {
                continue;
            }
            let mut escaped = false;
            let mut stack = vec![(x, y)];
            seen[slot(x, y)] = true;
            while let Some((cx, cy)) = stack.pop() {
                for dy in -1i64..=1 {
                    for dx in -1i64..=1 {
                        let (nx, ny) = (i64::from(cx) + dx, i64::from(cy) + dy);
                        if nx < 0
                            || ny < 0
                            || nx >= i64::from(fine.width)
                            || ny >= i64::from(fine.height)
                        {
                            continue;
                        }
                        let (nx, ny) = (nx as u32, ny as u32);
                        if !fine.ink(nx, ny) {
                            continue;
                        }
                        if nx < el || ny < et || nx > er || ny > eb {
                            escaped = true;
                            continue;
                        }
                        if !seen[slot(nx, ny)] {
                            seen[slot(nx, ny)] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            if !escaped {
                return true;
            }
        }
    }
    false
}

/// Counters the finer drawing of a text layer has and its printed dots lost.
fn closed_counters(text: &TextReference, drawn: &Drawn, label: [u32; 2], raw: &mut Vec<Raw>) {
    let Some(source) = drawn.layers.get(text.layer) else {
        return;
    };
    let Some(placement) = source.placement else {
        return;
    };
    let k = text.scale;
    let (fw, fh) = (
        text.reference.width as usize,
        text.reference.height as usize,
    );
    let (pw, ph) = (text.printed.width as usize, text.printed.height as usize);
    let hole = !text.letters_ink;
    // Holes smaller than half a dot are the finer drawing's own grain, not counters.
    let least = (k * k / 2) as usize;
    let fine: Vec<Piece> = pieces(&unpack(&text.reference), [fw, fh], hole, false, usize::MAX)
        .into_iter()
        .filter(|p| !p.edge && p.size >= least)
        .collect();
    if fine.is_empty() {
        return;
    }
    let mut printed_holes = vec![false; pw * ph];
    for piece in pieces(&unpack(&text.printed), [pw, ph], hole, false, usize::MAX) {
        if !piece.edge {
            for i in piece.dots {
                printed_holes[i] = true;
            }
        }
    }
    let mut lost: Vec<([u32; 4], Option<GlyphBox>)> = Vec::new();
    for piece in fine {
        let [l, t, r, b] = piece.bounds.map(|v| v / k);
        let survives = (t.saturating_sub(1)..=(b + 1).min(ph as u32 - 1)).any(|y| {
            (l.saturating_sub(1)..=(r + 1).min(pw as u32 - 1))
                .any(|x| printed_holes[y as usize * pw + x as usize])
        });
        if survives {
            continue;
        }
        let (sx, sy) = piece.dots.iter().fold((0., 0.), |(sx, sy), &i| {
            (sx + (i % fw) as f32, sy + (i / fw) as f32)
        });
        let n = piece.dots.len() as f32;
        let centre = [(sx / n + 0.5) / k as f32, (sy / n + 0.5) / k as f32];
        let glyph = glyph_at(&text.glyphs, centre);
        // One finding per letter, however many counters it lost.
        match lost
            .iter_mut()
            .find(|(_, g)| g.is_some() && g.map(|g| g.index) == glyph.map(|g| g.index))
        {
            Some((bounds, _)) => {
                *bounds = [
                    bounds[0].min(l),
                    bounds[1].min(t),
                    bounds[2].max(r),
                    bounds[3].max(b),
                ]
            }
            None => lost.push(([l, t, r, b], glyph)),
        }
    }
    for (bounds, glyph) in lost {
        raw.push(Raw {
            kind: Kind::ClosedCounter,
            severity: Severity::Warning,
            owner: (text.layer + 1) as u16,
            bounds: mapped_box(bounds, |p| placement.to_label(p), label),
            character: glyph.map(|g| Character {
                index: g.index,
                ch: g.ch,
            }),
        });
    }
}

/// The glyph whose ink box holds `point`, or the nearest within a dot.
fn glyph_at(glyphs: &[GlyphBox], [x, y]: [f32; 2]) -> Option<GlyphBox> {
    let distance = |g: &GlyphBox| {
        let [l, t, r, b] = g.bounds.map(|v| v as f32);
        let dx = (l - x).max(x - (r + 1.)).max(0.);
        let dy = (t - y).max(y - (b + 1.)).max(0.);
        let centre = [(l + r + 1.) / 2., (t + b + 1.) / 2.];
        (dx.hypot(dy), (centre[0] - x).hypot(centre[1] - y))
    };
    glyphs
        .iter()
        .map(|g| (distance(g), *g))
        .filter(|((outside, _), _)| *outside <= 1.)
        .min_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, g)| g)
}

/// Gathers raw findings into the report: more than [`GROUP_AFTER`] of one kind and severity in
/// one layer become one group.
fn group(raw: Vec<Raw>, drawn: &Drawn, dpi: u16) -> Report {
    let mut groups: Vec<((u16, Kind, Severity), Vec<Raw>)> = Vec::new();
    for r in raw {
        let key = (r.owner, r.kind, r.severity);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, members)) => members.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    let spot = |r: &Raw| Spot {
        bounds: [
            r.bounds[0],
            r.bounds[1],
            r.bounds[2] - r.bounds[0] + 1,
            r.bounds[3] - r.bounds[1] + 1,
        ],
        character: r.character,
    };
    let mut findings = Vec::new();
    for ((owner, kind, severity), mut members) in groups {
        members.sort_by_key(|r| (r.bounds[1], r.bounds[0]));
        let source = drawn.source(owner);
        let finding = |members: &[Raw]| {
            let l = members.iter().map(|r| r.bounds[0]).min().unwrap_or(0);
            let t = members.iter().map(|r| r.bounds[1]).min().unwrap_or(0);
            let r = members.iter().map(|r| r.bounds[2]).max().unwrap_or(0);
            let b = members.iter().map(|r| r.bounds[3]).max().unwrap_or(0);
            Finding {
                profile: None,
                kind,
                severity,
                layer: source.layer,
                layer_name: source.name.clone(),
                in_text: source.role == Role::Text,
                count: members.len(),
                bounds: [l, t, r - l + 1, b - t + 1],
                spots: members.iter().take(MAX_SPOTS).map(spot).collect(),
            }
        };
        if members.len() > GROUP_AFTER {
            findings.push(finding(&members));
        } else {
            for m in &members {
                findings.push(finding(std::slice::from_ref(m)));
            }
        }
    }
    findings.sort_by_key(|f| (f.severity, f.kind, f.layer, f.bounds[1], f.bounds[0]));
    Report {
        dpi,
        findings,
        barcodes: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
