//! The user's rolls and ribbons are shared by all designs.
use serde_json::{Value, json};

use super::{Args, EDIT, Output, READ, REMOVE, SET, tool};
mod management;
use crate::stock::{Product, Stock};
use management::{coverage, edit_stock};

pub(super) fn list(_: &Args) -> Result<Output, String> {
    let stock = Stock::load()?;
    Ok(Output::json(json!({
        "products": stock.products,
        "low_stock": stock.products.iter().filter(|p| p.is_low(stock.total(&p.id))).map(|p| &p.id).collect::<Vec<_>>(),
        "rolls": stock.rolls,
        "ribbons": stock.ribbons,
        "reservations": stock.usage.keys().filter_map(|key| stock.reservation(key)).map(|r| json!({"token":r.token,"roll":r.roll,"ribbon":r.ribbon,"reserved":r.reserved,"confirmed":r.confirmed})).collect::<Vec<_>>(),
    })))
}

pub(super) fn add(a: &Args) -> Result<Output, String> {
    if let Some(ribbon) = a.get("ribbon") {
        a.only(&["ribbon"])?;
        let r = Args::new(ribbon)?;
        r.only(&["printer_family", "colour"])?;
        let id =
            Stock::update(|stock| stock.add_ribbon(r.str("printer_family")?, r.str("colour")?))?;
        return Ok(Output::json(json!({"ribbon": id})));
    }
    let quantity = a.opt_u32("quantity")?.unwrap_or(1);
    let note = a.opt_str("note")?.unwrap_or_default();
    let product = a.get("product").ok_or("Choose a product or ribbon.")?;
    let ids = Stock::update(|stock| {
        let id = match product {
            Value::String(id) => id.clone(),
            Value::Object(_) => {
                let new = management::product_details(stock, product, false)?;
                let id = new.id.clone();
                stock.upsert_product(new)?;
                id
            }
            _ => return Err("Enter a product ID or a new product.".into()),
        };
        stock.add_rolls(&id, quantity, note)
    })?;
    Ok(Output::json(json!({"rolls": ids})))
}

/// Refuses while the window is printing, since a job's next segment is planned against the
/// loaded roll. Stock itself refuses to move a roll or ribbon with an uncounted run.
#[cfg(unix)]
fn not_printing() -> Result<(), String> {
    if crate::control::window_statuses()?
        .iter()
        .any(|s| s.printing)
    {
        Err("Peelwell is printing. Change the loaded stock after the run finishes.".into())
    } else {
        Ok(())
    }
}

pub(super) fn load(a: &Args) -> Result<Output, String> {
    let printer = a.str("printer")?;
    if a.raw("roll").is_none() && a.raw("ribbon").is_none() {
        return Err("Specify a roll or ribbon ID, or null to unload.".into());
    }
    #[cfg(unix)]
    not_printing()?;
    let result = Stock::update(|stock| {
        if a.raw("roll").is_some() {
            stock.set_loaded_roll(printer, a.opt_u64("roll")?)?;
        }
        if a.raw("ribbon").is_some() {
            stock.set_loaded_ribbon(printer, a.opt_u64("ribbon")?)?;
        }
        Ok(json!({"printer": printer,
            "roll": stock.loaded_roll(printer).map(|(_, r)| r.id),
            "ribbon": stock.loaded_ribbon(printer).map(|r| r.id)}))
    })?;
    Ok(Output::json(result))
}

pub(super) fn adjust(a: &Args) -> Result<Output, String> {
    let remaining = a
        .opt_u32("remaining")?
        .ok_or("Enter the remaining quantity.")?;
    let (roll, ribbon) = (a.opt_u64("roll")?, a.opt_u64("ribbon")?);
    Stock::update(|stock| match (roll, ribbon) {
        (Some(id), None) => stock.adjust_roll(id, remaining),
        (None, Some(id)) => stock.adjust_ribbon(id, remaining),
        _ => Err("Choose exactly one roll or ribbon.".into()),
    })?;
    Ok(Output::json(
        json!({"roll": roll, "ribbon": ribbon, "remaining": remaining}),
    ))
}

