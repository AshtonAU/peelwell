//! Printing: what blocks a run, the confirmation, the ledger written before every job, the
//! virtual printer and density per model.
//!
//! Safety rules: counts are saved before anything is sent, a confirmation is tied to the exact
//! proof, copies, density and printer it showed, and a job that fails part-way is never resent.

use super::*;
use crate::settings::SampleCheck;

/// Unscoped records from older settings cannot establish where the sample printed.
fn sample_key(endpoint: &str, routine: &str) -> String {
    let origin = if super::printer::simulated_niimbot(endpoint) {
        "simulated"
    } else {
        "physical"
    };
    format!("{origin}/{routine}")
}

/// Always deliver a terminal result to the window, including when a driver unwinds.
/// How recent a run must be for a run-out at the start of the next job to put its last
/// label in doubt: long enough to change the job, short enough to be the same roll.
const PREVIOUS_RUN_MINUTES: i64 = 30;

pub(super) fn worker<T, E>(
    run: impl FnOnce() -> Result<T, E>,
    interrupted: impl FnOnce() -> E,
) -> Result<T, E> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err(interrupted()))
}

fn print_worker<T>(
    run: impl FnOnce() -> Result<T, peelwell::device::PrintFailure>,
) -> Result<T, peelwell::device::PrintFailure> {
    worker(run, || peelwell::device::PrintFailure {
        problem: peelwell::device::Problem::Interrupted,
        uncertain: true,
        detail: t!("workflow.print.worker_stopped").into(),
        transfers: None,
        refusal: None,
    })
}

pub(super) struct DispatchSnapshot {
    pub(super) project: Project,
    pub(super) writer: Option<peelwell::TransferWriter>,
}

fn watch_reserved_design(
    control: &mut peelwell::device::PrintControl,
    snapshot: std::sync::Arc<std::sync::Mutex<DispatchSnapshot>>,
) {
    control.set_reservation_check(move || {
        let mut saved = snapshot
            .lock()
            .map_err(|_| t!("workflow.print.worker_stopped"))?;
        let DispatchSnapshot { project, writer } = &mut *saved;
        writer
            .as_mut()
            .ok_or(t!("workflow.print.worker_stopped"))?
            .check_design(project)
    });
}

fn checkpoint_transfer(
    saved: &std::sync::Mutex<DispatchSnapshot>,
    counts: peelwell::device::TransferCounts,
) -> Result<(), String> {
    let mut saved = saved
        .lock()
        .map_err(|_| t!("workflow.print.worker_stopped"))?;
    let DispatchSnapshot { project, writer } = &mut *saved;
    writer
        .as_mut()
        .ok_or(t!("workflow.print.worker_stopped"))?
        .checkpoint(project, counts)
}

fn checkpoint_display(
    snapshot: std::sync::Arc<std::sync::Mutex<DispatchSnapshot>>,
    approval: u64,
    counts: peelwell::device::TransferCounts,
) -> impl FnOnce(&mut Studio) {
    move |studio| {
        if studio
            .job
            .as_ref()
            .is_some_and(|job| std::sync::Arc::ptr_eq(&job.saved_at_dispatch, &snapshot))
            && let Err(error) = studio.project.settle_transfer(approval, counts)
        {
            studio.say(Tone::Bad, error);
        }
    }
}

/// What to tell the person once a job is settled. A connection warning stays visible even
/// when the count couldn't be saved and the proof needs reconciling.
fn settlement_notice(
    saved: Result<(), String>,
    approval: u64,
    successful: bool,
    mut detail: String,
    connection_warning: Option<&str>,
) -> (Tone, String) {
    let mut tone = if successful { Tone::Good } else { Tone::Warn };
    if let Err(e) = saved {
        tone = Tone::Warn;
        detail = t!("workflow.print.count_not_saved", error = e, id = approval);
    }
    if let Some(warning) = connection_warning {
        tone = Tone::Warn;
        detail.push(' ');
        detail.push_str(&super::printer::connection_detail(warning));
    }
    (tone, detail)
}

/// A refusal from the library, in the interface's words.
pub fn refusal_text(refusal: peelwell::device::Refusal) -> String {
    use peelwell::device::Refusal;
    match refusal {
        Refusal::TooWide {
            model,
            across,
            head,
        } => t!(
            "workflow.refusal.too_wide",
            dots = across,
            printer = model,
            head = head
        ),
        Refusal::TooLong {
            model,
            along,
            longest,
        } => t!(
            "workflow.refusal.too_long",
            dots = along,
            printer = model,
            longest = longest
        ),
        Refusal::WrongModel {
            connected,
            approved,
        } => t!(
            "workflow.refusal.wrong_model",
            connected = connected,
            approved = approved
        ),
        Refusal::NarrowHead { head, across } => {
            t!("workflow.refusal.narrow_head", head = head, dots = across)
        }
        Refusal::WrongMedia { approved, .. } => t!(
            "workflow.refusal.wrong_media",
            media = crate::i18n::names::media_in_sentence(approved)
        ),
        Refusal::WrongRollSize { roll, label } => t!(
            "workflow.refusal.wrong_roll_size",
            roll = fmt_size(roll.across_mm, roll.along_mm),
            label = fmt_size(label.across_mm, label.along_mm)
        ),
        Refusal::RollTooShort { left } => tn!("workflow.refusal.roll_too_short", left),
    }
}

pub fn job_issue_text(issue: peelwell::device::JobIssue) -> String {
    use peelwell::device::JobIssue;
    match issue {
        JobIssue::Fit(r) => refusal_text(r),
        JobIssue::Resolution(dpi, m) => t!(
            "workflow.refusal.resolution",
            dpi = dpi,
            printer = m.name,
            target = m.dpi
        ),
        JobIssue::Copies => t!("workflow.print.blocker.invalid_copies").into(),
        JobIssue::Density(m) => t!(
            "workflow.refusal.density",
            printer = m.name,
            min = m.density_min,
            max = m.density_max
        ),
        JobIssue::Unsupported(m) => t!("workflow.print.blocker.unsupported", printer = m.name),
        JobIssue::Media(m, media) => t!(
            "workflow.refusal.media",
            printer = m.name,
            media = crate::i18n::names::media_in_sentence(media)
        ),
        JobIssue::Experimental(media) => t!(
            "workflow.refusal.experimental",
            media = crate::i18n::names::media_in_sentence(media)
        ),
        JobIssue::Detail(detail) => detail,
    }
}

/// Why a print didn't go ahead, in the interface's words where the library said exactly what
/// refused it.
pub fn failure_text(failure: &peelwell::device::PrintFailure) -> String {
    let mut detail = failure.detail.clone();
    if let Some(refusal) = failure.refusal {
        // A refusal may also carry a warning from disconnecting. Keep both.
        detail = detail.replacen(&refusal.to_string(), &refusal_text(refusal), 1);
    }
    super::printer::connection_detail(&detail)
}

pub(crate) fn readiness_text(
    reason: peelwell::device::Readiness,
    proof: &peelwell::Approval,
    status: ApprovalStatus,
) -> String {
    use peelwell::device::Readiness;
    match reason {
        Readiness::Inventory(error) => error,
        Readiness::Speed => t!("workflow.print.blocker.needs_speed").into(),
        Readiness::Observed(why) => refusal_text(why),
        Readiness::Supplies(why) => {
            use peelwell::stock::usage::RunRefusal;
            match why {
                RunRefusal::Product => t!("press.inventory.mismatch").into(),
                RunRefusal::LoadProduct => t!("press.inventory.load").into(),
                RunRefusal::Pending => t!("press.inventory.pending").into(),
                RunRefusal::Ribbon => t!(
                    "press.inventory.ribbon_differs",
                    ribbon = ribbon_in_sentence(proof.ribbon),
                    printer = peelwell::printers::display_name(proof.printer_name())
                ),
                RunRefusal::RibbonShort(left) => tn!("press.inventory.ribbon_short", left),
                RunRefusal::RollBalance(0) => t!("workflow.print.blocker.roll_empty").into(),
                RunRefusal::RollBalance(left) => tn!("workflow.refusal.roll_too_short", left),
                RunRefusal::Printer(error) => error,
            }
        }
        Readiness::Superseded if status == ApprovalStatus::Missing => {
            t!("workflow.print.blocker.variant_missing").into()
        }
        Readiness::Superseded => t!("workflow.print.blocker.superseded").into(),
        Readiness::Unconfirmed => t!("workflow.print.blocker.reconcile_first").into(),
        Readiness::Copies => t!("workflow.print.blocker.exceeds_quantity").into(),
        Readiness::StaleDate(fallback) => proof
            .date
            .as_ref()
            .map(|date| {
                format!(
                    "{} {}",
                    crate::i18n::names::frozen_date(date),
                    t!("workflow.print.blocker.date")
                )
            })
            .unwrap_or(fallback),
        Readiness::Numbering(why) => why,
    }
}

/// What the verified printer's roll tag says about the selected proof's label size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RollSize {
    /// The tag names this proof's size.
    Matches(peelwell::labels::Preset),
    /// The tag names another size: printing is refused until the roll matches.
    Differs {
        roll: peelwell::labels::Preset,
        label: peelwell::labels::Preset,
    },
    /// The printer read no tag (`tagged` false), or a tag without a size Peelwell knows.
    Unchecked {
        tagged: bool,
        label: peelwell::labels::Preset,
    },
}

