//! Read from one immutable, size-checked snapshot. XLSX formula metadata is
//! available beside the cached value in the streaming cell iterator.
use super::*;
use crate::units::{ORDER_SHEETS, WORKBOOK_BYTES, WORKBOOK_ENTRY_BYTES};
use calamine::{Reader, Xlsx};
use roxmltree::{Document, Node};
use std::io::Cursor;

pub(super) enum Workbook {
    Excel(Box<Xlsx<Cursor<Vec<u8>>>>),
    OpenDocument(String),
}

fn xml(input: &str) -> Result<Document<'_>, String> {
    crate::import::parse_xml(input, 500_000)
}

fn checked_entry_size(size: u64, compressed: u64, total: &mut usize) -> Result<usize, String> {
    if size > WORKBOOK_ENTRY_BYTES as u64 || size > compressed.saturating_mul(200) {
        return Err("Workbook entry exceeds its size or compression limit.".into());
    }
    let size = size as usize;
    *total += size;
    if *total > WORKBOOK_BYTES {
        return Err("Expanded workbook exceeds 32 MiB.".into());
    }
    Ok(size)
}

pub(super) fn open(path: &Path) -> Result<Workbook, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "xlsx" | "xlsm" | "ods") {
        return Err("Save this workbook as XLSX, ODS or CSV to import it.".into());
    }
    let bytes = std::fs::File::open(path)
        .and_then(|file| {
            crate::dirs::read_bounded(file, WORKBOOK_BYTES, "Workbook exceeds 32 MiB.")
        })
        .map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes))
        .map_err(|_| crate::diag!("order.import.problem.workbook"))?;
    if archive.len() > 1024 {
        return Err("Workbook has too many archive entries.".into());
    }
    let mut total = 0;
    let mut ods = None;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| e.to_string())?;
        let size = checked_entry_size(entry.size(), entry.compressed_size(), &mut total)?;
        let data = crate::dirs::read_bounded(
            &mut entry,
            size,
            "Workbook entry size differs from its directory.",
        )
        .map_err(|e| e.to_string())?;
        if size != data.len() {
            return Err("Workbook entry size differs from its directory.".into());
        }
        let name = entry
            .name()
            .map_err(|e| e.to_string())?
            .to_ascii_lowercase();
        if ext == "ods" && name == "content.xml" {
            ods = Some(String::from_utf8(data).map_err(|e| e.to_string())?);
        } else if name.ends_with("sharedstrings.xml") || name.ends_with("workbook.xml") {
            let doc = xml(std::str::from_utf8(&data).map_err(|e| e.to_string())?)?;
            for node in doc.descendants().filter(|n| n.has_tag_name("sst")) {
                if let Some(count) = node.attribute("uniqueCount")
                    && count.parse::<usize>().map_err(|e| e.to_string())?
                        > ORDER_COLUMNS * (ORDER_ROWS + 1)
                {
                    return Err("Workbook has too many shared strings.".into());
                }
            }
            if doc
                .descendants()
                .filter(|n| n.has_tag_name("sheet"))
                .count()
                > ORDER_SHEETS
            {
                return Err("Workbook has too many sheets.".into());
            }
        }
    }
    drop(archive);
    if ext == "ods" {
        return Ok(Workbook::OpenDocument(
            ods.ok_or("Missing workbook content.")?,
        ));
    }
    Ok(Workbook::Excel(Box::new(
        Xlsx::new(Cursor::new(bytes)).map_err(|e| e.to_string())?,
    )))
}

