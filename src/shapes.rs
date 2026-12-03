//! Options for outlined and filled artwork. Endpoints are relative to the layer box,
//! so resizing or changing printer resolution keeps the line attached to its corners.
use serde::{Deserialize, Serialize};

pub const SHAPES: &[&str] = &[
    "rect",
    "ellipse",
    "line",
    "rounded_rect",
    "triangle",
    "polygon",
    "arrow",
];

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokePattern {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl StrokePattern {
    pub fn name(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
            Self::Dotted => "dotted",
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeOptions {
    /// None uses one sixth of the shorter side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    /// None draws a hexagon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sides: Option<u8>,
    #[serde(skip_serializing_if = "is_solid")]
    pub pattern: StrokePattern,
    /// Start x/y, end x/y as fractions from the top left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoints: Option<[f32; 4]>,
}

fn is_solid(pattern: &StrokePattern) -> bool {
    *pattern == StrokePattern::Solid
}
impl ShapeOptions {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn validate(&self, shape: &str) -> Result<(), String> {
        if self.radius.is_some_and(|r| {
            shape != "rounded_rect" || !crate::layer_limits::SHAPE_STROKE.contains(&r)
        }) {
            return Err(
                "Corner radius belongs to a rounded rectangle and must be 0–8192 dots.".into(),
            );
        }
        if self
            .sides
            .is_some_and(|n| shape != "polygon" || !crate::layer_limits::POLYGON_SIDES.contains(&n))
        {
            return Err("A regular polygon has 3–32 sides.".into());
        }
        if self.endpoints.is_some_and(|p| {
            !matches!(shape, "line" | "arrow")
                || p.iter().any(|v| !(0.0..=1.0).contains(v))
                || p[..2] == p[2..]
        }) {
            return Err(
                "Line and arrow endpoints must be distinct points inside their box (0–1).".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::LayerKind;
    #[test]
    fn old_shape_representation_is_unchanged() {
        for shape in ["rect", "ellipse", "line"] {
            let original =
                serde_json::json!({"type":"shape","shape":shape,"filled":false,"stroke":2.0});
            let kind: LayerKind = serde_json::from_value(original.clone()).unwrap();
            assert_eq!(kind, LayerKind::shape(shape, 2.));
            assert_eq!(serde_json::to_value(kind).unwrap(), original);
        }
    }

    #[test]
    fn old_shape_masks_keep_their_exact_dots() {
        let mut doc = crate::Project::demo();
        doc.master.imported = Some(Vec::new());
        for (shape, rows) in [
            ("rect", ["#####", "#...#", "#...#", "#...#", "#####"]),
            ("ellipse", [".###.", "#...#", "#...#", "#...#", ".###."]),
            ("line", [".....", ".....", "#####", ".....", "....."]),
        ] {
            let saved = serde_json::json!({"name":"Mark","x":2,"y":3,"width":5,"height":5,"rotation":0,"kind":{"type":"shape","shape":shape,"filled":false,"stroke":1}});
            doc.master.layers = vec![serde_json::from_value(saved).unwrap()];
            let mask = doc.render(0).unwrap();
            for (y, row) in rows.iter().enumerate() {
                for (x, ch) in row.bytes().enumerate() {
                    assert_eq!(
                        mask.ink(2 + x as u32, 3 + y as u32),
                        ch == b'#',
                        "{shape} at ({x}, {y})"
                    );
                }
            }
        }
    }
}