impl Studio {
    /// How the loaded roll compares with the selected proof, once a NIIMBOT printer of the
    /// proof's model has been verified. `None` without such a printer or proof.
    pub fn roll_size(&self) -> Option<RollSize> {
        let Link::Verified { info: Some(v), .. } = &self.link else {
            return None;
        };
        if self.printer.as_deref() == Some(VIRTUAL_PRINTER) {
            return None;
        }
        let a = &self.project.approvals[self.approval_ix(self.selected_approval?)?];
        let model = a.target_model().ok()?;
        if model.vendor != printers::Vendor::Niimbot || v.model != model.name {
            return None;
        }
        let label = peelwell::labels::mask_size(&model, &a.mask);
        if v.roll_tag.is_none() && v.stock_code.is_none() {
            return Some(RollSize::Unchecked {
                tagged: false,
                label,
            });
        }
        Some(
            match peelwell::labels::roll_match(&model, v.stock_code.as_deref(), label) {
                peelwell::labels::RollMatch::Matches(size) => RollSize::Matches(size),
                peelwell::labels::RollMatch::Differs { roll, label } => {
                    RollSize::Differs { roll, label }
                }
                peelwell::labels::RollMatch::Unknown => RollSize::Unchecked {
                    tagged: true,
                    label,
                },
            },
        )
    }

    pub fn selected_printer(&self) -> Option<&Printer> {
        let id = self.printer.as_ref()?;
        self.printers.iter().find(|p| &p.id == id)
    }

    fn verified_usb(&self) -> Option<peelwell::device::UsbIdentity> {
        match &self.link {
            Link::Verified {
                info: Some(info), ..
            } => info.usb_identity,
            _ => None,
        }
    }

    /// A Speed proof can't go to the chosen printer: experimental printing is off, or the
    /// printer's last check didn't list high speed. The virtual printer shows any proof.
    pub fn needs_speed_printer(&self, approval: &peelwell::Approval) -> bool {
        approval.print_mode == peelwell::PrintMode::Speed
            && (!self.experimental()
                || (!self.verified_speed(approval.printer_name())
                    && self.selected_printer().is_some_and(|p| !p.is_virtual())))
    }

    pub fn copies(&self) -> Option<u32> {
        parse_count(&self.f.copies.text).filter(|c| peelwell::units::COPIES.contains(c))
    }

    /// Why Print can't run now, in words for the button's hint; `None` when it can.
    pub fn print_blocker(&self) -> Option<String> {
        self.print_blocker_for(self.copies())
    }

    fn numbered_link_blocker(&self, proof: &peelwell::Approval, endpoint: &str) -> Option<String> {
        if endpoint != VIRTUAL_PRINTER
            && proof.numbered.is_some()
            && proof
                .target_model()
                .is_ok_and(|model| model.vendor == peelwell::printers::Vendor::Niimbot)
            && !matches!(&self.link, Link::Verified { info: Some(info), .. } if info.model == proof.printer_name())
        {
            return Some(t!(
                "workflow.print.blocker.verify_printer",
                printer = proof.printer_name()
            ));
        }
        None
    }

    pub fn print_blocker_for(&self, count: Option<u32>) -> Option<String> {
        if self.errors.width.is_some()
            || self.errors.height.is_some()
            || self.errors.quantity.is_some()
        {
            return Some(t!("workflow.print.blocker.fix_fields").into());
        }
        let Some(id) = self.selected_approval else {
            return Some(t!("workflow.print.blocker.select_proof").into());
        };
        if self.approval_ix(id).is_none() {
            return Some(t!("workflow.print.blocker.select_proof").into());
        }
        if self.job.is_some() {
            return Some(t!("workflow.print.blocker.job_running").into());
        }
        if self.link == Link::Checking {
            return Some(t!("workflow.print.blocker.checking").into());
        }
        if self.scanning {
            return Some(t!("workflow.print.blocker.scanning").into());
        }
        if self.dirty() || self.path.is_none() {
            return Some(t!("workflow.print.blocker.save_first").into());
        }
        if let Some(printer) = self.selected_printer() {
            let requires_check = if peelwell::device::physical_usb_id(&printer.id) {
                printer.usb_identity.is_none() || printer.usb_identity != self.verified_usb()
            } else {
                printer.id == super::printer::SIMULATED_USB
                    && !matches!(self.link, Link::Verified { info: Some(_), .. })
            };
            if requires_check {
                return Some(t!("workflow.print.blocker.verify_usb").into());
            }
        }
        let a = &self.project.approvals[self.approval_ix(id)?];
        if self.conflicting_original.is_some() && a.reserves_numbers() {
            return Some(t!("workflow.print.blocker.identity_conflict").into());
        }
        let Some(copies) = count else {
            return Some(t!("workflow.print.blocker.invalid_copies").into());
        };
        let status = self.status_of(id);
        if let Err(reason) = self.proof_ready(a, copies) {
            if let peelwell::device::Readiness::Supplies(
                peelwell::stock::usage::RunRefusal::RollBalance(left),
            ) = reason
                && self.roll_status().is_none()
                && self.loaded_stock().is_some()
            {
                return Some(tn!("press.inventory.stock_short", left));
            }
            return Some(readiness_text(reason, a, status));
        }
        let job = match self.job_for(a, copies) {
            Ok(job) => job,
            Err(e) => return Some(e),
        };
        let model = job.model;
        if let Err(issue) = peelwell::device::validate_proof_job(&job) {
            return Some(job_issue_text(issue));
        }
        let Some(printer) = self.selected_printer() else {
            return Some(match self.selected_name() {
                Some(name) => t!("workflow.print.blocker.verify_printer", printer = name),
                None => t!("workflow.print.blocker.choose_printer").into(),
            });
        };
        if rune::tooling::headless_run().is_some()
            && !printer.is_virtual()
            && !super::printer::simulated_niimbot(&printer.id)
            && !peelwell::device::simulated_driver(&printer.id)
        {
            return Some(t!("workflow.print.blocker.headless").into());
        }
        if !printer.supported(self.experimental()) {
            return Some(t!(
                "workflow.print.blocker.unsupported",
                printer = printer.name
            ));
        }
        if self.needs_speed_printer(a) {
            return Some(t!("workflow.print.blocker.needs_speed").into());
        }
        if let Some(reason) = self.numbered_link_blocker(a, &printer.id) {
            return Some(reason);
        }
        if let Some(other) = printer
            .model()
            .filter(|m| m.name != model.name && !printer.is_virtual())
        {
            return Some(t!(
                "workflow.print.blocker.wrong_model",
                approved = peelwell::printers::display_name(model.name),
                printer = printer.name,
                printer_model = other.name,
                model = model.name
            ));
        }
        if self.handle.is_none() {
            return Some(t!("workflow.print.blocker.no_session").into());
        }
        None
    }

