//! Order operations and artwork navigation.
use super::{FileDialogOptions, Path, Studio, Tone, Tx, file_stem, with_extension};
use peelwell::batch;

impl Studio {
    pub fn edit_approved_variant(&mut self, id: u64) {
        if let Some(index) = self
            .approval_ix(id)
            .and_then(|ix| self.project.variant_of(&self.project.approvals[ix]))
        {
            self.select_variant(index);
            self.open_tab(super::Tab::Artwork);
        } else {
            self.say(Tone::Warn, t!("workflow.production.variant_unavailable"));
        }
    }

    pub fn open_layers(&mut self) {
        self.layer_panel = true;
        self.master_inspector = true;
        self.sync_layer_fields();
    }

    pub fn import_csv_dialog(&mut self, tx: &mut Tx) {
        let path_at_open = self.path.clone();
        let rev_at_open = self.rev;
        let dialog = FileDialogOptions {
            title: t!("workflow.production.import_dialog_title").into(),
            ..Default::default()
        }
        .filter(
            t!("workflow.production.spreadsheet_filter"),
            &["csv", "xlsx", "xlsm", "ods"],
        );
        tx.open_file(dialog, move |s: &mut Self, result, _| match result {
            Ok(Some(csv)) if s.path == path_at_open && s.rev == rev_at_open && s.job.is_none() => {
                let Some(handle) = s.handle.clone() else {
                    s.say(Tone::Bad, t!("workflow.documents.no_window"));
                    return;
                };
                match crate::order_view::CsvImport::open(
                    csv,
                    path_at_open,
                    rev_at_open,
                    s.project.variants.len(),
                    handle,
                ) {
                    Ok(review) => {
                        s.csv_import = Some(review);
                        s.open_tab(super::Tab::Order);
                    }
                    Err(error) => s.say(Tone::Bad, error),
                }
            }
            Ok(Some(_)) => s.say(Tone::Warn, t!("workflow.production.import_stale")),
            Ok(None) => {}
            Err(e) => s.say(
                Tone::Bad,
                t!("workflow.production.file_picker_failed", error = e),
            ),
        });
    }

    pub fn csv_review_current(&self, review: &crate::order_view::CsvImport) -> bool {
        self.path == review.project_path && self.rev == review.revision && self.job.is_none()
    }

    pub fn commit_csv_review(&mut self) {
        let Some(review) = self.csv_import.take() else {
            return;
        };
        if !self.csv_review_current(&review) {
            self.say(Tone::Warn, t!("workflow.production.review_stale"));
            return;
        }
        let first = if review.replace {
            0
        } else {
            self.project.variants.len()
        };
        match review
            .preview
            .and_then(|preview| batch::apply_import(&mut self.project, preview, review.replace))
        {
            Ok(count) => {
                self.selected = first;
                self.load_variant_fields();
                self.touch();
                self.refresh_statuses();
                self.say(
                    Tone::Good,
                    tn!(
                        "workflow.production.imported_rows",
                        count,
                        name = file_stem(&review.file)
                    ),
                );
            }
            Err(error) => self.say(Tone::Bad, error.clone()),
        }
    }

    pub fn export_pages_dialog(&mut self, sheet: bool) {
        use peelwell::export::{Options, Paper, Selection};
        self.prompt = Some(super::Prompt::ExportPages(Options {
            selection: if self.tab == super::Tab::Press && !self.project.approvals.is_empty() {
                Selection::Approved
            } else if sheet {
                Selection::All
            } else {
                Selection::Variant(self.selected)
            },
            paper: if sheet { Paper::A4 } else { Paper::Label },
            ..Default::default()
        }));
    }

