//! Editing the open design: fields, nudges, finishes, variants and the logo.

use super::*;
use peelwell::units;

impl Studio {
    pub fn select_variant(&mut self, index: usize) {
        if index < self.project.variants.len() && index != self.selected {
            self.history.end_typing();
            self.selected = index;
            self.load_variant_fields();
            self.sync_layer_fields();
            self.refresh_proof();
        }
    }

    pub fn step_variant(&mut self, delta: i32) {
        let n = self.project.variants.len() as i32;
        if n > 0 {
            self.select_variant((self.selected as i32 + delta).clamp(0, n - 1) as usize);
        }
    }

    pub fn apply_title(&mut self, _: &mut Tx) {
        if self.project.title != self.f.title.text {
            self.project.title = self.f.title.text.clone();
            self.touch_text("title", word_boundary(&self.f.title));
        }
    }

    pub fn apply_brand(&mut self, _: &mut Tx) {
        if self.project.master.brand != self.f.brand.text {
            self.project.master.brand = self.f.brand.text.clone();
            self.touch_text("brand", word_boundary(&self.f.brand));
        }
    }

    pub fn apply_footer(&mut self, _: &mut Tx) {
        if self.project.master.footer != self.f.footer.text {
            self.project.master.footer = self.f.footer.text.clone();
            self.touch_text("footer", word_boundary(&self.f.footer));
        }
    }

    pub fn apply_width(&mut self, _: &mut Tx) {
        self.apply_numeric(Numeric::Width);
    }

    pub fn apply_height(&mut self, _: &mut Tx) {
        self.apply_numeric(Numeric::Height);
    }

    pub fn apply_quantity(&mut self, _: &mut Tx) {
        self.apply_numeric(Numeric::Quantity);
    }

    pub fn apply_copies(&mut self, _: &mut Tx) {
        self.apply_numeric(Numeric::Copies);
    }

    pub fn apply_reconcile(&mut self, _: &mut Tx) {
        self.errors.reconcile = match parse_count(&self.f.reconcile.text) {
            Some(_) => None,
            None => Some(t!("workflow.editing.whole_number").into()),
        };
    }

    pub fn apply_name(&mut self, _: &mut Tx) {
        let text = self.f.name.text.clone();
        if let Some(v) = self.project.variants.get_mut(self.selected)
            && v.name != text
        {
            v.name = text;
            self.touch_text("name", word_boundary(&self.f.name));
            self.refresh_variant_status();
        }
    }

    pub fn apply_detail(&mut self, _: &mut Tx) {
        let text = self.f.detail.text.clone();
        if let Some(v) = self.project.variants.get_mut(self.selected)
            && v.detail != text
        {
            v.detail = text;
            self.touch_text("detail", word_boundary(&self.f.detail));
        }
    }

