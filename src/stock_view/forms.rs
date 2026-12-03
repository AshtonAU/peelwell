//! Receiving stock and editing product or item details.
use super::*;
use crate::ui_widgets::caption;
use crate::ui_widgets::{FieldSpec, field};
use peelwell::Media;

#[derive(PartialEq)]
enum Original {
    Product(Product),
    Roll(Roll),
    Ribbon(Ribbon),
}

fn original(page: &Page, stock: &Stock) -> Option<Original> {
    match page {
        Page::Product { id: Some(id), .. } => stock
            .products
            .iter()
            .find(|p| p.id == *id)
            .cloned()
            .map(Original::Product),
        Page::Roll(id) => stock
            .rolls
            .iter()
            .find(|r| r.id == *id)
            .cloned()
            .map(Original::Roll),
        Page::Ribbon(Some(id)) => stock
            .ribbons
            .iter()
            .find(|r| r.id == *id)
            .cloned()
            .map(Original::Ribbon),
        _ => None,
    }
}

pub(super) struct Draft {
    original: Option<Original>,
    name: TextEdit,
    material: TextEdit,
    finish: TextEdit,
    width: TextEdit,
    length: TextEdit,
    families: TextEdit,
    colour: TextEdit,
    amount: TextEdit,
    threshold: TextEdit,
    note: TextEdit,
    search: TextEdit,
    media: Media,
}
fn edit(v: impl ToString) -> TextEdit {
    TextEdit::new(v.to_string())
}
impl Default for Draft {
    fn default() -> Self {
        Self {
            original: None,
            name: edit(""),
            material: edit(""),
            finish: edit(""),
            width: edit(40),
            length: edit(20),
            families: edit("M2, M3"),
            colour: edit("White"),
            amount: edit(1),
            threshold: edit(""),
            note: edit(""),
            search: edit(""),
            media: Media::Gap,
        }
    }
}
impl Draft {
    pub(super) fn from_page(page: &Page, stock: Option<&Stock>) -> Self {
        let mut d = Self::default();
        let Some(stock) = stock else { return d };
        d.original = original(page, stock);
        match page {
            Page::Product { id: Some(id), .. } => {
                if let Some(p) = stock.products.iter().find(|p| p.id == *id) {
                    d.name = edit(&p.name);
                    d.material = edit(&p.material);
                    d.finish = edit(&p.finish);
                    d.width = edit(p.across_mm);
                    d.length = edit(p.along_mm);
                    d.families = edit(p.families.join(", "));
                    d.colour = edit(&p.colour);
                    d.amount = edit(p.labels_per_roll);
                    d.threshold = edit(p.threshold.map(|n| n.to_string()).unwrap_or_default());
                    d.media = p.media;
                }
            }
            Page::Roll(id) => {
                if let Some(r) = stock.rolls.iter().find(|r| r.id == *id) {
                    d.amount = edit(r.remaining);
                    d.note = edit(&r.note);
                }
            }
            Page::Ribbon(id) => {
                d.families = edit("M3");
                d.colour = edit(crate::ui::ribbon_name(peelwell::Ribbon::Black));
                if let Some(r) = stock.ribbons.iter().find(|r| Some(r.id) == *id) {
                    d.families = edit(&r.printer_family);
                    d.colour = edit(match peelwell::Ribbon::from_name(&r.colour) {
                        Some(colour) => crate::ui::ribbon_name(colour),
                        None => r.colour.as_str(),
                    });
                    d.amount = edit(r.remaining_mm);
                }
            }
            Page::Product { id: None, .. } => d.amount = edit(300),
            Page::Reservation(_) => d.amount = edit(""),
            _ => {}
        }
        d
    }
}
fn ribbon_input(text: &str) -> &str {
    let input = text.trim();
    match peelwell::Ribbon::ALL
        .into_iter()
        .find(|r| crate::ui::ribbon_name(*r).eq_ignore_ascii_case(input))
    {
        Some(colour) => colour.name(),
        None => input,
    }
}

