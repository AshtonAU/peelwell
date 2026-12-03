use super::{Output, args::Args, convert};
use crate::profiles::{MediaProfile, Offset, directory};
use serde_json::json;

pub fn profile(a: &Args, save: bool) -> Result<Output, String> {
    let model = crate::printers::named(a.str("printer")?).ok_or("Unknown printer.")?;
    let stock = convert::stock(a.str("stock")?)?;
    let ribbon = convert::ribbon(a.str("ribbon")?)?;
    let dir = directory()?;
    if save {
        let axis = |key: &str| {
            a.get(key)
                .and_then(|v| v.as_i64())
                .and_then(|n| i16::try_from(n).ok())
                .ok_or_else(Offset::range_error)
        };
        let density = a
            .u64("density")?
            .try_into()
            .map_err(|_| "Invalid density.")?;
        let replace = a.bool_or("replace", false)?;
        let measurement = match a.raw("measurement") {
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|e| format!("Invalid measurement: {e}"))?,
            None if replace => {
                MediaProfile::load(&dir, model.name, stock, ribbon)?.and_then(|p| p.measurement)
            }
            None => None,
        };
        let profile = MediaProfile {
            printer: model.name.into(),
            stock,
            ribbon,
            density,
            offset: Offset {
                x: axis("x")?,
                y: axis("y")?,
            },
            note: a.opt_str("note")?.unwrap_or_default().into(),
            measurement,
            photo: a.opt_str("photo")?.map(str::to_owned),
        };
        profile.store(&dir, replace)?;
        return Ok(Output::json(json!({"saved":profile})));
    }
    Ok(Output::json(
        json!({"profile":MediaProfile::load(&dir,model.name,stock,ribbon)?}),
    ))
}

pub fn measurement_schema() -> serde_json::Value {
    let width = json!({"type":"integer","minimum":crate::units::CHART_WIDTHS.start(),"maximum":crate::units::CHART_WIDTHS.end()});
    json!({"type":["object","null"],"additionalProperties":false,
        "properties":{"density":{"type":"integer","minimum":1},"mode":{"type":"string","enum":["quality","speed"]},
        "date":{"type":"string","format":"date"},"x_ink":width,"x_gap":width,"y_ink":width,"y_gap":width,
        "spread":{"type":"string","enum":["none","x","y","xy"]},"stock_id":{"type":"string"},"ribbon_id":{"type":"string"}},
        "required":["density","mode","date","x_ink","x_gap","y_ink","y_gap","spread"]})
}
