//! Starting artwork. Geometry is authored in millimetres and converted directly
//! to the target printer's dots, just like a document created on the canvas.
use crate::{
    CodeKind, Identity, Layer, LayerKind, Project, Stock, Variant, assets, labels, printers::Model,
};

#[derive(Clone, Copy)]
enum Layout {
    Seal,
    Ticket,
    Strip,
    Address,
    Flag,
    Preserve,
    Notice,
    Botanical,
    Matrix(&'static str),
    Price(&'static str),
}

struct Design {
    id: &'static str,
    name: &'static str,
    category: &'static str,
    size: (f32, f32),
    layout: Layout,
    heading: &'static str,
    subject: &'static str,
    detail: &'static str,
}

macro_rules! designs {
    ($(($id:literal,$name:literal,$cat:literal,$w:literal,$h:literal,$layout:expr,$heading:literal,$subject:literal,$detail:literal)),+ $(,)?) => {
        &[$(Design{id:$id,name:$name,category:$cat,size:($w,$h),layout:$layout,heading:$heading,subject:$subject,detail:$detail}),+]
    };
}
use Layout::*;

#[rustfmt::skip]
const DESIGNS: &[Design] = designs![
    ("pantry","Pantry jar","Kitchen",40.0,30.0,Seal,"DRY GOODS","Jasmine rice","LONG GRAIN  /  500 g"),
    ("asset","Equipment asset tag","Workshop",50.0,30.0,Matrix("ASSET-0042"),"EQUIPMENT REGISTER","Asset 0042","Workshop  •  Cabinet B"),
    ("jam","Jam jar","Kitchen",50.0,50.0,Preserve,"SMALL BATCH PRESERVES","Strawberry","JUNE HARVEST   /   240 g"),
    ("spice","Spice drawer","Kitchen",40.0,12.0,Strip,"SPICES","Smoked paprika","GROUND"),
    ("freezer","Freezer bag","Kitchen",50.0,30.0,Ticket,"FREEZER   /   BATCH 01","Tomato soup","Frozen __________    Serves ____"),
    ("leftovers","Leftovers","Kitchen",40.0,30.0,Ticket,"REFRIGERATE","Sunday roast","Packed ________    Use by ________"),
    ("cable-flag","Cable flag with tail","Workshop",30.0,45.0,Flag,"NETWORK","SW 01","PORT 08"),
    ("cable-wrap","Cable wrap","Workshop",40.0,12.0,Strip,"POWER","Desk charger","USB-C"),
    ("storage","Storage bin","Home",50.0,30.0,Ticket,"STORAGE   /   BOX 06","Winter linen","UPSTAIRS  •  LID ON"),
    ("toolbox","Tool drawer","Workshop",50.0,30.0,Ticket,"WORKSHOP   /   02","Hex keys","METRIC     2 — 10 mm"),
    ("folder","File folder tab","Office",40.0,12.0,Strip,"ARCHIVE","Invoices","FY 2026"),
    ("shipping","Shipping address","Post",60.0,80.0,Address,"DELIVER TO","Receiving desk","Building ____\nStreet __________________\nCity __________  Postcode ____"),
    ("return","Return address","Post",50.0,30.0,Address,"RETURN TO","Studio dispatch","Street __________________\nCity __________  Postcode ____"),
    ("fragile","Fragile parcel","Post",50.0,30.0,Notice,"PARCEL HANDLING","Fragile","Handle with care"),
    ("badge","Name badge","Office",50.0,30.0,Ticket,"HELLO, MY NAME IS","Alex","DESIGN WORKSHOP"),
    ("price","Retail price and EAN","Shop",50.0,30.0,Price("2000000000015"),"STONEWARE","$18.00","CUP   /   SAND"),
    ("shelf","Shelf edge","Shop",50.0,30.0,Ticket,"PANTRY   /   AISLE 04","Oat milk","1 L   •   $3.50"),
    ("plant","Plant marker","Garden",30.0,50.0,Botanical,"KITCHEN GARDEN","Basil","GENOVESE\nSown __________"),
    ("wine","Wine bottle","Kitchen",50.0,80.0,Seal,"CELLAR SERIES","Pinot noir","2025   /   SMALL BATCH"),
    ("sale","Garage sale","Shop",40.0,30.0,Seal,"GARAGE SALE","$5","BOOKS   /   EACH"),
    ("classroom","Classroom supplies","Office",50.0,30.0,Ticket,"ART ROOM   /   SHELF 2","Colour pencils","RETURN AFTER CLASS"),
    ("aid","First-aid kit","Home",50.0,30.0,Ticket,"SUPPLIES   /   01","First aid kit","Check contents __________"),
    ("chemical","Chemical bottle","Workshop",50.0,30.0,Notice,"WORKSHOP CHEMICAL","Flammable","Keep away from ignition sources"),
    ("allergen","Allergen notice","Kitchen",50.0,30.0,Notice,"ALLERGEN NOTICE","Peanuts","Contains peanuts"),
    ("wifi","Guest Wi-Fi","Office",50.0,50.0,Matrix("WIFI:T:nopass;S:Guest;;"),"GUEST NETWORK","Guest Wi-Fi","Scan to join"),
    ("lost","Lost and found","Home",50.0,30.0,Address,"IF FOUND, RETURN TO","Lost property","Item ____________________\nContact __________________"),
    ("medication","Medication reminder","Home",50.0,30.0,Ticket,"DAILY REMINDER","Morning dose","Taken at ________   Initials ____"),
    ("gift","Gift tag","Post",40.0,30.0,Seal,"A LITTLE SOMETHING","For you","FROM __________________"),
    ("battery","Battery date","Workshop",40.0,12.0,Strip,"BATTERY","Installed ________","AA"),
    ("filament","Filament spool","Workshop",50.0,30.0,Ticket,"MATERIAL   /   SPOOL 03","PLA matte","1.75 mm   •   Opened __________"),
    ("seed","Seed packet","Garden",40.0,30.0,Botanical,"SEED LIBRARY","Calendula","Collected __________"),
    ("coffee","Coffee tin","Kitchen",50.0,30.0,Seal,"FILTER SERIES","House blend","ROASTED __________"),
];

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub category: &'static str,
    pub width_mm: f32,
    pub height_mm: f32,
}

pub fn entries(library: &assets::Library) -> Vec<Entry> {
    let originals = DESIGNS.iter().map(|d| Entry {
        id: d.id.into(),
        name: d.name.into(),
        category: d.category,
        width_mm: d.size.0,
        height_mm: d.size.1,
    });
    originals
        .chain(library.items.iter().filter_map(|a| {
            let assets::Content::Template {
                width_mm,
                height_mm,
                ..
            } = a.content
            else {
                return None;
            };
            Some(Entry {
                id: format!("yours/{}", a.id),
                name: a.name.clone(),
                category: "Yours",
                width_mm,
                height_mm,
            })
        }))
        .collect()
}

impl Entry {
    pub fn mismatch(&self, printer: &Model) -> Option<String> {
        let (across, along) = labels::roll_size(printer, self.width_mm, self.height_mm);
        if !labels::fits(printer, across) {
            Some(format!("Too wide for {}", printer.name))
        } else if !labels::feeds(printer, along) {
            Some(format!("Too long for {}", printer.name))
        } else {
            None
        }
    }

