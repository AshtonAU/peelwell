//! Optional foreground extraction from a retained picture. Only verified weights enter the runtime.
use crate::{ImageSource, dirs};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tract_onnx::prelude::*;

const URL: &str = "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx";
const BYTES: u64 = 4_574_861;
const DIGEST: &str = "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8";
const SIDE: usize = 320;

pub fn path() -> Result<PathBuf, String> {
    dirs::data_dir()
        .map(|p| p.join("u2netp.onnx"))
        .ok_or_else(|| "No user data folder available.".into())
}

#[derive(Debug)]
pub enum BackgroundError {
    Checksum,
    Other(String),
}

impl From<String> for BackgroundError {
    fn from(detail: String) -> Self {
        Self::Other(detail)
    }
}

impl From<&str> for BackgroundError {
    fn from(detail: &str) -> Self {
        Self::Other(detail.into())
    }
}

impl From<BackgroundError> for String {
    fn from(error: BackgroundError) -> Self {
        match error {
            BackgroundError::Checksum => {
                "Checksum mismatch. Download the background remover again.".into()
            }
            BackgroundError::Other(detail) => detail,
        }
    }
}

fn checked_weights(file: &Path) -> Result<Vec<u8>, BackgroundError> {
    let buf = std::fs::File::open(file)
        .and_then(|f| {
            dirs::read_bounded(f, BYTES as usize, "Weight file exceeds its expected size.")
        })
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => BackgroundError::from(
                "The background remover is not installed. Download it in Settings.",
            ),
            std::io::ErrorKind::InvalidData => BackgroundError::Checksum,
            _ => BackgroundError::Other(format!("Cannot read the background remover: {e}")),
        })?;
    if buf.len() as u64 != BYTES || format!("{:x}", Sha256::digest(&buf)) != DIGEST {
        return Err(BackgroundError::Checksum);
    }
    Ok(buf)
}

pub fn download(cancel: &AtomicBool, progress: impl Fn(u8)) -> Result<(), BackgroundError> {
    let dest = path()?;
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file = scratch.path().join("weights");
    let mut child = Command::new("curl")
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "15",
            "--max-time",
            "180",
            "--max-filesize",
            &BYTES.to_string(),
            "--output",
        ])
        .arg(&file)
        .arg(URL)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot start curl for the HTTPS download: {e}"))?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            child.wait().map_err(|e| e.to_string())?;
            return Err("Download cancelled.".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            match status.code() {
                Some(0) => break,
                Some(5..=7 | 28) => {
                    return Err(
                        "Offline or unreachable. Check the connection and try again.".into(),
                    );
                }
                _ => return Err(format!("Download failed ({status}). Try again.").into()),
            }
        }
        if let Ok(meta) = file.metadata() {
            progress((meta.len().min(BYTES) * 99 / BYTES) as u8);
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let weights = checked_weights(&file)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Download cancelled.".into());
    }
    std::fs::create_dir_all(dest.parent().expect("file in data directory"))
        .map_err(|e| e.to_string())?;
    dirs::atomic_write(&dest, &weights)
        .map_err(|e| format!("Cannot save the background remover: {e}").into())
}

pub fn foreground(
    source: &ImageSource,
    cancel: &AtomicBool,
    progress: impl Fn(u8),
) -> Result<Vec<u8>, BackgroundError> {
    let weights = checked_weights(&path()?)?;
    infer_mask(source, &weights, cancel, progress).map_err(Into::into)
}

fn infer_mask(
    source: &ImageSource,
    weights: &[u8],
    cancel: &AtomicBool,
    progress: impl Fn(u8),
) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Background removal cancelled.".into());
    }
    let original = image::GrayImage::from_raw(source.width, source.height, source.pixels()?)
        .ok_or("Invalid picture dimensions.")?;
    let small = image::imageops::resize(
        &original,
        SIDE as u32,
        SIDE as u32,
        image::imageops::FilterType::Triangle,
    );
    let peak = f32::from(small.as_raw().iter().copied().max().unwrap_or(255).max(1));
    let means = [0.485, 0.456, 0.406];
    let deviations = [0.229, 0.224, 0.225];
    let input = tract_ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, c, y, x)| {
        (f32::from(small[(x as u32, y as u32)][0]) / peak - means[c]) / deviations[c]
    })
    .into_tensor();
    let infer =
        || -> TractResult<Vec<u8>> {
            let mut graph = tract_onnx::onnx()
                .model_for_read(&mut std::io::Cursor::new(weights))?
                .with_input_fact(0, f32::fact([1, 3, SIDE, SIDE]).into())?;
            let fused = graph.output_outlets()?[0];
            graph.select_output_outlets(&[fused])?;
            let plan = graph.into_optimized()?.into_runnable()?;
            let count = plan.order_without_consts().len().max(1);
            let mut done = 0;
            let outputs = tract_onnx::tract_core::plan::SimpleState::new(&plan)?
                .run_plan_with_eval(tvec!(input.into()), |session, state, node, inputs| {
                    tract_onnx::tract_core::internal::ensure!(
                        !cancel.load(Ordering::Relaxed),
                        "Background removal cancelled."
                    );
                    let result = tract_onnx::tract_core::plan::eval(session, state, node, inputs)?;
                    done += 1;
                    progress((10 + 85 * done / count) as u8);
                    Ok::<_, TractError>(result)
                })?;
            let plane = outputs[0].try_as_plain_ram()?.as_slice::<f32>()?;
            tract_onnx::tract_core::internal::ensure!(
                plane.len() == SIDE * SIDE && plane.iter().all(|v| v.is_finite()),
                "Invalid foreground mask."
            );
            let min = plane.iter().copied().fold(f32::INFINITY, f32::min);
            let max = plane.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            Ok(plane
                .iter()
                .map(|v| {
                    if max - min > f32::EPSILON {
                        (255. * (v - min) / (max - min)).round() as u8
                    } else {
                        (255. * v.clamp(0., 1.)).round() as u8
                    }
                })
                .collect())
        };
    progress(2);
    let prediction = infer().map_err(|e| format!("{e:#}"))?;
    let prediction = image::GrayImage::from_raw(SIDE as u32, SIDE as u32, prediction)
        .ok_or("Invalid foreground mask.")?;
    let mask = image::imageops::resize(
        &prediction,
        source.width,
        source.height,
        image::imageops::FilterType::Triangle,
    );
    crate::image_prep::encode_grey(source.width, source.height, &mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_weights_do_not_reach_inference() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"broken download").unwrap();
        assert!(matches!(
            checked_weights(file.path()),
            Err(BackgroundError::Checksum)
        ));
    }

    #[test]
    fn inference_resizes_confidence_to_the_original_picture() {
        // Size-driven half-pixel resizes exercise the same operator as the downloaded weights.
        let graph = include_bytes!("../tests/fixtures/mean-channel.onnx");
        let mut source = ImageSource::from_rgba(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
        let cancel = AtomicBool::new(false);
        source.mask_png = infer_mask(&source, graph, &cancel, |_| {}).unwrap().into();
        source.adjust.invert = true;
        assert_eq!(source.dots(2, 1).unwrap().bits.as_ref(), [0x40]);
        cancel.store(true, Ordering::Relaxed);
        assert!(
            infer_mask(&source, graph, &cancel, |_| {})
                .unwrap_err()
                .contains("cancelled")
        );
    }
}
