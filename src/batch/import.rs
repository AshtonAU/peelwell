//! A mapping is applied to the reviewed cells, without reopening the source at commit.
use super::COLUMNS;
use crate::units::{ORDER_CELL_BYTES, ORDER_COLUMNS, ORDER_HEADER_BYTES, ORDER_ROWS};
use crate::{Project, Ribbon, Stock, Variant};
use calamine::Data;
mod workbook;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CellValue {
    #[default]
    Text,
    Number,
    Error,
    Missing,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct CellInfo {
    value: CellValue,
    formula: bool,
}

pub struct ImportTable {
    pub headers: Vec<String>,
    pub rows: Vec<Result<Vec<String>, String>>,
    first_record: usize,
    cell_info: BTreeMap<(usize, usize), CellInfo>,
}

/// The review worker holds one opened workbook while the user changes sheets.
pub struct OrderFile {
    path: std::path::PathBuf,
    workbook: Option<workbook::Workbook>,
    pub sheets: Vec<String>,
}

impl OrderFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let workbook = if path
            .extension()
            .is_none_or(|ext| ext.eq_ignore_ascii_case("csv"))
        {
            None
        } else {
            Some(workbook::open(path)?)
        };
        let sheets = workbook
            .as_ref()
            .map(|b| b.names())
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            path: path.to_owned(),
            workbook,
            sheets,
        })
    }
    pub fn sheet_index(&self, sheet: Option<&str>) -> Result<usize, String> {
        let index = match sheet {
            Some(_) if self.sheets.is_empty() => {
                return Err("CSV files have no worksheets. Omit the sheet name.".into());
            }
            Some(name) => self.sheets.iter().position(|n| n == name).ok_or_else(|| {
                format!(
                    "Sheet {name:?} does not exist. Choose one of: {}.",
                    self.sheets.join(", ")
                )
            })?,
            None => 0,
        };
        Ok(index)
    }
    pub fn read_sheet(&mut self, index: usize) -> Result<ImportTable, String> {
        match &mut self.workbook {
            Some(book) => book.table(self.sheets.get(index).ok_or("Sheet does not exist.")?),
            None => ImportTable::read(&self.path, None),
        }
    }
}

#[cfg(test)]
fn workbook_sheets(path: &Path) -> Result<Vec<String>, String> {
    Ok(OrderFile::open(path)?.sheets)
}

fn workbook_cell(cell: &Data) -> String {
    if let Data::DateTime(stamp) = cell
        && !stamp.is_duration()
    {
        let (year, month, day, hour, minute, second, millis) = stamp.to_ymd_hms_milli();
        let date = format!("{year:04}-{month:02}-{day:02}");
        let mut time = format!("{hour:02}:{minute:02}:{second:02}");
        if millis != 0 {
            time.push_str(&format!(".{millis:03}"));
        }
        if stamp.as_f64() < 1.0 {
            return time;
        }
        if (hour, minute, second, millis) == (0, 0, 0, 0) {
            return date;
        }
        return format!("{date} {time}");
    }
    cell.to_string()
}

fn unescape_csv(value: &str) -> String {
    value
        .strip_prefix('\'')
        .filter(|rest| super::needs_csv_quote(rest.trim_start_matches('\'')))
        .unwrap_or(value)
        .to_owned()
}