impl Workbook {
    pub(super) fn names(&self) -> Result<Vec<String>, String> {
        let names = match self {
            Self::Excel(book) => book.sheet_names(),
            Self::OpenDocument(input) => xml(input)?
                .descendants()
                .filter(|n| n.has_tag_name((TABLE, "table")))
                .map(|n| n.attribute((TABLE, "name")).unwrap_or("").to_owned())
                .collect(),
        };
        if names.is_empty()
            || names.len() > ORDER_SHEETS
            || names
                .iter()
                .any(|n| n.is_empty() || n.len() > ORDER_HEADER_BYTES)
        {
            return Err(
                "Workbook has missing or oversized sheet names, or too many sheets.".into(),
            );
        }
        Ok(names)
    }
    pub(super) fn table(&mut self, name: &str) -> Result<ImportTable, String> {
        if !self.names()?.iter().any(|n| n == name) {
            return Err("Sheet does not exist.".into());
        }
        let mut grid = Grid::default();
        match self {
            Self::Excel(book) => {
                let mut cells = book
                    .worksheet_cells_reader(name)
                    .map_err(|e| e.to_string())?;
                while let Some(c) = cells
                    .next_cell_with_formula_metadata()
                    .map_err(|e| e.to_string())?
                {
                    let data: Data = c.value.into();
                    grid.insert(
                        c.pos.0 as usize,
                        c.pos.1 as usize,
                        workbook_cell(&data),
                        CellInfo {
                            formula: c.formula.is_some(),
                            value: match data {
                                Data::Empty => CellValue::Missing,
                                Data::Int(_) | Data::Float(_) => CellValue::Number,
                                Data::Error(_) => CellValue::Error,
                                _ => CellValue::Text,
                            },
                        },
                    )?;
                }
            }
            Self::OpenDocument(input) => read_ods(&xml(input)?, name, &mut grid)?,
        }
        grid.finish()
    }
}

#[derive(Default)]
struct Grid {
    rows: Vec<Vec<String>>,
    info: BTreeMap<(usize, usize), CellInfo>,
    text_bytes: usize,
    width: usize,
}

impl Grid {
    fn insert(&mut self, r: usize, c: usize, value: String, info: CellInfo) -> Result<(), String> {
        if value.is_empty() && !info.formula && info.value != CellValue::Error {
            return Ok(());
        }
        if r > ORDER_ROWS || c >= ORDER_COLUMNS {
            return Err(format!(
                "Sheet exceeds {} rows including headers or {ORDER_COLUMNS} columns.",
                ORDER_ROWS + 1
            ));
        }
        if value.len() > ORDER_CELL_BYTES {
            return Err(format!(
                "Cell in row {} exceeds {ORDER_CELL_BYTES} bytes.",
                r + 1
            ));
        }
        self.text_bytes += value.len();
        if self.text_bytes > WORKBOOK_ENTRY_BYTES {
            return Err("Sheet text exceeds 16 MiB.".into());
        }
        self.rows.resize_with(self.rows.len().max(r + 1), Vec::new);
        let row = &mut self.rows[r];
        row.resize_with(row.len().max(c + 1), String::new);
        row[c] = value;
        self.width = self.width.max(c + 1);
        if info != CellInfo::default() {
            self.info.insert((r, c), info);
        }
        Ok(())
    }
    fn finish(mut self) -> Result<ImportTable, String> {
        let first = self
            .rows
            .iter()
            .position(|row| !row.is_empty())
            .ok_or("Sheet has no headers.")?;
        let mut rows = self.rows.drain(first..);
        let mut headers = rows.next().ok_or("Sheet has no headers.")?;
        headers.resize(self.width, String::new());
        if headers.iter().any(|v| v.len() > ORDER_HEADER_BYTES) {
            return Err("Column header exceeds 256 bytes.".into());
        }
        if self
            .info
            .range((first, 0)..=(first, usize::MAX))
            .any(|(_, info)| info.formula)
        {
            return Err("Column headers must contain literal values.".into());
        }
        let first_data = first + 1;
        Ok(ImportTable {
            headers,
            rows: rows
                .map(|mut r| {
                    r.resize(self.width, String::new());
                    Ok(r)
                })
                .collect(),
            first_record: first_data + 1,
            cell_info: self
                .info
                .into_iter()
                .filter_map(|((r, c), info)| Some(((r.checked_sub(first_data)?, c), info)))
                .collect(),
        })
    }
}

