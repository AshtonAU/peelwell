use super::*;

const PRODUCT_EXISTS: &str = "This product ID is already in use. Choose another ID.";
const PRODUCT_UNKNOWN: &str = "Choose an existing stock product ID.";
const ROLL_EDIT_REQUIRED: &str = "Supply a remaining count or a note.";

fn confirm(a: &Args) -> Result<(), String> {
    a.confirm_item()
}

pub(super) fn product_details(
    stock: &Stock,
    value: &Value,
    update: bool,
) -> Result<Product, String> {
    let fields = Args::new(value)?;
    fields.only(&[
        "id",
        "name",
        "material",
        "finish",
        "colour",
        "families",
        "media",
        "across_mm",
        "along_mm",
        "labels_per_roll",
        "threshold",
    ])?;
    let id = fields.str("id")?;
    let existing = stock.products.iter().find(|p| p.id == id);
    let value = if update {
        let mut base =
            serde_json::to_value(existing.ok_or(PRODUCT_UNKNOWN)?).map_err(|e| e.to_string())?;
        for (key, field) in value.as_object().expect("checked object").iter() {
            base[key] = field.clone();
        }
        base
    } else {
        if existing.is_some() {
            return Err(PRODUCT_EXISTS.into());
        }
        value.clone()
    };
    serde_json::from_value(value).map_err(|e| format!("Invalid stock product: {e}"))
}

pub(super) fn edit_stock(stock: &mut Stock, name: &str, a: &Args) -> Result<Value, String> {
    match name {
        "add_stock_product" | "update_stock_product" => {
            let value = a.get("product").ok_or("Supply the product details.")?;
            let product = product_details(stock, value, name == "update_stock_product")?;
            let id = product.id.clone();
            stock.upsert_product(product)?;
            Ok(json!({"product":id}))
        }
        "remove_stock_product" => {
            confirm(a)?;
            let id = a.str("product")?;
            stock.remove_product(id)?;
            Ok(json!({"removed":id}))
        }
        "update_roll" => {
            if !a.has("remaining") && !a.has("note") {
                return Err(ROLL_EDIT_REQUIRED.into());
            }
            let id = a.u64("roll")?;
            stock.update_roll(id, a.opt_u32("remaining")?, a.opt_str("note")?)?;
            Ok(json!({"roll":id}))
        }
        "update_ribbon" => {
            if !a.has("remaining_mm") && !a.has("colour") {
                return Err("Supply a remaining length or a colour.".into());
            }
            let id = a.u64("ribbon")?;
            stock.update_ribbon(id, a.opt_u32("remaining_mm")?, a.opt_str("colour")?)?;
            Ok(json!({"ribbon":id}))
        }
        "remove_roll" | "mark_roll_empty" => {
            confirm(a)?;
            let id = a.u64("roll")?;
            if name == "remove_roll" {
                stock.remove_roll(id)?;
            } else {
                stock.adjust_roll(id, 0)?;
            }
            Ok(json!({"roll":id}))
        }
        "remove_ribbon" | "mark_ribbon_empty" => {
            confirm(a)?;
            let id = a.u64("ribbon")?;
            if name == "remove_ribbon" {
                stock.remove_ribbon(id)?;
            } else {
                stock.adjust_ribbon(id, 0)?;
            }
            Ok(json!({"ribbon":id}))
        }
        "settle_reservation" => {
            confirm(a)?;
            let printed = a
                .opt_u32("printed")?
                .ok_or("Supply the number of newly counted labels.")?;
            stock.settle_reservation(a.str("token")?, printed)?;
            Ok(json!({"settled":true,"printed":printed}))
        }
        "discard_reservation" => {
            confirm(a)?;
            stock.discard_reservation(a.str("token")?)?;
            Ok(json!({"discarded":true}))
        }
        _ => Err("Choose a stock operation.".into()),
    }
}