macro_rules! input {
    ($s:expr,$p:expr,$name:ident,$key:literal,$label:literal) => {
        field(
            $p,
            &$s.stock_ui.draft.$name,
            FieldSpec::text($key, t!($label), |s| &mut s.stock_ui.draft.$name, |_, _| {}),
        )
    };
}
fn pair(key: &str, left: El, right: El) -> El {
    row()
        .key(key)
        .w_full()
        .gap(16.)
        .child(col().key("left").grow(1.).min_w(0.).child(left))
        .child(col().key("right").grow(1.).min_w(0.).child(right))
}
fn number<T: std::str::FromStr>(input: &TextEdit, label: &str) -> Result<T, String> {
    input
        .text
        .trim()
        .parse()
        .map_err(|_| t!("inventory.invalid_number", field = label))
}
fn save(s: &mut Studio) -> Result<(), String> {
    let page = s.stock_ui.page.clone();
    let d = &s.stock_ui.draft;
    let mut next = Page::OnHand;
    Stock::update(|stock| {
        if original(&page, stock) != d.original {
            return Err(t!("inventory.changed").into());
        }
        match &page {
            Page::Receive(product) => {
                stock.add_rolls(
                    product,
                    number(&d.amount, t!("order.field.quantity"))?,
                    d.note.text.trim(),
                )?;
            }
            Page::Product {
                id: existing,
                receive,
            } => {
                let id = existing.clone().unwrap_or_else(peelwell::new_id);
                let p = Product {
                    id: id.clone(),
                    name: d.name.text.trim().into(),
                    material: d.material.text.trim().into(),
                    finish: d.finish.text.trim().into(),
                    across_mm: number(&d.width, t!("label_size.width"))?,
                    along_mm: number(&d.length, t!("inventory.length"))?,
                    media: d.media,
                    families: d
                        .families
                        .text
                        .split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                        .collect(),
                    colour: d.colour.text.trim().into(),
                    labels_per_roll: number(&d.amount, t!("inventory.capacity"))?,
                    threshold: if d.threshold.text.trim().is_empty() {
                        None
                    } else {
                        Some(number(&d.threshold, t!("inventory.threshold"))?)
                    },
                };
                stock.upsert_product(p)?;
                if *receive {
                    next = Page::Receive(id);
                }
            }
            Page::Roll(id) => {
                stock.update_roll(
                    *id,
                    Some(number(&d.amount, t!("inventory.remaining"))?),
                    Some(d.note.text.trim()),
                )?;
            }
            Page::Ribbon(None) => {
                stock.add_ribbon(d.families.text.trim(), ribbon_input(&d.colour.text))?;
            }
            Page::Ribbon(Some(id)) => {
                stock.update_ribbon(
                    *id,
                    Some(number(&d.amount, t!("inventory.ribbon_remaining"))?),
                    Some(ribbon_input(&d.colour.text)),
                )?;
            }
            _ => return Err(t!("inventory.missing").into()),
        }
        Ok(())
    })?;
    s.stock_ui.refresh();
    s.stock_ui.draft = Draft::from_page(&next, s.stock_ui.inventory.as_ref());
    s.stock_ui.page = next;
    Ok(())
}
/// The design file a reservation belongs to, where it can still be opened: found by its
/// identity in the projects library, else at the path recorded with the run.
fn design_file(s: &Studio, owner: &peelwell::stock::usage::Owner) -> Option<std::path::PathBuf> {
    owner
        .identity
        .as_deref()
        .and_then(|id| s.library.record(id))
        .map(|record| record.path.clone())
        .filter(|path| path.is_file())
        .or_else(|| owner.path.is_file().then(|| owner.path.clone()))
}

fn settle(s: &mut Studio, token: &str) {
    let Some(open) = s
        .stock_ui
        .inventory
        .as_ref()
        .and_then(|stock| stock.reservation(token))
        .map(|held| held.open())
    else {
        s.stock_ui.error = Some(t!("inventory.settle.gone").into());
        return;
    };
    let printed = match s.stock_ui.draft.amount.text.trim().parse::<u32>() {
        Ok(n) if n <= open => n,
        _ => {
            s.stock_ui.error = Some(tn!("workflow.print.reconcile_range", open));
            return;
        }
    };
    let token = token.to_owned();
    if change(s, |st| st.settle_reservation(&token, printed)) {
        s.say(crate::ui::Tone::Info, tn!("inventory.settle.done", printed));
    }
}

