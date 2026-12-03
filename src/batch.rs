//! Bulk order interchange and portable proofs generated from printer dots.
use std::io::{BufWriter, Write};
use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
mod import;
mod pdf;
pub use import::*;

use crate::dirs::atomic_export;
use crate::{Mask, Project, Ribbon, Stock};

const COLUMNS: [&str; 5] = ["name", "detail", "quantity", "stock", "ribbon"];
pub(crate) fn stock_name(stock: Stock) -> &'static str {
    stock.name()
}

fn needs_csv_quote(text: &str) -> bool {
    text.trim_start_matches(' ')
        .starts_with(['=', '+', '-', '@', '\t', '\r', '\n'])
}

fn csv_text(text: &str) -> String {
    if needs_csv_quote(text.trim_start_matches("'")) {
        format!("'{text}")
    } else {
        text.into()
    }
}

pub fn export_csv(project: &Project, path: &Path) -> Result<(), String> {
    project.guard_export(path)?;
    project.validate()?;
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(Vec::new());
    let mut columns: Vec<String> = COLUMNS.into_iter().map(str::to_owned).collect();
    columns.extend(
        crate::fields::list_fields(&project.variants)
            .into_iter()
            .skip(2),
    );
    if columns.len() > crate::units::ORDER_COLUMNS {
        return Err(format!(
            "A spreadsheet can have up to {} columns.",
            crate::units::ORDER_COLUMNS
        ));
    }
    let headers: Vec<_> = columns.iter().map(|key| csv_text(key)).collect();
    if headers
        .iter()
        .any(|key| key.len() > crate::units::ORDER_HEADER_BYTES)
    {
        return Err(format!(
            "Column headers can have up to {} bytes.",
            crate::units::ORDER_HEADER_BYTES
        ));
    }
    writer.write_record(headers).map_err(|e| e.to_string())?;
    for v in &project.variants {
        let quantity = v.quantity.to_string();
        let row = columns.iter().map(|key| match key.as_str() {
            "stock" => stock_name(v.stock),
            "ribbon" => v.ribbon.name(),
            "quantity" => quantity.as_str(),
            key => crate::fields::named_value(v, key).unwrap_or_default(),
        });
        let row: Vec<_> = row.map(csv_text).collect();
        if row
            .iter()
            .any(|value| value.len() > crate::units::ORDER_CELL_BYTES)
        {
            return Err(format!(
                "Cell values can have up to {} bytes.",
                crate::units::ORDER_CELL_BYTES
            ));
        }
        writer.write_record(row).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        if writer.get_ref().len() > crate::units::ORDER_CSV_BYTES {
            return Err(crate::diag!("order.import.problem.size").into());
        }
    }
    let bytes = writer.into_inner().map_err(|e| e.to_string())?;
    atomic_export(path, &bytes)
}

pub fn write_csv_template(path: &Path) -> Result<(), String> {
    atomic_export(path, b"name,detail,quantity,stock,ribbon\nSandstone,Specimen 01,50,Gold,Green\nQuartzite,Specimen 02,25,Silver,Black\n")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn png_bytes(mask: &Mask, paper: [u8; 3], ribbon: Ribbon) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, mask.width, mask.height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::One);
        encoder.set_palette([paper, ribbon.rgb()].concat());
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(&mask.bits)
            .map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}

struct ProofLabel<'a> {
    name: &'a str,
    detail: &'a str,
    quantity: u32,
    paper: [u8; 3],
    product_name: &'a str,
    ribbon: Ribbon,
    width_mm: f32,
    height_mm: f32,
    revision: Option<u64>,
}

fn label_html(out: &mut impl Write, label: ProofLabel<'_>, mask: &Mask) -> Result<(), String> {
    let png = png_bytes(mask, label.paper, label.ribbon)?;
    let material = format!("{} on {}", label.ribbon.name(), escape(label.product_name));
    let version = label
        .revision
        .map(|n| format!(" · Approval {n}"))
        .unwrap_or_default();
    let name = escape(label.name);
    let detail = if label.detail.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>", escape(label.detail))
    };
    write!(out, r#"<article><div class="sample"><img src="data:image/png;base64,{}" width="{}" height="{}" style="--label-width:{}mm" alt="{} label"></div>
<div class="caption"><h2>{}</h2><span>× {}</span></div>{}<p>{} · {} × {} mm{}</p></article>"#,
        STANDARD.encode(png), mask.width, mask.height, label.width_mm, name, name, label.quantity,
        detail, material, label.width_mm, label.height_mm, version).map_err(|e| e.to_string())
}

pub fn export_proof(project: &Project, path: &Path) -> Result<(), String> {
    write_proof(project, path, false)
}

pub fn export_approvals(project: &Project, path: &Path) -> Result<(), String> {
    write_proof(project, path, true)
}

