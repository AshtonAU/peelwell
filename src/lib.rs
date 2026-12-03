//! Self-contained label documents, immutable print proofs and device access.
extern crate self as peelwell;
#[macro_use]
pub mod i18n;
pub mod agent;
pub mod arrange;
pub mod artwork;
pub mod assets;
#[cfg(feature = "background-removal")]
pub mod background;
pub mod batch;
mod brother;
pub mod calibration;
pub mod cli;
mod codes;
pub mod control;
pub mod device;
pub mod dirs;
pub mod dotcheck;
pub mod export;
pub mod fields;
pub mod fonts;
pub mod image_prep;
pub mod import;
pub mod labels;
mod layers;
pub mod library;
pub(crate) mod link;
mod model;
pub(crate) mod niimbot;
pub mod numbering;
pub mod order;
pub(crate) mod phomemo;
pub mod print_log;
pub mod printers;
pub mod profiles;
mod raster;
pub mod recovery;
pub mod refine;
pub mod rich_text;
pub mod svg_artwork;
pub mod tables;
pub mod templates;
pub use rich_text::TextSpan;
pub mod roll;
pub mod shapes;
pub mod stock;
mod template_layout;
pub use template_layout::TemplateField;
mod typeset;
pub mod units;
pub mod update;

pub use codes::{
    QR_HELPERS, QrContent, QrEcc, WifiSecurity, check_code_layer, check_code_layer_at, check_value,
    layer_payload, layer_payload_at, qr_minimum_dots,
};
pub use image_prep::{Dither, ImageAdjust, ImageSource};
pub use layers::{CodeKind, Layer, LayerKind, Wrap, is_bold, text_weight};
pub use layers::{KnockoutSpread, TextArc};
pub use raster::knockout::SpreadDifference;
pub mod layer_limits {
    //! Limits a layer must meet, shared by the model and the layer editor.
    pub use crate::layers::{
        ALIGNS, EDITABLE_FONT_SIZE, FONT_SIZE, LETTER_SPACING, LINE_HEIGHT, MAX_CODE_BYTES,
        MAX_LAYERS, MAX_OUTLINE, MAX_SVG_BYTES, MAX_TEXT_CHARS, POLYGON_SIDES, POSITION,
        SHAPE_STROKE, SIZE, VALIGNS, WEIGHT, right_angle,
    };
}
pub use model::{
    Approval, ApprovalOrigin, DesignVersion, DiskChange, Identity, Layout, Logo, Master, Media,
    PrintMode, Project, RendererRevision, Ribbon, Stock, TransferWriter, Variant, new_id,
};
pub use raster::Mask;

/// Editing dots and the first layer that must be corrected before approval.
pub struct EditingProof {
    pub mask: Mask,
    pub layer: Option<usize>,
    pub reason: Option<String>,
}

pub mod preferences;
pub mod settings;