fn empty(s: &mut Studio, id: u64, supply: Supply) {
    change(s, |st| {
        if supply == Supply::Ribbon {
            st.adjust_ribbon(id, 0)?;
        } else {
            st.adjust_roll(id, 0)?;
        }
        Ok(())
    });
}
pub(super) fn page(s: &Studio, p: Pal, stock: &Stock) -> Vec<El> {
    let ui = &s.stock_ui;
    let mut f = col().key("stock-form").w_full().max_w(680.).gap(16.);
    let amount = |label| {
        field(
            p,
            &ui.draft.amount,
            FieldSpec::text(
                "stock-amount",
                label,
                |s| &mut s.stock_ui.draft.amount,
                |_, _| {},
            ),
        )
    };
    let note = || input!(s, p, note, "stock-note", "inventory.note");
    let mut item = None;
    match &ui.page {
        Page::Catalogue => return catalogue(s, p, f, stock),
        Page::Receive(id) => {
            if let Some(prod) = stock.products.iter().find(|v| v.id == *id) {
                f = f
                    .child(
                        row()
                            .key("product-title")
                            .center_y()
                            .gap(8.)
                            .w_full()
                            .child(
                                text(&prod.name)
                                    .key("product")
                                    .font(ty::CARD_TITLE)
                                    .color(p.ink)
                                    .grow(1.)
                                    .min_w(0.)
                                    .wrap(),
                            )
                            .child(action(
                                p,
                                "stock-receive-edit",
                                t!("inventory.edit_product"),
                                Page::Product {
                                    id: Some(id.clone()),
                                    receive: true,
                                },
                                Kind::Quiet,
                            )),
                    )
                    .child(caption(
                        p,
                        "details",
                        format!(
                            "{} × {} mm · {}",
                            prod.across_mm,
                            prod.along_mm,
                            t!("inventory.full", count = prod.labels_per_roll.to_string())
                        ),
                    ));
            }
            f = f.child(amount(t!("inventory.quantity"))).child(note());
        }
        Page::Product { .. } => {
            f = f
                .child(input!(s, p, name, "stock-name", "assets.draft.name"))
                .child(pair(
                    "materials",
                    input!(s, p, material, "stock-material", "dialog.print.material"),
                    input!(s, p, finish, "stock-finish", "inventory.finish"),
                ))
                .child(pair(
                    "dimensions",
                    input!(s, p, width, "stock-width", "inventory.width"),
                    input!(s, p, length, "stock-length", "inventory.length"),
                ))
                .child(pair(
                    "fit",
                    input!(s, p, families, "stock-families", "inventory.families"),
                    field(
                        p,
                        &ui.draft.colour,
                        FieldSpec::text(
                            "stock-colour",
                            t!("inventory.stock_colour"),
                            |s| &mut s.stock_ui.draft.colour,
                            |_, _| {},
                        )
                        .placeholder("#D4AF37"),
                    ),
                ))
                .child(pair(
                    "counts",
                    amount(t!("inventory.capacity")),
                    input!(s, p, threshold, "stock-threshold", "inventory.threshold"),
                ));
            let mut media = row().key("media").gap(4.);
            for (index, value) in Media::ALL.into_iter().enumerate() {
                media = media.child(
                    button(
                        p,
                        &format!("stock-media-{index}"),
                        crate::i18n::names::media(value),
                        if ui.draft.media == value {
                            Kind::Secondary
                        } else {
                            Kind::Quiet
                        },
                        true,
                        move |s, _| s.stock_ui.draft.media = value,
                    )
                    .checked(ui.draft.media == value),
                );
            }
            f = f.child(media);
        }
        Page::Roll(id) => {
            f = f.child(amount(t!("inventory.remaining"))).child(note());
            item = Some((Supply::Roll, *id));
        }
        Page::Ribbon(id) => {
            f = f.child(input!(s, p, colour, "stock-colour", "inventory.colour"));
            if let Some(id) = id {
                f = f.child(amount(t!("inventory.ribbon_remaining")));
                if let Some(ribbon) = stock.ribbons.iter().find(|r| r.id == *id) {
                    f = f.child(caption(
                        p,
                        "estimate",
                        t!(
                            "inventory.ribbon_estimate",
                            full = super::metres(ribbon.capacity_mm)
                        ),
                    ));
                }
                item = Some((Supply::Ribbon, *id));
            } else {
                f = f.child(input!(
                    s,
                    p,
                    families,
                    "stock-families",
                    "inventory.ribbon_family"
                ));
            }
        }
        Page::Reservation(token) => return reservation(s, p, f, stock, token),
        Page::Discard(token) => {
            let token = token.clone();
            f = f
                .child(caption(p, "confirm", t!("inventory.settle.discard_detail")))
                .child(row().key("confirm-actions").child(button(
                    p,
                    "stock-confirm-discard",
                    t!("inventory.settle.discard_confirm"),
                    Kind::Danger,
                    s.job.is_none(),
                    move |s, _| {
                        if change(s, |st| st.discard_reservation(&token)) {
                            s.say(crate::ui::Tone::Info, t!("inventory.settle.discarded"));
                        }
                    },
                )));
            return vec![f];
        }
        Page::Remove(supply, id) => {
            let (supply, id) = (*supply, *id);
            f = f
                .child(caption(
                    p,
                    "confirm",
                    t!("inventory.remove_detail", number = id.to_string()),
                ))
                .child(row().key("confirm-actions").child(button(
                    p,
                    "stock-confirm-remove",
                    t!("common.remove"),
                    Kind::Danger,
                    true,
                    move |s, _| {
                        change(s, |st| {
                            if supply == Supply::Ribbon {
                                st.remove_ribbon(id)
                            } else {
                                st.remove_roll(id)
                            }
                        });
                    },
                )));
            return vec![f];
        }
        _ => return Vec::new(),
    }
    let mut controls = row().key("actions").w_full().gap(8.).child(button(
        p,
        "stock-save",
        if matches!(ui.page, Page::Receive(_) | Page::Ribbon(None)) {
            t!("common.add")
        } else {
            t!("common.save")
        },
        Kind::Primary,
        true,
        |s, tx| {
            if let Err(e) = save(s) {
                s.stock_ui.error = Some(e);
            } else if s.stock_ui.press_return.take().is_some() {
                // Back to the run the old count refused.
                s.library_open = false;
                tx.focus("review-run", true);
            } else if matches!(s.stock_ui.page, Page::Receive(_)) {
                tx.focus("field-stock-amount", true);
            }
        },
    ));
    if let Some((supply, id)) = item {
        controls = controls
            .child(button(
                p,
                "stock-empty",
                t!("inventory.mark_empty"),
                Kind::Secondary,
                s.job.is_none(),
                move |s, _| empty(s, id, supply),
            ))
            .child(action(
                p,
                "stock-remove",
                t!("common.remove"),
                Page::Remove(supply, id),
                Kind::Quiet,
            ));
    }
    vec![f.child(controls)]
}