    pub(super) fn apply_numeric(&mut self, which: Numeric) {
        match which {
            Numeric::Width | Numeric::Height => {
                let width = which == Numeric::Width;
                let (text, range) = match which {
                    Numeric::Width => (&self.f.width.text, units::LABEL_MM),
                    _ => (&self.f.height.text, units::LABEL_MM),
                };
                let result = match parse_mm(text) {
                    None => Err(match (width, crate::settings::inches()) {
                        (true, true) => t!("workflow.editing.width_not_inches"),
                        (true, false) => t!("workflow.editing.width_not_mm"),
                        (false, true) => t!("workflow.editing.height_not_inches"),
                        (false, false) => t!("workflow.editing.height_not_mm"),
                    }
                    .to_string()),
                    Some(v) if !range.contains(&v) => {
                        let (min, max) = (fmt_mm(*range.start()), fmt_mm(*range.end()));
                        Err(if width {
                            t!(
                                "workflow.editing.width_range",
                                min = min,
                                max = max,
                                unit = unit()
                            )
                        } else {
                            t!(
                                "workflow.editing.height_range",
                                min = min,
                                max = max,
                                unit = unit()
                            )
                        })
                    }
                    Some(v) => Ok((v * 10.0).round() / 10.0),
                };
                let m = &mut self.project.master;
                let resized = result.and_then(|v| {
                    let (w, h) = match which {
                        Numeric::Width => (v, m.height_mm),
                        _ => (m.width_mm, v),
                    };
                    let changed = (w, h) != (m.width_mm, m.height_mm);
                    m.set_size(w, h)?;
                    Ok(changed)
                });
                let error = match which {
                    Numeric::Width => &mut self.errors.width,
                    _ => &mut self.errors.height,
                };
                match resized {
                    Ok(changed) => {
                        *error = None;
                        if changed {
                            self.touch();
                        }
                    }
                    Err(e) => *error = Some(e),
                }
            }
            Numeric::Quantity => match parse_count(&self.f.quantity.text) {
                Some(q) if peelwell::units::QUANTITY.contains(&q) => {
                    self.errors.quantity = None;
                    if let Some(v) = self.project.variants.get_mut(self.selected)
                        && v.quantity != q
                    {
                        v.quantity = q;
                        self.touch();
                    }
                }
                _ => {
                    self.errors.quantity = Some(t!(
                        "workflow.editing.quantity_range",
                        min = crate::i18n::count(*peelwell::units::QUANTITY.start()),
                        max = crate::i18n::count(*peelwell::units::QUANTITY.end())
                    ))
                }
            },
            Numeric::Copies => {
                self.errors.copies = match parse_count(&self.f.copies.text) {
                    Some(c) if peelwell::units::COPIES.contains(&c) => None,
                    _ => Some(t!(
                        "workflow.editing.copies_range",
                        min = crate::i18n::count(*units::COPIES.start()),
                        max = crate::i18n::count(*units::COPIES.end())
                    )),
                };
            }
        }
    }

    /// Arrow-key and stepper nudges on numeric fields. Shift steps by ten.
    pub fn nudge(&mut self, which: Numeric, delta: i32) {
        match which {
            Numeric::Width | Numeric::Height => {
                let (field, current) = match which {
                    Numeric::Width => (&mut self.f.width, self.project.master.width_mm),
                    _ => (&mut self.f.height, self.project.master.height_mm),
                };
                let base = parse_mm(&field.text).unwrap_or(current);
                let step = self.prefs.settings.size_step_mm;
                let next = (base + delta as f32 * step)
                    .clamp(*units::LABEL_MM.start(), *units::LABEL_MM.end());
                field.text = fmt_mm(next);
            }
            Numeric::Quantity => {
                let current = self
                    .project
                    .variants
                    .get(self.selected)
                    .map_or(1, |v| v.quantity);
                let base = parse_count(&self.f.quantity.text).unwrap_or(current) as i64;
                self.f.quantity.text = (base + delta as i64)
                    .clamp(1, i64::from(*peelwell::units::QUANTITY.end()))
                    .to_string();
            }
            Numeric::Copies => {
                let base = parse_count(&self.f.copies.text).unwrap_or(1) as i64;
                self.f.copies.text = (base + delta as i64)
                    .clamp(1, i64::from(*peelwell::units::COPIES.end()))
                    .to_string();
            }
        }
        self.apply_numeric(which);
    }

    /// Sets the built-in layout's font. The default family is stored as no choice, so the
    /// design keeps drawing as it did before label fonts existed.
    pub fn set_label_font(&mut self, family: &str) {
        let stored = if family.eq_ignore_ascii_case(peelwell::fonts::DEFAULT_FAMILY) {
            String::new()
        } else {
            family.to_string()
        };
        if self.project.master.label_font != stored {
            self.project.master.label_font = stored;
            self.touch();
        }
    }

    pub fn set_layout(&mut self, layout: Layout) {
        if self.project.master.layout != layout {
            self.project.master.layout = layout;
            self.touch();
        }
    }