pub(super) fn schemas() -> Vec<Value> {
    let id = json!({"type":"integer","minimum":1});
    let nullable_id = json!({"type":["integer","null"],"minimum":1});
    let string = json!({"type":"string"});
    let product = json!({"type":"object","additionalProperties":false,
    "required":["id","name","material","finish","colour","families","media","across_mm","along_mm","labels_per_roll"],
    "properties":{
        "id":string, "name":string, "material":string, "finish":string, "colour":{"type":"string","description":"Preview colour name or a #RRGGBB hex colour."},
        "families":{"type":"array","items":string},
        "media":{"type":"string","enum":crate::Media::ALL},
        "across_mm":{"type":"number"}, "along_mm":{"type":"number"},
        "labels_per_roll":{"type":"integer","minimum":1},
        "threshold":{"type":["integer","null"],"minimum":0}
    }});
    let mut add = tool(
        "add_stock",
        "Add stock",
        "Add one or more rolls by product ID or create a custom product and its rolls. Alternatively add a single M2 or M3 ribbon.",
        json!({"product":{"oneOf":[string,product]}, "quantity":{"type":"integer","minimum":crate::units::STOCK_RECEIVE_ROLLS.start(),"maximum":crate::units::STOCK_RECEIVE_ROLLS.end(),"default":1},
        "note":string, "ribbon":{"type":"object","additionalProperties":false,"required":["printer_family","colour"],
        "properties":{"printer_family":{"type":"string","enum":crate::stock::RIBBON_FAMILIES.map(|(name, _, _)| name)},"colour":string}}}),
        &[],
        EDIT,
    );
    add["inputSchema"]["oneOf"] = json!([{"required":["product"],"not":{"required":["ribbon"]}},{"required":["ribbon"],"maxProperties":1}]);
    let mut load = tool(
        "set_loaded_roll",
        "Load stock",
        "Record the roll and/or ribbon loaded on a printer. Pass an item ID to load or null to unload it. Refused while Peelwell is printing, or while the roll or ribbon being changed has a run still to count.",
        json!({"printer":{"type":"string","description":"Physical printer ID (as returned by scan_printers)."},"roll":nullable_id,"ribbon":nullable_id}),
        &["printer"],
        SET,
    );
    load["inputSchema"]["anyOf"] = json!([{"required":["roll"]},{"required":["ribbon"]}]);
    let mut adjust = tool(
        "adjust_stock",
        "Adjust stock",
        "Set the absolute remaining count after a physical stocktake. Use labels for a roll or millimetres for a ribbon.",
        json!({"roll":id,"ribbon":id,"remaining":{"type":"integer","minimum":0}}),
        &["remaining"],
        SET,
    );
    adjust["inputSchema"]["oneOf"] = json!([{"required":["roll"]},{"required":["ribbon"]}]);
    let mut schemas = vec![
        tool(
            "list_stock",
            "List stock",
            "List roll products, individual rolls, ribbons and their loaded assignments.",
            json!({}),
            &[],
            READ,
        ),
        add,
        load,
        adjust,
    ];
    schemas.extend(management::schemas(product));
    schemas
}

pub(super) fn call(name: &str, a: &Args) -> Result<Output, String> {
    match name {
        "list_stock" => list(a),
        "add_stock" => add(a),
        "set_loaded_roll" => load(a),
        "adjust_stock" => adjust(a),
        "stock_coverage" => coverage(a),
        "save_as_template" | "rename_asset" | "delete_asset" => {
            super::library::manage_asset(name, a)
        }
        "list_stock_products" => Ok(Output::json(json!({"products":Stock::load()?.products}))),
        "add_stock_product"
        | "update_stock_product"
        | "remove_stock_product"
        | "update_roll"
        | "mark_roll_empty"
        | "remove_roll"
        | "update_ribbon"
        | "mark_ribbon_empty"
        | "remove_ribbon"
        | "settle_reservation"
        | "discard_reservation" => {
            Stock::update(|stock| edit_stock(stock, name, a)).map(Output::json)
        }
        _ => Err(format!("There is no stock operation called \"{name}\".")),
    }
}