fn catalogue(s: &Studio, p: Pal, mut f: El, stock: &Stock) -> Vec<El> {
    let ui = &s.stock_ui;
    f = f.child(input!(
        s,
        p,
        search,
        "stock-search",
        "inventory.find_product"
    ));
    let query = ui.draft.search.text.to_lowercase();
    let mut count = 0;
    for product in &stock.products {
        if ui.order && !product.fits_design(&s.project.master) {
            continue;
        }
        let details = format!(
            "{} × {} mm · {}",
            product.across_mm,
            product.along_mm,
            product.families.join(", ")
        );
        if !format!("{} {details}", product.name)
            .to_lowercase()
            .contains(query.trim())
        {
            continue;
        }
        if count >= ui.shown {
            f = f.child(more(p));
            break;
        }
        f = f.child(
            row()
                .key(format!("option-{}", product.id))
                .w_full()
                .gap(16.)
                .center_y()
                .child(
                    col()
                        .key("identity")
                        .grow(1.)
                        .min_w(0.)
                        .gap(4.)
                        .child(
                            text(&product.name)
                                .key("name")
                                .font(ty::ROW_TITLE)
                                .color(p.ink),
                        )
                        .child(caption(p, "details", &details)),
                )
                .child(
                    text(t!("inventory.full", count = product.labels_per_roll))
                        .key("capacity")
                        .font(ty::META)
                        .color(p.ink2),
                )
                .child(if ui.order {
                    let selection = product.clone();
                    button(
                        p,
                        &format!("select-{}", product.id),
                        t!("inventory.choose_action"),
                        Kind::Secondary,
                        true,
                        move |s, tx| {
                            s.set_order_product(&selection);
                            back(s, tx);
                        },
                    )
                } else {
                    action(
                        p,
                        &format!("receive-{}", product.id),
                        t!("common.add"),
                        Page::Receive(product.id.clone()),
                        Kind::Secondary,
                    )
                }),
        );
        count += 1;
    }
    if count == 0 {
        f = f.child(caption(p, "empty", t!("inventory.no_matches")));
    }
    vec![f]
}