    pub fn set_stock(&mut self, stock: Stock) {
        if let Some(v) = self.project.variants.get_mut(self.selected)
            && (v.stock != stock || v.stock_product.is_some())
        {
            v.stock_product = None;
            v.stock = stock;
            self.touch();
        }
    }

    pub fn set_order_product(&mut self, p: &peelwell::stock::Product) {
        if let Some(v) = self.project.variants.get_mut(self.selected) {
            v.choose_product(p);
            self.touch();
        }
    }

    pub fn set_ribbon(&mut self, ribbon: Ribbon) {
        if let Some(v) = self.project.variants.get_mut(self.selected)
            && v.ribbon != ribbon
        {
            v.ribbon = ribbon;
            self.touch();
        }
    }

    pub fn add_variant(&mut self, tx: &mut Tx) {
        let mut n = self.project.variants.len() + 1;
        let name = loop {
            let candidate = format!("Variant {n}");
            if !self.project.variants.iter().any(|v| v.name == candidate) {
                break candidate;
            }
            n += 1;
        };
        // A new variant starts on the same stock and ribbon as the one it was added from.
        let finish = self
            .project
            .variants
            .get(self.selected)
            .map(|v| (v.stock, v.ribbon));
        match self.project.add_variant(name) {
            Ok(index) => {
                if let Some((stock, ribbon)) = finish {
                    self.project.variants[index].stock = stock;
                    self.project.variants[index].ribbon = ribbon;
                }
                self.selected = index;
                self.load_variant_fields();
                self.touch();
                self.tab = Tab::Artwork;
                tx.focus("field-name", true);
            }
            Err(e) => self.say(
                Tone::Bad,
                t!("workflow.editing.add_variant_failed", error = e.to_string()),
            ),
        }
    }

    /// Moves the selected variant one place earlier (`up`) or later in the order. Approvals
    /// follow their variant whatever its place.
    pub fn move_variant(&mut self, up: bool) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.editing.wait_before_reordering"));
        }
        let from = self.selected;
        let Some(to) = (if up {
            from.checked_sub(1)
        } else {
            Some(from + 1).filter(|&to| to < self.project.variants.len())
        }) else {
            return;
        };
        if let Err(error) = self.project.move_variant(from, to) {
            return self.say(Tone::Bad, error);
        }
        self.selected = to;
        self.load_variant_fields();
        self.touch();
        self.refresh_statuses();
    }

    pub fn remove_variant(&mut self, index: usize) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.editing.wait_before_removing"));
        }
        let name = self
            .project
            .variants
            .get(index)
            .map(|v| v.name.clone())
            .unwrap_or_default();
        match self.project.remove_variant(index) {
            Ok(()) => {
                self.selected = self
                    .selected
                    .min(self.project.variants.len().saturating_sub(1));
                self.load_variant_fields();
                self.touch();
                self.refresh_statuses();
                self.say(
                    Tone::Info,
                    t!("workflow.editing.variant_removed", name = name),
                );
            }
            Err(e) => self.say(
                Tone::Bad,
                t!(
                    "workflow.editing.remove_variant_failed",
                    name = name,
                    error = e
                ),
            ),
        }
    }

    pub fn place_logo(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: t!("workflow.editing.logo_dialog_title").into(),
            ..Default::default()
        }
        .filter(
            t!("workflow.editing.image_filter"),
            &peelwell::image_prep::EXTENSIONS,
        );
        let generation = self.generation;
        tx.open_file(options, move |s: &mut Studio, result, _| match result {
            Ok(Some(_)) if s.generation != generation => {
                s.say(Tone::Warn, t!("workflow.editing.logo_stale"))
            }
            Ok(Some(path)) => match s.project.master.import_logo(&path) {
                Ok(()) => {
                    s.touch();
                    s.say(
                        Tone::Good,
                        t!("workflow.editing.logo_placed", name = file_stem(&path)),
                    );
                }
                Err(e) => s.say(Tone::Bad, e),
            },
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

    pub fn remove_logo(&mut self) {
        if self.project.master.remove_logo() {
            self.touch();
        }
    }
}
