//! Shape controls in the Design inspector.
use crate::layer_view::measure_field;
use crate::ui::Studio;
use crate::ui_theme::pal;
use crate::ui_widgets::{Segment, segmented};
use peelwell::{Layer, LayerKind, shapes::StrokePattern};
use rune::{El, col};

pub fn new_kind(name: &str) -> Option<LayerKind> {
    let shape = match name {
        "Rectangle" => "rect",
        "Rounded rectangle" => "rounded_rect",
        "Ellipse" => "ellipse",
        "Triangle" => "triangle",
        "Polygon" => "polygon",
        "Line" => "line",
        "Arrow" => "arrow",
        other if peelwell::shapes::SHAPES.contains(&other) => other,
        _ => return None,
    };
    Some(LayerKind::shape(shape, 2.))
}

fn change(s: &mut Studio, index: usize, apply: impl FnOnce(&mut Layer)) {
    let Some(layer) = s.project.master.layers.get_mut(index) else {
        return;
    };
    if layer.locked {
        return;
    }
    apply(layer);
    s.finish_canvas_edit();
}

/// A shape's stepped measures, each shown in the inspector as a field in the chosen length
/// unit (or as a count, for sides). Line ends are measured from the layer's top-left corner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Measure {
    Stroke,
    Radius,
    Sides,
    Endpoint(usize),
}

const DEFAULT_ENDS: [f32; 4] = [0., 0.5, 1., 0.5];

/// Dots per shown unit: per millimetre or per inch.
fn per_unit(dpi: f32) -> f32 {
    if crate::settings::inches() {
        dpi
    } else {
        peelwell::units::fractional_dots(1., dpi)
    }
}

impl Measure {
    /// The measure in dots, or the count of sides.
    fn dots(self, layer: &Layer) -> f32 {
        let LayerKind::Shape {
            stroke, options, ..
        } = &layer.kind
        else {
            return 0.;
        };
        match self {
            Self::Stroke => *stroke,
            Self::Radius => options.radius.unwrap_or(layer.width.min(layer.height) / 6.),
            Self::Sides => f32::from(options.sides.unwrap_or(6)),
            Self::Endpoint(i) => {
                let span = if i % 2 == 0 {
                    layer.width
                } else {
                    layer.height
                };
                options.endpoints.unwrap_or(DEFAULT_ENDS)[i] * span
            }
        }
    }

    /// The value as the field shows it.
    pub(crate) fn shown(self, layer: &Layer, dpi: f32) -> String {
        match self {
            Self::Sides => format!("{:.0}", self.dots(layer)),
            _ => crate::settings::fmt_len(peelwell::units::fractional_mm(self.dots(layer), dpi)),
        }
    }

    /// The key its − and + buttons are named from.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Stroke => "stroke",
            Self::Radius => "radius",
            Self::Sides => "sides",
            Self::Endpoint(0) => "start-x",
            Self::Endpoint(1) => "start-y",
            Self::Endpoint(2) => "end-x",
            Self::Endpoint(_) => "end-y",
        }
    }

    /// One − or + step, in the field's own units.
    pub(crate) fn step(self) -> f32 {
        match (self, crate::settings::inches()) {
            (Self::Sides, _) => 1.,
            (Self::Endpoint(_), false) => 0.5,
            (_, false) => 0.1,
            (_, true) => 0.01,
        }
    }

    /// Sets the measure from `value` in the field's units, kept within what the shape allows.
    pub(crate) fn set(self, layer: &mut Layer, value: f32, dpi: f32) -> Result<(), String> {
        if !value.is_finite() {
            return Err(t!("shape.error.not_a_number").into());
        }
        let (width, height) = (layer.width, layer.height);
        let LayerKind::Shape {
            stroke, options, ..
        } = &mut layer.kind
        else {
            return Ok(());
        };
        let dots = value * per_unit(dpi);
        match self {
            Self::Stroke => {
                *stroke = dots.clamp(
                    1., // A visible inspector stroke is at least one print dot.
                    *peelwell::layer_limits::SHAPE_STROKE.end(),
                )
            }
            Self::Radius => options.radius = Some(dots.clamp(0., width.min(height) / 2.)),
            Self::Sides => {
                options.sides = Some(value.round().clamp(
                    f32::from(*peelwell::layer_limits::POLYGON_SIDES.start()),
                    f32::from(*peelwell::layer_limits::POLYGON_SIDES.end()),
                ) as u8)
            }
            Self::Endpoint(i) => {
                let span = if i % 2 == 0 { width } else { height };
                let mut ends = options.endpoints.unwrap_or(DEFAULT_ENDS);
                ends[i] = (dots / span.max(1.)).clamp(0., 1.);
                if ends[..2] == ends[2..] {
                    return Err(t!("shape.error.same_ends").into());
                }
                options.endpoints = Some(ends);
            }
        }
        Ok(())
    }
}

