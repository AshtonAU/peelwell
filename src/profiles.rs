//! Printer-space adjustments and material samples kept separately from frozen proofs.
use crate::{Layer, LayerKind, Logo, Mask, Project, Ribbon, Stock, Variant, printers};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offset {
    /// Positive values move ink right across the head and forward along the feed.
    pub x: i16,
    pub y: i16,
}

impl Offset {
    pub fn range_error() -> String {
        let range = crate::units::OFFSET_DOTS;
        format!(
            "Each offset must be a whole number from {} to {} dots.",
            range.start(),
            range.end()
        )
    }

    pub fn validate(self) -> Result<(), String> {
        let range = crate::units::OFFSET_DOTS;
        if range.contains(&self.x) && range.contains(&self.y) {
            Ok(())
        } else {
            Err(Self::range_error())
        }
    }

    pub(crate) fn translation(self, direction: printers::Direction) -> (i32, i32) {
        let (x, y) = (i32::from(self.x), i32::from(self.y));
        match direction {
            printers::Direction::Top => (x, y),
            printers::Direction::Left => (y, -x),
            printers::Direction::Right => (-y, x),
        }
    }

    pub fn check_mask(self, mask: &Mask, direction: printers::Direction) -> Result<(), String> {
        mask.validate()?;
        self.validate()?;
        let (dx, dy) = self.translation(direction);
        if self != Self::default()
            && let Some([l, t, r, b]) = mask.ink_bounds()
            && (l as i32 + dx < 0
                || t as i32 + dy < 0
                || r as i32 + dx >= mask.width as i32
                || b as i32 + dy >= mask.height as i32)
        {
            return Err(crate::diag!("validation.offset").into());
        }
        Ok(())
    }