impl ImportTable {
    pub fn read(path: &Path, sheet: Option<&str>) -> Result<Self, String> {
        if let Some(sheet) = sheet {
            return workbook::open(path)?.table(sheet);
        }
        let bytes = std::fs::File::open(path)
            .and_then(|file| {
                crate::dirs::read_bounded(
                    file,
                    crate::units::ORDER_CSV_BYTES,
                    crate::diag!("order.import.problem.size"),
                )
            })
            .map_err(|e| e.to_string())?;
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::Headers)
            .from_reader(bytes.as_slice());
        let record = reader.headers().map_err(|e| e.to_string())?;
        if record.len() > ORDER_COLUMNS {
            return Err(crate::diag!(
                "order.import.problem.columns",
                limit = ORDER_COLUMNS
            ));
        }
        if record.iter().any(|h| h.len() > ORDER_HEADER_BYTES) {
            return Err(crate::diag!(
                "order.import.problem.header",
                limit = ORDER_HEADER_BYTES
            ));
        }
        let headers = record.iter().map(unescape_csv).collect();
        let rows = reader
            .records()
            .take(ORDER_ROWS + 1)
            .map(|r| {
                let record = r.map_err(|e| e.to_string())?;
                if record.iter().any(|v| v.len() > ORDER_CELL_BYTES) {
                    return Err(crate::diag!(
                        "order.import.problem.cell",
                        limit = ORDER_CELL_BYTES
                    ));
                }
                Ok(record.iter().map(unescape_csv).collect())
            })
            .collect();
        Ok(Self {
            headers,
            rows,
            first_record: 2,
            cell_info: BTreeMap::new(),
        })
    }

    pub fn default_mapping(&self) -> Vec<String> {
        self.headers
            .iter()
            .map(|h| {
                let h = h.trim();
                COLUMNS
                    .iter()
                    .find(|k| k.eq_ignore_ascii_case(h))
                    .map_or(h, |k| *k)
                    .to_owned()
            })
            .collect()
    }

    pub fn mapped_columns(
        &self,
        mapping: &BTreeMap<String, Option<String>>,
    ) -> Result<Vec<String>, String> {
        let mut destinations = self.default_mapping();
        for (source, target) in mapping {
            let mut matches = self
                .headers
                .iter()
                .enumerate()
                .filter(|(_, h)| *h == source);
            let (i, _) = matches
                .next()
                .ok_or_else(|| format!("Missing source column {source:?}."))?;
            if matches.next().is_some() {
                return Err(format!("Ambiguous source column {source:?}."));
            }
            destinations[i] = target.clone().unwrap_or_default();
        }
        Ok(destinations)
    }

    pub fn preview(&self, mappings: &[String], existing: usize) -> Result<CsvPreview, String> {
        if mappings.len() != self.headers.len() {
            return Err(crate::diag!("order.import.problem.dest").into());
        }
        let mut used = BTreeSet::new();
        for key in mappings.iter().filter(|key| !key.is_empty()) {
            if !used.insert(key.as_str()) {
                return Err(crate::diag!(
                    "order.import.problem.duplicate",
                    field = format_args!("{key:?}")
                ));
            }
            if !COLUMNS.contains(&key.as_str()) {
                crate::fields::validate_name(key)?;
            }
        }
        if !used.contains("name") {
            return Err(crate::diag!("order.import.problem.need_name").into());
        }
        let mut result = CsvPreview {
            columns: mappings.to_vec(),
            variants: Vec::new(),
            errors: Vec::new(),
            records: self.rows.len(),
            formulas: Vec::new(),
            numeric_text: Vec::new(),
        };
        if self.rows.is_empty() {
            result
                .errors
                .push(crate::diag!("order.import.problem.empty").into());
        }
        if existing.saturating_add(self.rows.len()) > crate::units::MAX_VARIANTS {
            result
                .errors
                .push(crate::diag!("order.import.problem.variants").into());
        }
        for (i, row) in self.rows.iter().enumerate() {
            let mut invalid = false;
            if let Ok(cells) = row {
                for (&(_, col), info) in self.cell_info.range((i, 0)..=(i, usize::MAX)) {
                    let field = &mappings[col];
                    if field.is_empty() {
                        continue;
                    }
                    let location = format!(
                        "Order record {}, column {}",
                        self.first_record + i,
                        self.headers[col]
                    );
                    if info.formula {
                        result.formulas.push(FormulaCell {
                            row: self.first_record + i,
                            column: self.headers[col].clone(),
                        });
                    }
                    match info.value {
                        CellValue::Missing if info.formula => {
                            result.errors.push(format!("{location}: formula has no cached value. Recalculate and save the workbook."));
                            invalid = true;
                        }
                        CellValue::Error => {
                            result
                                .errors
                                .push(format!("{location}: spreadsheet error {}.", cells[col]));
                            invalid = true;
                        }
                        CellValue::Number
                            if !matches!(field.as_str(), "quantity" | "stock" | "ribbon") =>
                        {
                            result
                                .numeric_text
                                .push(format!("{location} → {field}: {}", cells[col]));
                        }
                        _ => {}
                    }
                }
            }
            if invalid {
                continue;
            }
            match row
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|r| parse(mappings, r))
            {
                Ok(v) => result.variants.push(v),
                Err(e) => result.errors.push(crate::diag!(
                    "order.import.problem.record",
                    row = self.first_record + i,
                    error = e
                )),
            }
        }
        Ok(result)
    }
}