const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";

fn repeat(n: Node<'_, '_>, ns: &str, attr: &str, max: usize) -> Result<usize, String> {
    n.attribute((ns, attr))
        .unwrap_or("1")
        .parse::<usize>()
        .ok()
        .filter(|i| (1..=max).contains(i))
        .ok_or_else(|| format!("Spreadsheet {attr} exceeds the import limit."))
}

fn ods_value(n: Node<'_, '_>) -> Result<String, String> {
    for attr in [
        "string-value",
        "value",
        "date-value",
        "time-value",
        "boolean-value",
    ] {
        if let Some(v) = n.attribute((OFFICE, attr)) {
            return Ok(v.into());
        }
    }
    let mut value = String::new();
    for (i, p) in n
        .children()
        .filter(|d| d.has_tag_name((TEXT, "p")))
        .enumerate()
    {
        if i > 0 {
            value.push('\n');
        }
        for d in p.descendants() {
            if d.is_text() {
                value.push_str(d.text().unwrap_or(""));
            } else if d.has_tag_name((TEXT, "s")) {
                value.extend(std::iter::repeat_n(
                    ' ',
                    repeat(d, TEXT, "c", ORDER_CELL_BYTES)?,
                ));
            } else if d.has_tag_name((TEXT, "tab")) {
                value.push('\t');
            } else if d.has_tag_name((TEXT, "line-break")) {
                value.push('\n');
            }
            if value.len() > ORDER_CELL_BYTES {
                return Err("Cell text exceeds 4096 bytes.".into());
            }
        }
    }
    Ok(value)
}

