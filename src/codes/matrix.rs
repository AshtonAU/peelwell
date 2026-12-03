//! Two-dimensional stacked and matrix codes other than QR: Data Matrix and PDF417.
use super::Footprint;
use crate::Mask;

/// Modules of a 2D symbol, row by row, without its quiet zone.
struct Grid {
    width: usize,
    height: usize,
    cells: Vec<bool>,
}

/// Draws a grid at the largest whole number of dots per module that fits, centred, with
/// `quiet` modules of quiet zone. `row_height` modules make one grid row tall (PDF417 rows
/// are three modules high).
fn draw(
    grid: &Grid,
    quiet: u32,
    row_height: u32,
    width: u32,
    height: u32,
    name: &str,
) -> Result<(Mask, Footprint), String> {
    let full_w = grid.width as u32 + 2 * quiet;
    let full_h = grid.height as u32 * row_height + 2 * quiet;
    let scale = (width / full_w).min(height / full_h);
    if scale == 0 {
        return Err(format!(
            "This {name} needs at least {full_w} × {full_h} printer dots, including its quiet zone."
        ));
    }
    let x0 = (width - full_w * scale) / 2 + quiet * scale;
    let y0 = (height - full_h * scale) / 2 + quiet * scale;
    let mut mask = Mask::blank(width, height);
    for y in 0..grid.height {
        let mut x = 0;
        while x < grid.width {
            if !grid.cells[y * grid.width + x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < grid.width && grid.cells[y * grid.width + x] {
                x += 1;
            }
            mask.rect(
                (x0 + start as u32 * scale) as i32,
                (y0 + y as u32 * row_height * scale) as i32,
                ((x - start) as u32 * scale) as i32,
                (row_height * scale) as i32,
                true,
            );
        }
    }
    Ok((
        mask,
        Footprint {
            module: scale,
            symbol: [
                x0,
                y0,
                grid.width as u32 * scale,
                grid.height as u32 * row_height * scale,
            ],
            quiet: [quiet; 4],
        },
    ))
}

pub(super) fn aztec_modules(value: &str) -> Result<rxing::common::BitMatrix, String> {
    use rxing::{BarcodeFormat, EncodeHints, Writer, aztec::AztecWriter};
    if value.len() > 8000 {
        return Err("The text is too long for an Aztec code.".into());
    }
    let hints = EncodeHints {
        CharacterSet: (!value.is_ascii()).then(|| "UTF-8".to_owned()),
        ..Default::default()
    };
    AztecWriter
        .encode_with_hints(value, &BarcodeFormat::AZTEC, 0, 0, &hints)
        .map_err(|e| format!("Aztec code: {e}"))
}

pub(crate) fn aztec(value: &str, width: u32, height: u32) -> Result<Mask, String> {
    let modules = aztec_modules(value)?;
    let side = modules.getWidth();
    let mut cells = Vec::with_capacity((side * side) as usize);
    for y in 0..side {
        for x in 0..side {
            cells.push(modules.get(x, y));
        }
    }
    draw(
        &Grid {
            width: side as usize,
            height: side as usize,
            cells,
        },
        2,
        1,
        width,
        height,
        "Aztec code",
    )
    .map(|(mask, _)| mask)
}

pub(super) fn data_matrix_symbol(
    kind: super::CodeKind,
    value: &str,
    sizes: datamatrix::SymbolList,
) -> Result<(datamatrix::DataMatrix, Option<super::gs1::Elements<'_>>), String> {
    use datamatrix::{DataMatrix, SymbolList};
    let gs1 = kind
        .application_identifiers()
        .then(|| super::gs1::parse(value))
        .transpose()?;
    let code = if let Some(data) = &gs1 {
        DataMatrix::encode_gs1(data.encoded.as_bytes(), sizes)
    } else {
        DataMatrix::encode_str(value, sizes)
            .or_else(|_| DataMatrix::encode(value.as_bytes(), SymbolList::default()))
    }
    .map_err(|_| "The text is too long for a Data Matrix code.".to_string())?;
    Ok((code, gs1))
}

pub(crate) fn data_matrix(
    spec: &super::CodeSpec,
    width: u32,
    height: u32,
) -> Result<(Mask, Footprint), String> {
    let mut sizes = datamatrix::SymbolList::default();
    if width < height * 2 && height < width * 2 {
        sizes = sizes.enforce_square();
    }
    let (code, gs1) = data_matrix_symbol(spec.kind, spec.value, sizes)?;
    let bitmap = code.bitmap();
    let grid = Grid {
        width: bitmap.width(),
        height: bitmap.height(),
        cells: bitmap.bits().to_vec(),
    };
    // The specification asks for one module of quiet zone; two give scanners more room.
    let Some(data) = gs1.filter(|_| spec.readable) else {
        let (mask, mut footprint) = draw(&grid, 2, 1, width, height, "Data Matrix code")?;
        footprint.quiet = [1; 4];
        return Ok((mask, footprint));
    };
    let lines = data.caption_lines(width);
    let line_count = lines.len() as u32;
    let band = super::text_band(1, height).max(12 * line_count);
    if height <= band || height - band < grid.height as u32 + 4 {
        return Err("Make the GS1 DataMatrix taller to fit its readable text.".into());
    }
    let symbol_height = height - band;
    let (mut mask, mut footprint) = draw(&grid, 2, 1, width, symbol_height, "GS1 DataMatrix")?;
    mask.height = height;
    mask.bits.resize((width.div_ceil(8) * height) as usize, 0);
    let step = band / line_count;
    for (i, line) in lines.iter().enumerate() {
        mask.drawing().label_line(
            line,
            spec.family,
            false,
            0,
            (symbol_height + i as u32 * step) as i32,
            width as i32,
            step as i32,
            step as f32,
            "center",
            "center",
            true,
            1,
            spec.renderer,
        )?;
    }
    footprint.quiet = [1; 4];
    Ok((mask, footprint))
}

/// PDF417 error-correction level the specification recommends for this many data codewords.
fn pdf417_level(bytes: usize) -> u32 {
    match bytes {
        0..=40 => 2,
        41..=160 => 3,
        161..=320 => 4,
        _ => 5,
    }
}

pub(super) fn pdf417_symbol(
    value: &str,
    min_cols: u32,
    max_cols: u32,
) -> Option<rxing::pdf417::encoder::PDF417> {
    use rxing::pdf417::encoder::PDF417;
    let mut encoder = PDF417::new();
    encoder.setDimensions(max_cols, min_cols, 90, 3);
    encoder
        .generateBarcodeLogic(value, pdf417_level(value.len()))
        .ok()?;
    Some(encoder)
}

fn pdf417_grid(value: &str, columns: u32) -> Option<Grid> {
    let encoder = pdf417_symbol(value, columns, columns)?;
    // The encoder's matrix lists rows from the bottom up; a mirrored stack doesn't scan.
    let mut rows = encoder.getBarcodeMatrix().as_ref()?.getMatrix();
    rows.reverse();
    let width = rows.first()?.len();
    let cells = rows
        .iter()
        .flat_map(|r| r.iter().map(|&m| m != 0))
        .collect();
    Some(Grid {
        width,
        height: rows.len(),
        cells,
    })
}

pub(crate) fn pdf417(value: &str, width: u32, height: u32) -> Result<Mask, String> {
    // Rows are three modules tall. Try each column count and keep the one that gives the
    // widest modules in this box; ties go to fewer columns, which stacks taller rows.
    const QUIET: u32 = 2;
    let mut best: Option<(u32, Grid)> = None;
    for columns in 1..=30 {
        let Some(grid) = pdf417_grid(value, columns) else {
            continue;
        };
        let scale = (width / (grid.width as u32 + 2 * QUIET))
            .min(height / (grid.height as u32 * 3 + 2 * QUIET));
        if best.as_ref().is_none_or(|(s, _)| scale > *s) {
            best = Some((scale, grid));
        }
    }
    let (_, grid) = best.ok_or("The text is too long for a PDF417 code.")?;
    draw(&grid, QUIET, 3, width, height, "PDF417 code").map(|(mask, _)| mask)
}
