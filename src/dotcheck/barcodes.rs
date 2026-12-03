//! Check the exact symbol grid and its clear margins after all artwork has been placed.
use crate::{CodeKind, Layer, Mask, Master, codes::Footprint, layers::Placement};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CodeWarning {
    QrModule {
        minimum: u32,
    },
    RetailModule {
        minimum: u32,
        target: u32,
        maximum: u32,
    },
    LadderModule {
        minimum: u32,
    },
    QuietZone {
        required_modules: [u32; 4],
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CodeFinding {
    pub layer: usize,
    pub name: String,
    pub code: CodeKind,
    pub module_dots: u32,
    #[serde(flatten)]
    pub warning: CodeWarning,
}

fn quiet_intact(mask: &Mask, layer: &Layer, footprint: &Footprint) -> bool {
    let [left, top, w, h] = footprint.symbol.map(i64::from);
    let [l, t, r, b] = footprint.quiet.map(|v| i64::from(v * footprint.module));
    let place = Placement::of(layer);
    let clear = |x, y| {
        let [x, y] = place
            .to_label([x as f32 + 0.5, y as f32 + 0.5])
            .map(f32::floor);
        x >= 0.
            && y >= 0.
            && x < mask.width as f32
            && y < mask.height as f32
            && !mask.ink(x as u32, y as u32)
    };
    for y in top - t..top + h + b {
        if y < top || y >= top + h {
            if !(left - l..left + w + r).all(|x| clear(x, y)) {
                return false;
            }
        } else if !(left - l..left)
            .chain(left + w..left + w + r)
            .all(|x| clear(x, y))
        {
            return false;
        }
    }
    true
}

pub(super) fn inspect(
    master: &Master,
    mask: &Mask,
    symbols: &[(usize, Footprint, bool)],
) -> Vec<CodeFinding> {
    let mut findings = Vec::new();
    for &(index, footprint, retail) in symbols {
        let layer = &master.layers[index];
        let crate::LayerKind::Code { code, .. } = &layer.kind else {
            continue;
        };
        let module = footprint.module;
        let mut flag = |warning| {
            findings.push(CodeFinding {
                layer: index,
                name: layer.name.clone(),
                code: *code,
                module_dots: module,
                warning,
            })
        };
        if retail {
            // GS1 retail POS uses 0.396–0.990 mm with a 0.495 mm target.
            let pitch = f64::from(master.dpi) / 25.4;
            let minimum = (0.396 * pitch).ceil() as u32;
            let target = (0.495 * pitch).round() as u32;
            let maximum = (0.990 * pitch).floor() as u32;
            if !(minimum..=maximum).contains(&module) {
                flag(CodeWarning::RetailModule {
                    minimum,
                    target,
                    maximum,
                });
            }
        } else if *code == CodeKind::Qr && module < 4 {
            flag(CodeWarning::QrModule { minimum: 4 });
        } else if code.is_linear() && module < 3 {
            let sideways = master
                .printer_model()
                .is_some_and(|m| m.direction.sideways());
            let angle = layer.rotation.rem_euclid(180.);
            if (angle == 90.) != sideways && (angle == 90. || angle == 0.) {
                flag(CodeWarning::LadderModule { minimum: 3 });
            }
        }
        if !quiet_intact(mask, layer, &footprint) {
            flag(CodeWarning::QuietZone {
                required_modules: footprint.quiet,
            });
        }
    }
    findings
}
