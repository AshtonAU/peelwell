//! Choose a fresh design by inspecting the actual label artwork at the selected resolution.
use peelwell::{
    Project, labels, printers,
    templates::{self, Entry},
};
use rune::{Cursor, El, Pixels, ScrollSpec, TextEdit, Tx, col, el, row, spacer, text};
use std::collections::HashMap;

use crate::{
    ui::{Action, Studio, Tone},
    ui_theme::{Elevation, FLOAT_GAP, Pal, R_CONTROL, R_PANEL, ty},
    ui_widgets::search_box,
    ui_widgets::{Kind, button, overline},
};

const PAGE: usize = 12;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Printer,
    Size,
}

pub struct Gallery {
    pub open: bool,
    query: TextEdit,
    category: &'static str,
    show_all: bool,
    entries: Vec<Entry>,
    pub printer: printers::Model,
    pub blank_size: labels::Preset,
    picker: Option<Picker>,
    thumbs: HashMap<String, Result<Pixels, String>>,
    take: usize,
    pub selected: Option<String>,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            open: false,
            query: TextEdit::new(""),
            category: "All",
            show_all: false,
            entries: vec![],
            printer: printers::named(printers::DEFAULT_MODEL).expect("default printer"),
            blank_size: labels::Preset {
                across_mm: 40.,
                along_mm: 20.,
            },
            picker: None,
            thumbs: HashMap::new(),
            take: PAGE,
            selected: None,
        }
    }
}

impl Gallery {
    fn visible(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| {
            (self.category == "All" || self.category == e.category)
                && (e.matches(&self.query.text) || {
                    let translated = format!("{} {}", template_name(e), category_name(e.category))
                        .to_lowercase();
                    self.query
                        .text
                        .to_lowercase()
                        .split_whitespace()
                        .all(|word| translated.contains(word))
                })
                && (self.show_all || e.mismatch(&self.printer).is_none())
        })
    }
}

fn blank_sizes(s: &Studio, printer: printers::Model) -> Vec<labels::Preset> {
    let defaults = &s.prefs.settings.label;
    let (across_mm, along_mm) = labels::roll_size(&printer, defaults.width_mm, defaults.height_mm);
    let media = printer
        .media()
        .first()
        .copied()
        .unwrap_or(peelwell::Media::Gap);
    let mut sizes = labels::presets(&printer, media);
    if printer.vendor != printers::Vendor::Brother {
        if sizes.is_empty() {
            sizes.extend_from_slice(labels::BUILT_IN);
        }
        sizes.insert(
            0,
            labels::Preset {
                across_mm,
                along_mm,
            },
        );
        sizes.extend(s.prefs.settings.labels.iter().map(|s| labels::Preset {
            across_mm: s.across_mm,
            along_mm: s.along_mm,
        }));
    }
    let mut valid = Vec::new();
    for size in sizes {
        if labels::fits(&printer, size.across_mm)
            && labels::feeds(&printer, size.along_mm)
            && !valid.contains(&size)
        {
            valid.push(size);
        }
    }
    valid
}

pub fn open(s: &mut Studio, tx: &mut Tx) {
    let verified = match &s.link {
        crate::ui::Link::Verified {
            info: Some(info), ..
        } => printers::named(&info.model),
        _ => None,
    };
    let document_or_default = || {
        if s.library_open {
            printers::named(&s.prefs.settings.printer_model)
        } else {
            s.project.master.printer_model()
        }
    };
    let Some(printer) = verified
        .or_else(|| s.selected_printer().and_then(|p| p.model()))
        .or_else(document_or_default)
    else {
        return s.say(Tone::Bad, t!("gallery.printer_unavailable"));
    };
    if !s.library_open {
        s.library.new_for = s.doc_group().map(|g| g.id.clone());
    }
    s.assets.reload();
    let mut entries = templates::entries(&s.assets);
    if !s.features().assets {
        entries.retain(|e| e.category != "Yours");
    }
    entries.sort_by_key(|e| e.mismatch(&printer).is_some());
    let Some(blank_size) = blank_sizes(s, printer).first().copied() else {
        return s.say(Tone::Bad, t!("gallery.no_sizes"));
    };
    s.gallery = Gallery {
        blank_size,
        open: true,
        printer,
        entries,
        ..Default::default()
    };
    s.menu = None;
    tx.instant();
    tx.focus("gallery-search", true);
}

