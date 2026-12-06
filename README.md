# Peelwell

A native label designer for NIIMBOT Bluetooth label printers, with selected Brother and Phomemo printers available experimentally, written in Rust with the [Rune](https://github.com/anomalyco/rune) UI framework. Design a label once, make as many variants as you need, approve the exact dots that will print, and keep count of what has been printed.

![Peelwell's design workspace: a spice-jar label with its variants, the proof with its printable-edge guide, and the printer and label inspector](docs/screenshots/design.png)

> **Before you print:** Peelwell prints real batches on a NIIMBOT M3 (protocol 3.02) over USB on Linux. That is the only printer and platform proven on hardware so far. Other printers are checked dot for dot against a simulated printer, but their feed, margins and density on real hardware are unproven, and the Windows and macOS builds are previews. Start with the virtual printer, then print one label on a cheap roll.

## What it does

- **Protected exports and restores.** Proofs and artwork can be saved alongside a design. Peelwell refuses to replace a design with an export, and leaves a newly created design intact if it appears during a library restore.

- Choose a printer and usual roll at first launch, then open a template. Settings ▸ Library reopens setup and saves or restores a ZIP of your library, designs, stock, media profiles, preferences and assets.

- Review all variant proofs and quantities together in Order or Press. Queue approved variants by roll product and pick up the saved queue next time.

- Track individual label rolls and ribbons in [Stock](docs/stock.md), choose a product in Order and split a print run when the loaded roll runs short. Correct a recorded balance from Press, or count a run in Stock if its design is gone.

- **Orders.** Record a job reference, due date and postage details. Edit quantities or materials across selected variants and replace text in names, details and custom fields.
- Press shows the NIIMBOT printer’s confirmed count, a progress bar and the estimated time remaining during a batch. Stop after a label, count any uncertain copies, or prepare extra copies of an approved proof with their own print history.

- **Designs with variants.** One master design (header, brand, logo, text, codes, shapes) with named variants, each with its own name, detail line, quantity, stock and ribbon. Edit the master once and every variant follows.
- **Barcodes and QR.** Choose from 16 symbologies including Aztec, GS1-128 and GS1 DataMatrix. Enter GS1 identifiers in parentheses to check and caption the code. QR helpers support links, contacts, Wi-Fi and map coordinates.
- **Pictures as dots.** Import PNG, JPEG, WebP, BMP or GIF. Adjust gamma and tone, crop, rotate, flip and choose from eight dithers including blue noise. The design keeps the greyscale source for later edits.
- **Text effects and scripts.** Curve a title around a seal, outline letters, add underlines or strike out a price. Select part of a text box to change its weight, italic, size or underline. Multilingual layers shape mixed-direction text and find installed faces for missing letters.
- **Data merge.** Import a CSV or an XLSX, XLSM or ODS sheet and pick the label field for each column from a list. The preview notes formula cells, flags missing cached results and numbers mapped to text that could lose spreadsheet formatting. Save older XLS or XLSB workbooks as XLSX, ODS or CSV first. Use named fields in text, codes and PNG filenames. Edit values in Order and export CSV, HTML or label-sized PDF proofs.
- **Dates and serials.** Insert a packing date, offset an expiry date or number a run. Approve the displayed date and time. Each counter only counts up, whatever you change on the label; **Start a new series…** with a distinct prefix or suffix counts from a lower number. Press checks every numbered label before dispatch. On NIIMBOT runs it saves each completed transfer and keeps the untouched suffix available if the run stops. Copied designs with numbering history start a new series of their own.
- **Typography for labels.** Twelve bundled families (condensed, sans, rounded, serif, mono and handwritten) plus your installed fonts, with weights, italics, kerning, letter spacing and line height. Text runs over several lines, wraps, shrinks to fit, justifies, turns to capitals or stacks vertically, and small type is tuned to stay legible in 1-bit dots.
- **Tables.** Nutrition panels, spec sheets, cable schedules and parts lists as one layer: rows and columns in millimetres or sharing the space, merged cells, outer and inner rules in whole dots, and an inverted header row. Each cell has its own type and fits its text, with the same fields, dates and serials as text. Add ▸ Table sweeps out the size; double-click a cell to type, Tab to the next, drag dividers to resize and right-click for insert, delete, merge and split.
- **Vector pictures.** Add your own SVG, resize, rotate and mirror it on the canvas. The design retains the vectors and draws them at the printer resolution.
- **Edit on the proof.** Edit text where it sits, in its own font on the label's stock: a double-click takes a word, a triple-click all of it, and Tab moves to the next text. Select, move, resize and rotate artwork with the pointer or the keyboard, and right-click anything for its actions. Group, lock, hide, align and distribute layers. Rulers, a grid and snapping help place them on the printer dots.
- **Label file import.** Import gLabels, DYMO Label, DYMO Connect and P-touch artwork in the background from the library. See [Importing label artwork](docs/importing.md). Unsupported objects stay in the design and block approval.
- **PDF and SVG.** Export one variant, all variants or frozen approvals at label size. Lay out multiple proofs on A4 or Letter with margins and optional cut marks.
- **Exact proofs.** Print and Dots show square printer dots at 100%, 200% and 400%. Fit samples the nearest dot. An edge guide marks the printhead and feed limits. Barcode conflicts stay visible while you fix the offending layer.
- **Artwork and Print views.** Switch the canvas between **Artwork**, the design drawn smooth from its own text, vectors and kept pictures in the label's colours, and **Print**, the exact dots that print; **Dots** shows them black on white. Ctrl+Y flips between Artwork and Print, and the choice is kept. Editing, guides and dot check markers line up in every view. Export a high-resolution artwork preview or a contact sheet of every variant as PNG for customers; proofs and printing only ever use the dots.
- **Refine a design.** Measure printed ink and gaps across variants, fit names to one size, compose centred field lines and align text by its ink. Design ▸ Refine checks the clearance between white lettering and the edge of its printed background and flags glyph dots lost at a text-box edge. Apply an undoable fit when it works for every variant.
- **Dot check.** Each proof is checked dot by dot for loose specks, pinholes, one-dot hairlines that ink spread may close or drop, and small letters whose counters fill in. Warnings sit under the label, point at the layer and the spot, and never block approval.
- **Crisp printed type.** New designs fit small letters to the printer grid. In an older design, choose **Design → Use crisp printed type** and approve the variants again. Earlier approvals keep their dots and serial layouts.
- **Approvals that can't drift.** Approving a variant freezes its dots, size, printer and media. Later edits make a new revision to approve; earlier proofs stay printable as they were.
- **Print history and diagnostics.** History dates each approval and run. Settings ▸ About can copy the last print log or open its folder. Logs keep the last 20 sessions, with image bytes omitted.
- **Updates when you ask.** Settings ▸ About checks GitHub for a newer release and shows its notes. A copy installed with `install.sh` can install it after checking its size and SHA-256, then restart into it; package-manager, Flatpak and AppImage installs update the way they were installed. The private release list needs a GitHub sign-in (`GITHUB_TOKEN`, `GH_TOKEN` or `gh auth login`). An optional check at launch is off by default.
- **Recover artwork.** After five idle seconds, unsaved edits have a recovery copy. Reopen the design after a crash and choose **Restore unsaved changes** to open that artwork as a separate copy.
- **Counted printing.** Approve and print a sample in one step from the design, through the same approval and confirmation. Queue approved proofs from several designs, grouped by proof or collated one copy at a time. Press shows the tagged roll balance and can split a batch across rolls. Each job has its own reservation and count.
- **Print mode.** With experimental printers allowed, choose Speed on a verified NIIMBOT printer that lists it. The mode is frozen with the proof, and changing it approves the labels still to print.
- **Line-up labels.** Line up a new roll with a label of your own, such as a promotional label to keep, instead of a test label. List its design in Settings ▸ Printers and connections; when it matches the job's printer and label size, Press offers **Print a line-up label…** beside the test label. It goes through the same checks and confirmation, is counted on its own design, and never counts toward the order.
- **Measured print quality.** In Press, open the printer menu and choose **Calibration → Compare** to make one native test label per density. Record the winning density, four surviving widths and a knockout column for that ribbon and stock. Refine flags features below those limits. The reversed-text inspector previews an optional one-dot spread.
- **Print calibration.** A ruled alignment chart helps measure printer offsets. Save density and dot offsets for a stock and ribbon, with a note and an optional swatch photo. Press previews the adjusted dots. A shift that would lose any approved ink blocks the job.
- **Printer connection.** Choose Bluetooth LE or a Linux USB serial port in Press. Cancel a scan or connection check in the printer panel. Press checks the tagged roll size against the approved proof before sending. Choose **Try the virtual printer** directly in Press to save the dots as a PNG.
- **A library.** Drag designs onto a project or back to Quick labels. Undo a move, find recent or pinned designs, and rename or duplicate a design from its tile or with a right-click.
- **Template gallery.** Browse 32 editable designs for kitchen, workshop, post, office, garden, shop and home, alongside your saved templates. Thumbnails show the actual one-bit proof.
- **Roll sizes.** Choose family-specific stock or use a recognised roll tag to size a design. [Roll catalogue](docs/label-sizes.md).
- **Only what you need.** Settings ▸ Features turns off Orders, History, the asset library, stock and ribbon colours, or the sample step, without deleting anything.
- **File sharing.** Save designs in a Syncthing, Nextcloud or Dropbox folder. Open designs flag recognised conflict copies. [Syncing designs and print counts](docs/sharing.md).
- **Seven languages.** The interface speaks English, German, Spanish, French, Brazilian Portuguese, Japanese and Simplified Chinese, following the system's language or the one chosen in Settings ▸ Appearance, and switches without a restart. Counts follow the language's plurals and digit grouping; label artwork keeps its own words. [Translating Peelwell](docs/translating.md).
- **Light or dark.** Peelwell follows your system's light or dark mode ([the design workspace in light mode](docs/screenshots/design-light.png)). Settings ▸ Appearance can keep it light or dark instead.

![The library: projects in the sidebar, design tiles with their approvals, and the sample design](docs/screenshots/library.png)

## Printers

With experimental printers enabled, Peelwell also prints to the Phomemo M110, M120, M220, D30, D35 and PM-241-BT over Bluetooth LE and, on Linux, a printer-class USB port or an existing Bluetooth serial pairing. All six are untested on hardware.

Linux also supports the Brother PT-P750W and QL-800 through USB with experimental printers enabled. Both drivers have been exercised in simulation. Supported media and connection details are in [Printer connections](docs/printer-connections.md).

Peelwell knows 77 NIIMBOT models:

| Tier | Models | What it means |
| --- | --- | --- |
| Supported, untested | 8, including the M3, D11, D110 and B21S | Peelwell has a print routine for the model and knows its printhead width, from its model table or from the printer itself. Its tests print a chart through every routine the model's printer could choose. Not yet tested on a real printer. |
| Experimental | 55 | Peelwell picks the routine from what the printer reports when it connects, and refuses if none fits. Off unless you allow it in Settings ▸ Printer models. |
| Not supported | 14 | Rebadged printers that speak another maker's protocol, and models that share their ID with another model. |

The full list, with resolution, printhead, feed direction, media and the longest label for each model, is in the [compatibility table](docs/compatibility.md). Before every job the printer must identify itself as the model the proof was approved for, with a printhead that fits and, when the roll has a tag, matching labels.

![Choosing the printer a design is laid out for](docs/screenshots/printer-model.png)

## Install

Each [GitHub release](https://github.com/AshtonAU/peelwell/releases) attaches the Linux tarball and its SHA-256. The other packages are built by GitHub Actions on version tags; download the matching workflow artifact and extract it to get the package inside.

### Linux

- **Tarball** — Build locally with `./packaging/release-linux.sh` or download a matching build. Unpack `peelwell-1.0.0-linux-x86_64.tar.gz` and run `./install.sh` inside the extracted directory. This installs the five programs in `~/.local/bin` and adds a menu entry. Run the included `./uninstall.sh` to remove the installation.
- **AppImage** — Make `Peelwell-x86_64.AppImage` executable and launch it. The AppImage uses the system FUSE 3 and zstd libraries. Rendering needs Vulkan, either a GPU driver or Mesa's software implementation.
- **Flatpak** — With the Flathub remote configured, run `flatpak install --user ./io.github.AshtonAU.Peelwell.flatpak`, then `flatpak run io.github.AshtonAU.Peelwell`. For USB serial printing, install the Linux tarball, AppImage or Arch package. The Flatpak grants Bluetooth access and its sandbox excludes serial devices. Save designs in Documents, where the package can create the temporary and lock files used for safe saves. To allow another folder, use `flatpak override --user --filesystem=/absolute/folder io.github.AshtonAU.Peelwell`.
- **Arch Linux** — [AUR recipes](packaging/aur/) build from a tagged source release or repackage its binary tarball. From the chosen recipe directory run `makepkg -si` once its release sources are available.

To build from the checkout, install the pinned Rust toolchain, a C toolchain, pkg-config, D-Bus, Wayland, XKB and fontconfig development files, and run `./packaging/install-linux.sh`. On x86-64 Linux, the tarball installation, AppImage, installed Flatpak and source-built Arch package each opened the library in a headless check. The binary Arch package contains the same executable as the tested tarball. Printer workflows were exercised with the simulator.

Local background removal is an optional build feature, left out of the default build to keep the app small (it adds about 22 MB). Build it with `cargo build --locked --release --features background-removal`; Settings ▸ Features then offers a 4.6 MB model download over HTTPS, checked against its SHA-256. Designs with saved foreground masks open and render in every build.

### Windows

Extract the entire x86-64 zip into one folder and launch `peelwell.exe`. Keep the companion commands beside it. Rendering uses Direct3D 12. All five programs cross-link on Linux with MinGW and build natively in Windows CI. The Windows build is a preview: it hasn't been run against a real printer.

Window control from another program is unavailable on Windows. Open designs directly in Peelwell and close its windows before editing saved designs through MCP.

### macOS

Open the universal disk image and drag **Peelwell** to **Applications**. The bundle targets macOS 13 or later on Apple silicon and Intel. Allow Bluetooth access when using a printer. You can change that permission in **System Settings ▸ Privacy & Security ▸ Bluetooth**. Release builds can be signed and notarized when credentials are configured. Unsigned-distribution builds use an ad hoc app signature.

The macOS workflow builds both architectures, checks the slices and exercises the packaged app on its native runner. The macOS build is a preview: some file-handling tests still fail there, and the disk image and native launch need verification on a Mac.

## Using it

1. **Start a design.** Open **New design**, choose the target printer, then pick a template that fits or choose a blank label size. Or open the sample from the library.
2. **Choose the printer and label.** In the inspector, switch to *Design*. Under *Printer and label*, pick the printer model and a label size from the library. The roll width crosses the printhead; the edge guide turns red if the label won't fit.
3. **Add the artwork.** Choose **Layers → Add** to place text, tables, codes, shapes, images or saved assets on the label. Click artwork to select it, drag its handles to resize or rotate, and double-click text to edit. The Design inspector shows its properties.
4. **Add variants.** Each variant has its own name, detail, quantity, stock and ribbon. In Order, import a CSV or workbook, map the columns, check the rows and choose append or replace.
5. **Approve.** **Approve proof** in the top bar (**Save and approve** while there are unsaved edits) freezes the selected variant's dots for printing.
6. **Print.** In Press, open the printer chip in the top bar to scan for your printer and verify the connection (nothing prints), then print a test label, which doesn't count toward the order, and the batch. If a job is interrupted, count the labels that came out and reconcile before printing again.

### Canvas shortcuts

Shift-click or Ctrl-click to change the selection, or drag across an empty part of the label. On the canvas, the arrow keys move the selection one printer dot. Shift-arrow moves it one millimetre. Hold Alt while dragging to suspend snapping. In **Arrange**, align to the selection or the label, or distribute three or more objects with equal gaps.

In the layer list, Up and Down navigate rows. Double-click a name to rename it, then press Enter to save or Escape to cancel. Use the eye and lock to hide or protect a layer. Alt+Up and Alt+Down move the selection forward or backward in the stack. The row menu also moves artwork to the front or back.

Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste artwork. Paste also accepts text and PNG images from other apps. Ctrl+D duplicates and Delete removes the selection. Ctrl+Z and Ctrl+Shift+Z undo and redo design edits. On macOS use Command for these shortcuts.

Click the zoom percentage for **Fit**, **100%** or **200%**. Ctrl+scroll and Ctrl+plus/minus change zoom. While zoomed, scroll to pan and hold Shift to pan sideways. **Rulers** keeps millimetre scales visible along the top and left as you pan. Toggle **Grid** to show or hide it. The arrow beside it sets the spacing to 1, 2 or 5 mm.

![Press with an approved proof, what to load, the run's counts and the print steps](docs/screenshots/press.png)

### Try it without a printer

Turn on **Virtual printer** in Settings ▸ Printers and connections. It runs every check a real printer gets, then saves the exact image the printer would receive (turned for sideways printers, padded to the printhead) as a PNG. No counts change.

### First print

The M3 on protocol 3.02 can print a frozen proof on gap stock in compressed raster strips when it reports a usable transfer size. Press saves confirmed counts as the run progresses. A tag-capable printer rechecks the roll before each later numbered label, even if the tag was unreadable at the start. On the first run, Press offers one test label and remembers your confirmation for that printer model and routine. Test labels come off the roll but not off the order, so print as many as it takes to line up a new roll. The M3 is the only printer with verified physical prints so far. Load a cheap roll, choose its size and your printer in Design, and approve one proof. In Press, select your physical printer and verify its connection. Choose **Print a test label…**, then check the printer, media and proof before confirming. Measure the margins with a ruler and check orientation and legibility before starting a batch. During a whole-image transfer, **Stop printing** finishes the current wire frame and requests cancellation. If the job stops, count the labels that actually came out and reconcile the count in Press.

In Settings ▸ Printers and connections, use **Copy compatibility report**. Include the result, measured margins, whether the job finished cleanly, and a photo of the sample beside the ruler. [Submit a compatibility result](https://github.com/AshtonAU/peelwell/issues).

![Settings ▸ Features: switches for the parts of Peelwell you may not use](docs/screenshots/features.png)

### Design with an AI agent

`peelwell-mcp` lets an AI agent work on your labels through the Model Context Protocol. An agent can:

- create designs, variants and layers, in millimetres
- look at the exact proof as an image
- approve a variant and send it to the virtual printer
- file designs in named projects, locate moved files and search by production status
- review an order, queue approved proofs, count an interrupted run and check roll coverage
- manage reusable artwork, preferences and library backups
- open the design in your Peelwell window and select its variant, layers or canvas view

The window follows the agent's changes as they're saved. Agents never print; you do that in Press. Register it with your MCP client as a stdio server, for example `claude mcp add peelwell -- peelwell-mcp`. The tools and setup are in [Working with AI agents](docs/agents.md).

## Your data

Everything stays on your computer. Designs are ordinary `.peelwell` files wherever you save them; the [file format](docs/file-format.md) is documented. On Linux the library lives in `~/.local/state/peelwell`, settings in `~/.config/peelwell`, and assets and virtual prints in `~/.local/share/peelwell`. macOS stores these under `~/Library/Application Support/peelwell`. Windows stores settings under `%APPDATA%\peelwell` and the catalogue and assets under `%LOCALAPPDATA%\peelwell`. Peelwell contacts GitHub only when you check for updates. It reads the Bluetooth adapter's state but never pairs devices, powers the adapter on or changes system settings.

## Companion commands

- `peelwell-device adapter | scan [--usb] [--brother | --phomemo --experimental] | models [--markdown] | verify <printer-id> [--details [--probe-unknown-usb]] [--experimental] | check <file> <approval> [--experimental]` reports the adapter, lists nearby printers and known models, runs a read-only connection check, and checks an approval offline.
- `peelwell-order` imports CSV quantities and exports HTML proof sheets. See [Order commands](packaging/Order-tools.md).
- `peelwell-layers <file> [variant]` opens the saved design in the main workspace with Layers selected. The optional variant index starts at zero.
- `peelwell-mcp` serves Peelwell's agent tools over MCP on standard input and output.

## Development

```sh
cargo test --locked                    # unit tests, driver tests and headless app workflows
cargo clippy --locked --all-targets -- -D warnings
./packaging/release-linux.sh           # tests, then a tarball in dist/
```

The app runs headless for tests and screenshots: `peelwell --script steps.json --snap out.png --at mark:name` drives it with scripted input, and `--tree tree.json` dumps the element tree. The `tests/workflows.rs` tests use this with a simulated printer, and `tests/mcp.rs` drives `peelwell-mcp` as a client would. Notes for coding agents working on the repository are in [AGENTS.md](AGENTS.md). How the driver and connection work is in [Printer connections](docs/printer-connections.md), and what's next is in the [roadmap](docs/roadmap.md).

## Licence

Copyright © 2026 Peelwell contributors.

Peelwell is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See [LICENSE](LICENSE) for the full text (SPDX: `GPL-3.0-or-later`).

The libraries and typefaces Peelwell is built with keep their own licences, listed in the [third-party notices](THIRD_PARTY.md) and [crate licences](licenses/CRATES.md).

## Trademarks

NIIMBOT is a trademark of its owner. Peelwell is independent and not affiliated with or endorsed by NIIMBOT.

Phomemo is a trademark of its owner. Peelwell is independent and not affiliated with or endorsed by Phomemo.

Brother and P-touch are trademarks of their owner. Peelwell is independent and not affiliated with or endorsed by Brother.

DYMO and other product names on this page belong to their respective owners and are used only to say which printers and files Peelwell works with.

Peelwell's NIIMBOT driver is an independent implementation written for interoperability. It includes no NIIMBOT code, documentation text, data files, firmware or images.
