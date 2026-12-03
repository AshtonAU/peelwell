//! The Assets page in the library: reusable logos, text blocks, codes and templates, with the
//! actions that place them in the design on the bench or start a design from a template.
use peelwell::CodeKind;
use rune::{El, FileDialogOptions, TextEdit, Tx, col, row, spacer, text};

use crate::library_view::{empty_state, query, section};
use crate::ui::{Action, Prompt, Studio, Tab, Tone};
use crate::ui_theme::{Elevation, Pal, ty};
use crate::ui_widgets::{
    FieldSpec, Kind as Button, Segment, button, field, page_head, page_title, segmented,
    underline_tabs,
};
use peelwell::assets::{Asset, Content, Kind};

/// The asset page's own state: the kind filter, an asset being written and a rename.
pub struct State {
    pub filter: Option<Kind>,
    /// The kind of text asset being written, if the form is open.
    pub draft: Option<Kind>,
    pub code: CodeKind,
    pub name: TextEdit,
    pub value: TextEdit,
    pub error: Option<String>,
    pub renaming: Option<String>,
    pub rename: TextEdit,
    original_name: String,
    /// The template a new design starts from once unsaved work is dealt with.
    pub template: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            filter: None,
            draft: None,
            code: CodeKind::Qr,
            name: TextEdit::new(""),
            value: TextEdit::new(""),
            error: None,
            renaming: None,
            rename: TextEdit::new(""),
            original_name: String::new(),
            template: None,
        }
    }
}

impl Studio {
    pub fn open_assets(&mut self) {
        if !self.features().assets {
            return;
        }
        self.library_open = true;
        crate::library_view::go(self, crate::library::Filter::Assets);
    }

    fn start_draft(&mut self, kind: Kind, tx: &mut Tx) {
        let ui = &mut self.asset_ui;
        ui.draft = Some(kind);
        ui.name = TextEdit::new("");
        ui.value = TextEdit::new("");
        ui.error = None;
        tx.focus("field-asset-name", true);
    }

    fn commit_draft(&mut self) {
        let ui = &self.asset_ui;
        let (name, value) = (ui.name.text.clone(), ui.value.text.clone());
        let result = match ui.draft {
            Some(Kind::Text) => self.assets.add_text(&name, &value),
            Some(Kind::Code) => self.assets.add_code(&name, &value, ui.code),
            _ => return,
        };
        match result {
            Ok(_) => {
                self.asset_ui.draft = None;
                self.asset_ui.error = None;
                self.say(Tone::Good, t!("assets.added", name = name.trim()));
            }
            Err(e) => self.asset_ui.error = Some(e),
        }
    }

