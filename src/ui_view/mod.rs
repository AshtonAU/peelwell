//! The workbench: a top bar over the desk, the variants panel floating on the left, the label
//! on the desk in the middle with its toolbar under it, and the inspector floating on the
//! right. Notices have their own row below the workspace.

mod calibration;
pub(crate) mod canvas_controls;
mod press;

use peelwell::{Layout, Ribbon, Stock};
use rune::{
    Align, Color, Cursor, Cx, El, Key, KeyEvent, LiveRegion, ScrollSpec, Side, Tx, col, el, icon,
    row, spacer, text,
};

use crate::ui::{
    Action, AfterSave, ApprovalStatus, Menu, Numeric, Prompt, Studio, Tab, Tone, ribbon_name,
    stock_name,
};
use crate::ui_theme::{
    CONTROL_H, Elevation, FLOAT_GAP, Pal, R_CONTROL, R_PANEL, R_ROW, icons, pal, ribbon_chip, ty,
};
use crate::ui_widgets::{
    FieldSpec, Kind, Segment, button, field, hairline, icon_button, icon_text_button, overline,
    scoped_section, segmented, segmented_sized, swatch_row, tone_colors,
};

mod dialogs;
mod dot_check;
mod export;
mod inspector;
mod masthead;
pub(crate) mod menus;
mod rail;
mod refinement;
mod stage;
mod status;

use dialogs::*;
use inspector::*;
use masthead::*;
use menus::*;
use rail::*;
use stage::*;
use status::*;

/// The top bar's height.
const MAST_H: f32 = 60.0;
const INSPECTOR_PAD: f32 = 20.0;

/// Panel widths for a window `width` points wide: roomy from 1360, narrower below so the
/// label keeps its room at the 1100-point minimum.
pub(crate) fn panel_widths(width: f32) -> (f32, f32) {
    if width >= 1360.0 {
        (280.0, 312.0)
    } else if width >= 1200.0 {
        (264.0, 300.0)
    } else {
        (244.0, 296.0)
    }
}

/// The Design workspace: the variants panel, the label on the desk and the inspector.
fn design_body(s: &Studio, p: Pal, width: f32, area: [f32; 2], cx: &Cx<Studio>) -> El {
    let (rail_w, inspector_w) = panel_widths(width);
    row()
        .key("design")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(FLOAT_GAP)
        .pt(8.0)
        .pb(FLOAT_GAP)
        .child(if s.layer_panel {
            crate::layer_view::palette(s, rail_w)
        } else {
            variant_rail(s, p, rail_w)
        })
        // The inspector casts a shadow into the desk. The proof must cover it.
        .child(workbench(s, p, area, cx).paint_order(1))
        .child(inspector(s, p, inspector_w))
}

