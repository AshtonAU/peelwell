//! Peelwell Label Maker: the desktop workbench.
//!
//! `peelwell [project.peelwell]` opens a project at launch. Closing the window with unsaved
//! edits or a running print brings the window back with a prompt.

#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// First, so its macros reach every view.
#[macro_use]
extern crate peelwell;
use peelwell::i18n;

mod asset_view;
#[cfg(feature = "background-removal")]
mod background_view;
mod canvas;
mod desktop;
mod history_view;
mod label_view;
mod layer_view;
use peelwell::library;
mod library_view;
mod order_view;
mod printer_view;
use peelwell::settings;
mod settings_view;
mod shape_view;
mod stock_view;
mod ui;
mod ui_theme;
mod ui_view;
mod ui_widgets;

mod font_picker;
mod gallery;

use std::path::PathBuf;

use rune::{App, AppSpec, Key, KeyEvent, Tx};

use ui::{Action, AfterSave, Prompt, Studio, Tab};

fn poll(s: &mut Studio, clock: f64, tx: &mut Tx) -> bool {
    #[cfg(feature = "background-removal")]
    let background_changed = background_view::poll(s, clock, tx);
    #[cfg(not(feature = "background-removal"))]
    let background_changed = false;
    let paths = s.library.poll_paths(tx);
    let recovery = s.poll_recovery(clock, tx);
    s.observe_edit_focus(tx.focused());
    s.sync_title(tx);
    let radio = s.poll_printer(clock, tx) | s.poll_lineup();
    if s.gallery.open {
        return gallery::poll(s, tx) || radio || background_changed || paths || recovery;
    }
    let menu = library_view::settle_tile_menu(s);
    // A third click that didn't come in time leaves the double-click's word selected.
    let run = s
        .canvas
        .inline_run
        .is_some_and(|(_, at)| clock - at > canvas::TRIPLE_CLICK || s.canvas.inline.is_none());
    if run {
        s.canvas.inline_run = None;
    }
    let refinement = s.poll_refinement(tx);
    let dots = s.poll_dot_check(clock, tx);
    let artwork = s.poll_artwork(clock, tx);
    s.poll_thumbs(clock, tx)
        || dots
        || refinement
        || artwork
        || menu
        || run
        || radio
        || background_changed
        || paths
        || recovery
}

/// Window-wide shortcuts. Text fields keep their own edit keys (copy, paste, undo…); these
/// arrive here because no field takes them.
fn on_key(s: &mut Studio, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.prompt.is_some() || s.canvas.active_edit() {
        return false;
    }
    if s.gallery.open {
        if ev.key == Key::Escape {
            gallery::close(s);
            return true;
        }
        if ev.is_command('q') {
            s.request(Action::Quit, tx);
            return true;
        }
        return false;
    }
    let shift = ev.mods.shift;
    if ev.is_command(',') {
        if s.settings_open {
            s.close_settings();
        } else {
            s.show_settings();
        }
    } else if s.settings_open {
        return false;
    } else if ev.is_command('k') {
        s.show_library();
        tx.focus("library-query", true);
    } else if s.library_open
        && s.library.filter == library::Filter::Stock
        && ev.key == Key::Escape
        && stock_view::back(s, tx)
    {
        return true;
    } else if s.library_open && !ev.is_command('n') && !ev.is_command('o') && !ev.is_command('q') {
        return false;
    } else if s.history_key(ev) || (s.tab == Tab::Artwork && s.layer_key(ev, tx)) {
        return true;
    } else if ev.is_command('s') {
        if shift {
            s.save_as(tx, AfterSave::Nothing)
        } else {
            s.save(tx, AfterSave::Nothing)
        }
    } else if ev.is_command('o') {
        s.request(Action::Open, tx);
    } else if ev.is_command('n') {
        s.request(Action::New, tx);
    } else if ev.is_command('q') {
        s.request(Action::Quit, tx);
    } else if ev.is_command('e') {
        s.export_png(tx);
    } else if ev.is_command('p') {
        s.ask_print();
    } else if ev.is_command('y') {
        s.toggle_artwork();
    } else if ev.is_command('1') {
        s.open_tab(Tab::Artwork);
    } else if ev.is_command('2') {
        s.open_tab(Tab::Press);
    } else if ev.is_command('3') {
        s.open_tab(Tab::Order);
    } else if ev.is_command('4') {
        s.open_tab(Tab::History);
    } else if ev.key == Key::Enter && ev.mods.cmd {
        s.approve(tx);
    } else if ev.mods.alt && ev.key == Key::Up {
        s.step_variant(-1);
    } else if ev.mods.alt && ev.key == Key::Down {
        s.step_variant(1);
    } else {
        return false;
    }
    true
}