pub fn close(s: &mut Studio) {
    s.gallery = Default::default();
    s.library.new_for = None;
}

pub fn chosen(s: &Studio) -> Result<Option<Project>, String> {
    s.gallery
        .selected
        .as_deref()
        .map(|id| templates::instantiate(id, &s.assets, &s.gallery.printer))
        .transpose()
}

fn select(s: &mut Studio, tx: &mut Tx, id: Option<String>) {
    s.gallery.selected = id;
    s.request(Action::StartGallery, tx);
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    if !s.gallery.open {
        return false;
    }
    let Some(id) = s
        .gallery
        .visible()
        .take(s.gallery.take)
        .find(|e| !s.gallery.thumbs.contains_key(&e.id))
        .map(|e| e.id.clone())
    else {
        return false;
    };
    let result = templates::instantiate(&id, &s.assets, &s.gallery.printer)
        .and_then(|project| project.render(0))
        .map(|mask| {
            let rgba = mask.colourize([255; 3], [0; 3]);
            let (w, h, data) = crate::ui::shrink(&mask, &rgba, 320);
            let img = Pixels::new();
            img.set(w, h, data);
            img
        });
    s.gallery.thumbs.insert(id, result);
    tx.wake_after(std::time::Duration::from_millis(1));
    true
}

/// The categories a template can be browsed by, as the templates name them ("All" is every
/// one).
const CATEGORIES: [&str; 9] = [
    "All", "Kitchen", "Home", "Workshop", "Office", "Post", "Garden", "Shop", "Yours",
];

/// A category's name in the rail.
fn category_name(category: &str) -> &'static str {
    match category {
        "Kitchen" => t!("gallery.category.kitchen"),
        "Home" => t!("gallery.category.home"),
        "Workshop" => t!("gallery.category.workshop"),
        "Office" => t!("gallery.category.office"),
        "Post" => t!("gallery.category.post"),
        "Garden" => t!("gallery.category.garden"),
        "Shop" => t!("gallery.category.shop"),
        "Yours" => t!("gallery.category.yours"),
        _ => t!("gallery.category.all"),
    }
}

/// A built-in template's name; a saved template keeps the name its owner gave it.
fn template_name(e: &Entry) -> &str {
    built_in_name(e).unwrap_or(&e.name)
}

fn built_in_name(e: &Entry) -> Option<&'static str> {
    Some(match e.id.as_str() {
        "pantry" => t!("gallery.template.pantry"),
        "asset" => t!("gallery.template.asset"),
        "jam" => t!("gallery.template.jam"),
        "spice" => t!("gallery.template.spice"),
        "freezer" => t!("gallery.template.freezer"),
        "leftovers" => t!("gallery.template.leftovers"),
        "cable-flag" => t!("gallery.template.cable_flag"),
        "cable-wrap" => t!("gallery.template.cable_wrap"),
        "storage" => t!("gallery.template.storage"),
        "toolbox" => t!("gallery.template.toolbox"),
        "folder" => t!("gallery.template.folder"),
        "shipping" => t!("gallery.template.shipping"),
        "return" => t!("gallery.template.return"),
        "fragile" => t!("gallery.template.fragile"),
        "badge" => t!("gallery.template.badge"),
        "price" => t!("gallery.template.price"),
        "shelf" => t!("gallery.template.shelf"),
        "plant" => t!("gallery.template.plant"),
        "wine" => t!("gallery.template.wine"),
        "sale" => t!("gallery.template.sale"),
        "classroom" => t!("gallery.template.classroom"),
        "aid" => t!("gallery.template.aid"),
        "chemical" => t!("gallery.template.chemical"),
        "allergen" => t!("gallery.template.allergen"),
        "wifi" => t!("gallery.template.wifi"),
        "lost" => t!("gallery.template.lost"),
        "medication" => t!("gallery.template.medication"),
        "gift" => t!("gallery.template.gift"),
        "battery" => t!("gallery.template.battery"),
        "filament" => t!("gallery.template.filament"),
        "seed" => t!("gallery.template.seed"),
        "coffee" => t!("gallery.template.coffee"),
        _ => return None,
    })
}