fn read_ods(doc: &Document<'_>, name: &str, grid: &mut Grid) -> Result<(), String> {
    let sheet = doc
        .descendants()
        .find(|n| n.has_tag_name((TABLE, "table")) && n.attribute((TABLE, "name")) == Some(name))
        .ok_or("Sheet does not exist.")?;
    let mut r: usize = 0;
    for row in sheet
        .descendants()
        .filter(|n| n.has_tag_name((TABLE, "table-row")))
    {
        let height = repeat(row, TABLE, "number-rows-repeated", usize::MAX)?;
        let row_end = r.saturating_add(height);
        let mut c: usize = 0;
        for cell in row.children().filter(|n| {
            n.has_tag_name((TABLE, "table-cell")) || n.has_tag_name((TABLE, "covered-table-cell"))
        }) {
            let width = repeat(cell, TABLE, "number-columns-repeated", usize::MAX)?;
            let col_end = c.saturating_add(width);
            let value = ods_value(cell)?;
            let formula = cell.attribute((TABLE, "formula")).is_some();
            let value_type = cell.attribute((OFFICE, "value-type"));
            let info = CellInfo {
                formula,
                value: if cell
                    .attributes()
                    .any(|a| a.name() == "value-type" && a.value() == "error")
                {
                    CellValue::Error
                } else if matches!(value_type, Some("float" | "currency" | "percentage")) {
                    if value.is_empty() {
                        CellValue::Missing
                    } else {
                        CellValue::Number
                    }
                } else if value.is_empty()
                    && !(value_type == Some("string")
                        && (cell.has_attribute((OFFICE, "string-value"))
                            || cell.descendants().any(|n| n.has_tag_name((TEXT, "p")))))
                {
                    CellValue::Missing
                } else {
                    CellValue::Text
                },
            };
            if formula || !value.is_empty() || info.value == CellValue::Error {
                if row_end > ORDER_ROWS + 1 || col_end > ORDER_COLUMNS {
                    return Err(format!(
                        "Sheet exceeds {} rows including headers or {ORDER_COLUMNS} columns.",
                        ORDER_ROWS + 1
                    ));
                }
                for rr in r..row_end {
                    for cc in c..col_end {
                        grid.insert(rr, cc, value.clone(), info)?;
                    }
                }
            }
            c = col_end;
        }
        r = row_end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn worksheet_xml_obeys_the_import_depth_limit() {
        let nested = |depth| format!("{}{}", "<row>".repeat(depth), "</row>".repeat(depth));
        assert!(xml(&nested(256)).is_ok());
        assert!(xml(&nested(257)).is_err());
    }

    // Copy the small order fixture, changing only one worksheet in the new file.
    fn fixture(folder: &Path, sheet: &str, extra: Option<(&str, &str)>) -> std::path::PathBuf {
        let template = include_bytes!("../../../tests/fixtures/order-sheets.xlsx");
        let mut source = zip::ZipArchive::new(Cursor::new(template.as_slice())).unwrap();
        let path = folder.join("order.xlsx");
        let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for i in 0..source.len() {
            let mut entry = source.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            out.start_file(&name, options).unwrap();
            if name == "xl/worksheets/s1.xml" {
                out.write_all(sheet.as_bytes()).unwrap();
            } else {
                std::io::copy(&mut entry, &mut out).unwrap();
            }
        }
        if let Some((name, text)) = extra {
            out.start_file(name, options).unwrap();
            out.write_all(text.as_bytes()).unwrap();
        }
        out.finish().unwrap();
        path
    }

    #[test]
    fn mapped_formulas_show_locations_and_need_nonempty_cached_values() {
        let dir = tempfile::tempdir().unwrap();
        for cache in ["", "<v></v>", "<v>24</v>"] {
            let sheet = format!(
                r#"<worksheet><sheetData><row><c r="A1" t="inlineStr"><is><t>name</t></is></c><c r="B1" t="inlineStr"><is><t>detail</t></is></c></row><row><c r="A2" t="inlineStr"><is><t>Cedar</t></is></c><c r="B2"><f>12+12</f>{cache}</c></row></sheetData></worksheet>"#
            );
            let path = fixture(dir.path(), &sheet, None);
            let table = ImportTable::read(&path, Some("Notes")).unwrap();
            let preview = table.preview(&table.default_mapping(), 0).unwrap();
            assert_eq!(
                preview.formulas,
                [super::FormulaCell {
                    row: 2,
                    column: "detail".into()
                }]
            );
            if cache.contains("24") {
                assert!(preview.errors.is_empty());
                assert_eq!(preview.variants[0].detail, "24");
            } else {
                assert!(preview.variants.is_empty());
                assert!(preview.errors[0].contains("no cached value"));
            }
            let ignored = table.preview(&["name".into(), String::new()], 0).unwrap();
            assert!(ignored.formulas.is_empty() && ignored.errors.is_empty());
        }
    }

    #[test]
    fn streamed_positions_and_declared_string_count_obey_the_import_limits() {
        let dir = tempfile::tempdir().unwrap();
        for coord in ["IW1", "A1002"] {
            let sheet = format!(
                r#"<worksheet><sheetData><row><c r="{coord}"><v>1</v></c></row></sheetData></worksheet>"#
            );
            let path = fixture(dir.path(), &sheet, None);
            assert!(
                ImportTable::read(&path, Some("Notes"))
                    .err()
                    .unwrap()
                    .contains("256 columns")
            );
        }
        let path = fixture(
            dir.path(),
            "",
            Some(("xl/sharedStrings.xml", r#"<sst uniqueCount="256257"/>"#)),
        );
        assert!(open(&path).err().unwrap().contains("shared strings"));
    }

    #[test]
    fn styled_empty_cells_do_not_expand_a_sheet_and_empty_text_caches_are_values() {
        let dir = tempfile::tempdir().unwrap();
        for (cache, has_value) in [("<v></v>", true), ("<v/>", true), ("", false)] {
            let sheet = format!(
                r#"<worksheet><sheetData><row><c r="A1" t="inlineStr"><is><t>name</t></is></c><c r="B1" t="inlineStr"><is><t>detail</t></is></c></row><row><c r="A2" t="inlineStr"><is><t>Cedar</t></is></c><c r="B2" t="str"><f>IF(1,"","x")</f>{cache}</c><c r="IW2" s="1"/></row><row r="1002"><c r="A1002" s="1"/></row></sheetData></worksheet>"#
            );
            let path = fixture(dir.path(), &sheet, None);
            let table = ImportTable::read(&path, Some("Notes")).unwrap();
            assert_eq!(table.headers, ["name", "detail"]);
            let preview = table.preview(&table.default_mapping(), 0).unwrap();
            assert_eq!(preview.records, 1);
            assert_eq!(
                preview.formulas,
                [super::FormulaCell {
                    row: 2,
                    column: "detail".into()
                }]
            );
            if has_value {
                assert!(preview.errors.is_empty(), "{:?}", preview.errors);
                assert_eq!(preview.variants[0].detail, "");
            } else {
                assert!(preview.errors[0].contains("no cached value"));
            }
        }
    }

    #[test]
    fn numeric_values_warn_only_when_mapped_to_text() {
        let path = Path::new("tests/fixtures/order-numbers.ods");
        let table = ImportTable::read(path, Some("Labels")).unwrap();
        assert_eq!(table.headers.len(), 5);
        let preview = table.preview(&table.default_mapping(), 0).unwrap();
        assert_eq!(preview.records, 1);
        assert!(preview.errors.is_empty(), "{:?}", preview.errors);
        let row = &preview.variants[0];
        assert_eq!(
            (
                &*row.fields["SKU"],
                &*row.fields["Concentration"],
                &*row.fields["Reading"],
                row.quantity
            ),
            ("12", "0.25", "0.30000000000000004", 5)
        );
        assert_eq!(
            preview.numeric_text,
            [
                "Order record 2, column SKU → SKU: 12",
                "Order record 2, column Concentration → Concentration: 0.25",
                "Order record 2, column Reading → Reading: 0.30000000000000004"
            ]
        );
        let remapped = table
            .preview(
                &[
                    "name".into(),
                    "".into(),
                    "".into(),
                    "".into(),
                    "quantity".into(),
                ],
                0,
            )
            .unwrap();
        assert!(remapped.numeric_text.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let xlsx = fixture(
            dir.path(),
            r#"<worksheet><sheetData><row><c r="A1" t="inlineStr"><is><t>name</t></is></c></row><row><c r="A2"><v>12</v></c></row><row><c r="A3" t="inlineStr"><is><t>00012</t></is></c></row></sheetData></worksheet>"#,
            None,
        );
        let table = ImportTable::read(&xlsx, Some("Notes")).unwrap();
        let preview = table.preview(&table.default_mapping(), 0).unwrap();
        assert_eq!(
            preview.numeric_text,
            ["Order record 2, column name → name: 12"]
        );
        assert_eq!(preview.variants[1].name, "00012");
    }

    #[test]
    fn ods_repeated_blanks_preserve_coordinates_for_later_data_and_formulas() {
        for placeholder in [
            r#"<table:table-cell table:number-columns-repeated="257"/>"#,
            r#"</table:table-row><table:table-row table:number-rows-repeated="1002"/><table:table-row>"#,
        ] {
            for content in [
                r#"<table:table-cell table:formula="of:=A1"/>"#,
                r#"<table:table-cell office:value="1"/>"#,
            ] {
                let xml = format!(
                    r#"<doc xmlns:table="{TABLE}" xmlns:office="{OFFICE}"><table:table table:name="Sheet"><table:table-row>{placeholder}{content}</table:table-row></table:table></doc>"#
                );
                assert!(
                    Workbook::OpenDocument(xml)
                        .table("Sheet")
                        .err()
                        .unwrap()
                        .contains("exceeds")
                );
            }
        }
    }

    #[test]
    fn declared_zip_capacity_and_expansion_are_bounded() {
        let mut total = 0;
        assert_eq!(checked_entry_size(200, 1, &mut total).unwrap(), 200);
        assert!(checked_entry_size(201, 1, &mut total).is_err());
        assert!(
            checked_entry_size(
                WORKBOOK_ENTRY_BYTES as u64 + 1,
                WORKBOOK_ENTRY_BYTES as u64,
                &mut total
            )
            .is_err()
        );
        let mut total = WORKBOOK_BYTES - 1;
        assert!(checked_entry_size(2, 2, &mut total).is_err());
    }

    #[test]
    fn ods_bounds_repetition_and_reports_a_missing_formula_cache() {
        let head = format!(
            r#"<doc xmlns:table="{TABLE}" xmlns:text="{TEXT}" xmlns:office="{OFFICE}"><table:table table:name="Order">"#
        );
        let row = r#"<table:table-row><table:table-cell><text:p>name</text:p></table:table-cell><table:table-cell><text:p>quantity</text:p></table:table-cell></table:table-row>"#;
        let xml = format!(
            r#"{head}{row}<table:table-row><table:table-cell><text:p>Cedar</text:p></table:table-cell><table:table-cell table:formula="of:=12+12"/></table:table-row></table:table></doc>"#
        );
        let table = Workbook::OpenDocument(xml.clone()).table("Order").unwrap();
        let preview = table.preview(&table.default_mapping(), 0).unwrap();
        assert!(
            preview.errors[0]
                .contains("Order record 2, column quantity: formula has no cached value")
        );
        assert!(
            Workbook::OpenDocument(xml.replace(
                "<table:table-row>",
                r#"<table:table-row table:number-rows-repeated="1002">"#
            ))
            .table("Order")
            .is_err()
        );
        let sheets = format!(
            "{head}{}",
            "</table:table><table:table table:name='Order'>".repeat(ORDER_SHEETS)
        ) + "</table:table></doc>";
        assert!(Workbook::OpenDocument(sheets).names().is_err());
    }

    #[test]
    fn csv_rejects_oversized_columns_headers_and_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.csv");
        for (input, message) in [
            ("a,".repeat(ORDER_COLUMNS) + "b\n", "256 columns"),
            ("x".repeat(ORDER_HEADER_BYTES + 1), "headers"),
        ] {
            std::fs::write(&path, input).unwrap();
            assert!(
                ImportTable::read(&path, None)
                    .err()
                    .unwrap()
                    .contains(message)
            );
        }
        std::fs::write(
            &path,
            format!("name\n{}\n", "x".repeat(ORDER_CELL_BYTES + 1)),
        )
        .unwrap();
        assert!(preview_csv(&path, 0).unwrap().errors[0].contains("4096 bytes"));
    }
}

#[test]
fn ods_nested_paragraph_text_is_read_once() {
    let xml =
        format!(r#"<cell xmlns:t="{TEXT}"><t:p>outer<t:p>inner</t:p></t:p><t:p>next</t:p></cell>"#);
    let doc = Document::parse(&xml).unwrap();
    assert_eq!(ods_value(doc.root_element()).unwrap(), "outerinner\nnext");
}

#[test]
fn partial_workbook_archives_do_not_import_rows() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        (
            "order.xlsx",
            include_bytes!("../../../tests/fixtures/order-sheets.xlsx").as_slice(),
        ),
        (
            "order.ods",
            include_bytes!("../../../tests/fixtures/order-sheets.ods").as_slice(),
        ),
    ] {
        let path = dir.path().join(name);
        for end in (0..bytes.len().saturating_sub(22)).step_by(53) {
            std::fs::write(&path, &bytes[..end]).unwrap();
            assert!(
                open(&path).is_err(),
                "accepted {name} prefix of {end} bytes"
            );
        }
    }
}
