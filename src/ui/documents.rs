//! Documents: asking about unsaved work, opening, saving and exporting, the catalogue,
//! duplicates and copies.

use super::*;

impl Studio {
    /// Runs `action`, first asking about unsaved edits or a running print.
    pub fn request(&mut self, action: Action, tx: &mut Tx) {
        if self.job.is_some() {
            if action == Action::Quit {
                self.prompt = Some(Prompt::QuitWhilePrinting);
            } else {
                self.say(Tone::Warn, t!("workflow.documents.wait_for_print_job"));
            }
            return;
        }
        if self.dirty() && action != Action::New {
            self.prompt = Some(Prompt::Unsaved(action));
        } else {
            self.run(action, tx);
        }
    }

    pub fn run(&mut self, action: Action, tx: &mut Tx) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.documents.wait_before_changing"));
        }
        self.prompt = None;
        match action {
            Action::OpenRecent => crate::library_view::open_recent(self),
            Action::Sample => self.replace_project(Project::demo(), None, false),
            Action::SampleVariant(i) => {
                self.replace_project(Project::demo(), None, false);
                self.select_variant(i);
            }
            Action::VersionCopy(i) => match self.project.version_copy(i) {
                Ok(copy) => {
                    self.replace_project(copy, None, true);
                    self.say(Tone::Info, t!("workflow.documents.editing_copy"));
                }
                Err(reason) => self.say(Tone::Bad, reason),
            },
            Action::Duplicate => self.duplicate_project(),
            Action::Template => self.open_template(),
            Action::New => crate::gallery::open(self, tx),
            Action::StartGallery => {
                let chosen = match crate::gallery::chosen(self) {
                    Ok(project) => project,
                    Err(e) => return self.say(Tone::Bad, e),
                };
                let is_template = chosen.is_some();
                let mut project = if let Some(project) = chosen {
                    project
                } else {
                    let d = self.prefs.settings.label.clone();
                    let mut project = Project::demo();
                    project.title = t!("workflow.documents.untitled_title").into();
                    project.master.brand = d.brand;
                    project.master.footer.clear();
                    let size = self.gallery.blank_size;
                    (project.master.width_mm, project.master.height_mm) =
                        peelwell::labels::design_size(
                            &self.gallery.printer,
                            size.across_mm,
                            size.along_mm,
                        );
                    project.master.media = self
                        .gallery
                        .printer
                        .media()
                        .first()
                        .copied()
                        .and_then(peelwell::Media::stored);
                    project.master.layout = d.layout;
                    if let Err(e) = project.master.retarget(&self.gallery.printer) {
                        return self.say(Tone::Bad, e);
                    }
                    project.variants = vec![peelwell::Variant {
                        stock: d.stock,
                        ribbon: d.ribbon,
                        quantity: d.quantity,
                        ..peelwell::Variant::default()
                    }];
                    project.identity = Some(Identity::new(None));
                    if let Err(e) = project.master.set_built_in_layout(false) {
                        return self.say(Tone::Bad, e);
                    }
                    project
                };
                if let Some(product) = self.stock_ui.inventory.as_ref().and_then(|inventory| {
                    inventory
                        .products
                        .iter()
                        .find(|p| Some(&p.id) == self.prefs.settings.usual_product.as_ref())
                }) {
                    if !is_template
                        && project.master.printer_name() == self.prefs.settings.printer_model
                    {
                        let (w, h) = peelwell::labels::design_size(
                            &self.gallery.printer,
                            product.across_mm,
                            product.along_mm,
                        );
                        if (w - project.master.width_mm).abs() < 0.01
                            && (h - project.master.height_mm).abs() < 0.01
                        {
                            project.master.media = product.media.stored();
                        }
                    }
                    if product.fits_design(&project.master) {
                        for variant in &mut project.variants {
                            variant.choose_product(product);
                        }
                    }
                }
                let group = self.library.new_for.take();
                self.replace_project(project, None, is_template);
                self.tab = Tab::Artwork;
                // A template opens with its main line ready to type over.
                if let Some(title) = main_text_layer(&self.project).filter(|_| is_template) {
                    crate::canvas::begin_text_with(self, title, crate::canvas::TextPick::All, tx);
                }
                match group.as_deref().and_then(|id| self.library.group(id)) {
                    Some(g) => {
                        let name = g.name.clone();
                        self.group_draft = group;
                        self.say(
                            Tone::Info,
                            t!("workflow.documents.new_in_project", project = name),
                        );
                    }
                    // Where a quick label lives is worth saying once a session, not every time.
                    None if !self.quick_label_explained => {
                        self.quick_label_explained = true;
                        self.say(Tone::Info, t!("workflow.documents.new_quick_label"));
                    }
                    None => {}
                }
            }
            Action::Import => {
                let options = FileDialogOptions {
                    title: t!("workflow.documents.import_dialog_title").into(),
                    directory: self.dialog_folder(),
                    ..Default::default()
                }
                .filter(
                    t!("workflow.documents.import_filter"),
                    &["glabels", "dymo", "label", "lbx"],
                );
                let revision = (self.generation, self.rev);
                tx.open_file(options, move |s: &mut Studio, result, _| match result {
                    Ok(Some(path)) => s.start_import(path, revision),
                    Ok(None) => (),
                    Err(e) => s.say(
                        Tone::Bad,
                        t!(
                            "workflow.documents.file_picker_failed",
                            error = e.to_string()
                        ),
                    ),
                });
            }
            Action::Open => {
                let options = FileDialogOptions {
                    title: t!("workflow.documents.open_dialog_title").into(),
                    directory: self.dialog_folder(),
                    ..Default::default()
                }
                .filter(
                    t!("workflow.documents.project_filter"),
                    &[PROJECT_EXT, "json"],
                );
                tx.open_file(options, |s: &mut Studio, result, _| match result {
                    Ok(Some(path)) => s.open_path(&path),
                    Ok(None) => {}
                    Err(e) => s.say(
                        Tone::Bad,
                        t!(
                            "workflow.documents.file_dialog_failed",
                            error = e.to_string()
                        ),
                    ),
                });
            }
            Action::Quit => {
                self.clear_recovery();
                tx.quit();
            }
            Action::Restart => {
                self.clear_recovery();
                crate::settings_view::restart_after_quit(self);
                tx.quit();
            }
        }
    }

    fn import_still_current(&mut self, revision: (u64, u64)) -> bool {
        if revision == (self.generation, self.rev) && self.job.is_none() {
            true
        } else {
            self.say(Tone::Warn, t!("workflow.documents.import_stale"));
            false
        }
    }

    fn start_import(&mut self, path: PathBuf, revision: (u64, u64)) {
        if !self.import_still_current(revision) {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return self.say(Tone::Bad, t!("workflow.documents.no_window"));
        };
        let worker = super::file_task("peelwell-design-import", !path.is_file(), move || {
            let result = peelwell::import::read(&path);
            handle.update(move |s, _| {
                if !s.import_still_current(revision) {
                    return;
                }
                match result {
                    Ok(project) => {
                        let unconverted = project.master.unconverted().len();
                        s.replace_project(project, None, true);
                        if unconverted > 0 {
                            s.say(
                                Tone::Warn,
                                tn!("workflow.documents.imported_unconverted", unconverted),
                            )
                        } else {
                            s.say(Tone::Good, t!("workflow.documents.imported"))
                        }
                    }
                    Err(e) => s.say(
                        Tone::Bad,
                        t!("workflow.documents.import_failed", error = e.to_string()),
                    ),
                }
            });
        });
        match worker {
            Ok(_) => self.say(Tone::Info, t!("workflow.documents.importing")),
            Err(e) => self.say(
                Tone::Bad,
                t!(
                    "workflow.documents.import_start_failed",
                    error = e.to_string()
                ),
            ),
        }
    }

    pub fn open_path(&mut self, path: &Path) {
        self.open_path_linked(path, None);
    }

    /// Opens a project and links it in the catalogue. `relocate` is the record the operator
    /// chose to locate, so an older file without an embedded identity keeps that entry.
    pub fn open_path_linked(&mut self, path: &Path, relocate: Option<String>) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.documents.wait_before_opening"));
        }
        self.open_loaded(path, relocate, Project::load(path));
    }

    pub(super) fn open_loaded(
        &mut self,
        path: &Path,
        relocate: Option<String>,
        result: Result<Project, String>,
    ) {
        match result {
            Ok(project) => {
                self.notice = None;
                self.replace_project(project, Some(path.to_path_buf()), false);
                let moved = self.link_document(path, relocate.as_deref(), None);
                self.remember_design(path);
                if let Some((index, name)) = self.library.pending_variant.take() {
                    // The sidebar's variant list was recorded at the last save; prefer the
                    // row with that name in case the order changed since.
                    let at = self
                        .project
                        .variants
                        .iter()
                        .position(|v| v.name == name)
                        .unwrap_or(index);
                    self.select_variant(at);
                }
                let open = self
                    .project
                    .approvals
                    .iter()
                    .fold(0u32, |n, a| n.saturating_add(a.unconfirmed()));
                if open > 0 {
                    self.tab = Tab::Press;
                    self.say(
                        Tone::Warn,
                        tn!(
                            "workflow.documents.opened_unconfirmed",
                            open,
                            name = file_stem(path)
                        ),
                    );
                } else if let Some(from) = moved {
                    self.say_unless_warning(
                        Tone::Good,
                        t!(
                            "workflow.documents.opened_moved",
                            name = file_stem(path),
                            path = from.display()
                        ),
                    );
                }
                self.check_open_conflicts(path);
                self.offer_recovery();
            }
            Err(e) => self.say(
                Tone::Bad,
                t!(
                    "workflow.documents.open_failed",
                    name = file_stem(path),
                    error = e
                ),
            ),
        }
    }

    pub fn save(&mut self, tx: &mut Tx, after: AfterSave) {
        match self.path.clone() {
            Some(path) => self.write(&path, tx, after),
            None => self.save_as(tx, after),
        }
    }

    pub fn save_as(&mut self, tx: &mut Tx, after: AfterSave) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.documents.wait_before_save_as"));
        }
        let suggested = peelwell::dirs::safe_file_stem(&self.project.title);
        let options = FileDialogOptions {
            title: t!("workflow.documents.save_dialog_title").into(),
            directory: self.dialog_folder(),
            file_name: Some(format!("{suggested}.{PROJECT_EXT}")),
            ..Default::default()
        }
        .filter(t!("workflow.documents.project_filter"), &[PROJECT_EXT]);
        let generation = self.generation;
        tx.save_file(options, move |s: &mut Studio, result, tx| match result {
            Ok(Some(_)) if s.generation != generation => {
                s.say(Tone::Warn, t!("workflow.documents.save_stale"))
            }
            Ok(Some(path)) => s.write(&with_extension(path, PROJECT_EXT), tx, after),
            Ok(None) => {
                if after != AfterSave::Nothing {
                    s.say(Tone::Info, t!("workflow.documents.save_cancelled"));
                }
            }
            Err(e) => s.say(
                Tone::Bad,
                t!(
                    "workflow.documents.file_dialog_failed",
                    error = e.to_string()
                ),
            ),
        });
    }

    pub(super) fn write(&mut self, path: &Path, tx: &mut Tx, after: AfterSave) {
        if self.has_invalid_fields() {
            return self.say(Tone::Warn, t!("workflow.documents.fix_fields_first"));
        }
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.documents.wait_before_saving"));
        }
        match self.persist_document(path, after != AfterSave::Approve, |project, path| {
            project.save(path)
        }) {
            Ok(false) => return,
            Err(e) => {
                self.prompt = None;
                return self.say(Tone::Bad, t!("workflow.documents.save_failed", error = e));
            }
            Ok(true) => {}
        }
        match after {
            AfterSave::Nothing => {}
            AfterSave::Run(action) => self.run(action, tx),
            AfterSave::Approve => {
                self.approve_saved();
                self.after_approval(tx);
            }
            AfterSave::ReviewOrder => self.review_saved_order(),
            AfterSave::Version => self.save_version(),
        }
    }

    /// Save artwork and update window, catalogue and recovery state together. A conflicting
    /// identity leaves the window at the normal resolution dialog.
    pub(super) fn persist_document(
        &mut self,
        path: &Path,
        refresh_proof: bool,
        save: impl FnOnce(&Project, &Path) -> Result<(), String>,
    ) -> Result<bool, String> {
        // Embed the catalogue identity. Saving somewhere new makes an archival copy with its
        // own identity that remembers its source and keeps the project.
        let mut next = self.project.clone();
        let current = next
            .identity
            .clone()
            .or_else(|| self.doc_id.clone().map(|id| Identity { id, source: None }));
        let elsewhere = self
            .path
            .as_ref()
            .is_some_and(|old| crate::library::canonical(old) != crate::library::canonical(path));
        let group = if elsewhere {
            next.fork_identity(current.map(|i| i.id));
            Some(self.doc_group().map(|g| g.id.clone()))
        } else {
            next.identity = Some(current.unwrap_or_else(|| Identity::new(None)));
            self.path.is_none().then(|| self.group_draft.clone())
        };
        next.assign_variant_ids()?;
        save(&next, path)?;
        self.notice = None;
        self.clear_recovery();
        self.project = next;
        self.path = Some(path.to_path_buf());
        self.saved_rev = self.history.id();
        self.group_draft = None;
        self.link_document(path, None, group);
        if matches!(self.prompt, Some(Prompt::IdentityConflict { .. })) {
            return Ok(false);
        }
        self.remember_design(path);
        self.refresh_statuses();
        if refresh_proof {
            self.refresh_proof();
        }
        self.say_unless_warning(
            Tone::Good,
            t!("workflow.documents.saved", name = file_stem(path)),
        );
        Ok(true)
    }

    /// What Export PNG writes, and the variant name for its file: in Press, the selected
    /// approval's frozen mask; elsewhere, the selected variant's current proof.
    pub fn export_source(&self) -> Result<(Mask, String), String> {
        if self.tab == Tab::Press && !self.library_open && !self.settings_open {
            return self
                .selected_approval
                .and_then(|id| self.approval_ix(id))
                .map(|ix| {
                    let a = &self.project.approvals[ix];
                    (a.mask.clone(), a.name.clone())
                })
                .ok_or_else(|| t!("workflow.documents.export_needs_proof").into());
        }
        if let Some(reason) = &self.proof_error {
            return Err(reason.clone());
        }
        let Some(mask) = self.proof_mask.clone() else {
            return Err(self
                .proof_error
                .clone()
                .unwrap_or_else(|| t!("workflow.documents.export_no_proof").into()));
        };
        let variant = self
            .project
            .variants
            .get(self.selected)
            .map_or_else(|| "proof".to_string(), |v| v.name.clone());
        Ok((mask, variant))
    }

    pub fn export_png(&mut self, tx: &mut Tx) {
        let (mask, variant) = match self.export_source() {
            Ok(source) => source,
            Err(why) => return self.say(Tone::Bad, why),
        };
        let name = match self.prefs.settings.export_name {
            crate::settings::ExportName::Variant => variant,
            crate::settings::ExportName::DesignAndVariant => {
                format!("{} - {variant}", self.project.title.trim())
            }
        };
        let options = FileDialogOptions {
            title: t!("workflow.documents.export_dialog_title").into(),
            file_name: Some(format!("{}.png", name.replace(['/', '\\'], "-"))),
            directory: self.dialog_folder(),
            ..Default::default()
        }
        .filter(t!("workflow.documents.png_filter"), &["png"]);
        let source = self.path.clone();
        tx.save_file(options, move |s: &mut Studio, result, _| match result {
            Ok(Some(path)) => {
                let path = with_extension(path, "png");
                let result = peelwell::dirs::guard_export(&path, source.as_deref())
                    .map_err(|e| e.to_string())
                    .and_then(|()| mask.save_png(&path));
                match result {
                    Ok(()) => s.say_saved(
                        t!("workflow.documents.exported", name = file_stem(&path)),
                        path,
                    ),
                    Err(e) => s.say(
                        Tone::Bad,
                        t!("workflow.documents.export_failed", error = e.to_string()),
                    ),
                }
            }
            Ok(None) => {}
            Err(e) => s.say(
                Tone::Bad,
                t!(
                    "workflow.documents.file_dialog_failed",
                    error = e.to_string()
                ),
            ),
        });
    }

    /// Exports a smooth artwork preview PNG in the label's colours, for showing customers: the
    /// selected variant, or with `sheet` every variant on a contact sheet. It's drawn from the
    /// design as it is now; approvals and print jobs never use it.
    pub fn export_artwork(&mut self, tx: &mut Tx, sheet: bool) {
        if self.project.variants.get(self.selected).is_none() {
            return self.say(Tone::Bad, t!("workflow.documents.export_no_proof"));
        }
        let variant = &self.project.variants[self.selected].name;
        let name = if sheet {
            format!("{} - artwork", self.project.title.trim())
        } else {
            match self.prefs.settings.export_name {
                crate::settings::ExportName::Variant => format!("{variant} - artwork"),
                crate::settings::ExportName::DesignAndVariant => {
                    format!("{} - {variant} - artwork", self.project.title.trim())
                }
            }
        };
        let options = FileDialogOptions {
            title: if sheet {
                t!("workflow.documents.artwork_sheet_dialog_title").into()
            } else {
                t!("workflow.documents.artwork_dialog_title").into()
            },
            file_name: Some(format!("{}.png", name.replace(['/', '\\'], "-"))),
            directory: self.dialog_folder(),
            ..Default::default()
        }
        .filter(t!("workflow.documents.png_filter"), &["png"]);
        let project = self.project.clone();
        let index = self.selected;
        let source = self.path.clone();
        tx.save_file(options, move |s: &mut Studio, result, _| match result {
            Ok(Some(path)) => {
                let path = with_extension(path, "png");
                let save = move || {
                    peelwell::dirs::guard_export(&path, source.as_deref())
                        .map_err(|e| e.to_string())?;
                    if sheet {
                        peelwell::artwork::save_sheet(
                            &project,
                            peelwell::artwork::SHEET_SCALE,
                            &path,
                        )
                        .map(drop)
                    } else {
                        peelwell::artwork::save_png(
                            &project,
                            index,
                            peelwell::artwork::EXPORT_SCALE,
                            &path,
                        )
                        .map(drop)
                    }
                    .map(|()| file_stem(&path))
                };
                let report = |s: &mut Studio, saved: Result<String, String>| match saved {
                    Ok(name) => s.say(Tone::Good, t!("workflow.documents.exported", name = name)),
                    Err(e) => s.say(
                        Tone::Bad,
                        t!("workflow.documents.export_failed", error = e.to_string()),
                    ),
                };
                // A large sheet takes a moment to draw; a window stays responsive meanwhile.
                match s.handle.clone().filter(|_| !rune::tooling::is_headless()) {
                    Some(handle) => {
                        let spawned = std::thread::Builder::new()
                            .name("peelwell-artwork-export".into())
                            .spawn(move || {
                                let saved = save();
                                handle.update(move |s: &mut Studio, _| report(s, saved));
                            });
                        if let Err(e) = spawned {
                            s.say(
                                Tone::Bad,
                                t!("workflow.documents.export_failed", error = e.to_string()),
                            );
                        }
                    }
                    None => report(s, save()),
                }
            }
            Ok(None) => {}
            Err(e) => s.say(
                Tone::Bad,
                t!(
                    "workflow.documents.file_dialog_failed",
                    error = e.to_string()
                ),
            ),
        });
    }

    // ---- Catalogue ---------------------------------------------------------------------------

    /// Links the open document in the catalogue, returning where a moved file used to be.
    pub(super) fn link_document(
        &mut self,
        path: &Path,
        relocate: Option<&str>,
        group: Option<Option<String>>,
    ) -> Option<PathBuf> {
        match self.library.link(path, &self.project, relocate, group) {
            crate::library::Link::Linked { id, moved_from } => {
                self.doc_id = Some(id);
                self.conflicting_original = None;
                moved_from
            }
            crate::library::Link::Conflict { id, original } => {
                self.doc_id = None;
                self.conflicting_original = Some(original.clone());
                self.prompt = Some(Prompt::IdentityConflict { id, original });
                None
            }
            crate::library::Link::Unavailable => {
                self.doc_id = None;
                None
            }
        }
    }

    /// Where file dialogs start: beside the open design, else the folder chosen in Settings.
    pub fn dialog_folder(&self) -> Option<PathBuf> {
        self.path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| {
                self.prefs
                    .settings
                    .design_folder
                    .clone()
                    .filter(|d| d.is_dir())
            })
    }

    /// Records the design for "Reopen the last design" at launch.
    pub(super) fn remember_design(&mut self, path: &Path) {
        let path = crate::library::canonical(path);
        self.change_settings(|s| s.last_design = Some(path));
    }

    /// The project the open design is filed under: its catalogue entry, or the choice held
    /// for a design that hasn't been saved yet.
    pub fn doc_group(&self) -> Option<&crate::library::Group> {
        let id = match &self.doc_id {
            Some(doc) => self.library.record(doc)?.group.as_deref()?,
            None => self.group_draft.as_deref()?,
        };
        self.library.group(id)
    }

    /// Files a design under a project, or leaves it unfiled with `None`. Files never move.
    pub fn file_design(&mut self, target: &Target, group: Option<String>) {
        let name = group
            .as_deref()
            .and_then(|id| self.library.group(id))
            .map(|g| g.name.clone());
        let record = match target {
            Target::Current => self.doc_id.clone(),
            Target::Record(id) => Some(id.clone()),
        };
        let unsaved = record.is_none() && self.path.is_none();
        if let Some(id) = record {
            let title = self
                .library
                .record(&id)
                .map(|r| r.title.clone())
                .unwrap_or_default();
            match self.library.move_design(&id, group.as_deref()) {
                Ok(Some(change)) => {
                    let text = match name.as_deref() {
                        Some(project) => {
                            t!(
                                "workflow.documents.moved_to_project",
                                title = title,
                                project = project
                            )
                        }
                        None => t!("workflow.documents.moved_to_quick_labels", title = title),
                    };
                    self.notice = Some(Notice {
                        tone: Tone::Good,
                        text,
                        filing: Some(change),
                        file: None,
                    });
                }
                Ok(None) => {}
                Err(e) => self.say(Tone::Bad, e),
            }
        } else if unsaved {
            self.group_draft = group;
            self.say(
                Tone::Info,
                match name.as_deref() {
                    Some(project) => t!("workflow.documents.goes_in_project", project = project),
                    None => t!("workflow.documents.goes_in_quick_labels").into(),
                },
            );
        } else {
            self.say(Tone::Bad, t!("workflow.documents.resolve_link_first"));
        }
    }

    /// Puts a new, unsaved design on the bench.
    pub(crate) fn adopt_new(&mut self, project: Project) {
        self.replace_project(project, None, false);
        self.tab = Tab::Artwork;
    }

    fn record_project(&self, id: &str) -> Result<(PathBuf, Project), String> {
        let record = self
            .library
            .record(id)
            .ok_or(t!("workflow.documents.left_library"))?;
        let project = if self.doc_id.as_deref() == Some(id) {
            self.project.clone()
        } else {
            Project::load(&record.path)?
        };
        if project.identity.as_ref().is_some_and(|i| i.id != id) {
            return Err(t!("workflow.documents.file_taken").into());
        }
        Ok((record.path.clone(), project))
    }

    pub fn rename_record(&mut self, id: &str, tx: &mut Tx) {
        let name = self.library.design_name.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.prompt = None;
        if self.doc_id.as_deref() == Some(id) {
            self.f.title = TextEdit::new(&name);
            self.apply_title(tx);
            self.save(tx, AfterSave::Nothing);
            return;
        }
        match self.record_project(id).and_then(|(path, mut project)| {
            project.title = name;
            project.save(&path)?;
            self.record_saved_tile(&path, &project, None)
        }) {
            Ok(()) => self.say(Tone::Good, t!("workflow.documents.renamed")),
            Err(e) => self.say(Tone::Bad, e),
        }
    }

    fn record_saved_tile(
        &mut self,
        path: &Path,
        project: &Project,
        group: Option<Option<String>>,
    ) -> Result<(), String> {
        match self.library.link(path, project, None, group) {
            crate::library::Link::Linked { .. } => Ok(()),
            _ => Err(t!("workflow.documents.library_entry_failed").into()),
        }
    }

    pub fn duplicate_record(&mut self, id: &str, tx: &mut Tx) {
        let (path, source) = match self.record_project(id) {
            Ok(pair) => pair,
            Err(e) => return self.say(Tone::Bad, e),
        };
        let group = self.library.record(id).and_then(|r| r.group.clone());
        let mut copy = source.duplicate(Some(id.to_owned()));
        if let Err(e) = copy.assign_variant_ids() {
            return self.say(Tone::Bad, e);
        }
        let title = source.title;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let options = FileDialogOptions {
            title: t!("workflow.documents.duplicate_dialog_title").into(),
            file_name: Some(format!("{stem} copy.{PROJECT_EXT}")),
            directory: path.parent().map(Path::to_path_buf),
            ..Default::default()
        }
        .filter(t!("workflow.documents.design_filter"), &[PROJECT_EXT]);
        tx.save_file(options, move |s: &mut Studio, result, _| match result {
            Ok(Some(path)) => {
                let path = with_extension(path, PROJECT_EXT);
                match copy
                    .save(&path)
                    .and_then(|()| s.record_saved_tile(&path, &copy, Some(group.clone())))
                {
                    Ok(()) => s.say(
                        Tone::Good,
                        t!("workflow.documents.duplicated_record", title = title),
                    ),
                    Err(e) => s.say(Tone::Bad, e),
                }
            }
            Ok(None) => {}
            Err(e) => s.say(
                Tone::Bad,
                t!(
                    "workflow.documents.file_picker_failed",
                    error = e.to_string()
                ),
            ),
        });
    }

    /// Opens an independent copy of the artwork and variants with no production history. It
    /// remembers the project it came from.
    pub(super) fn duplicate_project(&mut self) {
        let source = self
            .project
            .identity
            .as_ref()
            .map(|i| i.id.clone())
            .or_else(|| self.doc_id.clone());
        let title = self.project.title.clone();
        let group = self.doc_group().map(|g| g.id.clone());
        let copy = self.project.duplicate(source);
        self.replace_project(copy, None, true);
        self.group_draft = group;
        self.say(
            Tone::Info,
            t!("workflow.documents.duplicated_design", title = title),
        );
    }

    pub fn duplicate_variant(&mut self, tx: &mut Tx) {
        if self.job.is_some() {
            return self.say(
                Tone::Warn,
                t!("workflow.documents.wait_before_adding_variant"),
            );
        }
        match self.project.duplicate_variant(self.selected) {
            Ok(index) => {
                self.selected = index;
                self.load_variant_fields();
                self.touch();
                self.refresh_statuses();
                self.tab = Tab::Artwork;
                tx.focus("field-name", true);
                self.say(Tone::Info, t!("workflow.documents.duplicated_variant"));
            }
            Err(e) => self.say(
                Tone::Bad,
                t!(
                    "workflow.documents.duplicate_variant_failed",
                    error = e.to_string()
                ),
            ),
        }
    }

    fn inherit_original_reservations(&self, copy: &mut Project) -> Result<bool, String> {
        let Some(path) = self.conflicting_original.as_deref() else {
            return Ok(false);
        };
        let original = Project::load(path).map_err(|e| {
            t!(
                "workflow.documents.reservations_check_failed",
                error = e.to_string()
            )
        })?;
        copy.inherit_reservations(&original)
    }

    /// Identity conflict: keep the existing link and register this file as an independent
    /// copy. The new identity is written into this file straight away.
    pub fn register_copy(&mut self, original: String) {
        self.prompt = None;
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.dirty() || self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.documents.register_needs_idle"));
        }
        let mut next = self.project.clone();
        if next
            .approvals
            .iter()
            .any(|a| a.reserves_numbers() && a.confirmed != a.sent)
        {
            return self.say(Tone::Warn, t!("workflow.documents.register_needs_count"));
        }
        if let Err(e) = self.inherit_original_reservations(&mut next) {
            return self.say(Tone::Warn, e);
        }
        next.fork_identity(Some(original));
        match next.save(&path) {
            Ok(()) => {
                self.project = next;
                self.link_document(&path, None, None);
                self.refresh_statuses();
                self.refresh_proof();
                self.say(Tone::Good, t!("workflow.documents.registered_copy"));
            }
            Err(e) => self.say(
                Tone::Bad,
                t!("workflow.documents.register_failed", error = e.to_string()),
            ),
        }
    }

    /// Identity conflict: this file is the original, so the catalogue entry moves here.
    pub fn claim_original(&mut self, id: String) {
        self.prompt = None;
        if let Some(path) = self.path.clone() {
            let mut next = self.project.clone();
            match self.inherit_original_reservations(&mut next) {
                Ok(true) => {
                    if let Err(e) = next.save(&path) {
                        return self.say(Tone::Warn, e);
                    }
                    self.project = next;
                }
                Ok(false) => {}
                Err(e) => return self.say(Tone::Warn, e),
            }
            self.link_document(&path, Some(&id), None);
            if self.doc_id.is_some() {
                self.say(Tone::Good, t!("workflow.documents.claimed_original"));
            }
        }
    }

    /// Returns to the library with the open design's project selected and expanded.
    pub fn show_library(&mut self) {
        self.library.refresh();
        if let Some(group) = self.doc_group().map(|g| g.id.clone()) {
            if let Err(e) = self.library.set_collapsed(&group, false) {
                self.say(Tone::Bad, e);
            }
            self.library.filter = crate::library::Filter::Group(group);
        }
        self.library_open = true;
    }
}

/// The text layer a new design from a template starts editing: its "Title", else its largest
/// type.
fn main_text_layer(project: &Project) -> Option<usize> {
    let text = |l: &peelwell::Layer| match &l.kind {
        peelwell::LayerKind::Text { font_size, .. } if !l.locked && !l.hidden => Some(*font_size),
        _ => None,
    };
    let layers = &project.master.layers;
    layers
        .iter()
        .position(|l| l.name == "Title" && text(l).is_some())
        .or_else(|| {
            layers
                .iter()
                .enumerate()
                .filter_map(|(i, l)| Some((i, text(l)?)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        })
}