    pub fn matches(&self, query: &str) -> bool {
        let words = format!("{} {} {}", self.name, self.category, self.id).to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|w| words.contains(w))
    }
}

pub fn instantiate(
    id: &str,
    library: &assets::Library,
    printer: &Model,
) -> Result<Project, String> {
    if let Some(asset) = id.strip_prefix("yours/") {
        let mut project = library.instantiate(asset)?;
        project.master.retarget(printer)?;
        return Ok(project);
    }
    let d = DESIGNS
        .iter()
        .find(|d| d.id == id)
        .ok_or("Unknown template.")?;
    let mut project = Project::demo();
    project.identity = Some(Identity::new(None));
    project.title = d.name.into();
    project.master.set_built_in_layout(false)?;
    project.master.brand = d.heading.into();
    project.master.footer.clear();
    project.master.retarget(printer)?;
    project.master.set_size(d.size.0, d.size.1)?;
    project.variants = vec![Variant {
        name: d.subject.into(),
        stock: Stock::White,
        ..Default::default()
    }];
    let mut art = Artwork {
        layers: &mut project.master.layers,
        width: d.size.0,
        height: d.size.1,
        dots: crate::units::dots_per_mm(printer.dpi),
    };
    d.draw(&mut art);
    // The title and a one-line detail come from the variant, so each variant added later
    // prints its own; the first variant prints exactly what the template shows.
    for layer in &mut project.master.layers {
        if let LayerKind::Text { value, .. } = &mut layer.kind {
            let field = match layer.name.as_str() {
                "Title" if value == d.subject => "{name}",
                "Detail" if value == d.detail && !d.detail.contains('\n') => "{detail}",
                _ => continue,
            };
            if field == "{detail}" {
                project.variants[0].detail = d.detail.into();
            }
            *value = field.into();
        }
    }
    project.validate()?;
    Ok(project)
}