/// Why a template can't be used with `printer`, if it can't. The template library decides;
/// this says it in the interface's language.
fn mismatch(e: &Entry, printer: &printers::Model) -> Option<String> {
    e.mismatch(printer)?;
    let (across, _) = labels::roll_size(printer, e.width_mm, e.height_mm);
    Some(if labels::fits(printer, across) {
        t!("gallery.too_long", printer = printer.name)
    } else {
        t!("gallery.too_wide", printer = printer.name)
    })
}

fn tile(s: &Studio, p: Pal, e: &Entry, w: f32) -> El {
    let height = 144.;
    let mismatch = mismatch(e, &s.gallery.printer);
    let preview = s.gallery.thumbs.get(&e.id);
    let good = preview.is_some_and(Result::is_ok);
    let plate = col()
        .key("plate")
        .w_full()
        .h(height)
        .center()
        .radius(R_CONTROL)
        .fill(p.tint);
    let proof = match preview {
        Some(Ok(pixels)) => {
            let ratio = e.width_mm / e.height_mm;
            let width = (w - 32.).min((height - 32.) * ratio);
            el().key("proof")
                .size(width, width / ratio)
                .pixels(pixels)
                .label_lift()
                .opacity(if mismatch.is_some() { 0.5 } else { 1. })
        }
        Some(Err(_)) => text(t!("gallery.proof_unavailable"))
            .key("failed")
            .font(ty::META)
            .color(p.ink3),
        None => text(t!("gallery.proof_preparing"))
            .key("loading")
            .font(ty::META)
            .color(p.ink3),
    };
    let detail = mismatch
        .clone()
        .or_else(|| preview.and_then(|r| r.as_ref().err().cloned()))
        .unwrap_or_else(|| labels::describe(e.width_mm, e.height_mm));
    let id = e.id.clone();
    let enabled = good && mismatch.is_none();
    let tile = col()
        .key(format!("template-{}", id.replace('/', "-")))
        .w(w)
        .gap(8.)
        .role("button")
        .focusable(enabled)
        .focus_ring(2., 2., p.accent)
        .radius(R_CONTROL)
        .label(format!("{} · {detail}", template_name(e)))
        .help(&detail)
        .child(plate.child(proof))
        .child(
            col()
                .key("caption")
                .w_full()
                .gap(4.)
                .px(4.)
                .child(
                    text(template_name(e))
                        .key("name")
                        .font(ty::TILE_TITLE)
                        .color(if mismatch.is_some() { p.ink3 } else { p.ink })
                        .truncate(),
                )
                .child(
                    text(detail)
                        .key("detail")
                        .font(ty::META)
                        .color(p.ink2)
                        .truncate(),
                ),
        );
    if enabled {
        tile.cursor(Cursor::Pointer)
            .hover(p.hover)
            .on_press_tx(move |s: &mut Studio, tx| select(s, tx, Some(id.clone())))
    } else {
        tile.disabled(true)
    }
}

