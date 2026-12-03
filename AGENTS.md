# Working on Peelwell

Peelwell is a native label designer for NIIMBOT printers and selected experimental Phomemo and Brother printers, in Rust 2024 with the Rune UI framework. Read `README.md` for what it does and `docs/roadmap.md` for what's next.

## Layout

The library crate (`src/lib.rs`) holds everything without a window:

| Module | What it holds |
| --- | --- |
| `model` | The design document, approvals and their print counts. |
| `arrange`, `artwork`, `shapes`, `svg_artwork`, `tables` | Layout operations and drawing. |
| `background`, `dotcheck`, `export`, `import` | Picture processing, proof checks and interchange. |
| `fields`, `numbering`, `roll`, `profiles` | Variable data, production records and calibration. |
| `fonts`, `rich_text`, `typeset`, `template_layout`, `templates` | Text layout and reusable designs. |
| `brother/` | Experimental USB raster printing. |
| `library/` | The project catalogue. |
| `settings.rs` | Preferences. |
| `layers` | Placed artwork. |
| `raster` | 1-bit proofs. |
| `codes` | Linear and matrix codes, QR content helpers and error correction. |
| `image_prep` | Picture decoding, kept sources, adjustments and dithering. |
| `units` | Lengths and shared limits. |
| `dirs` | Folders and atomic writes. |
| `labels` | Roll sizes. |
| `printers` | The model catalogue and support tiers. |
| `device` | Scan, verify, print, the virtual printer and fit. |
| `link` | Byte channels shared by the printer drivers, Linux printer-class USB ports, and the Bluetooth pairing check. |
| `niimbot/` | Peelwell's own printer driver: framing, requests and replies, rows, sessions and routines, the model table, Bluetooth LE and USB serial, and a simulated printer for tests. |
| `phomemo/` | The experimental Phomemo driver: catalogue, ESC/POS and TSPL pages, status, Bluetooth LE credits, Linux USB and Bluetooth serial, and a simulated printer. |
| `batch` | CSV import and export, and proof sheets. |
| `assets` | The asset library. |
| `agent/` | Tools for AI agents. |
| `control` | The app's control-socket protocol. |

The app (`src/main.rs`) holds the window:

| Module | What it holds |
| --- | --- |
| `ui/` | The `Studio` state and its actions. `ui/bridge.rs` is the control socket and follows the open file on disk. |
| `ui_view/`, `library_view/`, `settings_view/`, `*_view.rs` | Views. |
| `ui_theme.rs`, `ui_widgets.rs` | The look and the shared controls. |
| `i18n/`, `canvas`, `desktop`, `font_picker`, `gallery` | Translations, editing, desktop integration and pickers. |

Companion programs are in `src/bin/`:

| Program | What it does |
| --- | --- |
| `peelwell-device` | Adapter, scan, models, read-only verify, offline checks. |
| `peelwell-order` | CSV and proof sheets. |
| `peelwell-layers` | Opens the main workspace on a design’s layers. |
| `peelwell-mcp` | The MCP server; see `docs/agents.md`. |

## Commands

```sh
cargo fmt
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked                       # unit, driver, MCP and headless app tests
./packaging/install-linux.sh              # build and install for this user
./packaging/release-linux.sh              # tests, then a tarball in dist/
```

The app runs headless for tests and screenshots, for example `peelwell --script steps.json --snap out.png --size 1280x800`. Use `--tree tree.json` to dump the element tree, and `--at mark:name` to capture at a script mark. `tests/workflows.rs` shows the pattern.

## Rules

- **Design.** Every screen follows `docs/design.md`: the tokens, the 4/8 spacing grid, structure through space rather than borders, one primary action, every state designed, both themes, and the screenshot-and-score loop with nothing below 4.

- **Never print, feed or pair.** Don't send anything to a real printer, update firmware, change Bluetooth settings or pair devices. Check print paths with the simulated printer (`PEELWELL_SIMULATED_PRINTER=ok`) or the virtual printer.
- **No test touches hardware.** Unit tests, and any run with `PEELWELL_SIMULATED_PRINTER` set, can't reach BlueZ, btleplug, serial ports or USB printer ports: every discovery and connection path checks `link::hardware_blocked()` first. Keep it that way for new paths.
- **Sandbox every app run.** Point `HOME` (with the `XDG_*` variables unset) or `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_DATA_HOME` at a temporary folder. Never touch the real `~/.config/peelwell`, `~/.local/state/peelwell` or `~/.local/share/peelwell`.
- **Independent code.** Everything here is written for Peelwell. Don't copy, port or cite code, data or documents from other NIIMBOT projects, and don't name them in code, docs or commits.
- **Keep the safety checks.** Approvals freeze dots, and print counts are saved before every job. A job only goes to the model, printhead and media it was approved for. Don't weaken these to make something work; add a test instead.
- **One rule, one place.** Limits live in `units` and `layer_limits`, and file writes go through `dirs::atomic_write`. The agent tools call the same model functions the app does.
- **Tests with changes.** Add focused tests for new behaviour. The suite, strict Clippy and `cargo fmt` must pass before a commit.