pub fn properties(s: &Studio, index: usize) -> El {
    let p = pal();
    let layer = &s.project.master.layers[index];
    let LayerKind::Shape {
        shape,
        filled,
        options,
        ..
    } = &layer.kind
    else {
        return col();
    };
    let unit = crate::ui::unit();
    let mut controls = col()
        .key("shape-properties")
        .w_full()
        .gap(12.)
        .child(measure_field(
            s,
            Measure::Stroke,
            &format!("{} · {unit}", t!("shape.stroke")),
        ));
    let patterns = [
        StrokePattern::Solid,
        StrokePattern::Dashed,
        StrokePattern::Dotted,
    ]
    .into_iter()
    .zip([
        t!("shape.pattern.solid"),
        t!("shape.pattern.dashed"),
        t!("shape.pattern.dotted"),
    ])
    .map(|(pattern, label)| Segment {
        key: pattern.name(),
        label: label.into(),
        selected: options.pattern == pattern,
        on: Box::new(move |s| {
            change(s, index, |l| {
                if let LayerKind::Shape { options, .. } = &mut l.kind {
                    options.pattern = pattern;
                }
            })
        }),
    })
    .collect();
    controls = controls.child(segmented(
        p,
        "pattern",
        t!("shape.pattern.label"),
        "radio",
        patterns,
    ));
    if matches!(shape.as_str(), "line" | "arrow") {
        let end = |i: usize, label: &str| measure_field(s, Measure::Endpoint(i), label);
        controls = controls
            .child(crate::layer_view::pair(
                end(0, &format!("{} · {unit}", t!("shape.start_x"))),
                end(1, &format!("{} · {unit}", t!("shape.start_y"))),
            ))
            .child(crate::layer_view::pair(
                end(2, &format!("{} · {unit}", t!("shape.end_x"))),
                end(3, &format!("{} · {unit}", t!("shape.end_y"))),
            ));
    } else {
        controls = controls.child(crate::ui_widgets::toggle_button(
            p,
            "fill",
            t!("shape.fill"),
            *filled,
            !layer.locked,
            move |s, _| {
                change(s, index, |l| {
                    if let LayerKind::Shape { filled, .. } = &mut l.kind {
                        *filled = !*filled;
                    }
                })
            },
        ));
        if shape == "rounded_rect" {
            controls = controls.child(measure_field(
                s,
                Measure::Radius,
                &format!("{} · {unit}", t!("shape.corner_radius")),
            ));
        }
        if shape == "polygon" {
            controls = controls.child(measure_field(s, Measure::Sides, t!("shape.sides")));
        }
    }
    controls
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> Layer {
        Layer {
            name: "Line".into(),
            x: 0.,
            y: 0.,
            // 20 × 10 mm at 300 dpi.
            width: 236.22,
            height: 118.11,
            rotation: 0.,
            locked: false,
            hidden: false,
            group: None,
            kind: LayerKind::shape("line", 2.),
        }
    }

    #[test]
    fn line_ends_read_and_set_in_millimetres_from_the_box_corner() {
        let mut l = line();
        assert_eq!(Measure::Endpoint(0).shown(&l, 300.), "0");
        assert_eq!(Measure::Endpoint(1).shown(&l, 300.), "5");
        assert_eq!(Measure::Endpoint(2).shown(&l, 300.), "20");
        Measure::Endpoint(2).set(&mut l, 12.5, 300.).unwrap();
        assert_eq!(Measure::Endpoint(2).shown(&l, 300.), "12.5");
        // Past the box, an end stays on its edge.
        Measure::Endpoint(1).set(&mut l, 40., 300.).unwrap();
        assert_eq!(Measure::Endpoint(1).shown(&l, 300.), "10");
    }

    #[test]
    fn a_line_cannot_end_where_it_starts() {
        let mut l = line();
        let before = l.clone();
        // The end moves onto the start, at the left edge halfway down.
        assert!(Measure::Endpoint(2).set(&mut l, 0., 300.).is_err());
        assert_eq!(
            l.kind, before.kind,
            "a refused end leaves the line as it was"
        );
    }

    #[test]
    fn strokes_and_sides_stay_within_what_the_shape_allows() {
        let mut l = line();
        Measure::Stroke.set(&mut l, 0., 300.).unwrap();
        assert!(matches!(l.kind, LayerKind::Shape { stroke, .. } if stroke == 1.));
        Measure::Stroke.set(&mut l, 0.5, 300.).unwrap();
        assert_eq!(Measure::Stroke.shown(&l, 300.), "0.5");
        Measure::Sides.set(&mut l, 99., 300.).unwrap();
        assert_eq!(Measure::Sides.shown(&l, 300.), "32");
        assert!(Measure::Stroke.set(&mut l, f32::NAN, 300.).is_err());
    }
}