fn parse(mappings: &[String], row: &[String]) -> Result<Variant, String> {
    let mut v = Variant {
        calibration: None,
        id: 0,
        name: String::new(),
        detail: String::new(),
        fields: BTreeMap::new(),
        counter: Default::default(),
        stock: Stock::Gold,
        stock_product: None,
        ribbon: Ribbon::Black,
        quantity: 1,
    };
    for (key, value) in mappings.iter().zip(row) {
        match key.as_str() {
            "" => {}
            "name" => v.name.clone_from(value),
            "detail" => v.detail.clone_from(value),
            "quantity" => {
                v.quantity = value
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|q| crate::units::QUANTITY.contains(q))
                    .ok_or(crate::diag!("validation.quantity"))?
            }
            "stock" => {
                v.stock = if value.trim().is_empty() {
                    Stock::Gold
                } else {
                    Stock::from_name(value).ok_or_else(|| {
                        crate::diag!(
                            "order.import.problem.stock",
                            value = format_args!("{value:?}")
                        )
                    })?
                };
            }
            "ribbon" => {
                v.ribbon = if value.trim().is_empty() {
                    Ribbon::Black
                } else {
                    Ribbon::from_name(value).ok_or_else(|| {
                        let colours = Ribbon::ALL.map(Ribbon::name).join(", ");
                        crate::diag!(
                            "order.import.problem.ribbon",
                            value = format_args!("{value:?}"),
                            colours = colours
                        )
                    })?
                };
            }
            _ => {
                v.fields.insert(key.to_owned(), value.to_owned());
            }
        }
    }
    crate::model::validate_text(
        crate::diag!("order.field.name"),
        &v.name,
        Some(crate::k!("order.import.problem.name_empty")),
    )?;
    crate::model::validate_text(crate::diag!("order.field.detail"), &v.detail, None)?;
    crate::fields::validate_fields(&v.fields)?;
    Ok(v)
}

/// A mapped workbook cell whose formula's saved result was read: its spreadsheet row and
/// column header.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FormulaCell {
    pub row: usize,
    pub column: String,
}

pub struct CsvPreview {
    pub columns: Vec<String>,
    pub variants: Vec<Variant>,
    pub errors: Vec<String>,
    pub records: usize,
    pub formulas: Vec<FormulaCell>,
    pub numeric_text: Vec<String>,
}

#[cfg(test)]
pub(super) fn preview_csv(path: &Path, existing_count: usize) -> Result<CsvPreview, String> {
    let table = ImportTable::read(path, None)?;
    table.preview(&table.default_mapping(), existing_count)
}

pub fn apply_import(
    project: &mut Project,
    preview: CsvPreview,
    replace: bool,
) -> Result<usize, String> {
    if !preview.errors.is_empty() {
        return Err(preview.errors.join("\n"));
    }
    let count = preview.variants.len();
    let mut next = project.clone();
    if replace {
        if next
            .approvals
            .iter()
            .any(|a| a.numbered.is_some() && next.variants.iter().any(|v| v.id == a.variant_id))
        {
            return Err(crate::diag!("order.import.problem.replace").into());
        }
        next.variants = preview.variants;
    } else {
        next.variants.extend(preview.variants);
    }
    next.assign_variant_ids()?;
    next.validate()?;
    *project = next;
    Ok(count)
}

#[cfg(test)]
pub(super) fn append_csv(project: &mut Project, preview: CsvPreview) -> Result<usize, String> {
    apply_import(project, preview, false)
}

