use super::*;
use peelwell::profiles::{AppliedProfile, MediaProfile, Offset, QualityMeasurement};

impl Studio {
    pub fn material(&self) -> (Stock, Ribbon) {
        self.selected_approval
            .and_then(|id| self.approval_ix(id))
            .map(|i| &self.project.approvals[i])
            .map(|a| (a.stock, a.ribbon))
            .unwrap_or_else(|| {
                let v = &self.project.variants[self.selected];
                (v.stock, v.ribbon)
            })
    }

    pub fn active_profile(&self, model: &printers::Model) -> Option<&MediaProfile> {
        self.media_profile
            .as_ref()
            .filter(|p| p.printer == model.name && self.material() == (p.stock, p.ribbon))
    }

    pub fn offset_for(&self, model: &printers::Model) -> Offset {
        self.profile_for(model).offset
    }

    pub(super) fn profile_for(&self, model: &printers::Model) -> AppliedProfile {
        let mut applied = self.production_profile(model);
        if let Some(density) = self.chart_density() {
            applied.density = density;
        }
        applied
    }

    /// The settings ordinary jobs use. A density chart's own density applies only to its job.
    fn production_profile(&self, model: &printers::Model) -> AppliedProfile {
        AppliedProfile::for_printer(
            model,
            &self.prefs.settings,
            self.active_profile(model),
            (self.density_model == model.name).then_some(self.density),
        )
    }

    pub fn chart_density(&self) -> Option<u8> {
        match self.selected_approval.and_then(|id| self.approval_ix(id)) {
            Some(i) => self.project.approvals[i].calibration_density,
            None => self
                .project
                .variants
                .get(self.selected)
                .and_then(|v| v.calibration.as_ref())
                .map(|s| s.density),
        }
    }

    pub fn applied_profile(&self) -> AppliedProfile {
        self.profile_for(&self.job_model())
    }

    fn draft_offset(&self) -> Result<Offset, String> {
        let parse = |s: &str| s.trim().parse::<i16>().map_err(|_| Offset::range_error());
        let offset = Offset {
            x: parse(&self.f.offset_x.text)?,
            y: parse(&self.f.offset_y.text)?,
        };
        offset.validate()?;
        Ok(offset)
    }

    pub fn open_calibration(&mut self) {
        self.menu = Some(Menu::Calibration);
        self.calibration_page = CalibrationPage::Compare;
        let model = self.job_model();
        let offset = self.offset_for(&model);
        reset(&mut self.f.offset_x, &offset.x.to_string());
        reset(&mut self.f.offset_y, &offset.y.to_string());
        let (stock, ribbon) = self.material();
        match peelwell::profiles::directory()
            .and_then(|dir| MediaProfile::load(&dir, model.name, stock, ribbon))
        {
            Ok(p) => {
                self.saved_profile = p;
                self.profile_feedback.clear();
            }
            Err(e) => {
                self.saved_profile = None;
                self.profile_feedback = e;
            }
        }
        let m = self
            .saved_profile
            .as_ref()
            .and_then(|p| p.measurement.as_ref());
        reset(
            &mut self.f.quality_density,
            &m.map(|q| q.density.to_string()).unwrap_or_default(),
        );
        for (i, edit) in self.f.quality_widths.iter_mut().enumerate() {
            reset(
                edit,
                &m.map(|q| [q.x_ink, q.x_gap, q.y_ink, q.y_gap][i].to_string())
                    .unwrap_or_default(),
            );
        }
        reset(&mut self.f.quality_stock, m.map_or("", |q| &q.stock_id));
        reset(&mut self.f.quality_ribbon, m.map_or("", |q| &q.ribbon_id));
        self.quality_spread = m.map(|q| q.spread);
        reset(
            &mut self.f.profile_note,
            self.saved_profile.as_ref().map_or("", |p| p.note.as_str()),
        );
        reset(
            &mut self.f.profile_photo,
            self.saved_profile
                .as_ref()
                .and_then(|p| p.photo.as_deref())
                .unwrap_or(""),
        );
    }

