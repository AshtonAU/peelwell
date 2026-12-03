/// Per-finish capacities, keyed separately from the dimension-only roll-tag catalogue.
pub fn stock_products() -> Vec<crate::stock::Product> {
    include_str!("products.tsv")
        .lines()
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            let [
                id,
                name,
                material,
                width,
                length,
                families,
                colour,
                media,
                count,
            ] = fields[..]
            else {
                panic!("Invalid built-in roll product")
            };
            crate::stock::Product {
                id: id.into(),
                name: name.into(),
                material: material.into(),
                finish: name.into(),
                across_mm: width.parse().expect("product width"),
                along_mm: length.parse().expect("product length"),
                families: families.split(',').map(str::to_owned).collect(),
                colour: colour.into(),
                media: match media {
                    "gap" => crate::Media::Gap,
                    "transparent" => crate::Media::Transparent,
                    _ => panic!("Invalid built-in media"),
                },
                labels_per_roll: count.parse().expect("product count"),
                threshold: None,
            }
        })
        .collect()
}

/// Stock numbers for which the label material, finish, dimensions and piece count match
/// a known product. A dimension-only tag cannot identify the finish.
pub fn tagged_product_id(code: &str) -> Option<&'static str> {
    match code.trim() {
        "NB595" => Some("m2-white-50x30"),
        "NB593" => Some("m2-white-50x70"),
        _ => None,
    }
}