    pub(super) fn supplies(
        &self,
    ) -> Result<Option<peelwell::device::Supplies<'_>>, peelwell::device::Readiness> {
        let Some(endpoint) = self.printer.as_deref().filter(|&id| id != VIRTUAL_PRINTER) else {
            return Ok(None);
        };
        let inventory = self.stock_ui.inventory.as_ref().ok_or_else(|| {
            peelwell::device::Readiness::Inventory(
                self.stock_ui
                    .error
                    .clone()
                    .unwrap_or_else(|| t!("inventory.read_error", detail = "").trim_end().into()),
            )
        })?;
        let verified = match &self.link {
            Link::Verified { info, .. } => info.as_ref(),
            _ => None,
        };
        Ok(Some(peelwell::device::Supplies {
            inventory,
            endpoint,
            verified,
        }))
    }

    pub fn proof_ready(
        &self,
        a: &peelwell::Approval,
        copies: u32,
    ) -> Result<Option<peelwell::numbering::SerialRange>, peelwell::device::Readiness> {
        peelwell::device::plan_run(
            &self.project,
            a,
            self.status_of(a.id) == ApprovalStatus::Current,
            copies,
            self.supplies()?,
            false,
        )
        .map(|plan| plan.serials)
    }

    pub fn queue_ready(
        &self,
        a: &peelwell::Approval,
        copies: u32,
    ) -> Result<u32, peelwell::device::Readiness> {
        peelwell::device::plan_run(
            &self.project,
            a,
            self.status_of(a.id) == ApprovalStatus::Current,
            copies,
            self.supplies()?,
            true,
        )
        .map(|plan| plan.copies)
    }

    /// The loaded stock roll, when its count alone stops the selected run: the printer
    /// reports no count of its own, and stock says too few labels are left.
    pub fn stock_count_short(&self) -> Option<u64> {
        if self.roll_status().is_some() {
            return None;
        }
        let proof = &self.project.approvals[self.approval_ix(self.selected_approval?)?];
        match self.proof_ready(proof, self.copies()?) {
            Err(peelwell::device::Readiness::Supplies(
                peelwell::stock::usage::RunRefusal::RollBalance(_),
            )) => self.loaded_stock().map(|(_, roll)| roll.id),
            _ => None,
        }
    }

    pub fn roll_status(&self) -> Option<peelwell::roll::RollStatus> {
        if let Link::Verified { info: Some(v), .. } = &self.link {
            v.roll_status()
        } else {
            None
        }
    }

    fn expected_roll(&self) -> Option<peelwell::roll::ExpectedRoll> {
        if let Link::Verified { info: Some(v), .. } = &self.link {
            v.expected_roll()
        } else {
            None
        }
    }

    pub fn loaded_stock(&self) -> Option<(&peelwell::stock::Product, &peelwell::stock::Roll)> {
        let printer = self
            .printer
            .as_deref()
            .filter(|&id| id != VIRTUAL_PRINTER)?;
        self.stock_ui.inventory.as_ref()?.loaded_roll(printer)
    }

    pub fn product_for_stock(
        &self,
        model: &peelwell::printers::Model,
        media: peelwell::Media,
        stock: peelwell::Stock,
        selected: Option<&peelwell::stock::Selection>,
        size: peelwell::labels::Preset,
    ) -> Option<&peelwell::stock::Product> {
        let inventory = self.stock_ui.inventory.as_ref()?;
        let loaded = self.loaded_stock().map(|(product, _)| product.id.as_str());
        inventory.product_for_proof(model, media, stock, selected, size, loaded)
    }

    pub fn stock_on_hand(&self, product: &peelwell::stock::Product) -> Option<(usize, u64)> {
        let inventory = self.stock_ui.inventory.as_ref()?;
        let observed = self
            .loaded_stock()
            .and_then(|(_, roll)| Some((roll.id, self.roll_estimate()?.left)));
        Some(inventory.on_hand(&product.id, observed))
    }

    pub fn coverage(&self, product: &peelwell::stock::Product, needed: u32) -> Option<String> {
        let (rolls, left) = self.stock_on_hand(product)?;
        Some(t!(
            "press.inventory.coverage",
            needed = tn!("count.labels", needed),
            name = product.name.as_str(),
            rolls = tn!(
                "press.inventory.rolls_needed",
                needed.div_ceil(product.labels_per_roll)
            ),
            held = crate::i18n::count(rolls),
            left = tn!("count.labels", left)
        ))
    }

    pub fn tag_suggestion(&self) -> Option<&peelwell::stock::Product> {
        let Link::Verified { info: Some(v), .. } = &self.link else {
            return None;
        };
        let model = self.selected_printer()?.model()?;
        let code = v.stock_code.as_deref()?;
        let tagged = peelwell::labels::tagged_stock(&model, code)?;
        let exact = peelwell::labels::tagged_product_id(code);
        let mut products = self
            .stock_ui
            .inventory
            .as_ref()?
            .products
            .iter()
            .filter(|p| {
                exact.is_none_or(|id| p.id == id)
                    && p.fits(&model)
                    && peelwell::labels::same_size(
                        tagged.size,
                        peelwell::labels::Preset {
                            across_mm: p.across_mm,
                            along_mm: p.along_mm,
                        },
                    )
                    && v.roll
                        .is_none_or(|(_, total)| p.labels_per_roll == u32::from(total))
                    && v.roll_type
                        .is_none_or(|ty| ty == 0 || ty == p.media.label_type())
            });
        let product = products.next()?;
        products.next().is_none().then_some(product)
    }

    fn stock_assignment(&self) -> (Option<u64>, Option<u64>) {
        self.stock_ui
            .inventory
            .as_ref()
            .zip(self.printer.as_deref())
            .map(|(stock, id)| stock.assignment(id))
            .unwrap_or_default()
    }

    pub(super) fn refresh_stock_usage(&mut self) {
        self.stock_ui.refresh();
        if self
            .stock_ui
            .inventory
            .as_ref()
            .is_some_and(|s| s.needs_settlement(&self.project))
        {
            match peelwell::stock::Stock::update(|stock| stock.apply_confirmed(&self.project)) {
                Ok(()) => self.stock_ui.refresh(),
                Err(error) => self.say(Tone::Bad, error),
            }
        }
    }

    pub fn labels_left(&self) -> Option<u32> {
        self.supplies().ok().flatten().and_then(|s| s.labels_left())
    }

    pub fn review_roll_segment(&mut self) {
        let Some(copies) = self.copies() else { return };
        let Some(proof) = self
            .selected_approval
            .and_then(|id| self.approval_ix(id))
            .map(|ix| &self.project.approvals[ix])
        else {
            return;
        };
        let Ok(left) = self.queue_ready(proof, copies) else {
            return;
        };
        if copies <= left || self.print_blocker_for(Some(left)).is_some() {
            return;
        }
        reset(&mut self.f.copies, &left.to_string());
        self.errors.copies = None;
        self.ask_print();
        if let Some(review) = &mut self.pending_send
            && !review.sample
        {
            review.remainder = copies - left;
        }
    }

    fn verified_sample_routine(&self) -> Option<(&str, &str)> {
        let Link::Verified {
            info: Some(info), ..
        } = &self.link
        else {
            return None;
        };
        Some((&info.model, info.sample_routine.as_deref()?))
    }

    pub fn sample_check(&self) -> Option<SampleCheck> {
        let (model, routine) = self.verified_sample_routine()?;
        Some(
            self.prefs
                .settings
                .routine_samples
                .get(model)
                .and_then(|routines| {
                    routines.get(&sample_key(&self.selected_printer()?.id, routine))
                })
                .copied()
                .unwrap_or_default(),
        )
    }

    pub fn accept_sample(&mut self) {
        if self.job.is_some() || self.sample_check() != Some(SampleCheck::Printed) {
            return;
        }
        // The printer's first sample doubles as the test label: accepting it answers both.
        self.test_check = None;
        let Some((model, routine)) = self.verified_sample_routine() else {
            return;
        };
        let Some(printer) = self.selected_printer() else {
            return;
        };
        let (model, routine) = (model.to_owned(), sample_key(&printer.id, routine));
        self.change_settings(|s| {
            if let Some(state) = s
                .routine_samples
                .get_mut(&model)
                .and_then(|routines| routines.get_mut(&routine))
                && *state == SampleCheck::Printed
            {
                *state = SampleCheck::Accepted;
            }
        });
    }

    /// Print, from the button or Ctrl+P: only ever opens the confirmation.
    pub fn ask_print(&mut self) {
        match self.sample_check() {
            Some(SampleCheck::Needed) => self.ask_sample(),
            Some(SampleCheck::Printed) => {
                self.open_tab(Tab::Press);
                self.say(Tone::Info, t!("press.sample.check_detail"));
            }
            _ => self.ask_print_of(None),
        }
    }

    /// Opens the confirmation for one sample label, leaving the batch's copies as they are.
    /// Outside a numbered run the sample is a test label: once it prints it's recorded as a
    /// misprint with its replacement, so the labels still to print stay what the order needs.
    pub fn ask_sample(&mut self) {
        self.ask_print_of(Some(1));
        let test = self
            .pending_send
            .as_ref()
            .is_some_and(|review| self.tests_with_label(review.approval));
        if let Some(review) = &mut self.pending_send {
            review.test = test;
        }
    }

    /// The confirmation for `sample` labels, or with `None` the copies the batch field holds.
    pub(super) fn ask_print_of(&mut self, sample: Option<u32>) {
        self.queue.cancel_review();
        self.pending_send = None;
        self.open_tab(Tab::Press);
        let count = sample.or_else(|| self.copies());
        match self.print_blocker_for(count) {
            Some(why) => {
                self.say(Tone::Warn, why);
            }
            None => {
                if let (Some(approval), Some(copies)) = (self.selected_approval, count) {
                    self.pending_send = self.printer.clone().map(|printer| PendingSend {
                        request: peelwell::new_id(),
                        preparing: false,
                        assignment: self.stock_assignment(),
                        approval,
                        copies,
                        sample: sample.is_some(),
                        settings: self.applied_profile(),
                        print_mode: self
                            .approval_ix(approval)
                            .map_or_else(Default::default, |i| {
                                self.project.approvals[i].print_mode
                            }),
                        printer,
                        usb_identity: self.verified_usb(),
                        roll: self.expected_roll(),
                        stock_confirmed: false,
                        remainder: 0,
                        test: false,
                    });
                    self.prompt = Some(Prompt::ConfirmPrint { approval, copies });
                }
            }
        }
    }

    /// For user-initiated ledger changes require the displayed revision to still be on disk.
    pub(super) fn persist_ledger(
        &mut self,
        change: impl FnOnce(&mut Project) -> Result<(), String>,
    ) -> Result<(), String> {
        self.persist_ledger_with(change, std::convert::identity)
    }

    pub(super) fn persist_ledger_with(
        &mut self,
        change: impl FnOnce(&mut Project) -> Result<(), String>,
        explain: impl FnOnce(String) -> String,
    ) -> Result<(), String> {
        if self.dirty() {
            return Err(t!("workflow.print.ledger_unsaved").into());
        }
        let path = self
            .path
            .as_ref()
            .ok_or(t!("workflow.print.ledger_no_file"))?;
        let mut next = self.project.clone();
        change(&mut next).map_err(explain)?;
        next.save(path)?;
        self.project = next;
        Ok(())
    }

    /// The proof and whether its stock is ticked as loaded, when the run under review goes to
    /// a printer that can't report its stock.
    pub fn stock_check(&self) -> Option<(&peelwell::Approval, bool)> {
        let review = self.pending_send.as_ref()?;
        let proof = &self.project.approvals[self.approval_ix(review.approval)?];
        (review.printer != VIRTUAL_PRINTER
            && proof.target_model().ok()?.requires_stock_confirmation())
        .then_some((proof, review.stock_confirmed))
    }

    pub fn toggle_stock_check(&mut self) {
        if matches!(self.prompt, Some(Prompt::ConfirmPrint { .. }))
            && let Some(review) = &mut self.pending_send
        {
            review.stock_confirmed = !review.stock_confirmed;
        }
    }

    pub fn confirm_print(&mut self, approval: u64, copies: u32) {
        if self.stock_check().is_some_and(|(_, checked)| !checked) {
            return self.say(Tone::Warn, t!("workflow.print.confirm_stock"));
        }
        let numbered = self
            .project
            .approvals
            .iter()
            .any(|a| a.id == approval && a.numbered.is_some());
        if !numbered || self.printer.as_deref() == Some(VIRTUAL_PRINTER) {
            return self.confirm_prepared(approval, copies, None);
        }
        if !matches!(self.prompt, Some(Prompt::ConfirmPrint {approval: id, copies:n}) if (id,n)==(approval,copies))
        {
            return;
        }
        let Some(review) = self.pending_send.as_mut() else {
            return;
        };
        if review.preparing || review.approval != approval || review.copies != copies {
            return;
        }
        review.preparing = true;
        let request = review.request.clone();
        let settings = review.settings.clone();
        let simulated = super::printer::simulated_niimbot(&review.printer);
        let experimental = self.experimental();
        if simulated {
            let result = worker(
                || {
                    self.project
                        .prepare_numbered_segment(approval, copies, &settings, experimental)
                },
                || t!("workflow.print.worker_stopped").into(),
            );
            return self.finish_preflight(&request, approval, copies, result);
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let project = self.project.clone();
        self.say(Tone::Info, t!("workflow.print.checking_numbered"));
        let spawned = std::thread::Builder::new()
            .name("peelwell-numbered-proofs".into())
            .spawn(move || {
                let result = worker(
                    || project.prepare_numbered_segment(approval, copies, &settings, experimental),
                    || t!("workflow.print.worker_stopped").into(),
                );
                handle.update(move |s: &mut Studio, _| {
                    s.finish_preflight(&request, approval, copies, result)
                });
            });
        if let Err(e) = spawned {
            self.pending_send = None;
            self.prompt = None;
            self.say(
                Tone::Bad,
                t!(
                    "workflow.print.numbered_check_failed",
                    error = e.to_string()
                ),
            );
        }
    }

    fn finish_preflight(
        &mut self,
        request: &str,
        approval: u64,
        copies: u32,
        result: Result<Option<peelwell::device::PreparedNumbered>, String>,
    ) {
        if self
            .pending_send
            .as_ref()
            .is_none_or(|p| p.request != request)
            || !matches!(self.prompt,Some(Prompt::ConfirmPrint {approval: id, copies:n}) if (id,n)==(approval,copies))
        {
            return;
        }
        match result {
            Ok(pages) => self.confirm_prepared(approval, copies, pages),
            Err(e) => {
                self.prompt = None;
                self.pending_send = None;
                self.say(
                    Tone::Bad,
                    t!("workflow.print.nothing_reserved", error = e.to_string()),
                );
            }
        }
    }

    fn confirm_prepared(
        &mut self,
        approval: u64,
        copies: u32,
        numbered: Option<peelwell::device::PreparedNumbered>,
    ) {
        let showing = matches!(self.prompt.take(), Some(Prompt::ConfirmPrint {
            approval: id,
            copies: n,
        }) if (id, n) == (approval, copies));
        let approved = self.pending_send.take();
        if let Some(why) = self.print_blocker_for(Some(copies)) {
            return self.say(Tone::Warn, why);
        }
        let (Some(handle), Some(printer)) = (
            self.handle
                .clone()
                .filter(|_| super::printer::real_hardware()),
            self.selected_printer(),
        ) else {
            return;
        };
        let printer_id = printer.id.clone();
        let printer_name = printer.name.clone();
        let settings = self.applied_profile();
        let roll = self.roll_status();
        let expected_roll = self.expected_roll();
        let Some(review) = approved else { return };
        if !showing
            || self.tab != Tab::Press
            || self.settings_open
            || self.library_open
            || review.approval != approval
            || review.copies != copies
            || review.settings != settings
            || Some(review.print_mode)
                != self
                    .approval_ix(approval)
                    .map(|i| self.project.approvals[i].print_mode)
            || review.printer != printer_id
            || review.usb_identity != self.verified_usb()
            || review.roll != expected_roll
            || self.selected_approval != Some(approval)
            || (!review.sample
                && (self.copies() != Some(copies)
                    || matches!(
                        self.sample_check(),
                        Some(SampleCheck::Needed | SampleCheck::Printed)
                    )))
        {
            return self.say(Tone::Warn, t!("workflow.print.run_changed"));
        }
        if printer_id == VIRTUAL_PRINTER {
            return self.virtual_print(approval, copies);
        }
        let simulated = super::printer::simulated_niimbot(&printer_id);
        let scenario = match super::printer::simulation().transpose() {
            Ok(scenario) => scenario.filter(|_| simulated),
            Err(error) => return self.say(Tone::Bad, error),
        };
        let simulated_link = scenario.and_then(peelwell::device::Scenario::link);
        if simulated
            && simulated_link.is_none()
            && !scenario.is_some_and(peelwell::device::Scenario::records_run)
        {
            let queued = match self.take_queue_job(approval, copies, false) {
                Ok(queued) => queued,
                Err(error) => return self.say(Tone::Bad, error),
            };
            // Scripted verification only: the confirmation was reached, nothing is sent and
            // no count changes.
            self.reset_copies();
            self.say(
                Tone::Info,
                tn!("workflow.print.simulated_confirmed", copies, id = approval),
            );
            return self.advance_queue(queued);
        }
        let Some(ix) = self.approval_ix(approval) else {
            return;
        };
        let proof = self.project.approvals[ix].clone();
        let model = match proof.target_model() {
            Ok(model) => model,
            Err(e) => return self.say(Tone::Bad, e),
        };
        let experimental = self.experimental();
        let verified_usb = review.usb_identity;
        let (stock_print_guard, queued, writer) =
            match self.reserve_dispatch(&review, ix, &printer_name, roll, numbered.as_ref()) {
                Ok(reservation) => reservation,
                Err(error) => return self.say(Tone::Bad, error),
            };
        self.notice = None;
        if self.prefs.settings.remember_printer {
            let (id, name) = (printer_id.clone(), printer_name.clone());
            self.change_settings(|s| {
                s.last_printer = Some(id);
                s.last_printer_name = Some(name);
            });
        }
        let observed = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let saved_at_dispatch = std::sync::Arc::new(std::sync::Mutex::new(DispatchSnapshot {
            project: self.project.clone(),
            writer,
        }));
        let control = (model.vendor == peelwell::printers::Vendor::Niimbot).then(|| {
            let count = observed.clone();
            let window = handle.clone();
            let mut control = peelwell::device::PrintControl::new(move |n| {
                if count.fetch_max(n, std::sync::atomic::Ordering::AcqRel) < n {
                    window.update(|_: &mut Studio, _| {});
                }
            });
            watch_reserved_design(&mut control, saved_at_dispatch.clone());
            let snapshot = saved_at_dispatch.clone();
            let window = handle.clone();
            control.set_checkpoint(move |counts| {
                checkpoint_transfer(&snapshot, counts)?;
                let publish = checkpoint_display(snapshot.clone(), approval, counts);
                window.update(move |studio, _| publish(studio));
                Ok(())
            });
            let reviewed = self
                .verified_sample_routine()
                .zip(self.sample_check())
                .map(|((_, routine), check)| (routine, check));
            control.set_reviewed_sample(model.name, reviewed);
            control
        });
        self.job = Some(Job {
            _stock_print_guard: stock_print_guard,
            observed,
            control: control.clone(),
            started: std::time::Instant::now(),
            remainder: review.remainder,
            approval,
            copies,
            printer: printer_name.clone(),
            endpoint: printer_id.clone(),
            queued,
            saved_at_dispatch,
            test: review.test,
        });
        self.say_unless_warning(
            Tone::Info,
            tn!("workflow.print.sending", copies, printer = printer_name),
        );
        peelwell::print_log::describe_job(self.path.as_deref(), &proof.name, approval, copies);
        if let Some(scenario) = scenario.filter(|_| simulated_link.is_none()) {
            let result = self.simulated_dispatch(scenario, &model, roll, copies);
            return self.finish_print(approval, copies, result);
        }
        let spawned = std::thread::Builder::new()
            .name("peelwell-print".into())
            .spawn(move || {
                let result = print_worker(|| {
                    let job =
                        proof
                            .segment_job(copies, &settings, experimental)
                            .map_err(|detail| peelwell::device::PrintFailure {
                                problem: peelwell::device::Problem::Unsupported,
                                uncertain: false,
                                detail,
                                transfers: None,
                                refusal: None,
                            })?;
                    peelwell::device::print_controlled_pages(
                        peelwell::device::PrintDestination::new(
                            simulated_link.unwrap_or(&printer_id),
                            verified_usb,
                        ),
                        &job,
                        expected_roll,
                        numbered.as_ref(),
                        proof.date.as_ref(),
                        review.stock_confirmed,
                        control,
                    )
                });
                handle.update(move |s: &mut Studio, _| s.finish_print(approval, copies, result));
            });
        if let Err(e) = spawned {
            self.job = None;
            match self.persist_ledger(|p| p.settle_transfer(approval, Default::default())) {
                Ok(()) => self.say(
                    Tone::Bad,
                    t!(
                        "workflow.print.worker_failed_released",
                        error = e.to_string()
                    ),
                ),
                Err(save) => self.say(
                    Tone::Bad,
                    t!(
                        "workflow.print.worker_failed_reconcile",
                        id = approval,
                        error = save
                    ),
                ),
            }
            self.refresh_stock_usage();
            self.reset_copies();
        }
    }

    fn reserve_dispatch(
        &mut self,
        review: &PendingSend,
        ix: usize,
        printer_name: &str,
        roll: Option<peelwell::roll::RollStatus>,
        numbered: Option<&peelwell::device::PreparedNumbered>,
    ) -> Result<(std::fs::File, bool, Option<peelwell::TransferWriter>), String> {
        if let Err(error) =
            peelwell::device::PrintDestination::new(&review.printer, review.usb_identity)
                .check_reviewed_usb()
        {
            self.link = Link::Unchecked;
            return Err(error.detail);
        }
        if let Some(reason) =
            self.numbered_link_blocker(&self.project.approvals[ix], &review.printer)
        {
            return Err(reason);
        }
        let (approval, copies) = (review.approval, review.copies);
        let opened = self
            .path
            .clone()
            .ok_or(t!("workflow.print.ledger_no_file"))?;
        let owner = Some(peelwell::stock::usage::Owner {
            path: opened.canonicalize().map_err(|e| e.to_string())?,
            title: self.project.title.clone(),
            identity: self.project.identity.as_ref().map(|i| i.id.clone()),
            approval,
        });
        let stock_print_guard = peelwell::stock::Stock::hold_loaded_stock()?;
        let mut writer = None;
        let mut ledger_saved = false;
        // Save the segment while the inventory lock still binds its consumables. Nothing
        // can reach the printer until both durable writes have succeeded.
        if let Err(error) = peelwell::stock::Stock::update(|stock| {
            let usage = stock.bind_run(
                &review.printer,
                &self.project.approvals[ix],
                copies,
                roll.map(|r| r.left()),
                review.assignment,
                owner,
            )?;
            let saved = (|| {
                if self.dirty() {
                    return Err(t!("workflow.print.ledger_unsaved").into());
                }
                let path = opened.as_path();
                let mut p = self.project.clone();
                p.reserve_prepared_segment(
                    approval,
                    copies,
                    roll.map(|mut balance| {
                        if let Some(observed) = &review.roll {
                            balance.used = observed.reported_used;
                        }
                        balance
                    }),
                    review.settings.clone(),
                    numbered,
                )?;
                let segment = p.approvals[ix]
                    .segments
                    .last_mut()
                    .ok_or("Missing reserved segment")?;
                segment.stock_usage = usage;
                segment.printer = Some(printer_name.to_owned());
                let wire = !super::printer::simulated_niimbot(&review.printer)
                    || super::printer::simulation()
                        .transpose()?
                        .and_then(peelwell::device::Scenario::link)
                        .is_some();
                if p.approvals[ix].target_model()?.vendor == peelwell::printers::Vendor::Niimbot
                    && wire
                {
                    writer = Some(p.save_for_dispatch(path, approval)?);
                } else {
                    p.save(path)?;
                }
                self.project = p;
                Ok(())
            })();
            ledger_saved = saved.is_ok();
            saved
        }) {
            self.stock_ui.refresh();
            let error = &error.to_owned();
            // The design now holds a reserved run that stock never recorded. Nothing was
            // sent, so counting it as 0 releases it.
            return Err(if ledger_saved {
                tn!(
                    "workflow.print.reserved_without_stock",
                    copies,
                    error = error
                )
            } else {
                t!("workflow.print.reserve_failed", error = error)
            });
        }
        let queued = match self.take_queue_job(approval, copies, true) {
            Ok(queued) => queued,
            Err(error) => {
                drop(writer);
                let released =
                    self.persist_ledger(|p| p.settle_transfer(approval, Default::default()));
                self.refresh_stock_usage();
                self.reset_copies();
                let message = match released {
                    Ok(()) => error,
                    Err(save) => format!(
                        "{error}\n{}",
                        t!(
                            "workflow.print.worker_failed_reconcile",
                            id = approval,
                            error = save
                        )
                    ),
                };
                return Err(message);
            }
        };
        Ok((stock_print_guard, queued, writer))
    }

    fn simulated_dispatch(
        &self,
        scenario: peelwell::device::Scenario,
        model: &peelwell::printers::Model,
        roll: Option<peelwell::roll::RollStatus>,
        copies: u32,
    ) -> Result<peelwell::device::Verified, peelwell::device::PrintFailure> {
        use peelwell::device::Scenario;
        print_worker(|| {
            peelwell::print_log::record(model.name, || {
                if scenario == Scenario::WorkerPanic {
                    panic!("simulated print worker failure")
                } else if let Some(failure) = (scenario == Scenario::RunsOut)
                    .then(|| peelwell::device::simulated_run_out(roll, copies))
                    .flatten()
                {
                    Err(failure)
                } else if scenario == Scenario::Interrupted {
                    Err(peelwell::device::PrintFailure {
                        problem: peelwell::device::Problem::Interrupted,
                        detail: t!("workflow.print.simulated_interruption").into(),
                        uncertain: true,
                        transfers: None,
                        refusal: None,
                    })
                } else {
                    let mut info = super::printer::sim_verified(model, 1);
                    super::printer::dress_simulated_roll(
                        &mut info,
                        model,
                        self.simulated_label(model),
                        scenario,
                    );
                    if scenario == Scenario::PairingChanged {
                        info.connection_warning =
                            Some(super::printer::SIMULATED_PAIRING_WARNING.into());
                    }
                    info.roll = roll.map(|r| (r.used + copies as u16, r.total));
                    info.roll_tag = roll.map(|r| r.tag);
                    info.starting_roll = roll;
                    info.roll_printed = if roll.is_some() { copies as u16 } else { 0 };
                    Ok(info)
                }
            })
        })
    }

    pub fn finish_print(
        &mut self,
        approval: u64,
        copies: u32,
        result: Result<peelwell::device::Verified, peelwell::device::PrintFailure>,
    ) {
        if !self
            .job
            .as_ref()
            .is_some_and(|j| j.approval == approval && j.copies == copies)
        {
            return;
        }
        self.record_print_link(approval, &result);
        let completed_job = self.job.take().expect("matched running job");
        let (mut snapshot, writer) = {
            let mut saved = completed_job
                .saved_at_dispatch
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (saved.project.clone(), saved.writer.take())
        };
        let observed = completed_job
            .observed
            .load(std::sync::atomic::Ordering::Acquire)
            .min(copies);
        let (counts, done) = match &result {
            Ok(_) => (
                peelwell::device::TransferCounts {
                    confirmed: copies,
                    pending: 0,
                },
                tn!("workflow.print.printed", copies, id = approval),
            ),
            Err(failure) => {
                // A worker unwind has no return value. The last durable checkpoint bounds
                // which labels the worker could have exposed before unwinding.
                let prior = snapshot
                    .approvals
                    .iter()
                    .find(|a| a.id == approval)
                    .and_then(|a| a.segments.last());
                let confirmed = observed.max(prior.map_or(0, |s| s.confirmed));
                let counts = failure
                    .transfers
                    .unwrap_or(peelwell::device::TransferCounts {
                        confirmed,
                        pending: if failure.uncertain {
                            prior
                                .map_or(copies, |s| s.reserved - s.released)
                                .saturating_sub(confirmed)
                        } else {
                            0
                        },
                    });
                let message = if counts.pending != 0 && counts.confirmed != 0 {
                    format!(
                        "{} {}",
                        failure_text(failure),
                        t!(
                            "press.live.settlement",
                            printed = counts.confirmed,
                            pending = counts.pending
                        )
                    )
                } else if counts.confirmed != 0 {
                    failure_text(failure)
                } else if failure.uncertain {
                    t!(
                        "workflow.print.interrupted",
                        failure = failure_text(failure),
                        id = approval
                    )
                } else {
                    let mut message = tn!(
                        "workflow.print.nothing_printed",
                        copies,
                        failure = failure_text(failure)
                    );
                    if let Some(check) = self.previous_last_label(&failure.detail) {
                        message.push(' ');
                        message.push_str(&check);
                    }
                    message
                };
                (counts, message)
            }
        };
        // A successful handshake can identify a roll even when no previous verify ran.
        if let Ok(info) = &result
            && let Some(status) = info.starting_roll
            && let Some(segment) = snapshot
                .approvals
                .iter_mut()
                .find(|a| a.id == approval)
                .and_then(|a| a.segments.last_mut())
        {
            segment.roll = Some(status);
        }
        // The labels ran out or didn't feed: the run waits for a roll change.
        let ran_out = result
            .as_ref()
            .is_err_and(|f| peelwell::device::names_media_fault(&f.detail));
        let mut test_label = None;
        let recorded = snapshot.settle_transfer(approval, counts).and_then(|()| {
            if let Some(segment) = snapshot
                .approvals
                .iter_mut()
                .find(|a| a.id == approval)
                .and_then(|a| a.segments.last_mut())
            {
                if counts.pending == 0 {
                    segment.settled_at = Some(chrono::Utc::now());
                }
                segment.ran_out |= ran_out;
            }
            // A test label after a roll change is a misprint with its own replacement, saved
            // with its count. A failure to record it leaves the label counted as printed.
            if completed_job.test && counts.confirmed == 1 && counts.pending == 0 {
                test_label = Some(snapshot.record_test_label(approval));
            }
            if let Some(writer) = writer {
                writer.finish(&snapshot)
            } else {
                snapshot.save(
                    self.path
                        .as_ref()
                        .ok_or(t!("workflow.print.no_project_file"))?,
                )
            }
        });
        let settled = completed_job.queued
            && recorded.is_ok()
            && !result.as_ref().is_err_and(|f| f.uncertain);
        let connection_warning = result
            .as_ref()
            .ok()
            .and_then(|info| info.connection_warning.as_deref());
        // A warning about the connection pauses the queue for the person to look.
        let advance = settled
            && result.is_ok()
            && connection_warning.is_none()
            && !completed_job
                .control
                .as_ref()
                .is_some_and(peelwell::device::PrintControl::stopping);
        if recorded.is_ok() {
            // Keep any artwork typed while the job ran. The dispatch snapshot owns the new
            // durable revision and the production totals.
            if self.dirty() {
                snapshot.job_card.clone_from(&self.project.job_card);
                snapshot.title = self.project.title.clone();
                snapshot.master = self.project.master.clone();
                snapshot.variants = self.project.variants.clone();
            }
            self.project = snapshot;
        }
        let consolidated = recorded.is_ok();
        let sample_recorded = copies == 1 && consolidated;
        let (tone, detail) =
            settlement_notice(recorded, approval, result.is_ok(), done, connection_warning);
        self.say(tone, detail);
        if sample_recorded
            && let Ok(info) = &result
            && let Some(routine) = &info.sample_routine
        {
            self.change_settings(|s| {
                let check = s
                    .routine_samples
                    .entry(info.model.clone())
                    .or_default()
                    .entry(sample_key(&completed_job.endpoint, routine))
                    .or_default();
                if *check == SampleCheck::Needed {
                    *check = SampleCheck::Printed;
                }
            });
        }
        drop(completed_job._stock_print_guard);
        if consolidated {
            self.refresh_stock_usage();
        }
        self.reset_copies();
        if completed_job.remainder > 0 && result.is_ok() {
            reset(&mut self.f.copies, &completed_job.remainder.to_string());
        }
        if consolidated {
            self.follow_queue();
        }
        self.after_roll_change_print(
            approval,
            completed_job.test,
            ran_out && consolidated,
            result.is_ok() && consolidated,
            test_label,
        );
        if self.settle_queue(settled) {
            self.advance_queue(advance && self.sample_check() != Some(SampleCheck::Printed));
        }
    }

    /// When a job stops before printing because the labels ran out or didn't feed, the last
    /// label of the run just before it may not have come out whole either, though the printer
    /// counted it. Names that run so the operator checks it.
    fn previous_last_label(&self, detail: &str) -> Option<String> {
        if !peelwell::device::names_media_fault(detail) {
            return None;
        }
        let (at, proof) = self.project.last_counted_run()?;
        (chrono::Utc::now() - at < chrono::Duration::minutes(PREVIOUS_RUN_MINUTES)).then(|| {
            t!(
                "workflow.print.check_previous_label",
                name = proof.name,
                id = proof.id
            )
        })
    }

    pub fn ask_reconcile(&mut self, approval: u64) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.print.wait_before_reconciling"));
        }
        reset(&mut self.f.reconcile, "");
        self.errors.reconcile = None;
        self.prompt = Some(Prompt::Reconcile { approval });
    }

    pub fn confirm_reconcile(&mut self, approval: u64) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.print.wait_before_reconciling"));
        }
        let open = self.unconfirmed_of(approval);
        let count = match parse_count(&self.f.reconcile.text) {
            Some(n) if n <= open => n,
            _ => {
                self.errors.reconcile = Some(tn!("workflow.print.reconcile_range", open));
                return;
            }
        };
        self.prompt = None;
        if open == 0 {
            return self.say(Tone::Info, t!("workflow.print.nothing_to_reconcile"));
        }
        let result = peelwell::stock::Stock::hold_reconciliation()
            .and_then(|_activity| self.persist_ledger(|p| p.reconcile_count(approval, count)));
        match result {
            Ok(()) => {
                self.reset_copies();
                let counted = t!(
                    "workflow.print.reconciled",
                    confirmed = crate::i18n::count(count),
                    returned = crate::i18n::count(open - count),
                    id = approval
                );
                // Once nothing is left to count, the interruption is settled. The printer
                // itself hasn't been heard from since, so it goes back to unchecked.
                if matches!(&self.link, Link::Failed { interrupted_proof: Some((path, id)), .. }
                    if Some(path) == self.path.as_ref() && *id == approval)
                {
                    self.link = Link::Unchecked;
                    self.say(
                        Tone::Good,
                        format!("{counted} {}", t!("workflow.print.reconciled_verify")),
                    );
                } else {
                    self.say(Tone::Good, counted);
                }
                self.refresh_stock_usage();
                self.follow_queue();
            }
            Err(e) => self.say(
                Tone::Bad,
                t!("workflow.print.reconcile_failed", error = e.to_string()),
            ),
        }
    }

    /// Keeps the virtual printer in the list exactly while the setting is on.
    pub fn sync_virtual(&mut self) {
        let on = self.prefs.settings.virtual_printer;
        self.printers.retain(|p| !p.is_virtual());
        if on {
            self.printers.insert(
                0,
                Printer {
                    id: VIRTUAL_PRINTER.into(),
                    name: t!("workflow.print.virtual_printer_name").into(),
                    model: None,
                    rssi: None,
                    usb_identity: None,
                },
            );
        } else if self.printer.as_deref() == Some(VIRTUAL_PRINTER) {
            self.printer = None;
            self.link = Link::Unchecked;
        }
    }

    /// Runs the job's checks and saves the image the printer would receive. No counts change.
    pub(super) fn virtual_print(&mut self, approval: u64, copies: u32) {
        let Some(ix) = self.approval_ix(approval) else {
            return;
        };
        let a = &self.project.approvals[ix];
        let job = match self.job_for(a, copies) {
            Ok(job) => job,
            Err(e) => return self.say(Tone::Bad, e),
        };
        let model = job.model;
        let stem = format!("{}-{}-proof{}", self.project.title, a.name, a.id);
        let Some(dir) = virtual_prints_dir() else {
            return self.say(Tone::Bad, t!("workflow.print.virtual_no_folder"));
        };
        let result = self.project.next_range(a, copies).and_then(|range| {
            peelwell::device::virtual_run(&job, &dir, &stem, a.numbered.as_ref().zip(range))
        });
        match result {
            Ok(paths) => {
                let path = paths[0].clone();
                let queued = match self.take_queue_job(approval, copies, false) {
                    Ok(queued) => queued,
                    Err(error) => return self.say(Tone::Bad, error),
                };
                self.reset_copies();
                self.say_saved(
                    tn!("workflow.print.virtual_saved", copies, model = model.name),
                    path,
                );
                self.advance_queue(queued);
            }
            Err(e) => self.say(
                Tone::Bad,
                t!("workflow.print.virtual_refused", error = e.to_string()),
            ),
        }
    }

    /// The job an approval prints as: the model and media it was approved for, its frozen
    /// dots, and the density chosen for that model.
    pub fn job_for<'a>(
        &self,
        a: &'a peelwell::Approval,
        copies: u32,
    ) -> Result<peelwell::device::Job<'a>, String> {
        let model = a.target_model()?;
        a.segment_job(
            copies,
            &peelwell::profiles::AppliedProfile {
                density: self.density_for(&model),
                offset: self.offset_for(&model),
                profile: None,
            },
            self.experimental(),
        )
    }

    /// The model the selected proof was approved for, which decides the density range.
    pub fn job_model(&self) -> printers::Model {
        self.selected_approval
            .and_then(|id| self.approval_ix(id))
            .and_then(|ix| printers::named(self.project.approvals[ix].printer_name()))
            .or_else(|| self.project.master.printer_model())
            .or_else(|| printers::named(&self.prefs.settings.printer_model))
            .unwrap_or_else(printers::default_model)
    }

    /// The density a job on `model` uses: what was chosen for that model in Press, else the
    /// Settings default for the default model, else the model's own default.
    pub fn density_for(&self, model: &printers::Model) -> u8 {
        self.profile_for(model).density
    }

    pub fn set_density(&mut self, density: u8) {
        let model = self.job_model();
        let density = density.clamp(model.density_min, model.density_max);
        if self.active_profile(&model).is_some()
            && let Some(profile) = self.media_profile.as_mut()
        {
            profile.density = density;
            self.proof_revision += 1;
            self.profile_feedback = t!("workflow.print.density_changed").into();
        }
        self.density = density;
        self.density_model = model.name;
    }
}