pub(super) fn coverage(a: &Args) -> Result<Output, String> {
    let (_, project) = a.design()?;
    let model = project
        .master
        .printer_model()
        .ok_or("Choose a known printer for this design.")?;
    let stock = Stock::load()?;
    let (across_mm, along_mm) =
        crate::labels::roll_size(&model, project.master.width_mm, project.master.height_mm);
    let size = crate::labels::Preset {
        across_mm,
        along_mm,
    };
    let window = super::super::app::optional_status()?;
    let prefs = super::super::prefs::load()?;
    let selected = window.as_ref().and_then(|s| s.printer_id.as_deref());
    let printer = a
        .opt_str("printer_id")?
        .or(selected)
        .or(prefs.last_printer.as_deref());
    let loaded = printer.and_then(|id| stock.loaded_roll(id));
    let observed = loaded.and_then(|(_, r)| {
        Some((
            r.id,
            window
                .as_ref()
                .filter(|_| printer == selected)?
                .labels_left?,
        ))
    });
    let mut demand = std::collections::BTreeMap::<&str, u64>::new();
    let mut unmatched = Vec::new();
    for (index, variant) in project.variants.iter().enumerate() {
        match stock.product_for_proof(
            &model,
            project.master.media(),
            variant.stock,
            variant.stock_product.as_ref(),
            size,
            loaded.map(|(p, _)| p.id.as_str()),
        ) {
            Some(product) => *demand.entry(&product.id).or_default() += u64::from(variant.quantity),
            None => unmatched
                .push(json!({"variant":index,"name":variant.name,"needed":variant.quantity})),
        }
    }
    let rows: Vec<_> = demand.into_iter().map(|(product,needed)| {
        let (rolls,available) = stock.on_hand(product,observed);
        json!({"product":product,"needed":needed,"available":available,"rolls":rolls,"shortfall":needed.saturating_sub(available)})
    }).collect();
    Ok(Output::json(json!({"products":rows,"unmatched":unmatched})))
}

