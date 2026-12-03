//! The user's rolls and ribbons, shared across designs.
use crate::library::Filter;
use crate::ui::Studio;
use crate::ui_theme::{Pal, ty};
use crate::ui_widgets::{Kind, button, page_head, page_title};
use peelwell::stock::usage::Reservation;
use peelwell::stock::{Product, Ribbon, Roll, Status, Stock};
use rune::{El, TextEdit, Tx, col, row, text};
mod forms;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Supply {
    Roll,
    Ribbon,
}

#[derive(Clone, Default, PartialEq)]
enum Page {
    #[default]
    OnHand,
    Catalogue,
    Receive(String),
    Product {
        id: Option<String>,
        receive: bool,
    },
    Roll(u64),
    Ribbon(Option<u64>),
    Remove(Supply, u64),
    /// An uncounted run holding a roll or ribbon, by its reservation.
    Reservation(String),
    Discard(String),
}
pub struct State {
    pub inventory: Option<Stock>,
    pub error: Option<String>,
    picker: Option<String>,
    order: bool,
    page: Page,
    shown: usize,
    draft: forms::Draft,
    /// Stock was opened from Press to correct a roll's count or a ribbon's length; finishing
    /// returns there, to the control that opened it.
    press_return: Option<&'static str>,
    /// The owner's count of the roll in the printer, while Press is taking it.
    pub(crate) count: TextEdit,
    pub(crate) counting: bool,
    pub(crate) count_error: Option<String>,
}
impl Default for State {
    fn default() -> Self {
        let mut s = Self {
            inventory: None,
            error: None,
            picker: None,
            order: false,
            page: Page::OnHand,
            shown: crate::library::PAGE,
            draft: Default::default(),
            press_return: None,
            count: TextEdit::new(""),
            counting: false,
            count_error: None,
        };
        s.refresh();
        s
    }
}
impl State {
    pub fn refresh(&mut self) {
        match Stock::load() {
            Ok(stock) => {
                self.inventory = Some(stock);
                self.error = None;
            }
            Err(e) => {
                self.inventory = None;
                self.error = Some(e);
            }
        }
    }
}
impl Studio {
    pub fn open_stock(&mut self) {
        self.stock_ui.refresh();
        self.stock_ui.page = Page::OnHand;
        self.stock_ui.picker = None;
        self.stock_ui.shown = crate::library::PAGE;
        self.library.search = TextEdit::new("");
        self.stock_ui.order = false;
        self.stock_ui.press_return = None;
        self.library_open = true;
        crate::library_view::go(self, Filter::Stock);
    }
    /// Opens a roll's count from Press, for a run refused only by that count. Saving or going
    /// back returns to Press.
    pub fn adjust_stock_count(&mut self, roll: u64) {
        self.edit_from_press(Page::Roll(roll), "adjust-stock-count");
    }
    /// Opens the loaded ribbon's estimated length from Press. Saving or going back returns to
    /// Press.
    pub fn correct_ribbon_length(&mut self, ribbon: u64, from: &'static str) {
        self.edit_from_press(Page::Ribbon(Some(ribbon)), from);
    }
    fn edit_from_press(&mut self, page: Page, from: &'static str) {
        self.open_stock();
        self.stock_ui.page = page;
        self.stock_ui.draft =
            forms::Draft::from_page(&self.stock_ui.page, self.stock_ui.inventory.as_ref());
        self.stock_ui.press_return = Some(from);
    }
    pub fn choose_order_product(&mut self) {
        self.open_stock();
        self.stock_ui.order = true;
        self.stock_ui.page = Page::Catalogue;
        self.stock_ui.draft = Default::default();
    }
    pub fn open_stock_picker(&mut self, printer: String) {
        self.open_stock();
        self.stock_ui.picker = Some(printer);
    }
}