#[cfg(test)]
mod settlement_tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Interruption {
        Between,
        DuringImage,
        ProcessExit,
        BeforeIdentification,
        AfterExposure,
        Replaced,
    }

    fn numbered_interruption(case: Interruption) {
        use peelwell::device::{PrintControl, TransferCounts};
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicU32, Ordering},
        };

        if !super::super::in_studio_sandbox() {
            return;
        }
        let path = std::path::PathBuf::from(std::env::var_os("PEELWELL_STUDIO_HOME").unwrap())
            .join("numbered.peelwell");
        if std::env::var_os("PEELWELL_CHECKPOINT_CHILD").is_none() {
            let name = std::thread::current().name().unwrap().to_owned();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name])
                .env("PEELWELL_CHECKPOINT_CHILD", "1")
                .env(
                    "PEELWELL_SIMULATED_PRINTER",
                    if case == Interruption::DuringImage {
                        "m3-disconnect-after-one"
                    } else {
                        "m3"
                    },
                )
                .status()
                .unwrap();
            assert_eq!(
                result.code(),
                Some(
                    if matches!(
                        case,
                        Interruption::ProcessExit
                            | Interruption::BeforeIdentification
                            | Interruption::AfterExposure
                    ) {
                        73
                    } else {
                        0
                    }
                )
            );
            if case == Interruption::Replaced {
                let err = Project::load(&path).unwrap_err();
                assert!(err.contains("1 confirmed and 0 awaiting a count"), "{err}");
                assert_eq!(std::fs::read(&path).unwrap(), b"replacement design");
                let backup = std::fs::read_dir(path.parent().unwrap())
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .find(|p| p.extension().is_some_and(|x| x == "reserved"))
                    .unwrap();
                assert!(err.contains(&backup.display().to_string()));
                std::fs::rename(&path, path.with_extension("replacement")).unwrap();
                std::fs::copy(backup, &path).unwrap();
            }
            let project = Project::load(&path).unwrap();
            let a = &project.approvals[0];
            let a_id = a.id;
            let segment = a.segments.last().unwrap();
            let confirmed = u32::from(case != Interruption::BeforeIdentification);
            let pending = u32::from(matches!(
                case,
                Interruption::DuringImage | Interruption::AfterExposure
            ));
            assert_eq!(
                (
                    segment.reserved,
                    segment.confirmed,
                    segment.pending(),
                    segment.released
                ),
                (3, confirmed, pending, 3 - confirmed - pending)
            );
            assert_eq!((a.sent, a.confirmed), (confirmed + pending, confirmed));
            assert_eq!(segment.serials.unwrap().at(2).unwrap(), 103);
            assert_eq!(project.next_range(a, 1).unwrap().unwrap().first, 104);
            let mut studio = Studio::boot();
            studio.replace_project(project, Some(path.clone()), false);
            let inventory = peelwell::stock::Stock::load().unwrap();
            assert_eq!(inventory.rolls[0].remaining, 225 - confirmed);
            let reservations: Vec<_> = inventory
                .reservations(inventory.rolls[0].id)
                .map(|r| r.open())
                .collect();
            assert_eq!(
                reservations,
                if pending == 0 { vec![] } else { vec![pending] }
            );
            if case == Interruption::AfterExposure {
                reset(&mut studio.f.reconcile, "0");
                studio.confirm_reconcile(a_id);
                assert_eq!(Project::load(&path).unwrap().approvals[0].unconfirmed(), 0);
            }
            return;
        }

        let mut studio = Studio::boot();
        let mut project = Project::demo();
        let model = project.master.printer_model().unwrap();
        (project.master.width_mm, project.master.height_mm) =
            peelwell::labels::design_size(&model, 50., 30.);
        project.master.set_built_in_layout(false).unwrap();
        project.master.dynamic_fields = true;
        project.master.layers.push(peelwell::Layer::placed(
            "Serial".into(),
            [8., 8., 180., 48.],
            peelwell::LayerKind::text("{serial}", 24., false, "left"),
        ));
        project.variants[0].stock = peelwell::Stock::White;
        project.variants[0].counter.start = 101;
        project.variants[0].counter.step = 1;
        let approval = project.approve(0).unwrap();
        project.save(&path).unwrap();
        studio.replace_project(project, Some(path.clone()), false);
        let endpoint = peelwell::device::Scenario::configured()
            .unwrap()
            .unwrap()
            .link()
            .unwrap();
        let assignment = peelwell::stock::Stock::update(|inventory| {
            let roll = inventory.add_rolls("m2-white-50x30", 1, "")?[0];
            inventory.set_loaded_roll(endpoint, Some(roll))?;
            Ok(inventory.assignment(endpoint))
        })
        .unwrap();
        let settings = peelwell::profiles::AppliedProfile {
            density: 2,
            ..Default::default()
        };
        let pages = studio
            .project
            .prepare_numbered_segment(approval, 3, &settings, false)
            .unwrap()
            .unwrap();
        let review = PendingSend {
            request: peelwell::new_id(),
            preparing: false,
            assignment,
            approval,
            copies: 3,
            sample: false,
            settings: settings.clone(),
            print_mode: Default::default(),
            printer: endpoint.into(),
            usb_identity: None,
            roll: None,
            stock_confirmed: true,
            remainder: 0,
            test: false,
        };
        studio.link = Link::Verified {
            at: 1,
            info: Some(super::super::printer::sim_verified(&model, 1)),
            by_print: false,
        };
        let (guard, queued, writer) = studio
            .reserve_dispatch(&review, 0, "M3", None, Some(&pages))
            .unwrap();
        if case == Interruption::BeforeIdentification {
            std::process::exit(73);
        }
        let saved = Arc::new(Mutex::new(DispatchSnapshot {
            project: studio.project.clone(),
            writer,
        }));
        let observed = Arc::new(AtomicU32::new(0));
        let live = observed.clone();
        let mut control = PrintControl::new(move |n| {
            live.store(n, Ordering::Release);
        });
        control.set_reviewed_sample("M3", Some(("sauto", SampleCheck::Accepted)));
        watch_reserved_design(&mut control, saved.clone());
        let stop = control.clone();
        let first_checkpoint = Arc::new(Mutex::new(None));
        let first = first_checkpoint.clone();
        let snapshot = saved.clone();
        let (display, updates) = std::sync::mpsc::channel();
        control.set_checkpoint(move |counts| {
            checkpoint_transfer(&snapshot, counts)?;
            display
                .send(checkpoint_display(snapshot.clone(), approval, counts))
                .unwrap();
            if counts
                == (TransferCounts {
                    confirmed: 1,
                    pending: 1,
                })
                && case == Interruption::AfterExposure
            {
                let mut other = Studio::boot();
                other.replace_project(Project::load(&path)?, Some(path.clone()), false);
                reset(&mut other.f.reconcile, "0");
                other.confirm_reconcile(approval);
                assert!(
                    other
                        .notice
                        .as_ref()
                        .unwrap()
                        .text
                        .contains(t!("workflow.print.wait_before_reconciling"))
                );
                assert_eq!(Project::load(&path)?.approvals[0].unconfirmed(), 1);
                std::process::exit(73);
            }
            if counts
                == (TransferCounts {
                    confirmed: 1,
                    pending: 0,
                })
            {
                let checkpoint = Project::load(&path)?;
                assert!(peelwell::stock::Stock::check_abandoned_checkpoint(&checkpoint).is_err());
                peelwell::stock::Stock::update(|inventory| inventory.apply_confirmed(&checkpoint))?;
                let inventory = peelwell::stock::Stock::load()?;
                assert!(
                    inventory
                        .reservations(inventory.rolls[0].id)
                        .next()
                        .is_some()
                );
                *first.lock().unwrap() = Some(checkpoint);
                match case {
                    Interruption::Between => stop.request_stop(),
                    Interruption::ProcessExit => std::process::exit(73),
                    Interruption::Replaced => {
                        peelwell::dirs::atomic_write(&path, b"replacement design").unwrap()
                    }
                    Interruption::DuringImage
                    | Interruption::AfterExposure
                    | Interruption::BeforeIdentification => {}
                }
            }
            Ok(())
        });
        studio.job = Some(Job {
            _stock_print_guard: guard,
            observed,
            control: Some(control.clone()),
            started: std::time::Instant::now(),
            approval,
            copies: 3,
            remainder: 0,
            printer: "M3".into(),
            endpoint: endpoint.into(),
            queued,
            saved_at_dispatch: saved,
            test: false,
        });
        let proof = &studio.project.approvals[0];
        let job = proof.segment_job(3, &settings, false).unwrap();
        let failure = print_worker(|| {
            peelwell::device::print_controlled_pages(
                endpoint,
                &job,
                None,
                Some(&pages),
                None,
                true,
                Some(control),
            )
        })
        .unwrap_err();
        assert_eq!(
            failure.uncertain,
            case == Interruption::DuringImage,
            "{failure}"
        );
        assert_eq!(
            failure.transfers,
            Some(TransferCounts {
                confirmed: 1,
                pending: u32::from(case == Interruption::DuringImage)
            }),
            "{failure}"
        );
        if case == Interruption::Replaced {
            assert!(failure.to_string().contains("replaced"), "{failure}");
        }
        for publish in updates.try_iter() {
            publish(&mut studio);
        }
        assert_eq!(studio.project.approvals[0].confirmed, 1);
        studio.finish_print(approval, 3, Err(failure));
        if case == Interruption::Replaced {
            let notice = &studio.notice.as_ref().unwrap().text;
            assert!(notice.contains(&format!("Proof #{approval}")), "{notice}");
            assert!(notice.contains(".reserved"), "{notice}");
            assert!(
                notice.contains("1 confirmed and 0 awaiting a count"),
                "{notice}"
            );
            studio.refresh_stock_usage();
            let refreshed = &studio.notice.as_ref().unwrap().text;
            assert!(
                refreshed.contains(".reserved")
                    && refreshed.contains("1 confirmed and 0 awaiting a count"),
                "{refreshed}"
            );
        }
        let stale = first_checkpoint.lock().unwrap().take().unwrap();
        assert!(peelwell::stock::Stock::check_abandoned_checkpoint(&stale).is_err());
        if case == Interruption::DuringImage {
            assert!(peelwell::stock::Stock::update(|stock| stock.apply_confirmed(&stale)).is_err());
        }
    }

    #[test]
    fn replacing_a_numbered_design_stops_the_worker_and_preserves_its_range_and_counts() {
        numbered_interruption(Interruption::Replaced);
    }

    #[test]
    fn exposure_and_confirmation_replace_only_a_small_receipt_for_any_design_size() {
        use peelwell::device::TransferCounts;
        for large in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("job.peelwell");
            let mut project = Project::demo();
            project.variants[0].quantity = 10;
            if large {
                project.master.logo = Some(peelwell::Logo {
                    width: 2048,
                    height: 1024,
                    bits: vec![0xa5; 256 * 1024].into(),
                });
            }
            let id = project.approve(0).unwrap();
            project.record_sent(id, 10).unwrap();
            let writer = project.save_for_dispatch(&path, id).unwrap();
            let base = std::fs::read(&path).unwrap();
            if large {
                assert!(base.len() > 300_000);
            }
            #[cfg(unix)]
            let original = std::fs::File::open(&path).unwrap();
            // A reader that knows only the design format sees all ten copies held.
            let legacy: Project = serde_json::from_slice(&base).unwrap();
            assert_eq!(legacy.approvals[0].unconfirmed(), 10);
            let receipt = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|f| f.unwrap().path())
                .find(|p| p.extension().is_some_and(|e| e == "run"))
                .unwrap();
            let mut stale = project.clone();
            let snapshot = std::sync::Mutex::new(DispatchSnapshot {
                project,
                writer: Some(writer),
            });
            let mut max_bytes = 0;
            for n in 0..10 {
                let mut bytes = 0;
                for counts in [
                    TransferCounts {
                        confirmed: n,
                        pending: 1,
                    },
                    TransferCounts {
                        confirmed: n + 1,
                        pending: 0,
                    },
                ] {
                    checkpoint_transfer(&snapshot, counts).unwrap();
                    bytes += std::fs::metadata(&receipt).unwrap().len();
                    let recovered = Project::load(&path).unwrap();
                    assert_eq!(
                        (
                            recovered.approvals[0].confirmed,
                            recovered.approvals[0].unconfirmed()
                        ),
                        (counts.confirmed, counts.pending)
                    );
                }
                max_bytes = max_bytes.max(bytes);
            }
            {
                let mut saved = snapshot.lock().unwrap();
                assert!(
                    saved
                        .writer
                        .as_mut()
                        .unwrap()
                        .checkpoint(
                            &mut stale,
                            TransferCounts {
                                confirmed: 0,
                                pending: 1
                            }
                        )
                        .is_err()
                );
                assert_eq!(Project::load(&path).unwrap().approvals[0].confirmed, 10);
            }
            assert_eq!(std::fs::read(&path).unwrap(), base);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(
                    std::fs::metadata(&path).unwrap().ino(),
                    original.metadata().unwrap().ino()
                );
            }
            assert_eq!(Project::backup_bytes(&path).unwrap(), base);
            drop(snapshot);
            let backup: Project =
                serde_json::from_slice(&Project::backup_bytes(&path).unwrap()).unwrap();
            assert_eq!(
                (
                    backup.approvals[0].confirmed,
                    backup.approvals[0].unconfirmed()
                ),
                (10, 0)
            );
            assert!(max_bytes < 128, "{max_bytes} bytes per label");
            eprintln!(
                "design {} bytes, at most {max_bytes} receipt bytes per label",
                base.len()
            );
        }
    }

    #[test]
    fn death_before_identification_keeps_serials_and_exposes_zero() {
        numbered_interruption(Interruption::BeforeIdentification);
    }

    #[test]
    fn a_second_window_can_count_an_exposed_label_only_after_the_worker_dies() {
        numbered_interruption(Interruption::AfterExposure);
    }

    #[test]
    fn numbered_stop_before_the_next_start_releases_the_untouched_suffix() {
        numbered_interruption(Interruption::Between);
    }

    #[test]
    fn numbered_disconnect_in_the_second_image_keeps_only_that_label_pending() {
        numbered_interruption(Interruption::DuringImage);
    }

    #[test]
    fn numbered_process_exit_at_a_completed_boundary_keeps_count_serials_and_stock() {
        numbered_interruption(Interruption::ProcessExit);
    }

    #[test]
    fn a_localized_refusal_keeps_a_warning_from_disconnect() {
        let refusal = peelwell::device::Refusal::RollTooShort { left: 2 };
        let warning = super::super::printer::SIMULATED_PAIRING_WARNING;
        let failure = peelwell::device::PrintFailure {
            problem: peelwell::device::Problem::Failed,
            detail: format!("{refusal} {warning}"),
            uncertain: false,
            transfers: None,
            refusal: Some(refusal),
        };
        assert_eq!(
            failure_text(&failure),
            format!("{} {warning}", refusal_text(refusal))
        );
    }

    #[test]
    fn settlement_keeps_the_dispatch_reading_when_the_tag_advances_between_labels() {
        if !super::super::in_studio_sandbox() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("numbered.peelwell");
        let mut studio = Studio::boot();
        let mut project = Project::demo();
        project.variants[0].quantity = 2;
        let approval = project.approve(0).unwrap();
        project.record_sent(approval, 2).unwrap();
        project.save(&path).unwrap();
        studio.replace_project(project, Some(path.clone()), false);
        let mut info = super::super::printer::sim_verified(&studio.job_model(), 1);
        let tag = [1; 8];
        info.roll = Some((18, 200));
        info.roll_tag = Some(tag);
        info.roll_type = Some(1);
        info.roll_printed = 1;
        info.starting_roll = Some(peelwell::roll::RollStatus {
            tag,
            used: 14,
            total: 200,
        });
        studio.job = Some(Job {
            _stock_print_guard: peelwell::stock::Stock::hold_loaded_stock().unwrap(),
            observed: Default::default(),
            control: None,
            started: std::time::Instant::now(),
            remainder: 0,
            approval,
            copies: 2,
            printer: info.model.clone(),
            endpoint: "simulated".into(),
            queued: false,
            saved_at_dispatch: std::sync::Arc::new(std::sync::Mutex::new(DispatchSnapshot {
                project: studio.project.clone(),
                writer: None,
            })),
            test: false,
        });
        studio.finish_print(approval, 2, Ok(info));
        let saved = Project::load(&path).unwrap();
        assert_eq!(saved.approvals[0].segments[0].roll.unwrap().used, 14);
        assert_eq!(studio.roll_status().unwrap().used, 18);
    }

    #[test]
    fn a_failed_count_save_keeps_the_connection_warning_and_the_reconcile_step() {
        let save_error = "count-save-error";
        let warning = super::super::printer::SIMULATED_PAIRING_WARNING;
        let (tone, detail) = settlement_notice(
            Err(save_error.into()),
            9,
            true,
            String::new(),
            Some(warning),
        );
        assert!(matches!(tone, Tone::Warn));
        assert_eq!(
            detail,
            format!(
                "{} {}",
                t!("workflow.print.count_not_saved", error = save_error, id = 9),
                super::super::printer::connection_detail(warning)
            )
        );
        let (tone, detail) = settlement_notice(Ok(()), 9, true, "Printed.".into(), None);
        assert!(matches!(tone, Tone::Good) && detail == "Printed.");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod usb_tests {
    use super::*;

    #[test]
    fn a_rehearsal_confirmation_in_the_same_profile_cannot_authorize_the_physical_m3() {
        if !super::super::in_studio_sandbox() {
            return;
        }
        let connect = |studio: &mut Studio, id: &str| {
            let model = peelwell::printers::named("M3").unwrap();
            let mut info = super::super::printer::sim_verified(&model, 1);
            info.sample_routine = Some("sauto".into());
            studio.printers = vec![Printer {
                id: id.into(),
                name: "M3".into(),
                model: Some("M3"),
                rssi: None,
                usb_identity: None,
            }];
            studio.printer = Some(id.into());
            studio.link = Link::Verified {
                at: 1,
                info: Some(info),
                by_print: false,
            };
        };
        let mut studio = Studio::boot();
        connect(&mut studio, super::super::printer::SIMULATED_USB);
        studio
            .prefs
            .change(|prefs| {
                let checks = prefs.routine_samples.entry("M3".into()).or_default();
                checks.insert("sauto".into(), SampleCheck::Accepted);
                checks.insert("simulated/sauto".into(), SampleCheck::Printed);
            })
            .unwrap();
        studio.accept_sample();
        drop(studio);
        let mut reopened = Studio::boot();
        connect(&mut reopened, super::super::printer::SIMULATED_USB);
        assert_eq!(reopened.sample_check(), Some(SampleCheck::Accepted));
        connect(&mut reopened, "/dev/ttyACM7");
        assert_eq!(reopened.sample_check(), Some(SampleCheck::Needed));
    }

    #[test]
    fn every_physical_usb_family_needs_a_verified_enumeration_before_review_or_reservation() {
        if !super::super::in_studio_sandbox() {
            return;
        }
        let mut studio = Studio::boot();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("labels.peelwell");
        let mut project = Project::demo();
        let approval = project.approve(0).unwrap();
        project.save(&path).unwrap();
        studio.replace_project(project, Some(path.clone()), false);
        studio.selected_approval = Some(approval);
        for (id, model) in [
            ("/dev/ttyACM7", "M3"),
            ("usb:/dev/usb/lp7", "QL-800"),
            ("usb:phomemo:/dev/usb/lp7", "M110"),
        ] {
            studio.printers = vec![Printer {
                id: id.into(),
                name: model.into(),
                model: Some(model),
                rssi: None,
                usb_identity: None,
            }];
            studio.printer = Some(id.into());
            for link in [
                Link::Unchecked,
                Link::Verified {
                    at: 1,
                    info: Some(super::super::printer::sim_verified(
                        &peelwell::printers::named(model).unwrap(),
                        1,
                    )),
                    by_print: false,
                },
            ] {
                studio.link = link;
                assert_eq!(
                    studio.print_blocker_for(Some(1)).as_deref(),
                    Some(t!("workflow.print.blocker.verify_usb")),
                    "{id}"
                );
                studio.ask_print();
                assert!(studio.pending_send.is_none(), "{id}");
                studio.confirm_print(approval, 1);
                let review = PendingSend {
                    request: peelwell::new_id(),
                    preparing: false,
                    assignment: (None, None),
                    approval,
                    copies: 1,
                    sample: false,
                    settings: Default::default(),
                    print_mode: Default::default(),
                    printer: id.into(),
                    usb_identity: None,
                    roll: None,
                    stock_confirmed: true,
                    remainder: 0,
                    test: false,
                };
                assert_eq!(
                    studio
                        .reserve_dispatch(&review, 0, model, None, None)
                        .unwrap_err(),
                    t!("printer.usb.changed"),
                    "{id}"
                );
                let saved = Project::load(&path).unwrap();
                assert_eq!(saved.approvals[0].sent, 0, "{id}");
                assert!(saved.approvals[0].segments.is_empty(), "{id}");
            }
        }
    }
}