pub fn import_mapped_csv(
    project: &mut Project,
    path: &Path,
    mapping: &BTreeMap<String, Option<String>>,
    replace: bool,
) -> Result<usize, String> {
    apply_mappings(project, ImportTable::read(path, None)?, mapping, replace)
}

fn apply_mappings(
    project: &mut Project,
    table: ImportTable,
    mapping: &BTreeMap<String, Option<String>>,
    replace: bool,
) -> Result<usize, String> {
    let destinations = table.mapped_columns(mapping)?;
    let preview = table.preview(
        &destinations,
        if replace { 0 } else { project.variants.len() },
    )?;
    apply_import(project, preview, replace)
}

pub fn import_csv(project: &mut Project, path: &Path) -> Result<usize, String> {
    import_mapped_csv(project, path, &BTreeMap::new(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheet_dates_use_the_workbook_epoch() {
        use calamine::{ExcelDateTime, ExcelDateTimeType};
        for (serial, epoch, expected) in [
            (1.0, true, "1904-01-02"),
            (45943.5, false, "2025-10-13 12:00:00"),
            (0.5, false, "12:00:00"),
        ] {
            let cell = Data::DateTime(ExcelDateTime::new(
                serial,
                ExcelDateTimeType::DateTime,
                epoch,
            ));
            assert_eq!(workbook_cell(&cell), expected);
        }
    }

    #[test]
    fn workbook_sheet_choice_uses_the_same_preview_as_csv() {
        for ext in ["ods", "xlsx"] {
            let path = Path::new("tests/fixtures").join(format!("order-sheets.{ext}"));
            assert_eq!(workbook_sheets(&path).unwrap(), ["Notes", "Labels"]);
            let table = ImportTable::read(&path, Some("Labels")).unwrap();
            let preview = table.preview(&table.default_mapping(), 0).unwrap();
            assert!(preview.errors.is_empty(), "{:?}", preview.errors);
            let v = &preview.variants[0];
            assert_eq!(
                (&*v.name, v.quantity, v.fields["Batch"].as_str()),
                ("Cardamom", 2, "B117")
            );
        }
    }

    #[test]
    fn workbook_error_in_a_mapped_column_blocks_the_row() {
        let table = ImportTable::read(Path::new("tests/fixtures/order-sheets.xlsx"), Some("Notes"))
            .unwrap();
        let result = table.preview(&["name".into(), "detail".into()], 0).unwrap();
        assert!(result.variants.is_empty());
        assert_eq!(
            result.errors,
            ["Order record 2, column formula: spreadsheet error #DIV/0!."]
        );
        assert!(
            table
                .preview(&["name".into(), String::new()], 0)
                .unwrap()
                .errors
                .is_empty()
        );
    }

    #[test]
    fn mapped_replacement_preserves_approval_and_exports_custom_fields() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.csv");
        std::fs::write(
            &path,
            "Product,Order count,Batch,Notes\nCardamom,12,\"jar, 04\",discard\n",
        )
        .unwrap();
        let mapping = BTreeMap::from([
            ("Product".into(), Some("name".into())),
            ("Order count".into(), Some("quantity".into())),
            ("Notes".into(), None),
        ]);
        let mut p = Project::demo();
        p.approve(0).unwrap();
        let frozen = serde_json::to_value(&p.approvals).unwrap();
        import_mapped_csv(&mut p, &path, &mapping, true).unwrap();
        assert_eq!(p.variants.len(), 1);
        assert_eq!(p.variants[0].quantity, 12);
        assert_eq!(
            p.variants[0].fields,
            BTreeMap::from([("Batch".into(), "jar, 04".into())])
        );
        assert_eq!(serde_json::to_value(&p.approvals).unwrap(), frozen);
        assert_eq!(p.variant_of(&p.approvals[0]), None);
        let out = temp.path().join("export.csv");
        crate::batch::export_csv(&p, &out).unwrap();
        let imported = preview_csv(&out, 0).unwrap();
        assert!(imported.errors.is_empty());
        assert_eq!(imported.variants[0].fields, p.variants[0].fields);
        assert_eq!(imported.variants[0].quantity, 12);
    }
}