/// The window is already hidden when this runs. With nothing at risk the app quits; otherwise
/// the window comes back with the matching prompt.
fn on_close(s: &mut Studio, tx: &mut Tx) {
    if matches!(
        s.prompt,
        Some(Prompt::WritingBackup | Prompt::RestoringBackup)
    ) {
        if let Some(handle) = &s.handle {
            handle.open();
        }
        return;
    }
    if s.job.is_some() {
        s.prompt = Some(Prompt::QuitWhilePrinting);
    } else if s.dirty() {
        s.prompt = Some(Prompt::Unsaved(Action::Quit));
    } else {
        tx.quit();
        return;
    }
    if let Some(handle) = &s.handle {
        handle.open();
    } else {
        // Without a handle the window can't come back, so don't strand the process.
        tx.quit();
    }
}

fn main() {
    #[cfg(unix)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--commit-queue")) {
        ui::queue::run_commit();
    }
    use peelwell::cli;
    let test_home = peelwell::dirs::check_test_home();
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    let (name, flag, usage) = if first.as_ref().is_some_and(|arg| arg == "--edit-layers") {
        ("peelwell-layers", arguments.next(), k!("cli.layers_usage"))
    } else {
        ("peelwell", first, k!("cli.usage"))
    };
    if cli::print_information(name, flag, || println!("{}", cli::message(usage))) {
        return;
    }
    let args = rune::extra_args();
    let artwork = args.first().is_some_and(|arg| arg == "--edit-layers");
    let mut positionals = args[usize::from(artwork)..].iter();
    if let Some(flag) = positionals.clone().find(|arg| arg.starts_with('-')) {
        cli::unknown_argument(flag.as_ref());
    }
    let open = positionals.next().map(PathBuf::from);
    let variant = if artwork {
        if open.is_none() {
            eprintln!("{}", cli::message(k!("cli.layers_usage")));
            std::process::exit(2);
        }
        let index = positionals
            .next()
            .map(|arg| arg.parse::<usize>())
            .transpose();
        match index {
            Ok(index) if positionals.next().is_none() => Some(index.unwrap_or(0)),
            _ => {
                eprintln!("{}", cli::message(k!("cli.layers_usage")));
                std::process::exit(2);
            }
        }
    } else if let Some(extra) = positionals.next() {
        cli::unknown_argument(extra.as_ref());
    } else {
        None
    };
    if test_home {
        assert!(
            rune::tooling::is_headless(),
            "test attempted to open a native window"
        );
    }
    ui::install_panic_report();
    #[cfg(windows)]
    let _window_lock = match peelwell::control::mark_open_window() {
        Ok(file) => file,
        Err(e) => {
            eprintln!("Could not protect open designs from concurrent edits: {e}");
            std::process::exit(1);
        }
    };
    rune::prewarm_gpu();
    const FLATPAK_ID: &str = "io.github.AshtonAU.Peelwell";
    rune::set_app_id(
        if std::env::var("FLATPAK_ID").as_deref() == Ok(FLATPAK_ID) {
            FLATPAK_ID
        } else {
            "peelwell"
        },
    );
    let spec = AppSpec {
        min_size: Some((1100.0, 720.0)),
        fonts: ui_theme::fonts(),
        families: (ui_theme::UI_FAMILY, ui_theme::MONO_FAMILY),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Peelwell", (1240.0, 820.0), Studio::boot, ui_view::view)
    };
    // An update installed from Settings starts once this process has quit.
    rune::fast_exit(settings_view::start_installed_update);
    let app = App::new(spec);
    let handle = app.handle();
    ui::bridge::start(&handle);
    app.init(move || {
        let mut s = Studio::launch(handle, open);
        if let Some(index) = variant {
            if s.path.is_none() || index >= s.project.variants.len() {
                eprintln!(
                    "{}",
                    s.notice
                        .as_ref()
                        .map_or("Selected variant does not exist.", |n| n.text.as_str())
                );
                std::process::exit(1);
            }
            s.layer_panel = true;
            s.master_inspector = true;
            s.select_variant(index);
        }
        s
    })
    .keep_running()
    .on_focus(|studio, focused, _| {
        if !focused {
            studio.end_typing();
        }
    })
    .on_close(on_close)
    .run();
}