fn change(s: &mut Studio, f: impl FnOnce(&mut Stock) -> Result<(), String>) -> bool {
    match Stock::update(f) {
        Ok(()) => {
            s.stock_ui.refresh();
            s.stock_ui.page = Page::OnHand;
            true
        }
        Err(e) => {
            s.stock_ui.error = Some(e);
            false
        }
    }
}
pub fn back(s: &mut Studio, tx: &mut Tx) -> bool {
    let ui = &mut s.stock_ui;
    if let Some(from) = ui.press_return.take() {
        ui.page = Page::OnHand;
        ui.error = None;
        s.library_open = false;
        tx.focus(from, true);
        return true;
    }
    if ui.order {
        ui.order = false;
        s.library_open = false;
        tx.focus("order-product", true);
        return true;
    }
    match &ui.page {
        Page::OnHand if ui.picker.take().is_some() => {
            s.library_open = false;
            tx.focus("change-roll", true);
        }
        Page::OnHand => return false,
        Page::Product {
            id: Some(id),
            receive: true,
        } => {
            ui.page = Page::Receive(id.clone());
            ui.draft = forms::Draft::from_page(&ui.page, ui.inventory.as_ref());
            tx.focus("field-stock-amount", true);
        }
        Page::Receive(_) | Page::Product { id: None, .. } => {
            ui.page = Page::Catalogue;
            tx.focus("field-stock-search", true);
        }
        Page::Discard(token) => {
            ui.page = Page::Reservation(token.clone());
            ui.draft = forms::Draft::from_page(&ui.page, ui.inventory.as_ref());
            tx.focus("stock-discard", true);
        }
        _ => {
            ui.page = Page::OnHand;
            tx.focus("stock-add", true);
        }
    }
    if ui.inventory.is_some() {
        ui.error = None;
    }
    true
}
fn switch(s: &mut Studio, page: Page, tx: &mut Tx) {
    s.stock_ui.error = None;
    s.stock_ui.press_return = None;
    s.stock_ui.shown = crate::library::PAGE;
    s.stock_ui.draft = forms::Draft::from_page(&page, s.stock_ui.inventory.as_ref());
    let field = match &page {
        Page::Catalogue => "field-stock-search",
        Page::Product { .. } => "field-stock-name",
        Page::Ribbon(_) => "field-stock-colour",
        Page::Remove(..) | Page::Discard(_) => "stock-back",
        _ => "field-stock-amount",
    };
    s.stock_ui.page = page;
    tx.focus(field, true);
}
fn action(p: Pal, key: &str, label: &str, page: Page, kind: Kind) -> El {
    button(p, key, label, kind, true, move |s, tx| {
        switch(s, page.clone(), tx)
    })
}
fn more(p: Pal) -> El {
    button(
        p,
        "stock-more",
        t!("inventory.more"),
        Kind::Secondary,
        true,
        |s, _| s.stock_ui.shown = s.stock_ui.shown.saturating_add(crate::library::PAGE),
    )
}
fn status(s: &Studio, status: &Status) -> String {
    match status {
        Status::Sealed => t!("inventory.sealed").into(),
        Status::Open => t!("inventory.open").into(),
        Status::Loaded(id) => t!(
            "inventory.loaded",
            printer = s
                .printers
                .iter()
                .find(|printer| &printer.id == id)
                .map_or(id.as_str(), |printer| printer.name.as_str())
        ),
    }
}
fn load_button(
    s: &Studio,
    p: Pal,
    id: u64,
    supply: Supply,
    status: &Status,
    remaining: u32,
) -> Option<El> {
    let printer = s.stock_ui.picker.as_ref().or(s.printer.as_ref())?;
    if printer == crate::ui::VIRTUAL_PRINTER {
        return None;
    }
    let loaded = matches!(status, Status::Loaded(v) if v==printer);
    let printer = printer.clone();
    Some(button(
        p,
        &format!("stock-load-{id}"),
        if loaded {
            t!("inventory.unload")
        } else {
            t!("inventory.load")
        },
        Kind::Secondary,
        (remaining > 0 || loaded) && s.job.is_none(),
        move |s, tx| {
            let item = (!loaded).then_some(id);
            if change(s, |st| {
                if supply == Supply::Ribbon {
                    st.set_loaded_ribbon(&printer, item)
                } else {
                    st.set_loaded_roll(&printer, item)
                }
            }) && !loaded
                && s.stock_ui.picker.take().is_some()
            {
                s.library_open = false;
                tx.focus("change-roll", true);
            }
        },
    ))
}