// Layout boxes are fractions of the label; type sizes are fractions of its shorter side.
struct Artwork<'a> {
    layers: &'a mut Vec<Layer>,
    width: f32,
    height: f32,
    dots: f32,
}

impl Artwork<'_> {
    fn place(&mut self, name: &str, [x, y, w, h]: [f32; 4], kind: LayerKind) {
        let (width, height) = (self.width * self.dots, self.height * self.dots);
        self.layers.push(Layer {
            name: name.into(),
            x: x * width,
            y: y * height,
            width: w * width,
            height: h * height,
            rotation: 0.,
            locked: false,
            hidden: false,
            group: None,
            kind,
        });
    }

    fn text(&mut self, name: &str, value: &str, rect: [f32; 4], size: f32, align: &str) {
        let mut kind = LayerKind::text(
            value,
            size * self.dots * self.width.min(self.height),
            name == "Title",
            align,
        );
        if let LayerKind::Text {
            font,
            letter_spacing,
            ..
        } = &mut kind
        {
            *font = if name == "Title" {
                "Barlow Semi Condensed"
            } else {
                "Barlow"
            }
            .into();
            if name == "Heading" {
                *letter_spacing = self.dots * 0.12;
            }
        }
        self.place(name, rect, kind);
    }

    fn rule(&mut self, x: f32, y: f32, w: f32) {
        let kind = LayerKind::Shape {
            shape: "rect".into(),
            filled: true,
            stroke: 1.,
            options: Default::default(),
        };
        self.place("Rule", [x, y, w, 0.25 / self.height], kind);
    }

    fn code(&mut self, rect: [f32; 4], code: CodeKind, value: &str) {
        self.place(
            code.title(),
            rect,
            LayerKind::Code {
                code,
                value: value.into(),
                readable: code == CodeKind::Ean13,
                check: false,
                ecc: Default::default(),
                qr: None,
            },
        );
    }
}

