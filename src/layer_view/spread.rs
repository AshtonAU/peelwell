//! The loupe compares the same small window before and after the layer edit.
use super::{Choice, Studio, action, choices, pal, ty};
use peelwell::{KnockoutSpread, LayerKind, SpreadDifference};
use rune::{El, Pixels, col, el, row, text};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct PreviewCache {
    last: RefCell<Option<Preview>>,
}

struct Preview {
    stamp: (u64, u64, usize, usize),
    comparison: Result<Comparison, String>,
}

struct Comparison {
    samples: [Pixels; 2],
    size: [u32; 2],
    added: u32,
    clipped: bool,
    lost_island: bool,
    merged: bool,
}

impl Comparison {
    fn new(diff: SpreadDifference) -> Self {
        let (w, h) = (diff.before.width.min(32), diff.before.height.min(24));
        // Centre both loupe windows on the first vanished island when there is one.
        let [left, top, _, bottom] = diff.before.ink_bounds().unwrap_or([0; 4]);
        let [cx, cy] = diff
            .lost_island
            .unwrap_or([left + w / 2, (top + bottom) / 2]);
        let x0 = cx.saturating_sub(w / 2).min(diff.before.width - w);
        let y0 = cy.saturating_sub(h / 2).min(diff.before.height - h);
        let samples = [&diff.before, &diff.after].map(|mask| {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    let c = if mask.ink(x, y) { 255 } else { 0 };
                    rgba.extend([c, c, c, 255]);
                }
            }
            let pixels = Pixels::new();
            pixels.set(w * 3, h * 3, crate::ui::upscale(&rgba, w, h, 3));
            pixels
        });
        Self {
            samples,
            size: [w * 3, h * 3],
            added: diff.added,
            clipped: diff.clipped,
            lost_island: diff.lost_island.is_some(),
            merged: diff.merged,
        }
    }

    fn view(&self) -> El {
        let p = pal();
        let mut samples = row().w_full().gap(16.);
        for (label, pixels) in [t!("spread.before"), t!("spread.after")]
            .into_iter()
            .zip(&self.samples)
        {
            samples = samples.child(
                col()
                    .gap(4.)
                    .child(text(label).font(ty::SMALL).color(p.ink2))
                    .child(
                        el().label(label)
                            .size(self.size[0] as f32, self.size[1] as f32)
                            .pixels(pixels),
                    ),
            );
        }
        let mut section = col()
            .key("spread-difference")
            .w_full()
            .gap(8.)
            .child(samples)
            .child(
                text(t!("spread.change", dots = self.added))
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .wrap(),
            );
        for (warning, message) in [
            (self.clipped, t!("spread.clipped")),
            (self.lost_island, t!("spread.island")),
            (self.merged, t!("spread.merged")),
        ] {
            if warning {
                section = section.child(text(message).font(ty::SMALL).color(p.warn).wrap());
            }
        }
        section
    }
}

fn apply(s: &mut Studio, setting: KnockoutSpread) {
    s.restyle(|kind| {
        if let LayerKind::Text {
            invert: true,
            knockout_spread,
            ..
        } = kind
        {
            *knockout_spread = setting;
        }
    });
}

pub(super) fn controls(s: &Studio, current: KnockoutSpread) -> El {
    let p = pal();
    let choices_list = [
        KnockoutSpread::None,
        KnockoutSpread::X,
        KnockoutSpread::Y,
        KnockoutSpread::Xy,
    ]
    .into_iter()
    .map(|setting| Choice {
        key: format!("spread-{}", setting.column()),
        label: setting.column().into(),
        selected: current == setting,
        on: Box::new(move |s| apply(s, setting)),
    })
    .collect();
    let mut section = col()
        .w_full()
        .gap(8.)
        .child(crate::ui_widgets::overline(
            p,
            "spread-label",
            t!("spread.title"),
        ))
        .child(choices("spread", t!("spread.title"), choices_list));
    if let Some(measurement) = s.design_profile().and_then(|p| p.measurement.as_ref())
        && measurement.spread != current
    {
        let suggestion = measurement.spread;
        section = section.child(action(
            "spread-apply-profile",
            &t!("spread.apply", column = suggestion.column()),
            false,
            move |s, _| apply(s, suggestion),
        ));
    }
    if current.is_none() {
        return section.child(text(t!("spread.hint")).font(ty::SMALL).color(p.ink2).wrap());
    }
    if let (Some(index), Some(ctx)) = (s.layer_index(), s.proof_context) {
        let stamp = (s.generation, s.proof_revision, s.selected, index);
        let mut cache = s.properties.spread.last.borrow_mut();
        if cache.as_ref().is_none_or(|p| p.stamp != stamp) {
            *cache = Some(Preview {
                stamp,
                comparison: s
                    .project
                    .spread_difference(s.selected, index, &ctx, current)
                    .map(Comparison::new),
            });
        }
        if let Some(preview) = cache.as_ref() {
            section = section.child(match &preview.comparison {
                Ok(comparison) => comparison.view(),
                Err(e) => text(e.clone()).font(ty::SMALL).color(p.warn).wrap(),
            });
        }
    }
    section
}
