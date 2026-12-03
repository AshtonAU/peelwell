//! Peelwell for AI agents: tools that read, draw, change and approve label designs, described
//! with JSON Schemas so any Model Context Protocol client can call them. `peelwell-mcp` serves
//! them over stdio.
//!
//! Every length is in millimetres from the label's top-left corner, as the design appears on
//! screen. Tools change design files the same way the app does, with the same checks, and
//! refuse a file the app has open with unsaved edits. None of them prints to a real printer:
//! agents approve proofs and use the virtual printer; a person prints from Press.

mod app;
mod calibration;
mod canvas;
mod catalogue;
mod orders;
mod workspace;
pub use orders::save_window_order;
mod args;
mod convert;
mod design;
mod document_control;
pub use document_control::{DocumentRefusal, save_window_document};
mod elements;
mod library;
mod paths;
mod prefs;
mod production;
mod profiles;
mod stock;
mod tables;

use serde_json::{Value, json};

use args::Args;
pub use paths::allow_current_folder;
pub(crate) use paths::recheck as check_workspace_path;

/// A tool's result: JSON text for the agent, and an optional PNG to look at.
#[derive(Debug)]
pub struct Output {
    pub text: String,
    pub image: Option<Vec<u8>>,
}

impl Output {
    fn json(value: Value) -> Output {
        Output {
            text: serde_json::to_string_pretty(&value).unwrap_or_else(|e| e.to_string()),
            image: None,
        }
    }

    fn with_image(mut self, image: Option<Vec<u8>>) -> Output {
        self.image = image;
        self
    }
}

/// Runs one tool. `Err` is a message for the agent explaining what to change.
pub fn call(name: &str, arguments: &Value) -> Result<Output, String> {
    crate::i18n::english_diagnostics(|| call_inner(name, arguments))
}

type Handler = fn(&str, &Args) -> Result<Output, String>;

struct Registry {
    schemas: Vec<Value>,
    handlers: std::collections::HashMap<String, (usize, Handler)>,
}

static REGISTRY: std::sync::LazyLock<Registry> = std::sync::LazyLock::new(|| {
    let mut schemas = Vec::new();
    let mut handlers = std::collections::HashMap::new();
    for (schema, handler) in registrations() {
        let name = schema["name"].as_str().expect("registered tool name");
        let previous = handlers.insert(name.to_owned(), (schemas.len(), handler));
        assert!(previous.is_none(), "duplicate tool name: {name}");
        schemas.push(schema);
    }
    Registry { schemas, handlers }
});

/// Published schemas use exactly the same entries and argument keys as dispatch.
pub fn tools() -> &'static [Value] {
    &REGISTRY.schemas
}

pub fn is_tool(name: &str) -> bool {
    REGISTRY.handlers.contains_key(name)
}

fn call_inner(name: &str, arguments: &Value) -> Result<Output, String> {
    let &(index, handler) = REGISTRY
        .handlers
        .get(name)
        .ok_or_else(|| format!("There is no tool called \"{name}\"."))?;
    let a = Args::new(arguments)?;
    let properties = REGISTRY.schemas[index]["inputSchema"]["properties"]
        .as_object()
        .expect("registered schema properties");
    if let Some(key) = arguments
        .as_object()
        .and_then(|args| args.keys().find(|k| !properties.contains_key(*k)))
    {
        return Err(format!(
            "Unknown argument \"{key}\". This takes: {}.",
            properties.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    handler(name, &a)
}

/// How to use the tools, sent to the agent when it connects.
pub const INSTRUCTIONS: &str = "\
Peelwell designs labels for NIIMBOT, Brother and Phomemo thermal printers. A design (.peelwell file) has one master \
layout shared by every variant (one row per label to print: name, detail, quantity, stock and \
ribbon colour).

Coordinates: millimetres from the label's top-left corner, x to the right, y down, as the \
design shows on screen. Printers print 1-bit dots, so check your work with render_proof; its \
dot_check summary, and check_dots in full, point out specks, pinholes, hairlines and letters \
whose counters fill in at small sizes.

The built-in layout draws a header band with the brand, the variant's name and detail, a \
rule and the footer, plus an optional logo. Layers draw over it. For a free-form label, set \
built_in_layout to false and draw everything with layers. Text and code layers may contain \
{name} and {detail}, replaced by each variant's values, so one master serves every variant.

A good loop: list_label_sizes (pick a size that fits the printer) → create_design → \
add_layers → render_proof (look at it) → adjust with update_layer → add_variants → \
approve_variant → virtual_print. Use app_open to show the design in the Peelwell window; \
the window follows changes made here while it has no unsaved edits.

Text layers take several lines (\\n between them). By default each line stays whole and the \
type shrinks until it fits; wrap: \"wrap\" breaks lines at spaces, and \"fit\" also shrinks \
until the box holds them. list_fonts gives the families; bundled ones print the same \
everywhere. Keep about 1 mm clear of every edge. Codes need right-angle rotations and a clear \
area around them.

Printing to a real printer is a person's choice in Peelwell's Press; these tools never do it.";

struct Hints {
    read_only: bool,
    destructive: bool,
    idempotent: bool,
}

const READ: Hints = Hints {
    read_only: true,
    destructive: false,
    idempotent: true,
};
const EDIT: Hints = Hints {
    read_only: false,
    destructive: false,
    idempotent: false,
};
const SET: Hints = Hints {
    read_only: false,
    destructive: false,
    idempotent: true,
};
const REMOVE: Hints = Hints {
    read_only: false,
    destructive: true,
    idempotent: false,
};

fn tool(
    name: &str,
    title: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    hints: Hints,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "title": title,
            "readOnlyHint": hints.read_only,
            "destructiveHint": hints.destructive,
            "idempotentHint": hints.idempotent,
            "openWorldHint": false,
        },
    })
}

fn print_mode() -> Value {
    json!({"type": "string", "enum": ["quality", "speed"], "description": "The per-job print mode. Speed is experimental: it needs the experimental-printer setting, and a NIIMBOT printer that lists high speed when it prints. Defaults to the mode the proof was approved in."})
}