    fn add_logo_asset(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: t!("assets.logo_dialog.title").into(),
            ..Default::default()
        }
        .filter(
            t!("assets.logo_dialog.file_type"),
            &peelwell::image_prep::EXTENSIONS,
        );
        tx.open_file(options, |s: &mut Studio, result, _| match result {
            Ok(Some(path)) => {
                let name = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().chars().take(80).collect::<String>())
                    .unwrap_or_else(|| "Logo".into());
                match s.assets.add_logo(&name, &path) {
                    Ok(_) => s.say(Tone::Good, t!("assets.added", name = name)),
                    Err(e) => s.say(Tone::Bad, t!("assets.add_logo_failed", error = e)),
                }
            }
            Ok(None) => {}
            Err(e) => s.say(Tone::Bad, t!("assets.file_dialog_failed", error = e)),
        });
    }

    /// Keeps the design on the bench as a template.
    pub fn save_template(&mut self) {
        let name = self.project.title.trim().to_string();
        match self.assets.add_template(&name, &self.project) {
            Ok(_) => self.say(Tone::Good, t!("assets.template_saved", name = name)),
            Err(e) => self.say(Tone::Bad, t!("assets.template_save_failed", error = e)),
        }
    }

    /// Places an asset in the design on the bench and goes back to it.
    pub fn place_asset(&mut self, id: &str, tx: &mut Tx) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("assets.place_busy"));
        }
        let Some(asset) = self.assets.get(id).cloned() else {
            return;
        };
        match peelwell::assets::place(&mut self.project.master, &asset) {
            Ok(index) => {
                self.select_layer(index);
                tx.focus(format!("layer-{index}"), true);
                self.touch();
                self.refresh_statuses();
                self.library_open = false;
                self.tab = Tab::Artwork;
                self.say(Tone::Good, t!("assets.placed", name = asset.name));
            }
            Err(e) => self.say(
                Tone::Bad,
                t!("assets.place_failed", name = asset.name, error = e),
            ),
        }
    }

    pub fn start_from_template(&mut self, id: &str, tx: &mut Tx) {
        self.asset_ui.template = Some(id.to_string());
        self.request(Action::Template, tx);
    }

    /// Runs after any unsaved work is saved or discarded.
    pub(crate) fn open_template(&mut self) {
        let Some(id) = self.asset_ui.template.take() else {
            return;
        };
        match self.assets.instantiate(&id) {
            Ok(project) => {
                let title = project.title.clone();
                self.adopt_new(project);
                self.say(Tone::Info, t!("assets.template_opened", title = title));
            }
            Err(e) => self.say(Tone::Bad, e),
        }
    }

    fn rename_asset(&mut self) {
        let Some(id) = self.asset_ui.renaming.clone() else {
            return;
        };
        if self
            .assets
            .get(&id)
            .is_none_or(|a| a.name != self.asset_ui.original_name)
        {
            self.asset_ui.renaming = None;
            return self.say(Tone::Warn, t!("assets.rename_changed"));
        }
        match self.assets.rename(&id, &self.asset_ui.rename.text) {
            Ok(()) => self.asset_ui.renaming = None,
            Err(e) => self.say(Tone::Warn, e),
        }
    }

    pub fn delete_asset(&mut self, id: &str) {
        self.prompt = None;
        match self.assets.delete(id) {
            Ok(name) => self.say(Tone::Info, t!("assets.deleted", name = name)),
            Err(e) => self.say(Tone::Bad, e),
        }
    }
}

/// What the empty list says when nothing of the kind shown matches the search.
fn no_match(kind: Option<Kind>) -> &'static str {
    match kind {
        None => t!("assets.empty.no_match.asset"),
        Some(Kind::Logo) => t!("assets.empty.no_match.logo"),
        Some(Kind::Text) => t!("assets.empty.no_match.text"),
        Some(Kind::Code) => t!("assets.empty.no_match.code"),
        Some(Kind::Template) => t!("assets.empty.no_match.template"),
    }
}

fn draft_form(s: &Studio, p: Pal, kind: Kind) -> El {
    let ui = &s.asset_ui;
    let mut form = col()
        .key("asset-draft")
        .w_full()
        .max_w(560.0)
        .gap(12.0)
        .padding(20.0)
        .radius(crate::ui_theme::R_PANEL)
        .fill(p.panel)
        .float()
        .role("group")
        .label(if kind == Kind::Code {
            t!("assets.draft.new_code")
        } else {
            t!("assets.draft.new_text")
        })
        .child(
            text(if kind == Kind::Code {
                t!("assets.draft.new_code")
            } else {
                t!("assets.draft.new_text")
            })
            .key("title")
            .font(ty::CARD_TITLE)
            .color(p.ink),
        )
        .child(field(
            p,
            &ui.name,
            FieldSpec::text(
                "asset-name",
                t!("assets.draft.name"),
                |s| &mut s.asset_ui.name,
                |_, _| {},
            )
            .placeholder(t!("assets.draft.name_placeholder")),
        ));
    if kind == Kind::Code {
        form = form.child(segmented(
            p,
            "asset-code-kind",
            t!("assets.draft.code_type"),
            "radio",
            vec![
                Segment {
                    key: "code-qr",
                    label: crate::i18n::names::code_kind(CodeKind::Qr).into(),
                    selected: ui.code == CodeKind::Qr,
                    on: Box::new(|s: &mut Studio| s.asset_ui.code = CodeKind::Qr),
                },
                Segment {
                    key: "code-128",
                    label: CodeKind::Code128.title().into(),
                    selected: ui.code == CodeKind::Code128,
                    on: Box::new(|s: &mut Studio| s.asset_ui.code = CodeKind::Code128),
                },
            ],
        ));
    }
    form = form.child(field(
        p,
        &ui.value,
        FieldSpec::text(
            "asset-value",
            if kind == Kind::Code {
                t!("assets.draft.contents")
            } else {
                t!("assets.draft.text")
            },
            |s| &mut s.asset_ui.value,
            |_, _| {},
        )
        .placeholder(if kind == Kind::Code {
            t!("assets.draft.contents_placeholder")
        } else {
            t!("assets.draft.text_placeholder")
        }),
    ));
    if let Some(e) = &ui.error {
        form = form.child(
            text(e)
                .key("error")
                .role("alert")
                .font(ty::SMALL)
                .color(p.bad)
                .wrap(),
        );
    }
    form.child(
        row()
            .key("form-actions")
            .gap(8.0)
            .child(
                button(
                    p,
                    "asset-save",
                    t!("assets.draft.add"),
                    Button::Primary,
                    true,
                    |s, _| s.commit_draft(),
                )
                .default_button(),
            )
            .child(button(
                p,
                "asset-cancel",
                t!("common.cancel"),
                Button::Secondary,
                true,
                |s, _| s.asset_ui.draft = None,
            )),
    )
}