impl Design {
    fn draw(&self, a: &mut Artwork) {
        let (title, heading, detail) = ("Title", "Heading", "Detail");
        match self.layout {
            Seal => {
                a.text(
                    heading,
                    self.heading,
                    [0.06, 0.07, 0.88, 0.17],
                    0.095,
                    "center",
                );
                a.rule(0.14, 0.27, 0.72);
                a.text(
                    title,
                    self.subject,
                    [0.05, 0.30, 0.90, 0.35],
                    0.275,
                    "center",
                );
                a.rule(0.14, 0.77, 0.72);
                a.text(
                    detail,
                    self.detail,
                    [0.06, 0.80, 0.88, 0.14],
                    0.09,
                    "center",
                );
            }
            Preserve => {
                a.place(
                    "Frame",
                    [0.04, 0.04, 0.92, 0.92],
                    LayerKind::shape("rect", a.dots * 0.36),
                );
                a.text(
                    heading,
                    self.heading,
                    [0.08, 0.11, 0.84, 0.14],
                    0.07,
                    "center",
                );
                a.text(
                    "Batch number",
                    "No. 03",
                    [0.22, 0.28, 0.56, 0.17],
                    0.125,
                    "center",
                );
                a.rule(0.41, 0.47, 0.18);
                a.text(
                    title,
                    self.subject,
                    [0.07, 0.49, 0.86, 0.25],
                    0.165,
                    "center",
                );
                a.text(
                    detail,
                    self.detail,
                    [0.08, 0.78, 0.84, 0.12],
                    0.063,
                    "center",
                );
            }
            Notice => {
                a.rule(0.06, 0.08, 0.88);
                a.text(
                    heading,
                    self.heading,
                    [0.06, 0.11, 0.88, 0.17],
                    0.11,
                    "left",
                );
                a.text(title, self.subject, [0.06, 0.30, 0.88, 0.36], 0.32, "left");
                a.rule(0.06, 0.69, 0.88);
                a.text(detail, self.detail, [0.06, 0.74, 0.88, 0.19], 0.135, "left");
            }
            Botanical => {
                a.text(
                    heading,
                    self.heading,
                    [0.09, 0.08, 0.82, 0.15],
                    0.098,
                    "left",
                );
                a.rule(0.09, 0.26, 0.28);
                a.text(title, self.subject, [0.08, 0.31, 0.84, 0.32], 0.29, "left");
                a.text(detail, self.detail, [0.09, 0.69, 0.82, 0.22], 0.13, "left");
            }
            Ticket | Address => {
                let address = matches!(self.layout, Address);
                a.text(
                    heading,
                    self.heading,
                    [0.06, 0.06, 0.88, 0.16],
                    0.106,
                    "left",
                );
                a.rule(0.06, 0.25, 0.88);
                a.text(title, self.subject, [0.06, 0.29, 0.88, 0.34], 0.25, "left");
                a.text(
                    detail,
                    self.detail,
                    [0.06, 0.65, 0.88, 0.29],
                    if address { 0.09 } else { 0.11 },
                    "left",
                );
            }
            Flag => {
                // Two reading faces on a folded cable flag. The object ends at
                // the catalogue's face length so no art spills onto the tail.
                for y in [0., 0.50] {
                    a.text(
                        heading,
                        self.heading,
                        [0.05, y + 0.035, 0.90, 0.10],
                        0.10,
                        "center",
                    );
                    a.text(
                        title,
                        self.subject,
                        [0.05, y + 0.14, 0.90, 0.18],
                        0.26,
                        "center",
                    );
                    a.text(
                        detail,
                        self.detail,
                        [0.05, y + 0.35, 0.90, 0.11],
                        0.13,
                        "center",
                    );
                }
            }
            Strip => {
                a.text(
                    heading,
                    self.heading,
                    [0.04, 0.06, 0.52, 0.25],
                    0.17,
                    "left",
                );
                a.text(detail, self.detail, [0.57, 0.06, 0.39, 0.25], 0.17, "right");
                a.rule(0.04, 0.36, 0.92);
                a.text(title, self.subject, [0.04, 0.41, 0.92, 0.50], 0.44, "left");
            }
            Matrix(id) => {
                let square = a.width.min(a.height) * if a.width <= a.height { 0.41 } else { 0.54 };
                let w = square / a.width;
                let h = square / a.height;
                let tall = a.width <= a.height;
                let rect = if tall {
                    [(1. - w) / 2., 0.21, w, h]
                } else {
                    [0.035, (1. - h) / 2., w, h]
                };
                a.code(rect, CodeKind::Qr, id);
                let x = if tall { 0.06 } else { 0.08 + w };
                let width = 1. - x - 0.055;
                let align = if tall { "center" } else { "left" };
                a.text(
                    heading,
                    self.heading,
                    [x, if tall { 0.04 } else { 0.10 }, width, 0.15],
                    0.085,
                    align,
                );
                a.text(
                    title,
                    self.subject,
                    [
                        x,
                        if tall { 0.65 } else { 0.31 },
                        width,
                        if tall { 0.14 } else { 0.32 },
                    ],
                    0.215,
                    align,
                );
                a.text(
                    detail,
                    self.detail,
                    [
                        x,
                        if tall { 0.80 } else { 0.65 },
                        width,
                        if tall { 0.16 } else { 0.28 },
                    ],
                    0.108,
                    align,
                );
            }
            Price(value) => {
                a.text(
                    heading,
                    self.heading,
                    [0.06, 0.055, 0.46, 0.15],
                    0.09,
                    "left",
                );
                a.text(
                    detail,
                    self.detail,
                    [0.52, 0.055, 0.42, 0.15],
                    0.08,
                    "right",
                );
                a.text(title, self.subject, [0.06, 0.22, 0.88, 0.33], 0.30, "left");
                a.code([0.055, 0.57, 0.89, 0.39], CodeKind::Ean13, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_templates_prove_at_203_dpi_and_start_fresh() {
        let printer = crate::printers::named("B21S").unwrap();
        let library = assets::Library::from_dir(None);
        let list = entries(&library);
        assert!(list.len() >= 30);
        let mut proofs = std::collections::HashSet::new();
        for entry in list {
            let p = instantiate(&entry.id, &library, &printer)
                .unwrap_or_else(|e| panic!("{}: {e}", entry.id));
            assert!(p.master.layers.iter().all(|layer| matches!(
                layer.kind,
                LayerKind::Text { .. } | LayerKind::Shape { .. } | LayerKind::Code { .. }
            )));
            let mask = p.render(0).unwrap_or_else(|e| panic!("{}: {e}", entry.id));
            assert_eq!(mask.dpi, 203);
            assert!(mask.bits.iter().any(|&b| b != 0));
            assert!(proofs.insert(*blake3::hash(&mask.bits).as_bytes()));
            assert!(p.approvals.is_empty() && p.versions.is_empty());
            assert!(p.identity.is_some());
        }
    }

    #[test]
    fn a_template_title_and_detail_follow_each_variant_and_prove_as_before() {
        let printer = crate::printers::named("M3").unwrap();
        let library = assets::Library::from_dir(None);
        for entry in entries(&library) {
            let mut p = instantiate(&entry.id, &library, &printer).unwrap();
            let d = DESIGNS.iter().find(|d| d.id == entry.id).unwrap();
            // The same label with the template's words written in, as it was drawn before.
            let mut literal = p.clone();
            for layer in &mut literal.master.layers {
                if let LayerKind::Text { value, .. } = &mut layer.kind {
                    if value == "{name}" {
                        *value = d.subject.into();
                    } else if value == "{detail}" {
                        *value = d.detail.into();
                    }
                }
            }
            assert_eq!(
                p.render(0).unwrap().bits,
                literal.render(0).unwrap().bits,
                "{} proves as it did with its words written in",
                entry.id
            );
            p.variants[0].name = "Rolled oats".into();
            let changed = p.render(0).unwrap();
            assert_ne!(
                changed.bits,
                literal.render(0).unwrap().bits,
                "{}",
                entry.id
            );
        }
        let jar = instantiate("pantry", &library, &printer).unwrap();
        assert_eq!(jar.variants[0].name, "Jasmine rice");
        assert_eq!(jar.variants[0].detail, "LONG GRAIN  /  500 g");
    }
}