fn path() -> Value {
    json!({"type": "string", "description": "The design file (.peelwell). \"~\" is the home folder."})
}

fn variant() -> Value {
    json!({"type": ["integer", "string"], "description": "A variant by index (from 0) or name. Defaults to the first."})
}

fn layer() -> Value {
    json!({"type": ["integer", "string"], "description": "A layer by index (0 is the bottom of the stack) or name."})
}

fn preview() -> Value {
    json!({"type": "boolean", "description": "Also return the proof image after the change. Default false."})
}

fn variant_item() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": {"type": "string", "description": "One line, up to 160 characters."},
            "fields": {"type":"object","additionalProperties":{"type":"string"},"description":"Named template values. If supplied, replaces this row’s custom field map."},
            "counter": {"type":"object", "properties": {
                "start":{"type":"integer","minimum":0}, "step":{"type":"integer","minimum":1}, "padding":{"type":"integer","minimum":0,"maximum":20},
                "prefix":{"type":"string"}, "suffix":{"type":"string"}
            },"additionalProperties":false,"description":"Number format for {serial}. Only supplied settings change."},
            "detail": {"type": "string", "description": "Second line, up to 160 characters."},
            "quantity": {"type": "integer", "minimum": 1, "maximum": crate::units::QUANTITY.end(), "description": "Labels wanted."},
            "stock": {"type": "string", "enum": crate::Stock::ALL.map(|s| s.name().to_ascii_lowercase()), "description": "Label colour, for previews."},
            "stock_product": {"type":["string","null"],"description":"A roll product ID from list_stock, compatible with this design. Its stock colour is used for previews. Pass null to clear."},
            "ribbon": {"type": "string", "enum": crate::Ribbon::ALL.map(|r|r.name().to_ascii_lowercase()), "description": "Ink colour, for previews."},
        },
        "additionalProperties": false,
    })
}

fn layer_properties() -> serde_json::Map<String, Value> {
    let props = json!({
        "type": {"type": "string", "enum": layer_types(), "description": "text, table, a shape, image, or a code: qr, datamatrix, gs1_datamatrix, gs1_128, aztec, pdf417, code128, ean13, ean8, upca, upce, code39, code93, itf14, itf (Interleaved 2 of 5) or codabar."},
        "name": {"type": "string", "description": "Shown in the layer list. Defaults to the type and a number."},
        "hidden": {"type": "boolean", "description": "Omit from every proof."},
        "locked": {"type": "boolean", "description": "Protect this layer from editing."},
        "x_mm": {"type": "number", "description": "Left edge, mm from the label's left."},
        "y_mm": {"type": "number", "description": "Top edge, mm from the label's top."},
        "width_mm": {"type": "number"},
        "height_mm": {"type": "number", "description": "Optional for qr, aztec, datamatrix and gs1_datamatrix (square), image (keeps proportions) and line (stroke)."},
        "rotation": {"type": "number", "description": "Degrees clockwise about the centre. Codes: multiples of 90."},
        "filled": {"type": "boolean", "description": "Fill a closed shape."},
        "radius_mm": {"type":"number","minimum":0,"description":"Rounded rectangle corner radius."},
        "sides": {"type":"integer","minimum":crate::layer_limits::POLYGON_SIDES.start(),"maximum":crate::layer_limits::POLYGON_SIDES.end(),"description":"Regular polygon side count."},
        "endpoints": {"type":"array","minItems":4,"maxItems":4,"items":{"type":"number","minimum":0,"maximum":1},"description":"Line or arrow start x/y and end x/y, fractions of the layer box."},
        "pattern": {"type":"string","enum":["solid","dashed","dotted"],"description":"Shape outline pattern."},
        "stroke_mm": {"type": "number", "description": "Shape stroke thickness."},
        "png_path": {"type": "string", "description": "Alias for image_path. A filename such as {sku}.png embeds one matched image per field value."},
        "threshold": {"type": "integer", "minimum": 1, "maximum": 254, "description": "image: darker than this prints (default 128)."},
    });
    match props {
        Value::Object(mut map) => {
            let Value::Object(text_fields) = json!({
            "text": {"type": "string", "description": "Text layers: the words, with \\n between lines. Accepts named, date, time and serial fields."},
            "value": {"type": "string", "description": "Codes: the data to encode. Accepts named, date, time and serial fields."},
            "font_size_mm": {"type": "number", "description": "Text: type size (em height) in mm; 3 mm is about 8.5 pt. Defaults to 75% of the layer's height. How it shrinks depends on wrap."},
            "font": {"type": "string", "description": "Text: a font family from list_fonts. \"default\" is Barlow Semi Condensed."},
            "arc": {"type": ["object", "null"], "description": "Circular guide centred in the box. Null restores straight text. Radius in printer dots; 0 degrees is twelve o’clock.", "required":["radius"], "additionalProperties":false, "properties":{"radius":{"type":"number","minimum":crate::layer_limits::SIZE.start(),"maximum":crate::layer_limits::SIZE.end()},"start_angle":{"type":"number","minimum":-360,"maximum":360},"counterclockwise":{"type":"boolean"},"inside":{"type":"boolean"}}},
            "weight": {"type": "integer", "minimum": 1, "maximum": 1000, "description": "Text: 400 regular, 700 bold, or another weight the family has (list_fonts); others draw at the nearest face."},
            "bold": {"type": "boolean", "description": "Text: weight 700 (true) or 400 (false)."},
            "italic": {"type": "boolean", "description": "Text: the family's italic faces; families without them draw upright."},
            "letter_spacing_mm": {"type": "number", "description": "Text: extra space after each character, in mm. Negative tightens. Default 0."},
            "line_height": {"type": ["number", "string"], "description": "Text: baseline to baseline as a multiple of the type size (0.5–5), or \"auto\" for the font's own spacing (default)."},
            "wrap": {"type": "string", "enum": ["shrink", "wrap", "fit"], "description": "Text: shrink (default) keeps each line whole and shrinks the type until it fits; wrap breaks lines at spaces at the chosen size; fit wraps and shrinks until every line fits the box."},
            "uniform_size":{"type":"boolean","description":"Use one fitted type size across the design’s variants."},
            "uppercase": {"type": "boolean", "description": "Text: draw in capitals."},
            "stacked": {"type": "boolean", "description": "Text: one character per line, top to bottom."},
            "spans": {"type":"array","description":"Styled ranges in the stored text. Start is inclusive, end exclusive, counted in Unicode scalar values. Ranges must be sorted and disjoint. An empty array clears formatting.","items":{"type":"object","required":["start","end"],"minProperties":3,"additionalProperties":false,"properties":{"start":{"type":"integer","minimum":0},"end":{"type":"integer","minimum":1},"weight":{"type":"integer","minimum":1,"maximum":1000},"font_size":{"type":"number","minimum":crate::layer_limits::EDITABLE_FONT_SIZE.start(),"maximum":crate::layer_limits::EDITABLE_FONT_SIZE.end(),"description":"Type size in printer dots."},"italic":{"type":"boolean"},"underline":{"type":"boolean"}}}},
            "underline": {"type":"boolean"},
            "strikethrough": {"type":"boolean"},
            "knockout_spread": {"type":"string","enum":["none","x","y","xy"],"description":"Spread clear letters of inverted text one total dot on each selected axis."},
            "outline_dots": {"type":"integer","minimum":0,"maximum":crate::layer_limits::MAX_OUTLINE},
            "hollow": {"type":"boolean","description":"Remove the glyph fill when an outline is present."},
            "multilingual": {"type":"boolean","description":"Use Unicode layout and font fallback. Enabled on new layers."},
            "kerning": {"type": "boolean", "description": "Text: set with the font's kerning and ligatures. New text layers have it on; layers from older designs keep their original spacing until it's turned on."},
            "exact_fit": {"type": "boolean", "description": "Text with wrap fit: size the type by the dots it prints, descenders included, so nothing is clipped at the box. New text layers have it on; layers from older designs keep their size until it's turned on."},
            "clip_to_backing": {"type": "boolean", "description": "Inverted text over ink: print the box's fill only on that ink, so the box never adds black beyond what it sits on. A box over bare paper still prints whole. New text layers have it on."},
            "align": {"type": "string", "enum": ["left", "center", "right", "justify"], "description": "Text: justify stretches wrapped lines to both edges; the last line of each paragraph stays left."},
            "valign": {"type": "string", "enum": ["top", "middle", "bottom"]},
            "invert": {"type": "boolean", "description": "Text: white on a black box. Image: swap ink and paper."},
                })
            else {
                unreachable!()
            };
            map.extend(text_fields);
            let Value::Object(extra) = elements::schema() else {
                unreachable!()
            };
            map.extend(extra);
            let Value::Object(table) = tables::schema() else {
                unreachable!()
            };
            map.extend(table);
            map
        }
        _ => unreachable!("layer properties are an object"),
    }
}