/// What an uncounted run holding an item says on its row.
fn held_caption(p: Pal, held: &Reservation) -> El {
    let open = held.open();
    let line = match held.owner.and_then(design_name) {
        Some(design) => tn!("inventory.held_by", open, design = design),
        None => tn!("inventory.held", open),
    };
    text(line).key("detail").font(ty::META).color(p.warn).wrap()
}
/// A reservation's design, by title, else by file name.
pub(crate) fn design_name(owner: &peelwell::stock::usage::Owner) -> Option<String> {
    let title = owner.title.trim();
    if title.is_empty() {
        owner
            .path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
    } else {
        Some(title.to_owned())
    }
}
/// One fixed-width lane for Load, Unload or the settle action, so the counts beside it line up
/// from row to row.
fn action_slot(action: Option<El>) -> El {
    row()
        .key("action-slot")
        .w(176.)
        .justify_end()
        .center_y()
        .children(action)
}
/// The settle action in an item's load slot, while a run holds it.
fn settle_button(p: Pal, id: u64, held: &Reservation) -> El {
    let page = Page::Reservation(held.token.to_owned());
    button(
        p,
        &format!("stock-settle-{id}"),
        t!("inventory.settle.action"),
        Kind::Secondary,
        true,
        move |s, tx| {
            if s.job.is_some() {
                return s.say(
                    crate::ui::Tone::Warn,
                    t!("workflow.print.wait_before_reconciling"),
                );
            }
            switch(s, page.clone(), tx)
        },
    )
}

fn roll_row(s: &Studio, p: Pal, product: &Product, r: &Roll, held: Option<Reservation>) -> El {
    let detail = if r.note.is_empty() {
        status(s, &r.status)
    } else {
        format!("{} · {}", status(s, &r.status), r.note)
    };
    row()
        .key(format!("roll-{}", r.id))
        .w_full()
        .center_y()
        .gap(16.)
        .py(8.)
        .child(
            col()
                .key("identity")
                .grow(1.)
                .min_w(0.)
                .gap(4.)
                .child(
                    text(t!("inventory.roll", number = r.id.to_string()))
                        .key("label")
                        .font(ty::ROW_TITLE)
                        .color(p.ink),
                )
                .child(match &held {
                    Some(held) => held_caption(p, held),
                    None => crate::ui_widgets::caption(p, "detail", &detail),
                }),
        )
        .child(
            col()
                .key("remaining")
                .w(104.)
                .gap(4.)
                .child(
                    text(format!("{} / {}", r.remaining, r.full(product)))
                        .key("value")
                        .font(ty::COUNT)
                        .color(p.ink),
                )
                .child(
                    crate::ui_widgets::progress_bar(
                        p,
                        "bar",
                        u64::from(r.remaining),
                        u64::from(r.full(product)),
                    )
                    .w(96.),
                ),
        )
        .child(action_slot(match &held {
            Some(held) => Some(settle_button(p, r.id, held)),
            None => load_button(s, p, r.id, Supply::Roll, &r.status, r.remaining),
        }))
        .child(action(
            p,
            &format!("stock-edit-{}", r.id),
            t!("system.menu_edit"),
            Page::Roll(r.id),
            Kind::Quiet,
        ))
}
/// A ribbon length in metres, to a tenth: "25.9", or "26" when whole.
pub(crate) fn metres(mm: u32) -> String {
    let tenths = mm.saturating_add(50) / 100;
    if tenths.is_multiple_of(10) {
        crate::i18n::count(tenths / 10)
    } else {
        format!("{}.{}", crate::i18n::count(tenths / 10), tenths % 10)
    }
}