pub(super) fn schemas(product: Value) -> Vec<Value> {
    let mut patch = product.clone();
    patch["required"] = json!(["id"]);
    let text = json!({"type":"string"});
    let id = json!({"type":"integer","minimum":1});
    let count = json!({"type":"integer","minimum":0});
    let yes = json!({"type":"boolean","const":true});
    vec![
        tool(
            "list_stock_products",
            "List stock products",
            "List known products with media, sizing and capacity.",
            json!({}),
            &[],
            READ,
        ),
        tool(
            "add_stock_product",
            "Add stock product",
            "Register a new roll product without receiving rolls.",
            json!({"product":product}),
            &["product"],
            EDIT,
        ),
        tool(
            "update_stock_product",
            "Update stock product",
            "Change supplied fields on an existing product by ID.",
            json!({"product":patch}),
            &["product"],
            SET,
        ),
        tool(
            "remove_stock_product",
            "Remove stock product",
            "Remove a product after removing its individual rolls.",
            json!({"product":text,"confirm":yes}),
            &["product", "confirm"],
            REMOVE,
        ),
        tool(
            "update_roll",
            "Update roll",
            "Record a count in labels and/or change the purchase note.",
            json!({"roll":id,"remaining":count,"note":text}),
            &["roll"],
            SET,
        ),
        tool(
            "update_ribbon",
            "Update ribbon",
            "Record remaining length in millimetres and/or correct the ribbon colour.",
            json!({"ribbon":id,"remaining_mm":count,"colour":text}),
            &["ribbon"],
            SET,
        ),
        tool(
            "mark_roll_empty",
            "Mark roll empty",
            "Record a zero label balance on this roll.",
            json!({"roll":id,"confirm":yes}),
            &["roll", "confirm"],
            REMOVE,
        ),
        tool(
            "mark_ribbon_empty",
            "Mark ribbon empty",
            "Record a zero length balance on this ribbon.",
            json!({"ribbon":id,"confirm":yes}),
            &["ribbon", "confirm"],
            REMOVE,
        ),
        tool(
            "remove_roll",
            "Remove roll",
            "Remove an unloaded roll without outstanding reservations.",
            json!({"roll":id,"confirm":yes}),
            &["roll", "confirm"],
            REMOVE,
        ),
        tool(
            "remove_ribbon",
            "Remove ribbon",
            "Remove an unloaded ribbon without outstanding reservations.",
            json!({"ribbon":id,"confirm":yes}),
            &["ribbon", "confirm"],
            REMOVE,
        ),
        tool(
            "settle_reservation",
            "Settle reservation",
            "Debit the newly counted labels from an outstanding stock reservation.",
            json!({"token":text,"printed":count,"confirm":yes}),
            &["token", "printed", "confirm"],
            REMOVE,
        ),
        tool(
            "discard_reservation",
            "Discard reservation",
            "Release an outstanding stock reservation without consuming supplies.",
            json!({"token":text,"confirm":yes}),
            &["token", "confirm"],
            REMOVE,
        ),
        tool(
            "stock_coverage",
            "Stock coverage",
            "Compare ordered label quantities against compatible rolls, using saved stock and the selected printer's latest observation.",
            json!({"path":text,"printer_id":text}),
            &["path"],
            READ,
        ),
        tool(
            "save_as_template",
            "Save as template",
            "Create a reusable template from saved artwork and variants, with fresh production history.",
            json!({"path":text,"name":text}),
            &["path"],
            EDIT,
        ),
        tool(
            "rename_asset",
            "Rename asset",
            "Update the display name of a saved asset or template.",
            json!({"asset":text,"name":text}),
            &["asset", "name"],
            SET,
        ),
        tool(
            "delete_asset",
            "Delete asset",
            "Delete the asset and its associated template file, if present.",
            json!({"asset":text,"confirm":yes}),
            &["asset", "confirm"],
            REMOVE,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(stock: &mut Stock, name: &str, input: Value) -> Result<Value, String> {
        edit_stock(stock, name, &Args::new(&input)?)
    }

    fn custom_product(stock: &Stock) -> Value {
        let mut product = json!(&stock.products[0]);
        product["id"] = json!("custom");
        product
    }

    #[test]
    fn add_product_leaves_roll_receipt_separate() {
        let mut stock = Stock::default();
        let input = json!({"product":custom_product(&stock)});
        let before = stock.products.len();
        assert_eq!(
            edit(&mut stock, "add_stock_product", input.clone()).unwrap()["product"],
            "custom"
        );
        assert!(stock.rolls.is_empty());
        assert_eq!(
            edit(&mut stock, "add_stock_product", input).unwrap_err(),
            PRODUCT_EXISTS
        );
        assert_eq!(stock.products.len(), before + 1);
    }

    #[test]
    fn update_product_preserves_unsupplied_fields() {
        let mut stock = Stock::default();
        let mut expected = stock.products[0].clone();
        expected.threshold = Some(7);
        edit(
            &mut stock,
            "update_stock_product",
            json!({"product":{"id":expected.id,"threshold":7}}),
        )
        .unwrap();
        assert_eq!(stock.products[0], expected);
        assert_eq!(
            edit(
                &mut stock,
                "update_stock_product",
                json!({"product":{"id":"missing"}})
            )
            .unwrap_err(),
            PRODUCT_UNKNOWN
        );
    }

    #[test]
    fn remove_product_requires_confirmation_and_no_rolls() {
        let mut stock = Stock::default();
        let id = stock.products[0].id.clone();
        assert_eq!(
            edit(&mut stock, "remove_stock_product", json!({"product":id})).unwrap_err(),
            Args::ITEM_CONFIRMATION
        );
        let roll = stock.add_rolls(&id, 1, "").unwrap()[0];
        let args = json!({"product":id,"confirm":true});
        crate::i18n::assert_diagnostic(crate::k!("inventory.remove_rolls"), || {
            edit(&mut stock, "remove_stock_product", args.clone())
        });
        stock.remove_roll(roll).unwrap();
        assert_eq!(
            edit(&mut stock, "remove_stock_product", args).unwrap()["removed"],
            id
        );
        assert!(stock.products.iter().all(|p| p.id != id));
    }

    fn roll(stock: &mut Stock) -> u64 {
        let product = stock.products[0].id.clone();
        stock.add_rolls(&product, 1, "original").unwrap()[0]
    }

    #[test]
    fn update_roll_edits_only_supplied_properties() {
        let mut stock = Stock::default();
        let id = roll(&mut stock);
        edit(&mut stock, "update_roll", json!({"roll":id,"remaining":1})).unwrap();
        assert_eq!(stock.rolls[0].note, "original");
        assert_eq!(stock.rolls[0].remaining, 1);
        assert_eq!(
            edit(&mut stock, "update_roll", json!({"roll":id})).unwrap_err(),
            ROLL_EDIT_REQUIRED
        );
    }

    #[test]
    fn mark_roll_empty_requires_confirmation_and_retains_the_item() {
        let mut stock = Stock::default();
        let id = roll(&mut stock);
        assert_eq!(
            edit(&mut stock, "mark_roll_empty", json!({"roll":id})).unwrap_err(),
            Args::ITEM_CONFIRMATION
        );
        assert!(stock.rolls[0].remaining > 0);
        edit(
            &mut stock,
            "mark_roll_empty",
            json!({"roll":id,"confirm":true}),
        )
        .unwrap();
        assert_eq!(stock.rolls[0].remaining, 0);
    }

    #[test]
    fn remove_roll_refuses_a_loaded_item() {
        let mut stock = Stock::default();
        let id = roll(&mut stock);
        stock.set_loaded_roll("press", Some(id)).unwrap();
        let input = json!({"roll":id,"confirm":true});
        crate::i18n::assert_diagnostic(crate::k!("inventory.unload_first"), || {
            edit(&mut stock, "remove_roll", input.clone())
        });
        stock.set_loaded_roll("press", None).unwrap();
        edit(&mut stock, "remove_roll", input).unwrap();
        assert!(stock.rolls.is_empty());
    }

    #[test]
    fn update_ribbon_treats_remaining_as_millimetres() {
        let mut stock = Stock::default();
        let id = stock.add_ribbon("M3", "black").unwrap();
        edit(
            &mut stock,
            "update_ribbon",
            json!({"ribbon":id,"remaining_mm":154}),
        )
        .unwrap();
        assert_eq!(stock.ribbons[0].remaining_mm, 154);
        assert_eq!(stock.ribbons[0].colour, "black");
        crate::i18n::assert_diagnostic(crate::k!("inventory.ribbon_capacity_error"), || {
            edit(
                &mut stock,
                "update_ribbon",
                json!({"ribbon":id,"remaining_mm":99999}),
            )
        });
        assert_eq!(stock.ribbons[0].remaining_mm, 154);
    }

    #[test]
    fn mark_ribbon_empty_keeps_its_capacity() {
        let mut stock = Stock::default();
        let id = stock.add_ribbon("M3", "black").unwrap();
        let capacity = stock.ribbons[0].capacity_mm;
        assert_eq!(
            edit(&mut stock, "mark_ribbon_empty", json!({"ribbon":id})).unwrap_err(),
            Args::ITEM_CONFIRMATION
        );
        edit(
            &mut stock,
            "mark_ribbon_empty",
            json!({"ribbon":id,"confirm":true}),
        )
        .unwrap();
        assert_eq!(stock.ribbons[0].remaining_mm, 0);
        assert_eq!(stock.ribbons[0].capacity_mm, capacity);
    }

    #[test]
    fn remove_ribbon_refuses_a_loaded_item() {
        let mut stock = Stock::default();
        let id = stock.add_ribbon("M3", "black").unwrap();
        stock.set_loaded_ribbon("press", Some(id)).unwrap();
        let input = json!({"ribbon":id,"confirm":true});
        crate::i18n::assert_diagnostic(crate::k!("inventory.unload_first"), || {
            edit(&mut stock, "remove_ribbon", input.clone())
        });
        stock.set_loaded_ribbon("press", None).unwrap();
        edit(&mut stock, "remove_ribbon", input).unwrap();
        assert!(stock.ribbons.is_empty());
    }

    fn run(name: &str, input: Value) -> Value {
        let output = crate::agent::call(name, &input).unwrap();
        serde_json::from_str(&output.text).unwrap()
    }

    #[test]
    fn list_stock_products_reads_the_registered_catalogue() {
        let product = custom_product(&Stock::default());
        run("add_stock_product", json!({"product":product}));
        let response = run("list_stock_products", json!({}));
        assert!(response["products"].as_array().unwrap().contains(&product));
    }

    #[test]
    fn stock_coverage_combines_demand_before_calculating_shortfall() {
        let mut design = crate::Project::demo();
        let id = "m2-laser-silver-40x20";
        let product = Stock::default()
            .products
            .into_iter()
            .find(|p| p.id == id)
            .unwrap();
        let model = design.master.printer_model().unwrap();
        (design.master.width_mm, design.master.height_mm) =
            crate::labels::design_size(&model, 40., 20.);
        for v in &mut design.variants {
            v.stock_product = Some((&product).into());
        }
        let folder = crate::agent::paths::fixture_folder();
        let file = folder.path().join("order.peelwell");
        design.save(&file).unwrap();
        let receipt = run("add_stock", json!({"product":id}));
        run(
            "update_roll",
            json!({"roll":receipt["rolls"][0],"remaining":23}),
        );
        let result = run("stock_coverage", json!({"path":file}));
        assert_eq!(result["unmatched"], json!([]));
        let demand: u64 = design.variants.iter().map(|v| u64::from(v.quantity)).sum();
        assert_eq!(
            result["products"],
            json!([{"product":id,"needed":demand,"available":23,"rolls":1,"shortfall":demand-23}])
        );
    }

    #[test]
    fn save_as_template_strips_print_history_and_uses_the_design_title() {
        let mut design = crate::Project::demo();
        let approval = design.approve(0).unwrap();
        design.record_sent(approval, 1).unwrap();
        let folder = crate::agent::paths::fixture_folder();
        let file = folder.path().join("source.peelwell");
        design.save(&file).unwrap();
        let response = run("save_as_template", json!({"path":file}));
        let assets = crate::assets::Library::load();
        let copy = assets
            .instantiate(response["asset"].as_str().unwrap())
            .unwrap();
        assert_eq!(copy.title, design.title);
        assert_eq!(copy.master, design.master);
        assert!(copy.approvals.is_empty());
        assert_eq!(
            crate::Project::load(&file).unwrap().approvals,
            design.approvals
        );
    }

    #[test]
    fn rename_asset_retains_identity_and_content_on_disk() {
        let id = crate::assets::Library::load()
            .add_text("First", "Original words")
            .unwrap();
        run("rename_asset", json!({"asset":id,"name":"Second"}));
        let library = crate::assets::Library::load();
        let asset = library.get(&id).unwrap();
        assert_eq!(asset.name, "Second");
        assert!(
            matches!(&asset.content,crate::assets::Content::Text {value,..} if value=="Original words")
        );
    }

    #[test]
    fn delete_asset_removes_template_metadata_and_artwork_only_after_confirmation() {
        let mut lib = crate::assets::Library::load();
        let id = lib.add_template("Box", &crate::Project::demo()).unwrap();
        let design = lib.dir().unwrap().join(format!("{id}.peelwell"));
        assert_eq!(
            crate::agent::call("delete_asset", &json!({"asset":id})).unwrap_err(),
            Args::ITEM_CONFIRMATION
        );
        assert!(design.is_file());
        run("delete_asset", json!({"asset":id,"confirm":true}));
        assert!(!design.exists());
        assert!(crate::assets::Library::load().get(&id).is_none());
    }

    #[test]
    fn settlement_changes_the_held_items_only_with_confirmation() {
        let mut stock = Stock::default();
        let product = "m2-laser-silver-40x20";
        let roll = stock.add_rolls(product, 1, "").unwrap()[0];
        stock.set_loaded_roll("press", Some(roll)).unwrap();
        let mut project = crate::Project::demo();
        let model = project.master.printer_model().unwrap();
        (project.master.width_mm, project.master.height_mm) =
            crate::labels::design_size(&model, 40., 20.);
        project.approve(0).unwrap();
        let original = stock.total(product);
        for (name, counted) in [("settle_reservation", 3u32), ("discard_reservation", 0)] {
            let token = stock
                .bind_run(
                    "press",
                    &project.approvals[0],
                    5,
                    None,
                    stock.assignment("press"),
                    None,
                )
                .unwrap()
                .unwrap();
            let mut input = json!({"token":token});
            if name == "settle_reservation" {
                input["printed"] = json!(counted);
            }
            assert_eq!(
                edit(&mut stock, name, input.clone()).unwrap_err(),
                Args::ITEM_CONFIRMATION
            );
            assert!(stock.reservation(&token).is_some());
            input["confirm"] = json!(true);
            edit_stock(&mut stock, name, &Args::new(&input).unwrap()).unwrap();
            assert!(stock.reservation(&token).is_none());
            crate::i18n::assert_diagnostic(crate::k!("inventory.settle.gone"), || {
                edit(&mut stock, name, input)
            });
        }
        assert_eq!(stock.total(product), original - 3);
    }
}