pub fn view(s: &Studio, p: Pal, grid_width: f32) -> El {
    let g = &s.gallery;
    let sidebar_w = 216.;
    let mut rail = col()
        .key("template-filters")
        .w(sidebar_w)
        .h_full()
        .px(16.)
        .py(16.)
        .gap(8.)
        .radius(R_PANEL)
        .fill(p.panel);
    let size = g.blank_size;
    if let Some(picker) = g.picker {
        let mut choices = col()
            .key("choices")
            .w_full()
            .grow(1.)
            .min_h(0.)
            .gap(4.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        match picker {
            Picker::Printer => {
                for printer in printers::printable(s.experimental()) {
                    choices = choices.child(
                        button(
                            p,
                            &format!("choose-{}", printer.name),
                            printer.name,
                            Kind::Quiet,
                            true,
                            move |s, tx| {
                                let Some(size) = blank_sizes(s, printer).first().copied() else {
                                    return s.say(Tone::Warn, t!("gallery.no_sizes_fit"));
                                };
                                s.gallery.blank_size = size;
                                s.gallery.printer = printer;
                                s.gallery.thumbs.clear();
                                s.gallery.take = PAGE;
                                s.gallery.picker = None;
                                tx.focus("gallery-printer", true);
                            },
                        )
                        .fill(if g.printer == printer {
                            p.select
                        } else {
                            p.panel
                        })
                        .checked(g.printer == printer),
                    );
                }
            }
            Picker::Size => {
                for (i, size) in blank_sizes(s, g.printer).into_iter().enumerate() {
                    let (w, h) = labels::design_size(&g.printer, size.across_mm, size.along_mm);
                    choices = choices.child(
                        button(
                            p,
                            &format!("choose-size-{i}"),
                            &labels::describe(w, h),
                            Kind::Quiet,
                            true,
                            move |s, tx| {
                                s.gallery.blank_size = size;
                                s.gallery.picker = None;
                                tx.focus("gallery-size", true);
                            },
                        )
                        .fill(if size == g.blank_size {
                            p.select
                        } else {
                            p.panel
                        })
                        .checked(size == g.blank_size),
                    );
                }
            }
        }
        rail = rail
            .child(overline(
                p,
                "label",
                if picker == Picker::Printer {
                    t!("gallery.picker.printer")
                } else {
                    t!("gallery.picker.size")
                },
            ))
            .child(choices);
    } else {
        rail = rail.child(overline(p, "label", t!("gallery.browse_by_use")));
        for category in CATEGORIES {
            if category == "Yours" && !s.features().assets {
                continue;
            }
            let active = category == g.category;
            let name = category_name(category);
            rail = rail.child(
                crate::ui_widgets::pressable(
                    row()
                        .key(format!("category-{}", category.to_lowercase()))
                        .w_full()
                        .h(32.)
                        .px(12.)
                        .center_y()
                        .radius(R_CONTROL)
                        .fill(if active { p.select } else { p.panel })
                        .role("button")
                        .label(name)
                        .checked(active),
                    p,
                )
                .on_press(move |s: &mut Studio| {
                    s.gallery.category = category;
                    s.gallery.take = PAGE;
                })
                .child(
                    text(name)
                        .key("name")
                        .a11y_hidden()
                        .font(if active { ty::BODY_BOLD } else { ty::BODY })
                        .color(p.ink),
                ),
            );
        }
    }
    let (w, h) = labels::design_size(&g.printer, size.across_mm, size.along_mm);
    let blank = col()
        .key("blank-choice")
        .w_full()
        .gap(8.)
        .child(button(
            p,
            "gallery-printer",
            &t!("gallery.printer_button", printer = g.printer.name),
            Kind::Secondary,
            true,
            |s, tx| {
                s.gallery.picker =
                    (s.gallery.picker != Some(Picker::Printer)).then_some(Picker::Printer);
                if s.gallery.picker.is_some() {
                    tx.focus(format!("choose-{}", s.gallery.printer.name), true);
                }
            },
        ))
        .child(button(
            p,
            "gallery-size",
            &t!("gallery.size_button", size = labels::describe(w, h)),
            Kind::Secondary,
            true,
            |s, tx| {
                s.gallery.picker = (s.gallery.picker != Some(Picker::Size)).then_some(Picker::Size);
                if s.gallery.picker.is_some()
                    && let Some(index) = blank_sizes(s, s.gallery.printer)
                        .iter()
                        .position(|size| *size == s.gallery.blank_size)
                {
                    tx.focus(format!("choose-size-{index}"), true);
                }
            },
        ))
        .child(button(
            p,
            "template-blank",
            t!("gallery.start_blank"),
            Kind::Primary,
            true,
            |s, tx| select(s, tx, None),
        ));
    if g.picker.is_none() {
        rail = rail.child(spacer());
    }
    rail = rail.child(blank);
    let columns = (grid_width / 232.).floor().clamp(2., 4.) as usize;
    let tile_w = (grid_width - (columns - 1) as f32 * 16.) / columns as f32;
    let visible = g.visible().collect::<Vec<_>>();
    let mut grid = col().key("template-grid").w_full().gap(24.);
    if visible.is_empty() {
        let (title, explain) = if !g.query.text.trim().is_empty() {
            (
                t!("gallery.empty.search_title"),
                t!("gallery.empty.search_detail"),
            )
        } else if g.category == "Yours" {
            (
                t!("gallery.empty.yours_title"),
                t!("gallery.empty.yours_detail"),
            )
        } else {
            (
                t!("gallery.empty.fit_title"),
                t!("gallery.empty.fit_detail"),
            )
        };
        grid = grid.child(
            col()
                .key("empty")
                .py(32.)
                .gap(8.)
                .child(text(title).key("heading").font(ty::CARD_TITLE).color(p.ink))
                .child(text(explain).key("note").font(ty::BODY).color(p.ink2)),
        );
    }
    for (i, group) in visible[..visible.len().min(g.take)]
        .chunks(columns)
        .enumerate()
    {
        let mut line = row().key(format!("row-{i}")).gap(16.).w_full();
        for e in group {
            line = line.child(tile(s, p, e, tile_w));
        }
        grid = grid.child(line);
    }
    if visible.len() > g.take {
        grid = grid.child(button(
            p,
            "template-more",
            t!("gallery.show_more"),
            Kind::Secondary,
            true,
            |s, _| s.gallery.take += PAGE,
        ));
    }
    let dest = s
        .library
        .new_for
        .as_deref()
        .and_then(|id| s.library.group(id))
        .map_or(t!("gallery.destination.quick_label"), |g| g.name.as_str());
    let heading = row()
        .key("heading")
        .w_full()
        .center_y()
        .gap(16.)
        .child(
            col()
                .key("titles")
                .grow(1.)
                .gap(4.)
                .child(overline(p, "destination", dest))
                .child(
                    text(t!("gallery.title"))
                        .key("title")
                        .font(ty::HERO)
                        .color(p.ink),
                ),
        )
        .child(button(
            p,
            "gallery-close",
            t!("common.cancel"),
            Kind::Secondary,
            true,
            |s, _| close(s),
        ));
    let filters = row()
        .key("filters")
        .w_full()
        .gap(16.)
        .center_y()
        .child(col().key("search").grow(1.).child(search_box(
            p,
            "gallery-search",
            &g.query,
            t!("gallery.search_label"),
            t!("gallery.search_placeholder"),
            |s| &mut s.gallery.query,
        )))
        .child(button(
            p,
            "template-fit",
            &format!(
                "{} · {}",
                g.printer.name,
                if g.show_all {
                    t!("gallery.fit.all_sizes")
                } else {
                    t!("gallery.fit.sizes_that_fit")
                }
            ),
            Kind::Secondary,
            true,
            |s, _| {
                s.gallery.show_all = !s.gallery.show_all;
                s.gallery.take = PAGE;
            },
        ));
    let body = row()
        .key("gallery-body")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(FLOAT_GAP)
        .py(FLOAT_GAP)
        .gap(FLOAT_GAP)
        .fill(p.chrome)
        .child(rail)
        .child(
            col()
                .key("gallery")
                .min_w(0.)
                .grow(1.)
                .h_full()
                .px(32.)
                .pt(24.)
                .gap(24.)
                .child(heading)
                .child(filters)
                .child(
                    col()
                        .key("results")
                        .grow(1.)
                        .w_full()
                        .min_h(0.)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .pr(8.)
                        .pb(24.)
                        .child(grid),
                ),
        );
    col()
        .key("root")
        .w_full()
        .h_full()
        .fill(p.chrome)
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In English the gallery names every built-in template as the template library does, and
    /// says why one doesn't fit in the library's words.
    #[test]
    fn english_template_words_are_the_library_s() {
        let assets = peelwell::assets::Library::from_dir(None);
        let entries = templates::entries(&assets);
        assert!(!entries.is_empty());
        for e in &entries {
            assert_eq!(built_in_name(e), Some(e.name.as_str()), "{}", e.id);
            assert!(CATEGORIES.contains(&e.category));
            assert_ne!(
                category_name(e.category),
                t!("gallery.category.all"),
                "{}",
                e.id
            );
        }
        for printer in printers::all() {
            for e in &entries {
                assert_eq!(mismatch(e, &printer), e.mismatch(&printer), "{}", e.id);
            }
        }
    }
}