pub fn view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    // Resolved every frame: Rune re-runs the view when the desktop switches between light and
    // dark, and a changed setting re-runs it too.
    let dark = s.prefs.settings.appearance.dark(cx.system_dark());
    crate::ui_theme::set_mode(crate::ui_theme::Mode::from_dark(dark));
    let p = pal();
    let width = cx.layout_size("root").map_or(1240.0, |size| size[0]);
    let mut design = false;
    let mut root = if s.gallery.open {
        let grid_width = cx
            .layout_with("template-grid", |rect| rect[2])
            .unwrap_or(480.);
        crate::gallery::view(s, p, grid_width)
    } else if s.settings_open {
        crate::settings_view::view(s, cx)
    } else if s.library_open {
        crate::library_view::view(s, cx)
    } else {
        let area = cx.layout_size("stage-area").unwrap_or([600.0, 520.0]);
        let body = match s.tab {
            Tab::Order if s.features().order => {
                crate::order_view::view(s, p, width, cx.env().scale)
            }
            Tab::History if s.features().history => crate::history_view::view(s, p, width),
            Tab::Press => press::workspace(s, p, cx.layout_size("root").unwrap_or([width, 820.0])),
            Tab::Artwork | Tab::Order | Tab::History => {
                design = true;
                design_body(s, p, width, area, cx)
            }
        };
        let root = col()
            .key("root")
            .w_full()
            .h_full()
            .fill(p.chrome)
            .child(masthead(s, p, width))
            .child(body);
        match cx.layout_size("root") {
            Some(size) if design => root.shape(desk_dots(p, size)),
            _ => root,
        }
    };
    let notice_left = if s.settings_open {
        crate::settings_view::page_left(width)
    } else if s.library_open {
        crate::library_view::page_left(width)
    } else if s.tab == Tab::Press {
        press::page_left(width)
    } else {
        FLOAT_GAP
    };
    root = root.child(toast(s, p, width, notice_left));
    if let Some(menu) = s.menu.filter(|_| !(s.library_open || s.settings_open)) {
        let [scrim, list] = menu_layer(
            s,
            p,
            menu,
            cx.layout_size("root").map_or(820.0, |size| size[1]),
        );
        root = root.child(scrim).child(list);
    }
    if s.properties.fonts.open
        && design
        && s.master_inspector
        && let Some(font) = picked_family(s)
    {
        let [scrim, list] = crate::font_picker::menu(
            "font-field",
            &s.properties.fonts,
            &font,
            |s: &mut Studio| &mut s.properties.fonts,
            |s: &mut Studio, family| s.set_family(family),
        );
        root = root.child(scrim).child(list);
    }
    if s.label_fonts.open && design && s.master_inspector {
        let [scrim, list] = crate::font_picker::menu(
            "label-font",
            &s.label_fonts,
            &s.project.master.label_font,
            |s: &mut Studio| &mut s.label_fonts,
            |s: &mut Studio, family| s.set_label_font(family),
        );
        root = root.child(scrim).child(list);
    }
    if let Some(prompt) = &s.prompt {
        root = root.child(dialog(s, p, prompt));
    }
    if design && s.prompt.is_none() && s.menu.is_none() && s.job.is_none() {
        let area = cx.layout_size("stage-area").unwrap_or([600., 520.]);
        let percent = stage::zoom_percent(s, area, cx.env().scale);
        root = root
            .on_key(move |s: &mut Studio, e, _| {
                if e.is_command('+') || e.is_command('=') || e.is_command('-') {
                    s.canvas.step_zoom(percent, !e.is_command('-'));
                    true
                } else {
                    false
                }
            })
            .on_paste_content(|s: &mut Studio, content, _| s.paste_layers(content));
    }
    root
}

/// Where focus starts in the printer panel when something other than its chip opens it.
pub(crate) fn printer_panel_first(s: &Studio) -> String {
    press::printer_panel_focus(s, false)
}

pub(crate) fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// The desk's faint dot grid, every 24 points, for a window `size` points large.
fn desk_dots(p: Pal, size: [f32; 2]) -> rune::Shape {
    const STEP: f32 = 24.0;
    let ink = p.desk_dot;
    let mut shape = rune::Shape::new();
    let mut y = STEP / 2.0;
    while y < size[1] {
        let mut x = STEP / 2.0;
        while x < size[0] {
            shape = shape.line([x, y], [x + 0.01, y], 2.0, rune::LineCap::Round, ink);
            x += STEP;
        }
        y += STEP;
    }
    shape
}

use crate::ui_widgets::sheet;

/// The family the inspector's font field shows: the selected text layer's, or the chosen table
/// cells'.
fn picked_family(s: &Studio) -> Option<String> {
    let i = s.layer_index()?;
    match &s.project.master.layers[i].kind {
        peelwell::LayerKind::Text { font, .. } => Some(font.clone()),
        peelwell::LayerKind::Table { table } => {
            let (_, area, _) = s.table_target()?;
            Some(
                table
                    .resolved(area.top, area.left, s.project.master.dpi)
                    .font,
            )
        }
        _ => None,
    }
}