fn ribbon_colour(ribbon: &Ribbon) -> &str {
    peelwell::Ribbon::from_name(&ribbon.colour)
        .map(crate::ui::ribbon_name)
        .unwrap_or(&ribbon.colour)
}

fn ribbon_row(s: &Studio, p: Pal, r: &Ribbon, held: Option<Reservation>) -> El {
    row()
        .key(format!("ribbon-{}", r.id))
        .w_full()
        .center_y()
        .gap(16.)
        .py(8.)
        .child(
            col()
                .key("identity")
                .grow(1.)
                .min_w(0.)
                .gap(4.)
                .child(
                    text(format!("{} · {}", ribbon_colour(r), r.printer_family))
                        .key("label")
                        .font(ty::ROW_TITLE)
                        .color(p.ink),
                )
                .child(match &held {
                    Some(held) => held_caption(p, held),
                    None => crate::ui_widgets::caption(p, "detail", status(s, &r.status)),
                }),
        )
        .child(
            col()
                .key("remaining")
                .w(104.)
                .gap(4.)
                .child(
                    // No printer reports a ribbon's length: this is the rated length less
                    // what Peelwell printed, until someone corrects it.
                    text(t!("inventory.ribbon_left", left = metres(r.remaining_mm)))
                        .key("value")
                        .font(ty::META)
                        .color(
                            if peelwell::stock::supplies::low(r.remaining_mm, r.capacity_mm) {
                                p.warn
                            } else {
                                p.ink
                            },
                        ),
                )
                .child(
                    crate::ui_widgets::progress_bar(
                        p,
                        "bar",
                        u64::from(r.remaining_mm),
                        u64::from(r.capacity_mm),
                    )
                    .w(96.),
                ),
        )
        .child(action_slot(match &held {
            Some(held) => Some(settle_button(p, r.id, held)),
            None => load_button(s, p, r.id, Supply::Ribbon, &r.status, r.remaining_mm),
        }))
        .child(action(
            p,
            &format!("stock-edit-ribbon-{}", r.id),
            t!("system.menu_edit"),
            Page::Ribbon(Some(r.id)),
            Kind::Quiet,
        ))
}
pub fn page(s: &Studio, p: Pal, compact: bool) -> Vec<El> {
    let ui = &s.stock_ui;
    let mut actions = Vec::new();
    if ui.page != Page::OnHand || ui.picker.is_some() {
        actions.push(button(
            p,
            "stock-back",
            if matches!(ui.page, Page::Remove(..) | Page::Discard(_)) {
                t!("common.cancel")
            } else {
                t!("common.back")
            },
            Kind::Quiet,
            true,
            |s, tx| {
                back(s, tx);
            },
        ));
    }
    let title = match &ui.page {
        Page::OnHand => {
            if ui.inventory.is_some() {
                actions.push(action(
                    p,
                    "stock-ribbon",
                    t!("inventory.add_ribbon"),
                    Page::Ribbon(None),
                    Kind::Secondary,
                ));
                actions.push(action(
                    p,
                    "stock-add",
                    t!("inventory.add"),
                    Page::Catalogue,
                    Kind::Primary,
                ));
            } else {
                actions.push(button(
                    p,
                    "stock-retry",
                    t!("inventory.retry"),
                    Kind::Primary,
                    true,
                    |s, _| s.stock_ui.refresh(),
                ));
            }
            t!("inventory.title")
        }
        Page::Catalogue if ui.order => t!("inventory.find_product"),
        Page::Catalogue => {
            actions.push(action(
                p,
                "stock-custom",
                t!("inventory.custom"),
                Page::Product {
                    id: None,
                    receive: true,
                },
                Kind::Secondary,
            ));
            t!("inventory.add")
        }
        Page::Receive(_) => t!("inventory.add"),
        Page::Product { id: None, .. } => t!("inventory.custom"),
        Page::Product { id: Some(_), .. } => t!("inventory.edit_product"),
        Page::Roll(_) => t!("inventory.edit_roll"),
        Page::Ribbon(None) => t!("inventory.add_ribbon"),
        Page::Ribbon(Some(_)) => t!("inventory.edit_ribbon"),
        Page::Remove(..) => t!("inventory.remove"),
        Page::Reservation(_) => t!("inventory.settle.title"),
        Page::Discard(_) => t!("inventory.settle.discard_title"),
    };
    let mut parts = vec![page_head(
        p,
        compact,
        page_title(p, title, compact),
        ui.picker.as_ref().map(|id| {
            t!(
                "inventory.choose",
                printer = s
                    .printers
                    .iter()
                    .find(|printer| &printer.id == id)
                    .map_or(id.as_str(), |printer| printer.name.as_str())
            )
        }),
        actions,
    )];
    if let Some(err) = &ui.error {
        parts.push(
            text(err.to_owned())
                .key("stock-error")
                .role("alert")
                .font(ty::BODY)
                .color(p.bad)
                .wrap(),
        );
    }
    let Some(stock) = &ui.inventory else {
        return parts;
    };
    if ui.page != Page::OnHand {
        parts.extend(forms::page(s, p, stock));
        return parts;
    }
    let query = crate::library_view::query(s);
    let mut shown = false;
    let mut count = 0;
    for product in &stock.products {
        let rolls: Vec<_> = stock
            .rolls
            .iter()
            .filter(|r| r.product == product.id)
            .collect();
        if rolls.is_empty() || !product.name.to_lowercase().contains(&query) {
            continue;
        }
        if count >= ui.shown {
            count += rolls.len();
            continue;
        }
        shown = true;
        let id = product.id.clone();
        let total = stock.total(&id);
        let low = product.is_low(total);
        let mut group = col()
            .key(format!("product-{id}"))
            .w_full()
            .gap(4.)
            .child(
                row()
                    .key("header")
                    .center_y()
                    .w_full()
                    .gap(8.)
                    .child(
                        text(format!(
                            "{} · {} × {} mm",
                            product.name, product.across_mm, product.along_mm
                        ))
                        .key("title")
                        .font(ty::HEADLINE)
                        .color(p.ink)
                        .grow(1.)
                        .min_w(0.)
                        .wrap(),
                    )
                    .child(action(
                        p,
                        &format!("product-edit-{id}"),
                        t!("inventory.edit_product"),
                        Page::Product {
                            id: Some(id.clone()),
                            receive: false,
                        },
                        Kind::Quiet,
                    )),
            )
            .child(
                text(if low {
                    t!("inventory.low", count = total.to_string())
                } else {
                    t!("inventory.left", count = total.to_string())
                })
                .key("total")
                .font(ty::META)
                .color(if low { p.warn } else { p.ink2 }),
            );
        let available = ui.shown.saturating_sub(count);
        count += rolls.len();
        for r in rolls.into_iter().take(available) {
            group = group.child(roll_row(s, p, product, r, stock.reservations(r.id).next()));
        }
        parts.push(group);
    }
    if !stock.ribbons.is_empty() {
        let mut group = col().key("stock-ribbons").w_full().gap(4.).child(
            text(t!("inventory.ribbons"))
                .key("title")
                .font(ty::HEADLINE)
                .color(p.ink),
        );
        let mut any = false;
        for r in &stock.ribbons {
            if format!("{} {} {}", ribbon_colour(r), r.colour, r.printer_family)
                .to_lowercase()
                .contains(&query)
            {
                count += 1;
                if count > ui.shown {
                    continue;
                }
                group = group.child(ribbon_row(s, p, r, stock.reservations(r.id).next()));
                any = true;
            }
        }
        if any {
            parts.push(group);
            shown = true;
        }
    }
    if count > ui.shown {
        parts.push(more(p));
    }
    if !shown {
        parts.push(crate::library_view::empty_state(
            p,
            if query.is_empty() {
                t!("inventory.empty")
            } else {
                t!("inventory.no_matches")
            },
            if query.is_empty() {
                t!("inventory.empty_detail")
            } else {
                ""
            },
            !query.is_empty(),
        ));
    }
    parts
}