fn layer_types() -> Vec<&'static str> {
    let mut types = vec!["text", "table", "image"];
    types.extend(crate::shapes::SHAPES.iter().copied());
    types.extend(elements::code_types());
    types
}

fn layer_item() -> Value {
    json!({
        "type": "object",
        "properties": layer_properties(),
        "required": ["type", "x_mm", "y_mm", "width_mm"],
        "additionalProperties": false,
    })
}

fn design_properties(create: bool) -> Value {
    let mut props = json!({
        "path": path(),
        "title": {"type": "string", "description": "The design's name in the library."},
        "printer": {"type": "string", "description": "Printer model, e.g. \"M3\", \"D110\", \"B21_PRO\" (list_printers). Changing it rescales the artwork to keep its physical size."},
        "width_mm": {"type": "number", "description": "Design width as on screen, 1–250 mm. list_label_sizes gives sizes per printer."},
        "height_mm": {"type": "number", "description": "Design height as on screen, 1–250 mm."},
        "built_in_layout": {"type": "boolean", "description": "Draw the built-in header/name/detail/footer layout under the layers. false for a free-form label."},
        "layout": {"type": "string", "enum": crate::Layout::ALL, "description": "Built-in layout style: a solid black header band, or an open header with a rule."},
        "brand": {"type": "string", "description": "Header text of the built-in layout. Required by the file format even when the layout is hidden."},
        "footer": {"type": "string", "description": "Footer text of the built-in layout."},
        "label_font": {"type": "string", "description": "Font family of the built-in layout's brand, name, detail and footer (list_fonts). \"default\" is Barlow Semi Condensed."},
        "media": {"type": "string", "enum": crate::Media::ALL, "description": "The roll type. Gap labels unless told otherwise."},
        "logo_png": {"type": "string", "description": "A PNG, JPEG, WebP, BMP, GIF or SVG for the built-in layout's logo, kept as greyscale and turned into 1-bit dots."},
        "logo_dither": {"type": "string", "enum": crate::Dither::ALL.map(crate::Dither::key), "description": "How the logo's grey becomes dots (default threshold). Needs a logo imported with its picture."},
        "preview": preview(),
    });
    let map = props.as_object_mut().expect("object");
    if create {
        map.insert("path".into(), json!({"type": "string", "description": "Where to save the new design; \".peelwell\" is added when there's no extension. Must not exist yet."}));
        map.insert("variants".into(), json!({"type": "array", "items": variant_item(), "description": "The rows to print. Defaults to one named after the title."}));
        map.insert("layers".into(), json!({"type": "array", "items": layer_item(), "description": "Layers to draw, bottom first."}));
        map.insert("from_asset".into(), json!({"type": "string", "description": "Start from a template asset (list_assets kind template)."}));
    } else {
        map.insert("upgrade_renderer".into(), json!({"type":"boolean","description":"Upgrade this design from original to crisp printed type (file format 11). Fresh approvals start at each variant’s full quantity with zero counts. After saving, the change requires this version of Peelwell or later and cannot be reversed on reopen."}));
        map.insert("convert_template".into(), json!({"type":"boolean","description":"Convert the visible built-in layout into editable artwork while keeping per-variant text."}));
        map.insert("remove_logo".into(), json!({"type": "boolean"}));
        map.insert("remove_unconverted".into(), json!({"oneOf":[{"type":"boolean"},{"type":"integer","minimum":0}],"description":"True removes all unsupported objects; a zero-based index removes just that object. Inspect unconverted_items first."}));
        map.insert("confirm".into(), json!({"type":"boolean","description":"Set true to confirm removal of unsupported objects."}));
    }
    props
}

