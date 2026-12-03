//! Geometry shared by the built-in artwork, its canvas targets and editable conversion.
use crate::{Layer, LayerKind, Layout, Master, Variant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateField {
    Brand,
    Name,
    Detail,
    Footer,
}

impl TemplateField {
    pub const ALL: [Self; 4] = [Self::Brand, Self::Name, Self::Detail, Self::Footer];

    pub fn label(self) -> &'static str {
        match self {
            Self::Brand => "Brand",
            Self::Name => "Name",
            Self::Detail => "Detail",
            Self::Footer => "Footer",
        }
    }
    pub fn value<'a>(self, master: &'a Master, variant: &'a Variant) -> &'a str {
        match self {
            Self::Brand => &master.brand,
            Self::Name => &variant.name,
            Self::Detail => &variant.detail,
            Self::Footer => &master.footer,
        }
    }
    pub fn geometry(self, master: &Master, w: i32, h: i32) -> [i32; 4] {
        let margin = margin(h);
        let band = band(h);
        match self {
            Self::Brand => [margin, 0, w - 2 * margin, band],
            Self::Name => [
                margin,
                band + margin / 2,
                w - 2 * margin
                    - if master.logo.is_some() {
                        logo_slot(w, h)[0]
                    } else {
                        0
                    },
                h * 32 / 100,
            ],
            Self::Detail => [margin, h * 60 / 100, w - 2 * margin, h * 16 / 100],
            Self::Footer => [margin, h * 81 / 100, w - 2 * margin, h * 17 / 100],
        }
    }
    pub(crate) fn font_size(self, h: i32) -> f32 {
        match self {
            Self::Brand => band(h) as f32 * 0.66,
            Self::Name => h as f32 * 0.29,
            Self::Detail => h as f32 * 0.14,
            Self::Footer => h as f32 * 0.11,
        }
    }
    pub fn bold(self) -> bool {
        matches!(self, Self::Brand | Self::Name)
    }
}

pub(crate) fn logo_slot(w: i32, h: i32) -> [i32; 2] {
    [w / 5, h / 3]
}

fn margin(h: i32) -> i32 {
    ((h as f32 * 0.075) as i32).max(2)
}
fn band(h: i32) -> i32 {
    (h as f32 * 0.26) as i32
}

pub(crate) fn rules(master: &Master, w: i32, h: i32) -> [[i32; 4]; 2] {
    let m = margin(h);
    [
        if master.layout == Layout::SolidHeader {
            [0, 0, w, band(h)]
        } else {
            [m, band(h), w - 2 * m, (h / 100).max(1)]
        },
        [m, h * 80 / 100, w - 2 * m, (h / 95).max(1)],
    ]
}
pub(crate) fn logo_box(master: &Master, w: i32, h: i32) -> Option<[i32; 4]> {
    let logo = master.logo.as_ref()?;
    let [width, height] = logo_slot(w, h);
    let scale = (width as f32 / logo.width as f32).min(height as f32 / logo.height as f32);
    let (lw, lh) = (
        (logo.width as f32 * scale).round().max(1.) as i32,
        (logo.height as f32 * scale).round().max(1.) as i32,
    );
    Some([w - margin(h) - lw, band(h) + margin(h), lw, lh])
}

impl Master {
    pub fn convert_template(&mut self) -> Result<(), String> {
        if !self.built_in_layout() {
            return Err("The built-in layout is hidden.".into());
        }
        let (w, h) = self.size_dots()?;
        let (w, h) = (w as i32, h as i32);
        let mut parts = Vec::new();
        let mut add = |name: &str, [x, y, width, height]: [i32; 4], kind| {
            parts.push(Layer {
                name: name.into(),
                x: x as f32,
                y: y as f32,
                width: width as f32,
                height: height as f32,
                kind,
                rotation: 0.,
                locked: false,
                hidden: false,
                group: None,
            });
        };
        for (name, rect) in ["Header", "Footer rule"].into_iter().zip(rules(self, w, h)) {
            let mut kind = LayerKind::shape("rect", 1.);
            if let LayerKind::Shape { filled, .. } = &mut kind {
                *filled = true;
            }
            add(name, rect, kind);
        }
        if let (Some(logo), Some(rect)) = (&self.logo, logo_box(self, w, h)) {
            add(
                "Logo",
                rect,
                LayerKind::Image {
                    logo: logo.clone(),
                    source: self.logo_source.clone(),
                    binding: None,
                },
            );
        }
        for field in TemplateField::ALL {
            let value = match field {
                TemplateField::Brand => self.brand.as_str(),
                TemplateField::Name => "{name}",
                TemplateField::Detail => "{detail}",
                TemplateField::Footer => self.footer.as_str(),
            };
            let mut kind = LayerKind::text(value, field.font_size(h).max(1.), field.bold(), "left");
            if let LayerKind::Text {
                font,
                invert,
                kerning,
                multilingual,
                ..
            } = &mut kind
            {
                font.clone_from(&self.label_font);
                *invert = field == TemplateField::Brand && self.layout == Layout::SolidHeader;
                *kerning = !font.trim().is_empty();
                *multilingual = false;
            }
            add(field.label(), field.geometry(self, w, h), kind);
        }
        if parts.len() + self.layers.len() > crate::layer_limits::MAX_LAYERS {
            return Err("Conversion would exceed the artwork layer limit.".into());
        }
        for part in &parts {
            part.validate()?;
        }
        self.set_built_in_layout(false)?;
        self.layers.splice(0..0, parts);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    #[test]
    fn converted_template_keeps_variant_dots_and_approvals() {
        for layout in [Layout::SolidHeader, Layout::OpenHeader] {
            let mut p = Project::demo();
            p.master.layout = layout;
            p.approve(0).unwrap();
            let previous: Vec<_> = (0..p.variants.len())
                .map(|i| p.render(i).unwrap())
                .collect();
            let frozen = serde_json::to_value(&p.approvals).unwrap();
            p.master.convert_template().unwrap();
            for (i, mask) in previous.iter().enumerate() {
                assert_eq!(&p.render(i).unwrap(), mask);
            }
            assert_eq!(serde_json::to_value(&p.approvals).unwrap(), frozen);
        }
    }
}
