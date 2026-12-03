//! A review freezes the candidate proofs in memory until the operator accepts the sheet.
use super::*;
use rune::Pixels;

pub struct Review {
    project: Project,
    rows: Vec<ReviewRow>,
}

pub struct ReviewRow {
    id: u64,
    context: peelwell::fields::Context,
    pub pixels: Pixels,
    pub size: (u32, u32),
    pub name: String,
    pub quantity: u32,
    /// The dot check with the active material's measurements, as Refine shows it.
    pub dots: peelwell::dotcheck::Report,
}

impl Review {
    fn prepare(
        source: &Project,
        experimental: bool,
        profile: Option<&peelwell::profiles::MediaProfile>,
    ) -> Result<Self, String> {
        let mut project = source.clone();
        let mut rows = Vec::new();
        for index in 0..source.variants.len() {
            let variant = &source.variants[index];
            let context = peelwell::fields::Context::now(variant);
            let id = project
                .review_order_row(index, context, experimental)
                .map_err(|e| format!("{} · {e}", variant.name))?;
            let a = project
                .approvals
                .iter()
                .find(|a| a.id == id)
                .ok_or(t!("workflow.queue.proof_gone"))?;
            let measured = profile.filter(|p| p.quality_for(&project, index).is_some());
            let dots = peelwell::dotcheck::check_with_profile(
                source.fitted_master(&context)?.as_ref(),
                variant,
                &context,
                measured,
            )?;
            let rgba = a.mask.colourize(variant.paper_rgb(), variant.ribbon.rgb());
            let (w, h, data) = thumbs::shrink(&a.mask, &rgba, thumbs::THUMB_PX);
            let pixels = Pixels::new();
            pixels.set(w, h, data);
            rows.push(ReviewRow {
                id,
                context,
                pixels,
                size: (w, h),
                name: variant.name.clone(),
                quantity: a.quantity,
                dots,
            });
        }
        project.validate()?;
        Ok(Self { project, rows })
    }

    pub fn rows(&self) -> &[ReviewRow] {
        &self.rows
    }

    fn accept(self, path: &Path) -> Result<(Project, Option<u64>), String> {
        if !self
            .project
            .order_dates_match(self.rows.iter().map(|row| &row.context))?
        {
            return Err(t!("workflow.approval.date_changed").into());
        }
        self.project.save(path)?;
        Ok((self.project, self.rows.first().map(|row| row.id)))
    }
}

impl Studio {
    pub fn review_order(&mut self, tx: &mut Tx) {
        if self.job.is_some() || self.has_invalid_fields() {
            return;
        }
        if self.dirty() || self.path.is_none() {
            self.save(tx, AfterSave::ReviewOrder);
        } else {
            self.review_saved_order();
        }
    }

    pub(super) fn review_saved_order(&mut self) {
        match Review::prepare(
            &self.project,
            self.prefs.settings.experimental,
            self.media_profile.as_ref(),
        ) {
            Ok(sheet) => self.prompt = Some(Prompt::ApproveOrder(Box::new(sheet))),
            Err(e) => self.say(Tone::Warn, e),
        }
    }

    pub fn accept_order(&mut self) {
        let Some(Prompt::ApproveOrder(review)) = self.prompt.take() else {
            return;
        };
        let Some(path) = &self.path else { return };
        if self.job.is_some() || self.dirty() {
            return;
        }
        match review.accept(path) {
            Ok((project, id)) => {
                self.project = project;
                self.selected_approval = id;
                self.refresh_proof();
                self.refresh_statuses();
                self.reset_copies();
                self.follow_queue();
                self.say(Tone::Good, t!("order.approved_all"));
            }
            Err(e) => self.say(Tone::Bad, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peelwell::{CodeKind, Layer, LayerKind, Logo};

    fn one_layer(layer: Layer) -> Project {
        let mut project = Project::demo();
        project.variants.truncate(1);
        project.master.set_built_in_layout(false).unwrap();
        project.master.layers = vec![layer];
        project
    }

    #[test]
    fn the_sheet_keeps_barcode_advice_and_the_active_material_limits() {
        let code = one_layer(Layer::placed(
            "Checkout".into(),
            [10., 10., 87., 87.],
            LayerKind::code("12", CodeKind::Qr),
        ));
        let refined =
            peelwell::refine::refine_with_profiles(&code, peelwell::refine::DEFAULT_CLEARANCE, &[])
                .unwrap();
        let sheet = Review::prepare(&code, false, None).unwrap();
        for dots in [&refined.dots[0], &sheet.rows[0].dots] {
            assert!(dots.findings.is_empty());
            assert_eq!(dots.advisories(), 1);
            assert!(!dots.is_clear());
            assert_eq!(dots.summary(), "1 barcode advisory");
        }

        // A two-dot stem passes the general check but not a three-dot material limit.
        let stem = one_layer(Layer::placed(
            "Stem".into(),
            [100., 50., 2., 30.],
            LayerKind::Image {
                source: None,
                binding: None,
                logo: Logo {
                    width: 2,
                    height: 30,
                    bits: vec![0xC0u8; 30].into(),
                },
            },
        ));
        let v = &stem.variants[0];
        let profile = peelwell::profiles::MediaProfile {
            printer: "M3".into(),
            stock: v.stock,
            ribbon: v.ribbon,
            density: 3,
            offset: Default::default(),
            note: String::new(),
            photo: None,
            measurement: Some(peelwell::profiles::QualityMeasurement {
                density: 3,
                mode: peelwell::PrintMode::Quality,
                date: chrono::NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
                x_ink: 3,
                x_gap: 1,
                y_ink: 1,
                y_gap: 1,
                spread: peelwell::KnockoutSpread::None,
                stock_id: String::new(),
                ribbon_id: String::new(),
            }),
        };
        assert!(
            Review::prepare(&stem, false, None).unwrap().rows[0]
                .dots
                .is_clear()
        );
        let refined = peelwell::refine::refine_with_profiles(
            &stem,
            peelwell::refine::DEFAULT_CLEARANCE,
            std::slice::from_ref(&profile),
        )
        .unwrap();
        let sheet = Review::prepare(&stem, false, Some(&profile)).unwrap();
        for dots in [&refined.dots[0], &sheet.rows[0].dots] {
            assert!(dots.warnings() > 0);
            assert!(dots.findings.iter().all(|f| f.profile.is_some()));
            assert!(!dots.is_clear());
        }
    }

    #[test]
    fn accepting_twice_keeps_the_original_ledger_and_rejects_a_stale_sheet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vials.peelwell");
        let mut project = Project::demo();
        let existing = project.approve(0).unwrap();
        project.record_sent(existing, 2).unwrap();
        project.record_confirmed(existing, 2).unwrap();
        let frozen = project.approvals[0].clone();
        project.save(&path).unwrap();

        let sheet = Review::prepare(&project, false, None).unwrap();
        assert_eq!(Project::load(&path).unwrap().approvals.len(), 1);
        let (approved, _) = sheet.accept(&path).unwrap();
        let repeated = Review::prepare(&approved, false, None).unwrap();
        assert_eq!(repeated.project.approvals.len(), approved.variants.len());
        assert_eq!(repeated.project.approvals[0], frozen);
        let mut changed = Project::load(&path).unwrap();
        changed.variants[1].detail = "New lot".into();
        changed.save(&path).unwrap();
        assert!(repeated.accept(&path).is_err());
        assert_eq!(Project::load(path).unwrap(), changed);
    }
}