fn asset_row(s: &Studio, p: Pal, asset: &Asset, bench: bool) -> El {
    let id = asset.id.clone();
    let busy = s.job.is_some();
    let renaming = s.asset_ui.renaming.as_deref() == Some(asset.id.as_str());
    let mut words = col().key("words").grow(1.0).min_w(0.0).gap(2.0);
    if renaming {
        words = words.child(field(
            p,
            &s.asset_ui.rename,
            FieldSpec::text(
                "asset-rename",
                t!("assets.row.rename_field"),
                |s| &mut s.asset_ui.rename,
                |s, _| s.rename_asset(),
            ),
        ));
    } else {
        words = words
            .child(
                text(&asset.name)
                    .key("name")
                    .font(ty::TILE_TITLE)
                    .color(p.ink)
                    .truncate(),
            )
            .child(
                text(crate::i18n::names::asset_summary(asset))
                    .key("summary")
                    .font(ty::META)
                    .color(p.ink2)
                    .truncate(),
            );
    }
    let mut actions = row().key("actions").gap(6.0).center_y();
    if renaming {
        let save = id.clone();
        actions = actions
            .child(button(
                p,
                "rename-save",
                t!("common.save"),
                Button::Primary,
                true,
                move |s, _| {
                    if s.asset_ui.renaming.as_deref() == Some(save.as_str()) {
                        s.rename_asset();
                    }
                },
            ))
            .child(button(
                p,
                "rename-cancel",
                t!("common.cancel"),
                Button::Secondary,
                true,
                |s, _| s.asset_ui.renaming = None,
            ));
    } else {
        if asset.kind() == Kind::Template {
            let open = id.clone();
            actions = actions.child(
                button(
                    p,
                    "use",
                    t!("assets.row.new_design"),
                    Button::Secondary,
                    !busy,
                    move |s, tx| s.start_from_template(&open, tx),
                )
                .label(t!("assets.row.new_design_label", name = asset.name))
                .help(t!("assets.row.new_design_help")),
            );
        } else {
            let place = id.clone();
            actions = actions.child(
                button(
                    p,
                    "place",
                    t!("assets.row.place"),
                    Button::Secondary,
                    bench && !busy,
                    move |s, tx| s.place_asset(&place, tx),
                )
                .label(t!("assets.row.place_label", name = asset.name))
                .help(if bench {
                    t!("assets.row.place_help")
                } else {
                    t!("assets.row.place_help_no_design")
                }),
            );
        }
        let (rename, name) = (id.clone(), asset.name.clone());
        let delete = id.clone();
        actions = actions
            .child(
                button(
                    p,
                    "rename",
                    t!("common.rename"),
                    Button::Quiet,
                    true,
                    move |s, tx| {
                        s.asset_ui.renaming = Some(rename.clone());
                        s.asset_ui.original_name = name.clone();
                        s.asset_ui.rename = TextEdit::new(name.clone());
                        tx.focus("field-asset-rename", true);
                    },
                )
                .label(t!("assets.row.rename_label", name = asset.name)),
            )
            .child(
                button(
                    p,
                    "delete",
                    t!("assets.row.delete"),
                    Button::Quiet,
                    true,
                    move |s, _| s.prompt = Some(Prompt::DeleteAsset(delete.clone())),
                )
                .label(t!("assets.row.delete_label", name = asset.name)),
            );
    }
    let mut item = row()
        .key(format!("asset-{}", asset.id))
        .w_full()
        .min_h(64.0)
        .px(12.0)
        .py(10.0)
        .gap(14.0)
        .center_y()
        .radius(crate::ui_theme::R_ROW)
        .fill(p.tint);
    if let Content::Logo { logo, .. } = &asset.content {
        item = item.child(logo_chip(p, &asset.id, logo));
    } else {
        item = item.child(
            col()
                .key("chip")
                .size(40.0, 40.0)
                .radius(4.0)
                .fill(p.panel)
                .center()
                .a11y_hidden()
                .child(
                    text(match asset.kind() {
                        Kind::Text => "Aa",
                        Kind::Code => "▦",
                        Kind::Template => "▭",
                        Kind::Logo => "",
                    })
                    .key("glyph")
                    .font(ty::BODY_BOLD)
                    .color(p.ink2),
                ),
        );
    }
    item.child(words).child(actions)
}