    pub fn apply_offset(&mut self) {
        let model = self.job_model();
        let offset = match self.draft_offset() {
            Ok(o) => o,
            Err(e) => {
                self.profile_feedback = e;
                return;
            }
        };
        self.media_profile = None;
        self.proof_revision += 1;
        self.change_settings(|s| {
            s.offsets.insert(model.name.to_owned(), offset);
        });
        self.profile_feedback = self
            .prefs
            .problem
            .clone()
            .unwrap_or_else(|| t!("workflow.calibration.offset_saved", model = model.name));
    }

    pub fn save_media_profile(&mut self) {
        let model = self.job_model();
        let (stock, ribbon) = self.material();
        let mut profile = self.saved_profile.clone().unwrap_or_else(|| MediaProfile {
            printer: model.name.into(),
            stock,
            ribbon,
            density: self.production_profile(&model).density,
            offset: self.offset_for(&model),
            measurement: None,
            note: String::new(),
            photo: None,
        });
        if self.calibration_page == CalibrationPage::Record {
            match self.read_chart(&model) {
                Ok(m) => {
                    profile.density = m.density;
                    profile.measurement = Some(m);
                }
                Err(e) => {
                    self.profile_feedback = e;
                    return;
                }
            }
        } else {
            profile.offset = match self.draft_offset() {
                Ok(offset) => offset,
                Err(e) => {
                    self.profile_feedback = e;
                    return;
                }
            };
            profile.density = self.production_profile(&model).density;
            profile.note = self.f.profile_note.text.clone();
            let photo = self.f.profile_photo.text.trim();
            profile.photo = (!photo.is_empty()).then(|| photo.to_owned());
        }
        match peelwell::profiles::directory().and_then(|dir| profile.save(&dir)) {
            Ok(()) => {
                self.saved_profile = Some(profile);
                self.use_media_profile();
            }
            Err(e) => self.profile_feedback = e,
        }
    }

    pub fn use_media_profile(&mut self) {
        if let Some(profile) = self.saved_profile.clone() {
            reset(&mut self.f.offset_x, &profile.offset.x.to_string());
            reset(&mut self.f.offset_y, &profile.offset.y.to_string());
            reset(&mut self.f.profile_note, &profile.note);
            reset(
                &mut self.f.profile_photo,
                profile.photo.as_deref().unwrap_or(""),
            );
            self.profile_feedback = t!(
                "workflow.calibration.using_profile",
                printer = profile.printer,
                stock = stock_name(profile.stock),
                ribbon = ribbon_name(profile.ribbon)
            );
            self.media_profile = Some(profile);
            self.proof_revision += 1;
        }
    }

    pub fn design_profile(&self) -> Option<&MediaProfile> {
        let profile = self.media_profile.as_ref()?;
        let variant = self.project.variants.get(self.selected)?;
        let mode = self
            .proof_approval
            .and_then(|id| self.approval_ix(id))
            .map(|i| self.project.approvals[i].print_mode)
            .unwrap_or_default();
        profile
            .matches_reading(&self.project.master, variant, mode)
            .then_some(profile)
    }