fn write_proof(project: &Project, path: &Path, approved: bool) -> Result<(), String> {
    project.guard_export(path)?;
    project.validate()?;
    if !approved && !project.master.unconverted().is_empty() {
        return Err("Resolve unsupported artwork before exporting a proof sheet.".into());
    }
    if approved && project.approvals.is_empty() {
        return Err("This project has no approved proofs.".into());
    }
    if path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
    {
        return pdf::write(project, path, approved);
    }
    crate::dirs::atomic_export_with(path, |file| {
        write_html(file, project, approved).map_err(std::io::Error::other)
    })
    .map_err(|e| format!("Cannot save {}: {e}", path.display()))
}

fn write_html(file: &mut std::fs::File, project: &Project, approved: bool) -> Result<(), String> {
    let mut out = BufWriter::new(file);
    let title = escape(&project.title);
    let heading = if approved {
        "Approved label proofs"
    } else {
        "Design proofs"
    };
    write!(out, r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title} · {heading}</title><style>{}</style></head><body>
<header><p>{heading}</p><h1>{title}</h1><p>Ribbon and stock colours are approximate. Artwork is shown at printer-dot resolution.</p></header><main>"#, include_str!("proof.css")).map_err(|e| e.to_string())?;
    if approved {
        for a in &project.approvals {
            label_html(
                &mut out,
                ProofLabel {
                    name: &a.name,
                    detail: "",
                    quantity: a.quantity,
                    paper: a.paper_rgb(),
                    product_name: a
                        .stock_product
                        .as_ref()
                        .map_or(stock_name(a.stock), |p| &p.name),
                    ribbon: a.ribbon,
                    width_mm: a.width_mm,
                    height_mm: a.height_mm,
                    revision: Some(a.id),
                },
                &a.mask,
            )?;
        }
    } else {
        let stamp = chrono::Local::now().fixed_offset();
        for v in &project.variants {
            let mask = project.render_variant(v, &crate::fields::Context::at(v, stamp))?;
            label_html(
                &mut out,
                ProofLabel {
                    name: &v.name,
                    detail: &v.detail,
                    quantity: v.quantity,
                    paper: v.paper_rgb(),
                    product_name: v
                        .stock_product
                        .as_ref()
                        .map_or(stock_name(v.stock), |p| &p.name),
                    ribbon: v.ribbon,
                    width_mm: project.master.width_mm,
                    height_mm: project.master.height_mm,
                    revision: None,
                },
                &mask,
            )?;
        }
    }
    out.write_all(b"</main></body></html>")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod csv_review_tests {
    use super::*;

    #[test]
    fn invalid_rows_report_separately_and_leave_the_order_untouched() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("order.csv");
        std::fs::write(
            &file,
            "name,quantity,ribbon\nCedar,50,red\nSmoke,0,black\nMoss,30,unknown\n",
        )
        .unwrap();
        let mut order = Project::demo();
        let before = order.variants.clone();
        let preview = preview_csv(&file, before.len()).unwrap();
        assert_eq!(preview.variants.len(), 1);
        assert_eq!(preview.variants[0].ribbon, Ribbon::Red);
        assert_eq!(preview.errors.len(), 2);
        assert!(preview.errors[0].contains("record 3"));
        assert!(preview.errors[1].contains("record 4"));
        assert!(append_csv(&mut order, preview).is_err());
        assert_eq!(order.variants, before);
    }

    #[test]
    fn commit_appends_the_reviewed_rows_even_if_the_source_changed() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("order.csv");
        std::fs::write(&file, "quantity,name\n50,Cedar\n30,Fig\n").unwrap();
        let mut order = Project::demo();
        let start = order.variants.len();
        let preview = preview_csv(&file, start).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(append_csv(&mut order, preview).unwrap(), 2);
        assert_eq!(order.variants[start].name, "Cedar");
        assert_eq!(order.variants[start + 1].name, "Fig");
        assert_eq!(order.variants[start].stock, Stock::Gold);
        assert_eq!(order.variants[start].ribbon, Ribbon::Black);
    }
}

#[cfg(test)]
#[test]
fn formula_prefixes_round_trip_as_plain_csv_text() {
    let mut project = Project::demo();
    project.variants.truncate(1);
    let path = tempfile::NamedTempFile::new().unwrap();
    for value in ["=1+2", "+3", "-4", "@name", "'=1+2", "''@name", "ordinary"] {
        project.variants[0].name = value.into();
        project.variants[0].fields = [(value.to_owned(), "sample".into())].into();
        export_csv(&project, path.path()).unwrap();
        let bytes = std::fs::read(path.path()).unwrap();
        let mut reader = csv::Reader::from_reader(&bytes[..]);
        assert!(!needs_csv_quote(&reader.headers().unwrap()[5]));
        let record = reader.records().next().unwrap().unwrap();
        assert!(!needs_csv_quote(&record[0]));
        let table = ImportTable::read(path.path(), None).unwrap();
        assert_eq!(table.headers[5], value);
        assert_eq!(table.rows[0].as_ref().unwrap()[0], value);
    }
}