    /// A checked, calibrated proof in label coordinates, before feed rotation and byte padding.
    pub fn shifted(
        self,
        mask: &Mask,
        direction: printers::Direction,
    ) -> Result<std::borrow::Cow<'_, Mask>, String> {
        self.check_mask(mask, direction)?;
        if self == Self::default() {
            return Ok(std::borrow::Cow::Borrowed(mask));
        }
        let (dx, dy) = self.translation(direction);
        Ok(std::borrow::Cow::Owned(mask.translated(dx, dy)))
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedProfile {
    pub offset: Offset,
    pub density: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

impl AppliedProfile {
    pub fn for_printer(
        model: &printers::Model,
        prefs: &crate::preferences::Settings,
        material: Option<&MediaProfile>,
        selected_density: Option<u8>,
    ) -> Self {
        let offset = material
            .map(|p| p.offset)
            .or_else(|| prefs.offsets.get(model.name).copied())
            .unwrap_or_default();
        let density = material.map_or_else(
            || {
                crate::device::density_for(
                    model,
                    &prefs.printer_model,
                    prefs.density,
                    selected_density,
                )
            },
            |p| p.density,
        );
        Self {
            offset,
            density,
            profile: material.map(MediaProfile::label),
        }
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Results read from one printed chart at the stated density and mode.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityMeasurement {
    pub density: u8,
    pub mode: crate::PrintMode,
    pub date: chrono::NaiveDate,
    pub x_ink: u8,
    pub x_gap: u8,
    pub y_ink: u8,
    pub y_gap: u8,
    pub spread: crate::KnockoutSpread,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stock_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ribbon_id: String,
}

impl QualityMeasurement {
    fn validate(&self, model: &printers::Model) -> Result<(), String> {
        if [self.x_ink, self.x_gap, self.y_ink, self.y_gap]
            .iter()
            .any(|n| !crate::units::CHART_WIDTHS.contains(n))
        {
            return Err(crate::diag!("quality.width_error").into());
        }
        model.check_density(self.density)?;
        self.mode.check(model, true)?;
        if [&self.stock_id, &self.ribbon_id]
            .iter()
            .any(|s| s.len() > crate::units::STOCK_TEXT_BYTES || s.chars().any(char::is_control))
        {
            return Err(crate::diag!("quality.id_error").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaProfile {
    pub printer: String,
    pub stock: Stock,
    pub ribbon: Ribbon,
    pub density: u8,
    pub offset: Offset,
    pub note: String,
    pub photo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<QualityMeasurement>,
}

impl MediaProfile {
    pub fn label(&self) -> String {
        format!("{} · {:?} / {:?}", self.printer, self.stock, self.ribbon)
    }

    pub fn reading_label(&self, stock: &str, ribbon: &str) -> String {
        let mut label = format!("{} · {stock} / {ribbon}", self.printer);
        if let Some(reading) = &self.measurement {
            for id in [&reading.stock_id, &reading.ribbon_id] {
                if !id.is_empty() {
                    label.push_str(" · ");
                    label.push_str(id);
                }
            }
        }
        label
    }

    pub fn quality_for(&self, project: &Project, index: usize) -> Option<&QualityMeasurement> {
        let variant = project.variants.get(index)?;
        let measurement = self.measurement.as_ref()?;
        let mode = project
            .current_approval(index)
            .map(|a| a.print_mode)
            .unwrap_or_default();
        self.matches_reading(&project.master, variant, mode)
            .then_some(measurement)
    }

    pub fn matches_reading(
        &self,
        master: &crate::Master,
        variant: &Variant,
        mode: crate::PrintMode,
    ) -> bool {
        let (density, mode) = variant
            .calibration
            .as_ref()
            .map_or((self.density, mode), |sample| (sample.density, sample.mode));
        self.printer == master.printer_name()
            && (self.stock, self.ribbon) == (variant.stock, variant.ribbon)
            && self
                .measurement
                .as_ref()
                .is_some_and(|q| density == q.density && mode == q.mode)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.offset.validate()?;
        let model = printers::named(&self.printer).ok_or("Unknown printer.")?;
        model.check_density(self.density)?;
        if let Some(measured) = &self.measurement {
            measured.validate(&model)?;
        }
        if self.note.len() > crate::units::PROFILE_NOTE_BYTES
            || self
                .photo
                .as_ref()
                .is_some_and(|s| s.len() > crate::units::PATH_BYTES || s.contains('\0'))
        {
            return Err("The note or photo path exceeds its limit.".into());
        }
        Ok(())
    }

    fn filename(printer: &str, stock: Stock, ribbon: Ribbon) -> Result<String, String> {
        let code = printers::named(printer).ok_or("Unknown printer.")?.name;
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let code = URL_SAFE_NO_PAD.encode(code);
        Ok(format!("{code}-{stock:?}-{ribbon:?}.json"))
    }

    pub fn load(
        dir: &Path,
        printer: &str,
        stock: Stock,
        ribbon: Ribbon,
    ) -> Result<Option<Self>, String> {
        let path = dir.join(Self::filename(printer, stock, ribbon)?);
        if path.is_symlink() {
            return Err("Choose a regular profile file.".into());
        }
        let file = match crate::dirs::open_regular(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let profile = Self::read_file(&path, file)?;
        if profile.printer != printer || profile.stock != stock || profile.ribbon != ribbon {
            return Err("Profile material or printer mismatch.".into());
        }
        Ok(Some(profile))
    }

    /// Read a stored profile, including its size bound and material-specific filename.
    pub fn read_file(path: &Path, file: std::fs::File) -> Result<Self, String> {
        let data = crate::dirs::read_bounded(
            file,
            crate::units::PROFILE_BYTES,
            "The profile file is too large.",
        )
        .map_err(|e| e.to_string())?;
        let profile: Self = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        profile.validate()?;
        let expected = Self::filename(&profile.printer, profile.stock, profile.ribbon)?;
        if path.file_name().and_then(|n| n.to_str()) != Some(expected.as_str()) {
            return Err("Profile material or printer mismatch.".into());
        }
        Ok(profile)
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        self.store(dir, true)
    }

    pub(crate) fn store(&self, dir: &Path, replace: bool) -> Result<(), String> {
        self.validate()?;
        let path = dir.join(Self::filename(&self.printer, self.stock, self.ribbon)?);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            return Err("Choose a regular profile file.".into());
        }
        if replace {
            crate::dirs::atomic_write(&path, &bytes)
        } else {
            crate::dirs::atomic_create_new(&path, |file| std::io::Write::write_all(file, &bytes))
        }
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "A profile already exists. Set replace to true to replace it.".into()
            } else {
                e.to_string()
            }
        })
    }
}

pub fn directory() -> Result<std::path::PathBuf, String> {
    crate::dirs::config_dir()
        .map(|d| d.join("media-profiles"))
        .ok_or_else(|| "No configuration folder is available.".into())
}

/// A separate design which goes through the usual save, approval and count checks.
pub fn alignment_design(
    master: &crate::Master,
    stock: Stock,
    ribbon: Ribbon,
) -> Result<Project, String> {
    let mut p = Project::demo();
    p.title = format!(
        "{} calibration {} × {} mm",
        master.printer_name(),
        master.width_mm,
        master.height_mm
    );
    p.master = master.clone();
    p.master.imported = Some(Vec::new());
    p.master.brand = "Alignment".into();
    p.master.footer.clear();
    p.master.remove_logo();
    let (w, h) = master.size_dots()?;
    if !Logo::size_ok(w, h) {
        return Err("Choose a smaller label for the alignment chart.".into());
    }
    let mut m = Mask::blank(w, h);
    let (cx, cy) = (w as i32 / 2, h as i32 / 2);
    m.rect(0, cy, w as i32, 1, true);
    m.rect(cx, 0, 1, h as i32, true);
    for (centre, length, horizontal) in [(cx, w, true), (cy, h, false)] {
        for step in 0..=(length as i32 / 2 / 5) {
            let tick = if step % 10 == 0 {
                8
            } else if step % 2 == 0 {
                5
            } else {
                2
            };
            for pos in [centre - step * 5, centre + step * 5] {
                if horizontal {
                    m.rect(pos, cy - tick, 1, 2 * tick + 1, true);
                } else {
                    m.rect(cx - tick, pos, 2 * tick + 1, 1, true);
                }
            }
        }
    }
    p.master.layers = vec![Layer {
        hidden: false,
        locked: false,
        group: None,
        name: "Centred ruler · 5 dots per tick".into(),
        x: 0.,
        y: 0.,
        width: w as f32,
        height: h as f32,
        rotation: 0.,
        kind: LayerKind::Image {
            source: None,
            binding: None,
            logo: Logo {
                width: w,
                height: h,
                bits: m.bits.into(),
            },
        },
    }];
    p.variants = vec![Variant {
        name: "Alignment · 5-dot ruler".into(),
        stock,
        ribbon,
        ..Variant::default()
    }];
    p.validate()?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_preserves_every_approved_dot_in_both_feed_directions() {
        for name in ["M3", "D11"] {
            let model = printers::named(name).unwrap();
            let mut m = Mask::blank(5, 7);
            m.dpi = model.dpi;
            m.rect(1, 1, 1, 1, true);
            m.rect(3, 5, 1, 1, true);
            let original = m.clone();
            let job = crate::device::Job {
                print_mode: Default::default(),
                model,
                media: crate::Media::Gap,
                mask: &m,
                copies: 1,
                density: model.density_default,
                offset: Offset { x: 1, y: -1 },
                experimental: false,
            };
            crate::device::validate(&job).unwrap();
            let image = job.image().unwrap();
            let expected = if name == "M3" {
                [(2, 0), (4, 4)]
            } else {
                [(6, 0), (2, 2)]
            };
            for (x, y) in expected {
                assert!(image.ink(x, y));
            }
            assert_eq!(m, original);
            for (x, y) in [(-2, 0), (2, 0), (0, -2), (0, 2)] {
                let clipped = crate::device::Job {
                    offset: Offset { x, y },
                    ..job
                };
                assert!(
                    crate::device::validate(&clipped)
                        .unwrap_err()
                        .contains("approved ink")
                );
                assert!(clipped.image().is_err());
            }
        }
    }

    #[test]
    fn offsets_move_ink_across_and_along_the_head_for_every_turn() {
        for name in ["M3", "D11", "B16"] {
            let model = printers::named(name).unwrap();
            let mut m = Mask::blank(40, 30);
            m.dpi = model.dpi;
            m.rect(20, 15, 1, 1, true);
            let at = |offset: Offset| {
                let shifted = offset.shifted(&m, model.direction).unwrap();
                let image = crate::device::printer_image(&model, &shifted);
                (0..image.height)
                    .flat_map(|y| (0..image.width).map(move |x| (x, y)))
                    .find(|&(x, y)| image.ink(x, y))
                    .unwrap()
            };
            let (x0, y0) = at(Offset::default());
            assert_eq!(
                at(Offset { x: 3, y: 0 }),
                (x0 + 3, y0),
                "{name}: across the head"
            );
            assert_eq!(
                at(Offset { x: 0, y: 2 }),
                (x0, y0 + 2),
                "{name}: along the feed"
            );
        }
    }

    #[test]
    fn calibration_limits_include_both_endpoints() {
        assert!(Offset { x: -64, y: 64 }.validate().is_ok());
        assert!(Offset { x: -65, y: 0 }.validate().is_err());
        assert!(Offset { x: 0, y: 65 }.validate().is_err());
    }

    #[test]
    fn profiles_round_trip_per_material_and_chart_has_a_centred_five_dot_ruler() {
        let dir = tempfile::tempdir().unwrap();
        let p = MediaProfile {
            printer: "M3".into(),
            stock: Stock::Gold,
            ribbon: Ribbon::Black,
            density: 3,
            offset: Offset { x: -2, y: 3 },
            note: "Matte gold".into(),
            photo: Some("swatch.png".into()),
            measurement: None,
        };
        p.save(dir.path()).unwrap();
        assert_eq!(
            MediaProfile::load(dir.path(), "M3", Stock::Gold, Ribbon::Black).unwrap(),
            Some(p)
        );
        assert!(
            MediaProfile::load(dir.path(), "M3", Stock::Silver, Ribbon::Black)
                .unwrap()
                .is_none()
        );
        let chart = alignment_design(&Project::demo().master, Stock::Gold, Ribbon::Black).unwrap();
        let m = chart.render(0).unwrap();
        let (cx, cy) = (m.width / 2, m.height / 2);
        assert!(!m.ink(15, 15));
        assert!(m.ink(cx + 5, cy + 2) && !m.ink(cx + 4, cy + 2));
        assert!(m.ink(cx + 2, cy - 5) && !m.ink(cx + 2, cy - 4));
    }
}

#[cfg(test)]
#[test]
fn replacing_a_profile_requires_an_explicit_choice() {
    let dir = tempfile::tempdir().unwrap();
    let mut profile = MediaProfile {
        printer: "M3".into(),
        stock: Stock::Gold,
        ribbon: Ribbon::Black,
        density: 2,
        offset: Offset::default(),
        note: "Original".into(),
        photo: None,
        measurement: None,
    };
    profile.store(dir.path(), false).unwrap();
    profile.note = "Changed".into();
    assert!(profile.store(dir.path(), false).is_err());
    assert_eq!(
        MediaProfile::load(dir.path(), "M3", profile.stock, profile.ribbon)
            .unwrap()
            .unwrap()
            .note,
        "Original"
    );
    profile.store(dir.path(), true).unwrap();
    assert_eq!(
        MediaProfile::load(dir.path(), "M3", profile.stock, profile.ribbon).unwrap(),
        Some(profile)
    );
}

#[cfg(test)]
#[test]
fn existing_swatch_round_trips_without_measurements_and_readings_match_the_print_conditions() {
    let legacy = serde_json::json!({
        "printer":"M3","stock":"Gold","ribbon":"Green","density":3,
        "offset":{"x":1,"y":0},"note":"Matte","photo":"roll.png"
    });
    let mut profile: MediaProfile = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(&profile).unwrap(), legacy);
    let mut p = Project::demo();
    p.variants[0].stock = profile.stock;
    p.variants[0].ribbon = profile.ribbon;
    let q: QualityMeasurement = serde_json::from_value(serde_json::json!({
        "density":3,"mode":"quality","date":"2026-01-30","spread":"xy",
        "x_ink":2,"x_gap":3,"y_ink":1,"y_gap":6
    }))
    .unwrap();
    assert!(serde_json::to_value(&q).unwrap().get("ribbon_id").is_none());
    profile.measurement = Some(q);
    assert!(profile.validate().is_ok());
    assert!(profile.quality_for(&p, 0).is_some());
    assert!(!profile.matches_reading(&p.master, &p.variants[0], crate::PrintMode::Speed));
    let chart = crate::calibration::density_sweep(&p, 0, None, crate::PrintMode::Quality).unwrap();
    assert!(profile.quality_for(&chart, 0).is_none());
    assert!(profile.quality_for(&chart, 2).is_some());
    profile.density = 2;
    assert!(profile.quality_for(&p, 0).is_none());
    profile.measurement.as_mut().unwrap().y_gap = 7;
    assert!(profile.validate().is_err());
}