fn reservation(s: &Studio, p: Pal, mut f: El, stock: &Stock, token: &str) -> Vec<El> {
    let ui = &s.stock_ui;
    let Some(held) = stock.reservation(token) else {
        return vec![f.child(caption(p, "gone", t!("inventory.settle.gone")))];
    };
    let open = held.open();
    let file = held.owner.and_then(|owner| design_file(s, owner));
    let name = held
        .owner
        .and_then(super::design_name)
        .unwrap_or_else(|| t!("inventory.settle.unknown_design").into());
    let mut design = col().key("design").w_full().gap(4.).child(
        text(name)
            .key("name")
            .font(ty::CARD_TITLE)
            .color(p.ink)
            .wrap(),
    );
    if let Some(owner) = held.owner {
        design = design.child(caption(
            p,
            "path",
            file.as_ref().unwrap_or(&owner.path).display().to_string(),
        ));
    }
    let where_now = match (held.owner, &file) {
        (_, Some(_)) => t!("inventory.settle.open_hint"),
        (Some(_), None) => t!("inventory.settle.missing"),
        (None, None) => t!("inventory.settle.no_design"),
    };
    f = f
        .child(design)
        .child(
            col()
                .key("facts")
                .w_full()
                .gap(4.)
                .child(
                    text(tn!(
                        "inventory.settle.sent",
                        held.reserved,
                        counted = crate::i18n::count(held.confirmed)
                    ))
                    .key("sent")
                    .font(ty::BODY)
                    .color(p.ink)
                    .wrap(),
                )
                .child(caption(p, "where", where_now)),
        )
        .child(
            col()
                .key("count")
                .w_full()
                .gap(4.)
                .child(
                    field(
                        p,
                        &ui.draft.amount,
                        FieldSpec::text(
                            "stock-amount",
                            t!("inventory.settle.printed"),
                            |s| &mut s.stock_ui.draft.amount,
                            |_, _| {},
                        ),
                    )
                    .max_w(240.),
                )
                .child(caption(
                    p,
                    "range",
                    tn!("workflow.print.reconcile_range", open),
                )),
        );
    let settle_token = token.to_owned();
    let mut controls = row()
        .key("actions")
        .w_full()
        .gap(8.)
        .center_y()
        .child(button(
            p,
            "stock-settle-save",
            t!("inventory.settle.save"),
            Kind::Primary,
            s.job.is_none(),
            move |s, _| settle(s, &settle_token),
        ));
    if let Some(path) = file {
        controls = controls.child(button(
            p,
            "stock-open-design",
            t!("inventory.settle.open"),
            Kind::Secondary,
            s.job.is_none(),
            move |s, tx| crate::library_view::request_path(s, tx, &path, None),
        ));
    }
    controls = controls.child(button(
        p,
        "stock-discard",
        t!("inventory.settle.discard"),
        Kind::Quiet,
        s.job.is_none(),
        {
            let page = Page::Discard(token.to_owned());
            move |s, tx| switch(s, page.clone(), tx)
        },
    ));
    vec![f.child(controls)]
}