    pub fn save_pages(&mut self, tx: &mut Tx, options: peelwell::export::Options) {
        self.prompt = None;
        let project = self.project.clone();
        let ext = options.format.extension();
        let source = self.path.clone();
        let title = peelwell::dirs::safe_file_stem(&project.title);
        let dialog = FileDialogOptions {
            title: t!(
                "workflow.production.export_pages_title",
                format = ext.to_uppercase()
            ),
            file_name: Some(format!("{title}-proofs.{ext}")),
            directory: self
                .path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
            ..Default::default()
        }
        .filter(t!("workflow.production.proof_document_filter"), &[ext]);
        tx.save_file(dialog, move |s: &mut Self, result, _| match result {
            Ok(Some(path)) => {
                let path = with_extension(path, ext);
                if peelwell::dirs::guard_export(&path, source.as_deref()).is_err() {
                    return s.say(Tone::Bad, t!("workflow.production.sheet_same_file"));
                }
                let Some(handle) = s.handle.clone() else {
                    return s.say(Tone::Bad, t!("workflow.documents.no_window"));
                };
                let worker = super::file_task("peelwell-page-export", false, move || {
                    let result = peelwell::export::save(&project, options, &path);
                    handle.update(move |s, _| match result {
                        Ok(_) => s.say_saved(
                            t!(
                                "workflow.documents.exported",
                                name = path.file_name().unwrap_or_default().to_string_lossy()
                            ),
                            path,
                        ),
                        Err(e) => s.say(Tone::Bad, e),
                    });
                });
                match worker {
                    Ok(_) => s.say(Tone::Info, t!("workflow.production.preparing_proofs")),
                    Err(e) => s.say(Tone::Bad, e.to_string()),
                }
            }
            Ok(None) => {}
            Err(e) => s.say(
                Tone::Bad,
                t!("workflow.production.export_picker_failed", error = e),
            ),
        });
    }

    pub fn proof_sheet_dialog(&mut self, tx: &mut Tx, approved: bool) {
        if approved && self.project.approvals.is_empty() {
            self.say(Tone::Info, t!("workflow.production.sheet_needs_approval"));
            return;
        }
        let project = self.project.clone();
        let source = self.path.clone();
        let title = peelwell::dirs::safe_file_stem(&project.title);
        let suffix = if approved { "approved" } else { "design" };
        let dialog = FileDialogOptions {
            title: t!("workflow.production.sheet_dialog_title").into(),
            file_name: Some(format!("{title}-{suffix}-proofs.html")),
            directory: source
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
            ..Default::default()
        }
        .filter(t!("workflow.production.sheet_filter"), &["html", "pdf"]);
        tx.save_file(dialog, move |s: &mut Self, result, _| match result {
            Ok(Some(chosen)) => {
                let path = with_extension(chosen, "html");
                if !path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("pdf")
                    })
                {
                    s.say(Tone::Warn, t!("workflow.production.sheet_wrong_extension"));
                    return;
                }
                if peelwell::dirs::guard_export(&path, source.as_deref()).is_err() {
                    s.say(Tone::Bad, t!("workflow.production.sheet_same_file"));
                    return;
                }
                let Some(handle) = s.handle.clone() else {
                    s.say(Tone::Bad, t!("workflow.documents.no_window"));
                    return;
                };
                let job = super::file_task("peelwell-proof-export", false, move || {
                    let result = if approved {
                        batch::export_approvals(&project, &path)
                    } else {
                        batch::export_proof(&project, &path)
                    };
                    handle.update(move |s, _| match result {
                        Ok(()) => s.say(
                            Tone::Good,
                            t!("workflow.documents.exported", name = file_stem(&path)),
                        ),
                        Err(e) => {
                            s.say(Tone::Bad, t!("workflow.production.sheet_failed", error = e))
                        }
                    });
                });
                match job {
                    Ok(_) => s.say(Tone::Info, t!("workflow.production.preparing_sheet")),
                    Err(e) => s.say(Tone::Bad, e.to_string()),
                }
            }
            Ok(None) => {}
            Err(e) => s.say(
                Tone::Bad,
                t!("workflow.production.sheet_picker_failed", error = e),
            ),
        });
    }
}