    fn read_chart(&self, model: &printers::Model) -> Result<QualityMeasurement, String> {
        let density = self
            .f
            .quality_density
            .text
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|n| (model.density_min..=model.density_max).contains(n))
            .ok_or_else(|| {
                t!(
                    "quality.density_error",
                    min = model.density_min,
                    max = model.density_max
                )
            })?;
        let width = |i: usize| {
            self.f.quality_widths[i]
                .text
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|n| peelwell::units::CHART_WIDTHS.contains(n))
                .ok_or_else(|| t!("quality.width_error").to_string())
        };
        Ok(QualityMeasurement {
            density,
            date: chrono::Local::now().date_naive(),
            mode: peelwell::PrintMode::Quality,
            x_ink: width(0)?,
            x_gap: width(1)?,
            y_ink: width(2)?,
            y_gap: width(3)?,
            spread: self.quality_spread.ok_or(t!("quality.pick_spread"))?,
            stock_id: self.f.quality_stock.text.trim().to_owned(),
            ribbon_id: self.f.quality_ribbon.text.trim().to_owned(),
        })
    }

    pub fn open_density_chart(&mut self) {
        if self.job.is_some() || self.dirty() || self.path.is_none() {
            self.profile_feedback = t!("workflow.calibration.save_before_chart").into();
            return;
        }
        let layer =
            self.canvas.selected.iter().copied().find(|&i| {
                self.project.master.layers.get(i).is_some_and(|l| {
                    matches!(l.kind, peelwell::LayerKind::Text { invert: true, .. })
                })
            });
        match peelwell::calibration::density_sweep(
            &self.project,
            self.selected,
            layer,
            peelwell::PrintMode::Quality,
        ) {
            Ok(chart) => {
                self.menu = None;
                self.adopt_new(chart);
                self.say(Tone::Info, t!("quality.chart_ready"));
            }
            Err(e) => self.profile_feedback = e,
        }
    }

    pub fn alignment_chart(&mut self) {
        if self.job.is_some() || self.dirty() || self.path.is_none() {
            self.profile_feedback = t!("workflow.calibration.save_before_chart").into();
            return;
        }
        let (stock, ribbon) = self.material();
        match peelwell::profiles::alignment_design(&self.project.master, stock, ribbon) {
            Ok(chart) => {
                self.menu = None;
                self.adopt_new(chart);
                self.say(
                    Tone::Info,
                    t!(
                        "workflow.calibration.chart_opened",
                        title = self.project.title
                    ),
                );
            }
            Err(e) => self.profile_feedback = e,
        }
    }
}

#[cfg(test)]
#[test]
fn invalid_offsets_leave_applied_calibration_alone() {
    if !crate::ui::in_studio_sandbox() {
        return;
    }
    let mut studio = Studio::boot();
    let before = studio.applied_profile();
    studio.f.offset_x = rune::TextEdit::new("65");
    studio.f.offset_y = rune::TextEdit::new("0");
    assert!(studio.draft_offset().is_err());
    assert_eq!(studio.applied_profile(), before);
}

#[cfg(test)]
#[test]
fn profile_details_saved_from_a_chart_keep_the_winning_density() {
    if !crate::ui::in_studio_sandbox() {
        return;
    }
    let mut studio = Studio::boot();
    let source = Project::demo();
    let chart =
        peelwell::calibration::density_sweep(&source, 0, None, peelwell::PrintMode::Quality)
            .unwrap();
    studio.adopt_new(chart);
    studio.selected = 4;
    assert_eq!(studio.applied_profile().density, 5);
    studio.open_calibration();
    studio.calibration_page = CalibrationPage::Record;
    studio.f.quality_density = rune::TextEdit::new("2");
    for edit in &mut studio.f.quality_widths {
        *edit = rune::TextEdit::new("2");
    }
    studio.quality_spread = Some(peelwell::KnockoutSpread::None);
    studio.save_media_profile();
    studio.calibration_page = CalibrationPage::Profile;
    studio.f.profile_note = rune::TextEdit::new("Second roll");
    studio.save_media_profile();
    assert_eq!(studio.applied_profile().density, 5);
    let v = &source.variants[0];
    let saved = peelwell::profiles::directory()
        .and_then(|dir| MediaProfile::load(&dir, "M3", v.stock, v.ribbon))
        .unwrap()
        .unwrap();
    assert_eq!(saved.density, 2);
    assert_eq!(saved.note, "Second roll");
    assert_eq!(saved.measurement.as_ref().map(|m| m.density), Some(2));
    studio.adopt_new(source);
    assert_eq!(studio.applied_profile().density, 2);
}