thread_local! {
    // Rune keeps pixel handles across frames; one per logo asset avoids re-uploading them.
    static THUMBS: std::cell::RefCell<std::collections::HashMap<String, rune::Pixels>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// A small 1-bit preview of a logo asset.
fn logo_chip(p: Pal, id: &str, logo: &peelwell::Logo) -> El {
    let side = 40u32;
    let scale = (side as f32 / logo.width.max(logo.height) as f32).min(1.0);
    let (w, h) = (
        ((logo.width as f32 * scale).round() as u32).max(1),
        ((logo.height as f32 * scale).round() as u32).max(1),
    );
    let pixels = THUMBS.with_borrow_mut(|cache| {
        cache
            .entry(id.to_string())
            .or_insert_with(|| {
                let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                for y in 0..h {
                    for x in 0..w {
                        let sx = ((x as f32 / scale) as u32).min(logo.width - 1);
                        let sy = ((y as f32 / scale) as u32).min(logo.height - 1);
                        let on = logo.ink(sx, sy);
                        rgba.extend_from_slice(&if on {
                            [0, 0, 0, 255]
                        } else {
                            [255, 255, 255, 255]
                        });
                    }
                }
                let pixels = rune::Pixels::new();
                pixels.set(w, h, rgba);
                pixels
            })
            .clone()
    });
    col()
        .key("chip")
        .size(side as f32, side as f32)
        .radius(4.0)
        .fill(p.card)
        .center()
        .a11y_hidden()
        .child(
            rune::el()
                .key("art")
                .size(w as f32, h as f32)
                .pixels(&pixels),
        )
        .border(1.0, p.rule)
}

pub fn page(s: &Studio, p: Pal, compact: bool) -> Vec<El> {
    let ui = &s.asset_ui;
    let q = query(s);
    let bench = s.library.has_workspace;
    let busy = s.job.is_some();
    let mut actions = vec![
        button(
            p,
            "add-logo",
            t!("assets.page.add_logo"),
            Button::Secondary,
            true,
            |s, tx| s.add_logo_asset(tx),
        )
        .help(t!("assets.page.add_logo_help")),
        button(
            p,
            "add-text",
            t!("assets.page.add_text"),
            Button::Secondary,
            true,
            |s, tx| s.start_draft(Kind::Text, tx),
        ),
        button(
            p,
            "add-code",
            t!("assets.page.add_code"),
            Button::Secondary,
            true,
            |s, tx| s.start_draft(Kind::Code, tx),
        ),
    ];
    if bench {
        actions.push(
            button(
                p,
                "save-template",
                t!("assets.page.save_template"),
                Button::Primary,
                !busy,
                |s, _| s.save_template(),
            )
            .help(t!("assets.page.save_template_help")),
        );
    }
    let mut out = vec![
        page_head(
            p,
            compact,
            page_title(p, t!("assets.page.title"), compact),
            Some(tn!("count.assets", s.assets.items.len())),
            actions,
        ),
        text(if bench {
            t!("assets.page.explain_bench", title = s.project.title)
        } else {
            t!("assets.page.explain").into()
        })
        .key("explain")
        .font(ty::BODY)
        .color(p.ink2)
        .max_w(720.0)
        .wrap(),
    ];
    let mut filters = vec![Segment {
        key: "assets-all",
        label: format!(
            "{} · {}",
            t!("assets.page.filter_all"),
            crate::i18n::count(s.assets.items.len())
        ),
        selected: ui.filter.is_none(),
        on: Box::new(|s: &mut Studio| s.asset_ui.filter = None),
    }];
    for kind in Kind::ALL {
        let n = s.assets.items.iter().filter(|a| a.kind() == kind).count();
        filters.push(Segment {
            key: match kind {
                Kind::Logo => "assets-logos",
                Kind::Text => "assets-text",
                Kind::Code => "assets-codes",
                Kind::Template => "assets-templates",
            },
            label: format!(
                "{} · {}",
                crate::i18n::names::asset_kind(kind),
                crate::i18n::count(n)
            ),
            selected: ui.filter == Some(kind),
            on: Box::new(move |s: &mut Studio| s.asset_ui.filter = Some(kind)),
        });
    }
    // With nothing saved yet, filters and a heading over an empty list only add noise.
    let none_yet = s.assets.items.is_empty();
    if !none_yet {
        out.push(underline_tabs(
            p,
            "asset-filter",
            t!("assets.page.filter_label"),
            filters,
            None,
        ));
    }
    if let Some(kind) = ui.draft {
        out.push(draft_form(s, p, kind));
    }
    let shown: Vec<&Asset> = s
        .assets
        .items
        .iter()
        .filter(|a| ui.filter.is_none_or(|k| a.kind() == k) && a.matches(&q))
        .collect();
    let mut list = col().key("asset-list").w_full().gap(8.0);
    if shown.is_empty() {
        list = list.child(if none_yet {
            empty_state(
                p,
                t!("assets.empty.none_title"),
                t!("assets.empty.none_detail"),
                false,
            )
        } else {
            empty_state(
                p,
                t!("assets.empty.no_match_title"),
                no_match(ui.filter),
                !q.is_empty(),
            )
        });
    }
    for asset in shown {
        list = list.child(asset_row(s, p, asset, bench));
    }
    out.push(if none_yet {
        list
    } else {
        section(p, "assets", t!("assets.page.section"), vec![list])
    });
    if !s.assets.skipped.is_empty() {
        out.push(
            text(tn!(
                "assets.page.skipped",
                s.assets.skipped.len(),
                files = s.assets.skipped.join("; ")
            ))
            .key("skipped")
            .font(ty::SMALL)
            .color(p.warn)
            .wrap(),
        );
    }
    if let Some(dir) = s.assets.dir() {
        out.push(
            text(t!(
                "assets.page.stored_in",
                folder = crate::desktop::shown(dir)
            ))
            .key("where")
            .font(ty::SMALL)
            .color(p.ink3)
            .wrap(),
        );
    }
    out
}

pub fn delete_dialog(s: &Studio, p: Pal, id: &str) -> (String, Vec<El>, Vec<El>) {
    let title = match s.assets.get(id) {
        Some(a) => t!("assets.delete.title", name = a.name),
        None => t!("assets.delete.title_unknown").into(),
    };
    let template = s.assets.get(id).is_some_and(|a| a.kind() == Kind::Template);
    let id = id.to_string();
    (
        title,
        vec![
            text(if template {
                t!("assets.delete.template_explain")
            } else {
                t!("assets.delete.explain")
            })
            .key("body")
            .font(ty::BODY)
            .color(p.ink2)
            .wrap(),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Button::Secondary,
                true,
                |s, _| s.prompt = None,
            )
            .default_button(),
            button(
                p,
                "confirm",
                t!("common.delete"),
                Button::Danger,
                true,
                move |s, _| s.delete_asset(&id),
            ),
        ],
    )
}