fn asset_kinds() -> Vec<&'static str> {
    let mut kinds = vec!["text", "logo", "template"];
    kinds.extend(elements::code_types());
    kinds
}

fn with(mut base: serde_json::Map<String, Value>, extra: Value) -> Value {
    if let Value::Object(extra) = extra {
        base.extend(extra);
    }
    Value::Object(base)
}

fn registered(
    name: &str,
    handler: Handler,
    title: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    hints: Hints,
) -> (Value, Handler) {
    (
        tool(name, title, description, properties, required, hints),
        handler,
    )
}

fn pages_tool(name: &str, title: &str, handler: Handler) -> (Value, Handler) {
    registered(
        name,
        handler,
        title,
        "Export dot-exact proofs at label size or on printable sheets. Existing files are preserved.",
        json!({"path":path(),"to":{"type":"string"},"selection":{"enum":["variant","all","approved"],"default":"all"},"variant":variant(),"paper":{"enum":["label","a4","letter"],"default":"label"},"margin_mm":{"type":"number","minimum":0,"default":10},"cut_marks":{"type":"boolean","default":false}}),
        &["path", "to"],
        EDIT,
    )
}

fn registrations() -> Vec<(Value, Handler)> {
    let mut listed = vec![
        registered(
            "list_templates",
            |_, a| design::list_templates(a),
            "Browse templates",
            "Search the built-in and saved label templates by name, category and printer fit.",
            json!({"query":{"type":"string"},"category":{"type":"string"},"printer":{"type":"string"},"fits_only":{"type":"boolean"}}),
            &[],
            READ,
        ),
        registered(
            "new_from_template",
            |_, a| design::new_from_template(a),
            "Start from a template",
            "Create a fresh independent design from a label template, with no approvals or print counts.",
            json!({"path":path(),"template":{"type":"string"},"printer":{"type":"string"},"title":{"type":"string"},"preview":preview()}),
            &["path", "template"],
            EDIT,
        ),
        registered(
            "list_designs",
            |_, a| library::list_designs(a),
            "List saved designs",
            "Designs in the Peelwell library, most recently used first, with their project, size and variant count. Filter with a search over titles, projects and variant names.",
            json!({
                "query": {"type": "string"},
                "project":{"type":["string","null"],"description":"Project ID, or null for Quick labels."},
                "status":{"enum":["designed","approved","printing","printed","posted","missing"]},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "Default 50."},
            }),
            &[],
            READ,
        ),
        registered(
            "read_design",
            |_, a| design::read_design(a),
            "Read a design",
            "Everything in a design: printer, size, built-in layout fields, variants (with the approval matching each one's current proof), layers in mm, approvals with print counts, and whether the first variant's proof draws and fits.",
            json!({
                "path": path(),
                "offset": {"type": "integer", "minimum": 0, "description": "First variant to list; 100 are listed at a time."},
            }),
            &["path"],
            READ,
        ),
        registered(
            "render_proof",
            |_, a| design::render_proof(a),
            "Render a proof",
            "Draws one variant exactly as it would print (1-bit dots) and returns it as an image, with how it fits the printer (blank labels, ink past the printhead or too close to the edge) and a short dot check summary. Look at this after every layout change.",
            json!({
                "path": path(),
                "variant": variant(),
                "finish": {"type": "boolean", "description": "Show the variant's stock and ribbon colours instead of black on white."},
            }),
            &["path"],
            READ,
        ),
        registered(
            "render_artwork",
            |_, a| design::render_artwork(a),
            "Render the artwork",
            "Draws one variant smooth from its artwork (vector text and shapes, pictures from the picture the design keeps, SVG as vectors) in its stock and ribbon colours, and returns it as an image. Compare it with render_proof to see what detail the printer's dots keep. It is never a proof.",
            json!({
                "path": path(),
                "variant": variant(),
                "scale": {"type": "integer", "minimum": 1, "maximum": crate::artwork::MAX_SCALE, "description": "Pixels to the printer's dot. Defaults to about 1,200 pixels across the label's long side."},
            }),
            &["path"],
            READ,
        ),
        registered(
            "check_dots",
            |_, a| design::check_dots(a),
            "Check a proof's dots",
            "Finds print-quality problems in one variant's 1-bit dots: loose specks, pinholes in solid ink, one-dot gaps that ink spread may close, one-dot strokes that may print faintly, and letters whose counters (the holes in P, a, e) don't survive at their size. Each finding names its layer, a severity (warning or info) and its place in dots and mm; closed counters give the character. Findings never block approval.",
            json!({
                "path": path(),
                "variant": variant(),
                "use_profile":{"type":"boolean","description":"Include measured feature limits for the matching material and mode."},
            }),
            &["path"],
            READ,
        ),
        registered(
            "import_design",
            |_, a| design::import_design(a),
            "Import label artwork",
            "Converts an existing label file to a new Peelwell design. Unconverted objects are preserved and block approval.",
            json!({"source":{"type":"string","description":"A .glabels, .dymo, .label or .lbx file."},"path":path(),"preview":preview()}),
            &["source", "path"],
            EDIT,
        ),
        registered(
            "save_sample_design",
            |_, a| design::save_sample_design(a),
            "Save the sample design",
            "Save a new independent copy of the built-in Field collection, including its sample variants.",
            json!({"path":path(),"preview":preview()}),
            &["path"],
            EDIT,
        ),
        registered(
            "create_design",
            |_, a| design::create_design(a),
            "Create a design",
            "Makes and saves a new design. Size, printer, layout and variants default to the person's settings for new labels. Pass layers to draw the whole label in one call.",
            design_properties(true),
            &["path", "title"],
            EDIT,
        ),
        registered(
            "update_design",
            |_, a| design::update_design(a),
            "Change a design",
            "Changes the design-wide fields: title, printer, size, built-in layout, brand, footer, media or logo. Only the fields given change.",
            design_properties(false),
            &["path"],
            SET,
        ),
        registered(
            "duplicate_design",
            |_, a| design::duplicate_design(a),
            "Duplicate a design",
            "Saves an independent copy of a design's artwork and variants to a new file, without its approvals or print history.",
            json!({
                "path": path(),
                "to": {"type": "string", "description": "The new file."},
                "project":{"type":["string","null"],"description":"File the copy under this project ID, or null for Quick labels."},
                "title": {"type": "string"},
            }),
            &["path", "to"],
            EDIT,
        ),
        registered(
            "save_version",
            |_, a| design::save_version(a),
            "Save a version",
            "Keeps a snapshot of the current artwork and variants in the design's history, to go back to later in the app.",
            json!({"path": path()}),
            &["path"],
            EDIT,
        ),
        registered(
            "list_fields",
            |_, a| design::list_fields(a),
            "List template fields",
            "Lists built-in and custom field names across every variant, plus the computed field types.",
            json!({"path": path()}),
            &["path"],
            READ,
        ),
        registered(
            "add_variants",
            |_, a| design::add_variants(a),
            "Add variants",
            "Adds rows to print. New rows take the stock and ribbon of the row before them unless given.",
            json!({
                "path": path(),
                "variants": {"type": "array", "items": variant_item(), "minItems": 1},
                "at": {"type": "integer", "minimum": 0, "description": "Insert before this index. Default: at the end."},
                "preview": preview(),
            }),
            &["path", "variants"],
            EDIT,
        ),
        registered(
            "set_job_card",
            |_, a| design::set_job_card(a),
            "Set job details",
            "Replace the optional job card. An empty card clears it. Dates use YYYY-MM-DD.",
            json!({"path": path(), "card": {"type":"object", "additionalProperties":false, "properties":{
                "reference":{"type":"string"}, "due":{"type":"string"}, "notes":{"type":"string"}, "posted":{"type":"string"}, "tracking":{"type":"string"}
            }}}),
            &["path", "card"],
            SET,
        ),
        registered(
            "edit_order_rows",
            |_, a| design::edit_order_rows(a),
            "Edit order rows",
            "Update selected variant rows together and replace literal text in names, details and custom field values.",
            json!({"path":path(),"rows":{"type":"array","items":{"type":"integer","minimum":0},"minItems":1},
                "stock_product":{"type":"string","description":"Roll product ID, in place of a stock colour."},"quantity":{"type":"integer","minimum":1,"maximum":crate::units::QUANTITY.end()},"stock":{"type":"string","enum":crate::Stock::ALL.map(|s| s.name().to_ascii_lowercase())},
                "ribbon":{"type":"string","enum":crate::Ribbon::ALL.map(|r|r.name().to_ascii_lowercase())},
                "replace":{"type":"array","items":{"type":"string"},"minItems":2,"maxItems":2,"description":"Find, replacement"}
            }),
            &["path", "rows"],
            EDIT,
        ),
        registered(
            "update_variant",
            |_, a| design::update_variant(a),
            "Change a variant",
            "Changes a variant’s name, detail, quantity, media, field values or serial settings.",
            with(
                variant_item()["properties"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
                json!({
                    "path": path(),
                    "variant": variant(),
                    "series_choice": {"type":"string","enum":["new"],"description":"Start a new series: a new counter with the supplied counter.prefix or counter.suffix, which must be visibly distinct from every earlier format, and counter.start as its first number (default 1). Copied designs with numbering history or a serial need this before printing numbered labels."},
                    "preview": preview(),
                }),
            ),
            &["path", "variant"],
            SET,
        ),
        registered(
            "remove_variant",
            |_, a| design::remove_variant(a),
            "Remove a variant",
            "Removes one variant. A design keeps at least one. Approvals already made for it stay in the history.",
            json!({"path": path(), "variant": variant(), "confirm":{"const":true}}),
            &["path", "variant", "confirm"],
            REMOVE,
        ),
        registered(
            "add_svg",
            |_, a| design::add_svg(a),
            "Place vector artwork",
            "Place a self-contained SVG at the centre of the label. Its source stays in the design and is rasterized at the printer resolution.",
            json!({"path":path(),"svg_path":{"type":"string","description":"SVG or SVGZ file; supply this or svg_text."},"svg_text":{"type":"string","description":"UTF-8 SVG source; supply this or svg_path."},"preview":preview()}),
            &["path"],
            EDIT,
        ),
        registered(
            "add_layers",
            |_, a| design::add_layers(a),
            "Add layers",
            "Adds text, codes, shapes or images on top of the design, in order. Returns the proof check for the chosen variant; pass preview to see it.",
            json!({
                "path": path(),
                "layers": {"type": "array", "items": layer_item(), "minItems": 1},
                "variant": variant(),
                "preview": preview(),
            }),
            &["path", "layers"],
            EDIT,
        ),
        registered(
            "update_layer",
            |_, a| design::update_layer(a),
            "Change a layer",
            "Moves, resizes, rotates or restyles one layer, or changes its text, code data and options, or how its picture becomes dots. Only the fields given change; a layer can't change type.",
            with(
                layer_properties(),
                json!({
                    "path": path(),
                    "layer": layer(),
                    "foreground": {"type":"string","enum":["extract","restore"],"description":"Retained picture: extract a foreground mask with the locally installed background remover, or restore the original background by clearing the mask."},
                    "variant": variant(),
                    "preview": preview(),
                }),
            ),
            &["path", "layer"],
            SET,
        ),
        registered(
            "remove_layer",
            |_, a| design::remove_layer(a),
            "Remove a layer",
            "Removes one layer from the shared artwork, for every variant.",
            json!({"path": path(), "layer": layer(), "confirm":{"const":true}}),
            &["path", "layer", "confirm"],
            REMOVE,
        ),
        registered(
            "move_layer",
            |_, a| design::move_layer(a),
            "Reorder a layer",
            "Moves a layer up or down the stack; later layers draw over earlier ones.",
            json!({
                "path": path(),
                "layer": layer(),
                "to": {"type": ["string", "integer"], "description": "front, back, forward, backward, or an index."},
            }),
            &["path", "layer", "to"],
            SET,
        ),
        registered(
            "group_layers",
            |name, a| design::arrange_layers(a, name),
            "Group artwork",
            "Join selected layers into a group, or release the groups containing the selection.",
            json!({"path":path(), "layers":{"type":"array","items":layer(),"minItems":1},"ungroup":{"type":"boolean"}}),
            &["path", "layers"],
            EDIT,
        ),
        registered(
            "measure_layout",
            |name, a| design::layout_report(a, name),
            "Measure layout",
            "Measure ink, margins, spacing and fitted text in the printer dots of one variant or every variant when omitted.",
            json!({"path":path(), "variant":variant()}),
            &["path"],
            READ,
        ),
        registered(
            "check_layout",
            |name, a| design::layout_report(a, name),
            "Check layout",
            "Inspect every variant for inconsistent type, alignment, spacing, collisions and margins.",
            json!({"path":path(),"min_edge_dots":{"type":"integer","minimum":0,"default":crate::refine::DEFAULT_CLEARANCE}}),
            &["path"],
            READ,
        ),
        registered(
            "refine_design",
            |name, a| design::layout_report(a, name),
            "Refine design",
            "Inspect layout and dot checks across all variants and return prioritised edits for the shared design.",
            json!({"path":path(),"use_profile":{"type":"boolean","description":"Include saved material measurements for matching variants."},"min_edge_dots":{"type":"integer","minimum":0,"default":crate::refine::DEFAULT_CLEARANCE}}),
            &["path"],
            READ,
        ),
        registered(
            "compose_line",
            |_, a| design::compose_line(a),
            "Compose a field line",
            "Place a single centred text layer with per-field type sizes and a divider, such as name / strength.",
            json!({"path":path(),"name":{"type":"string"},"x_mm":{"type":"number"},"y_mm":{"type":"number"},"width_mm":{"type":"number"},"height_mm":{"type":"number"},
            "divider":{"type":"string","default":"/"},"parts":{"type":"array","minItems":1,"items":{"type":"object","additionalProperties":false,"required":["field","font_size_mm"],"properties":{"field":{"type":"string"},"font_size_mm":{"type":"number","exclusiveMinimum":0}}}}}),
            &["path", "parts", "x_mm", "y_mm", "width_mm", "height_mm"],
            EDIT,
        ),
        registered(
            "arrange_layers",
            |name, a| design::arrange_layers(a, name),
            "Arrange artwork",
            "Align selected objects or distribute them with equal gaps. Each group moves together.",
            json!({"path":path(),"layers":{"type":"array","items":layer(),"minItems":1},
            "operation":{"enum":["left","center","right","top","middle","bottom","horizontal","vertical","match_size","match_width","match_height","snap_dots"]},
            "target":{"enum":["selection","label","frame","printable"]},
            "optical":{"type":"boolean","description":"Align text by its printed ink on the chosen variant."},
            "variant":variant(),
            "to_label":{"type":"boolean","description":"Use the label edges instead of the outer selection bounds."}}),
            &["path", "layers", "operation"],
            SET,
        ),
        registered(
            "prepare_extra_run",
            |_, a| production::prepare_extra_run(a),
            "Prepare extra copies",
            "Adds extra copies to a current frozen proof's own row. The extras stay recorded apart from the ordered quantity.",
            json!({"path":path(), "approval":{"type":"integer"}, "copies":{"type":"integer","minimum":crate::units::COPIES.start(),"maximum":crate::units::COPIES.end()}}),
            &["path", "approval", "copies"],
            EDIT,
        ),
        registered(
            "approve_variant",
            |_, a| production::approve_variant(a),
            "Approve a proof",
            "Freezes a variant's current proof for printing, as Save and approve does in the app. Approving the same unchanged proof in the same print mode again does nothing. Changing the mode approves only the labels still to print; count any outstanding labels first. Look at render_proof first.",
            json!({"path": path(), "variant": variant(), "print_mode": print_mode(), "preview_stamp":{"type":"string","description":"Timestamp from render_proof, required for artwork containing date or time fields."}, "allow_hidden": {"type":"boolean","description":"Acknowledge that hidden artwork is omitted."}}),
            &["path", "variant"],
            EDIT,
        ),
        registered(
            "read_media_profile",
            |_, a| profiles::profile(a, false),
            "Read a media profile",
            "Reads the saved density, offset and swatch details for one printer and material pair.",
            json!({"printer":{"type":"string"},"stock":{"type":"string"},"ribbon":{"type":"string"}}),
            &["printer", "stock", "ribbon"],
            READ,
        ),
        registered(
            "save_media_profile",
            |_, a| profiles::profile(a, true),
            "Save a media profile",
            "Saves the density, offset and swatch details for one printer and material pair.",
            json!({"printer":{"type":"string"},"stock":{"type":"string"},"ribbon":{"type":"string"},"density":{"type":"integer"},"x":{"type":"integer","minimum":crate::units::OFFSET_DOTS.start(),"maximum":crate::units::OFFSET_DOTS.end()},"y":{"type":"integer","minimum":crate::units::OFFSET_DOTS.start(),"maximum":crate::units::OFFSET_DOTS.end()},"note":{"type":"string"},"photo":{"type":"string"},"measurement":profiles::measurement_schema(),"replace":{"type":"boolean"}}),
            &["printer", "stock", "ribbon", "density", "x", "y"],
            SET,
        ),
        registered(
            "check_print",
            |_, a| production::check_print(a),
            "Check a print job",
            "Runs every check a print job gets before Bluetooth is touched (printer model, printhead, label length, media, copies, density) and the job's print counts, without printing.",
            json!({
                "path": path(),
                "approval": {"type": "integer", "description": "Approval id from read_design or approve_variant."},
                "printer_id": {"type":"string","description":"Physical printer ID whose loaded supplies should be checked. Defaults to the remembered printer."},
                "print_mode": print_mode(),
                "use_profile":{"type":"boolean","description":"Apply the saved profile matching the proof stock, ribbon and printer."},
                "copies": {"type": "integer", "minimum": 1, "description": "Default: the labels still to print."},
                "density": {"type": "integer", "description": "Default: the person's setting, within the printer's range."},
            }),
            &["path", "approval"],
            READ,
        ),
        registered(
            "virtual_print",
            |_, a| production::virtual_print(a),
            "Print to the virtual printer",
            "Checks a job exactly as for a real printer, then saves the image the printer would receive as a PNG and returns it. Nothing is sent anywhere and no counts change.",
            json!({
                "path": path(),
                "approval": {"type": "integer"},
                "print_mode": print_mode(),
                "use_profile":{"type":"boolean","description":"Apply the saved profile matching the proof stock, ribbon and printer."},
                "copies": {"type": "integer", "minimum": 1},
                "density": {"type": "integer"},
            }),
            &["path", "approval"],
            EDIT,
        ),
        pages_tool("export_pdf", "Export PDF proofs", |_, a| {
            production::export_pages(a, crate::export::Format::Pdf)
        }),
        pages_tool("export_svg", "Export SVG proofs", |_, a| {
            production::export_pages(a, crate::export::Format::Svg)
        }),
        registered(
            "export_png",
            |_, a| production::export_png(a),
            "Export a proof PNG",
            "Save a 1-bit PNG, one pixel per printer dot. Choose a frozen approval number or a current variant.",
            json!({"path": path(), "variant": variant(), "approval":{"type":"integer","minimum":1,"description":"Use this saved approval's frozen mask."}, "to": {"type": "string"}}),
            &["path", "to"],
            EDIT,
        ),
        registered(
            "export_artwork_png",
            |_, a| production::export_artwork_png(a),
            "Export an artwork preview",
            "Saves one variant drawn smooth from its artwork, in its stock and ribbon colours, as a high-resolution PNG for showing customers. Not a proof: the label prints the 1-bit dots export_png saves.",
            json!({
                "path": path(),
                "variant": variant(),
                "to": {"type": "string", "description": "A new .png file."},
                "scale": {"type": "integer", "minimum": 1, "maximum": crate::artwork::MAX_SCALE, "description": "Pixels to the printer's dot (default 8). Very large labels get fewer."},
            }),
            &["path", "to"],
            EDIT,
        ),
        registered(
            "export_artwork_sheet",
            |_, a| production::export_artwork_sheet(a),
            "Export an artwork contact sheet",
            "Saves every variant drawn smooth in its own stock and ribbon colours on one PNG contact sheet for showing customers, each captioned with its quantity, name and detail under a header with the title, variant count, total labels, size, stock and ribbon.",
            json!({
                "path": path(),
                "to": {"type": "string", "description": "A new .png file."},
                "scale": {"type": "integer", "minimum": 1, "maximum": crate::artwork::MAX_SCALE, "description": "Pixels to the printer's dot for each label (default 4). A large sheet gets fewer."},
            }),
            &["path", "to"],
            EDIT,
        ),
        registered(
            "export_proof_sheet",
            |_, a| production::export_proof_sheet(a),
            "Export a proof sheet",
            "Saves an HTML sheet or a label-sized PDF of every variant (or only approved proofs) for someone to check before printing.",
            json!({
                "path": path(),
                "to": {"type": "string", "description": "An .html or .pdf file."},
                "approved_only": {"type": "boolean"},
            }),
            &["path", "to"],
            EDIT,
        ),
        registered(
            "import_csv",
            |_, a| production::import_csv(a),
            "Import order rows",
            "Imports rows from CSV or a workbook sheet. Map source columns to name, detail, quantity, stock, ribbon or a custom field. Use null to ignore a column. All rows must pass validation.",
            json!({"path": path(), "csv": {"type": "string", "description": "A CSV, XLSX, XLSM or ODS file."}, "sheet": {"type":"string","description":"Worksheet name for workbook imports."},
                "mapping": {"type":"object", "additionalProperties":{"type":["string","null"]}, "description":"Source header to destination field. Unspecified columns use their header."},
                "columns":{"type":"array","items":{"type":["string","null"]},"description":"Destination for every source column, in order; use this instead of mapping for repeated headers."},
                "preview":{"type":"boolean","description":"Inspect worksheet names, source columns, sample variants and validation messages without saving."},
                "review_token":{"type":"string","description":"Apply only the exact source and design revision previously previewed."},
                "confirm":{"type":"boolean","description":"Required true to replace existing rows when applying."},
                "replace": {"type":"boolean","description":"Replace existing variants, unless a row has a numbered approval. Defaults to appending."}
            }),
            &["path", "csv"],
            EDIT,
        ),
        registered(
            "export_csv",
            |_, a| production::export_csv(a),
            "Export variants to CSV",
            "Saves the variants as CSV, in the columns import_csv reads.",
            json!({"path": path(), "to": {"type": "string"}}),
            &["path", "to"],
            EDIT,
        ),
        registered(
            "list_assets",
            |_, a| library::list_assets(a),
            "List assets",
            "Reusable logos, text, codes and whole-design templates saved in Peelwell.",
            json!({
                "query": {"type": "string"},
                "kind": {"type": "string", "enum": ["logo", "text", "code", "template"]},
            }),
            &[],
            READ,
        ),
        registered(
            "place_asset",
            |_, a| library::place_asset(a),
            "Place an asset",
            "Adds a saved logo, text or code to a design as a layer, centred and sized to fit unless a position or size is given.",
            json!({
                "path": path(),
                "asset": {"type": "string", "description": "Asset id from list_assets."},
                "x_mm": {"type": "number"}, "y_mm": {"type": "number"},
                "width_mm": {"type": "number"}, "height_mm": {"type": "number"},
            }),
            &["path", "asset"],
            EDIT,
        ),
        registered(
            "save_asset",
            |_, a| library::save_asset(a),
            "Save an asset",
            "Saves a logo, text, code or a whole design as a template in the asset library for reuse.",
            json!({
                "name": {"type": "string"},
                "kind": {"type": "string", "enum": asset_kinds()},
                "text": {"type": "string", "description": "For text."},
                "value": {"type": "string", "description": "For codes."},
                "png_path": {"type": "string", "description": "For logo: a PNG, JPEG, WebP, BMP, GIF or SVG."},
                "design_path": {"type": "string", "description": "For template."},
            }),
            &["name", "kind"],
            EDIT,
        ),
        registered(
            "list_fonts",
            |_, a| library::list_fonts(a),
            "List fonts",
            "Font families text layers and the built-in layout can use: the bundled ones (the same on every computer), then the ones installed on this computer, each with the weights it has and whether it has italics.",
            json!({
                "query": {"type": "string", "description": "Only families whose name contains this."},
                "installed": {"type": "boolean", "description": "Include installed families. Default true."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 2000, "description": "Most installed families to list (default 200)."},
            }),
            &[],
            READ,
        ),
        registered(
            "list_printers",
            |_, a| library::list_printers(a),
            "List printer models",
            "Printers Peelwell can design for: resolution, printhead width, feed direction, longest label, media and density range.",
            json!({"all": {"type": "boolean", "description": "Include models Peelwell can't print to."}}),
            &[],
            READ,
        ),
        registered(
            "list_label_sizes",
            |_, a| library::list_label_sizes(a),
            "List label sizes",
            "Common roll sizes and the person's saved sizes, as the design's width and height on a printer, and whether each fits.",
            json!({"printer": {"type": "string", "description": "Default: the person's printer model."}}),
            &[],
            READ,
        ),
        registered(
            "printer_adapter",
            |_, a| library::printer_adapter(a),
            "Bluetooth adapter state",
            "Whether the Bluetooth adapter is ready, off or blocked. Read only; never changes the adapter.",
            json!({}),
            &[],
            READ,
        ),
        registered(
            "scan_printers",
            |_, a| library::scan_printers(a),
            "Scan for printers",
            "List printers of the target model's maker: nearby Bluetooth printers, Linux printer-class USB ports, and for Phomemo also printers already paired with this computer on Linux. Discovery never opens or pairs a printer.",
            json!({"printer":{"type":"string","description":"The target model. Defaults to the printer in the person's settings. Phomemo needs the experimental-printer setting."},"usb":{"type":"boolean","description":"List Linux printer-class USB ports instead of Bluetooth. The default for Brother targets."}}),
            &[],
            READ,
        ),
        registered(
            "app_status",
            |_, a| app::app_status(a),
            "What the app shows",
            "What the Peelwell window shows now: the open design, its selected variant and approval, whether it has unsaved edits or is printing, the latest message and labels_left when a verified roll balance is available.",
            json!({}),
            &[],
            READ,
        ),
        registered(
            "review_order",
            |_, _| app::order_action(|path| crate::control::Request::ReviewOrder { path }),
            "Review all variants",
            "Show proof thumbnails, quantities and dot warnings for the open saved design. The operator approves the sheet.",
            json!({}),
            &[],
            SET,
        ),
        registered(
            "queue_all",
            |_, _| app::order_action(|path| crate::control::Request::QueueAll { path }),
            "Queue all approved variants",
            "Add the remaining current proofs of the open saved design to Press, grouped by roll product. Each job still needs operator confirmation.",
            json!({}),
            &[],
            EDIT,
        ),
        registered(
            "queue_order",
            |_, a| app::queue_order(a),
            "Set queue collation",
            "Choose whether the Press queue prints one copy of each proof in turn or groups each proof's copies.",
            json!({"collated":{"type":"boolean"}}),
            &["collated"],
            SET,
        ),
        registered(
            "app_open",
            |_, a| app::app_open(a),
            "Open in the app",
            "Opens a design in the Peelwell window (starting it if needed) so the person can see it, optionally selecting a variant. Refused while the open design has unsaved edits.",
            json!({"path": path(), "variant": {"type": "integer", "minimum": 0}}),
            &["path"],
            SET,
        ),
        registered(
            "queue_add",
            |_, a| app::queue_add(a),
            "Queue an approved proof",
            "Adds a saved proof to the running window's print queue for operator confirmation. See app_status for order and remaining copies.",
            json!({"path":path(), "approval":{"type":"integer"}, "copies":{"type":"integer","minimum":1}}),
            &["path", "approval", "copies"],
            EDIT,
        ),
        registered(
            "app_show",
            |_, a| app::app_show(a),
            "Show a view in the app",
            "Switches the Peelwell window to the library, design, press, orders, history or settings, optionally selecting a variant or approval, e.g. to hand an approved proof to the person in Press.",
            json!({
                "view": {"type": "string", "enum": ["library", "design", "press", "order","orders", "history","stock","assets", "settings"]},
                "page":{"enum":["appearance","library","labels","workspace","features","files","printing","models","about"]},
                "variant": {"type": "integer", "minimum": 0},
                "approval": {"type": "integer"},
            }),
            &["view"],
            SET,
        ),
    ];
    listed.extend([
        registered(
            "app_select_variant",
            app::navigate,
            "Select a variant",
            "Select a variant by its zero-based index in the open window.",
            json!({"variant":{"type":"integer","minimum":0}}),
            &["variant"],
            SET,
        ),
        registered(
            "app_set_view",
            app::navigate,
            "Set canvas view",
            "Show the open design in artwork, print or dots view.",
            json!({"view":{"enum":["artwork","print","dots"]}}),
            &["view"],
            SET,
        ),
        registered(
            "app_refresh",
            app::navigate,
            "Refresh the window",
            "Reload the catalogue, stock, preferences and asset library from disk.",
            json!({}),
            &[],
            SET,
        ),
    ]);
    for (schemas, handler) in [
        (workspace::schemas(), workspace::call as Handler),
        (canvas::schemas(), canvas::call),
        (document_control::schemas(), document_control::call),
        (catalogue::tools(), catalogue::call),
        (orders::schemas(), orders::call),
        (calibration::schemas(), calibration::call),
        (stock::schemas(), stock::call),
    ] {
        listed.extend(schemas.into_iter().map(|schema| (schema, handler)));
    }
    listed
}

#[cfg(test)]
mod tests;
