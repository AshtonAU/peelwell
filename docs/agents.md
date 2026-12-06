# Working with AI agents

Peelwell comes with `peelwell-mcp`, a [Model Context Protocol](https://modelcontextprotocol.io) server that lets an AI agent design labels with you. An agent can:

- Create and edit designs, variants and layers in millimetres.
- Look at the exact proof as an image.
- Approve variants and send them to the virtual printer.
- Reuse your assets and saved label sizes.
- Open a design in the Peelwell window so you can watch it change.

![A pantry-jar label an agent made with create_design, as render_proof returns it: a framed label with a kicker, the variant name, a use-by line, an inverted badge and a QR code](screenshots/agent-proof.png)

It runs on your computer over standard input and output. Nothing goes over the network.

Agents never print to a real printer. They prepare and approve; you print from **Press**.

## Connect a client

`peelwell-mcp` is installed next to `peelwell`. Register it as a stdio server. It needs no arguments; add `--current-folder` to let it use files in the folder it starts in (see [File access](#file-access)).

Command-line clients that manage MCP servers:

```sh
claude mcp add peelwell -- peelwell-mcp
```

Clients configured with TOML, such as `~/.codex/config.toml`:

```toml
[mcp_servers.peelwell]
command = "peelwell-mcp"
```

Clients configured with JSON (an `mcpServers` object):

```json
{ "mcpServers": { "peelwell": { "command": "peelwell-mcp" } } }
```

If the client can't find it, give the full path, usually `~/.local/bin/peelwell-mcp`. `peelwell-mcp --help` lists the tools.

`read_design` reports the printed type revision in `renderer`. New designs use `crisp`. To change an existing design from `original` to `crisp`, pass `upgrade_renderer: true` to `update_design`, then render and approve each variant again. Frozen proofs retain their dots and print counts.

## Starting from a template

`list_templates` accepts optional `query`, `category`, `printer` and `fits_only`. The results include template IDs, dimensions and fit details. Saved templates have category `Yours`. Pass the chosen ID to `new_from_template` with a new `path`. Optional `printer`, `title` and `preview` select the output settings. Each design has a fresh identity and starts without approvals, saved versions or print counts.

`list_label_sizes` includes a family-specific `catalogue`, with separate face and tail lengths, plus `other_stock` for multi-lane and variable-length stock. Read about [roll dimensions and sources](label-sizes.md).

## How designs look to an agent

- **Units.** Layer coordinates use millimetres measured from the label's top-left corner, with x increasing rightward and y downward. Layer dimensions and base type size also use millimetres. Arc radius, outline width and type sizes within spans use printer dots. Set type sizes within 1–512 printer dots at the design resolution.
- **Variants.** A design has one master layout and one or more variants, the rows to print. Each has a name, detail, quantity, stock and ribbon. Text and code layers may contain `{name}` and `{detail}`, which each variant fills in.
- **Built-in layout.** By default the master draws a header band with the brand, the variant's name and detail, a rule and the footer. For a free-form label, set `built_in_layout` to `false` and draw everything with layers.
- **Layers.** The types are `text`, `table`, `qr`, `code128`, `rect`, `rounded_rect`, `ellipse`, `triangle`, `polygon`, `line`, `arrow` and `image`, plus `datamatrix`, `aztec`, `gs1_128`, `gs1_datamatrix`, `pdf417`, `ean13`, `ean8`, `upca`, `upce`, `code39`, `code93`, `itf14`, `itf` and `codabar`. Images accept matched filename patterns such as `marks/{sku}.png`. Later layers draw over earlier ones.
  - Shapes take `stroke_mm`, `filled` and `pattern` (solid, dashed or dotted). Set `radius_mm` on a rounded rectangle, `sides` on a regular polygon, or `endpoints` on a line or arrow. Endpoints are start x/y and end x/y as fractions from 0 to 1 in the layer box.
  - A text layer holds one or more lines (`\n` between them). `font` picks a family from `list_fonts`: the bundled ones print the same on every computer, and installed ones are on this computer only. `weight` (or `bold`), `italic`, `letter_spacing_mm`, `line_height` (a multiple of the type size, or `"auto"`), `uppercase`, `stacked` and `kerning` shape the type. `align` is `left`, `center`, `right` or `justify`.
  - Text accepts `underline`, `strikethrough`, `outline_dots` (0–16) and `hollow`. Set `multilingual` to enable Unicode shaping and fallback on an older layer.
  - `exact_fit` makes `wrap: fit` size the type by the dots it prints, descenders included, so nothing is clipped at the box. `clip_to_backing` keeps an inverted box's fill to the ink beneath it, so a box a little larger than the bar it sits on adds no black past the bar; a box over bare paper still prints whole. New text layers have both on; layers from older designs keep their drawing until they are turned on, and a design using either saves in format 13.
  - Use `arc: {"radius": 80, "start_angle": -45, "counterclockwise": false, "inside": false}` for a circular baseline. Radius is in dots. Set `arc` to null to restore a straight baseline.
  - For mixed formatting, pass the complete `spans` array. For example, `[{"start": 0, "end": 3, "weight": 700, "italic": true, "font_size": 36, "underline": true}]` styles the first three characters. Indices count Unicode scalar values, and sizes are in dots. Pass an empty array to clear local formatting.
  - `wrap` says how text fills its box: `shrink` (the default) keeps each line whole and shrinks the type until it fits; `wrap` breaks lines at spaces at `font_size_mm`; `fit` breaks lines and shrinks until the box holds them all.
  - A `table` takes `rows` and `columns`, each a count or one size per track in mm, with `"auto"` sharing what the fixed tracks leave. Changing a count adds or removes tracks at the bottom or right. `cells` is rows of cells from the top: a cell is its text, an object such as `{"text": "{lot}", "align": "right", "weight": 700}`, or null to leave it, and a whole row may be null. Cell objects and `cell_style` (for every cell) take `font`, `weight`, `italic`, `font_size_mm`, `align`, `valign`, `wrap` (`fit` by default) and `padding_mm`. `merges` lists every merged cell as `{"row", "column", "rows", "columns"}`, counted from 0, and replaces the current merges; a merge joins the covered cells' words into its first cell, and covered cells must be null in `cells`. `borders` is `{"outer", "horizontal", "vertical", "stroke_dots"}`, every rule on and 2 dots by default. `header: true` prints the first row inverted and bold. Cell text accepts the same named, date, time and serial fields as text, and a serial on a numbered proof needs a plain cell of its own (no fallback shaping). `read_design` also reports each track as drawn in `column_widths_mm` and `row_heights_mm`. Without `rows` and `columns`, a new table takes its shape from `cells`.
  - `update_design` with `convert_template: true` turns the visible built-in layout into editable layers. Name and detail stay linked to each variant.
  - `label_font` on `create_design` or `update_design` sets the family for the built-in layout and readable barcode captions.
  - A design naming a font that isn't here still draws, in Barlow Semi Condensed. `read_design` lists it under `missing_fonts`, proofs warn about it, and `approve_variant` refuses until it's fixed.
  - Codes turn only in right angles, and nothing may draw over them or their quiet zone. Bars and cells are whole printer dots wide.
  - Barcodes take `readable` for human-readable text under the bars, and Code 39 and ITF take `check_digit`. EAN, UPC and ITF-14 calculate their check digit: give the number without it, or with it to have it verified. A value without placeholders is checked when it's set, with errors such as "EAN-13 needs 12 or 13 digits." Real retail numbers need a GS1 company prefix.
  - GS1-128 and GS1 DataMatrix take a parenthesised `value` such as `(01)09501101530003(17)261231(10)ABC123`. Both start with a readable caption. Set `readable` to false to omit it. The supported identifiers are 00, 01, 02, 10, 11, 13, 15, 17, 21, 30, 37, allocated measurement identifiers from 310n to 369n, 400, 410–415, 420 and 8020. Dates use YYMMDD.
  - A QR code takes `ecc` (`L`, `M`, `Q` or `H`) and, instead of `value`, a `qr` content helper whose fields are kept for later edits: `{"kind": "wifi", "ssid": "{name}", "password": "…", "security": "wpa"}`, or `url`, `text`, `contact` (a vCard: `name`, `phone`, `email`, `organisation`), `phone`, `sms`, `email`, `geo` (decimal-degree `latitude` and `longitude` strings) and `mecard` (`name`, optional `phone` and `email`). Helper fields may use `{name}` and `{detail}`.
  - An image reads `image_path`: PNG, JPEG, WebP, BMP, GIF (first frame) or SVG. The picture is kept in the design as greyscale, so `dither` (`threshold`, `floyd_steinberg`, `atkinson`, `stucki`, `burkes`, `bayer4`, `bayer8`, `blue_noise`), `gamma_percent` (20–500), `mask_threshold` (1–254 for masked pictures), `threshold`, `brightness`, `contrast`, `invert`, `crop`, `image_rotation` and `flip_horizontal`/`flip_vertical` can change later. Dots are made at the layer's size, one per printer dot. Use `threshold` for logos and line art and `atkinson` or `floyd_steinberg` for photos. `png_path` still works.
  - On a retained picture, `update_layer` accepts `"foreground":"extract"` to generate and save its confidence mask locally. This needs a build with the `background-removal` feature and the remover installed in Settings. Extraction verifies the installed weights and leaves downloads to Settings. Set `mask_threshold` in the same call or adjust it later. Use `"foreground":"restore"` to clear the saved mask and recover the original background, including in builds without the background remover.
- **Proofs.** `render_proof` returns the real 1-bit dots as an image, with how the label fits its printer:
  - blank labels
  - ink past the printhead or longer than the printer feeds
  - ink within 1 mm of the edge on free-form labels

  Every edit tool also reports whether the proof still draws.
- **Artwork.** `render_artwork` (`path`, optional `variant` and `scale`) returns the design drawn smooth from its artwork, in the variant's stock and ribbon colours: vector text and shapes, pictures from the picture the design keeps, SVG as vectors, and codes as whole modules. Compare it with `render_proof` to see what fine detail the printer's dots keep. `export_artwork_png` (`path`, `to`, optional `variant` and `scale`, 8 pixels to the dot by default) saves it as a high-resolution PNG, and `export_artwork_sheet` (`path`, `to`, optional `scale`) saves every variant on one PNG contact sheet for customers, each captioned with its quantity, name and detail under a header line. Neither is a proof: approvals and printing use only the 1-bit dots.
- **Dot check.** `render_proof` includes `dot_check`, a short summary of print-quality problems in the dots. `check_dots` (`path`, optional `variant`) returns every finding:
  - `closed_counter`: a letter whose counter (the hole in P, a or e) doesn't survive at its size, with the `character` and its `character_index` in the text
  - `speck`: a loose island of a few dots of ink
  - `pinhole`: a few dots of paper enclosed by ink
  - `hairline_gap`: paper one dot wide between ink, which ink spread may close
  - `hairline_stroke`: ink one dot wide, which may print faintly

  Each finding has the `layer` and `layer_name` that drew it, a `severity` (`warning` is likely to show on the label, `info` is often fine), a `message`, `advice`, and its `bounds` plus each of its `spots` in dots and mm from the label's top-left corner. Many of one kind in one layer come back as one finding with a `count`. Islands count as small up to 4 dots at 203 dpi, scaled by the dot's area (9 at 300 dpi), and hairlines must run at least 3 dots, scaled by its size. Generic speck and hairline checks exclude codes and dithered pictures. Code preflight separately reports module sizing and quiet zones on the composed mask, counted as `advisories` and included in the `summary`. The intended small marks of type, such as full stops, aren't specks. Findings never block approval.

## Tools

| Surface | App action | MCP operation |
| --- | --- | --- |
| Library | Browse projects, add, rename, pin, expand or delete a project | `list_projects`, `create_project`, `rename_project`, `pin_project`, `app_show_project`, `delete_project` |
| Library | Register a file, file it in a project or Quick labels, undo a filing | `add_to_library`, `move_design`, `undo_filing` |
| Library | Search designs by project, text or production status; rename, pin or forget a design | `list_designs`, `rename_design`, `pin_design`, `remove_from_library` |
| Library | Locate a moved file, resolve duplicate identities, rebuild a damaged catalogue | `locate_design`, `resolve_design_conflict`, `rebuild_catalogue` |
| Design | Start a blank design, save the built-in sample, duplicate artwork into a project | `create_design`, `save_sample_design`, `duplicate_design` |
| Design | Open, read, save or save as; recover offered artwork, or discard it or a design's leftover recovery copies | `app_open`, `read_design`, `app_save`, `app_recover_artwork`, `discard_recovery` |
| Design | Edit dimensions, media, layout, brand, footer, logo or printer target; convert the built-in layout or remove unconverted objects | `update_design` |
| Design | Find available printers, fonts and sizes; save or remove a custom size | `list_printers`, `list_fonts`, `list_label_sizes`, `save_label_size`, `remove_label_size` |
| Design | Create and edit shapes, pictures, codes, text, tables and SVG artwork; lock, hide or remove a layer | `add_layers`, `add_svg`, `update_layer`, `remove_layer` |
| Design | Change stacking, group, ungroup, align, distribute, copy and duplicate artwork | `move_layer`, `group_layers`, `arrange_layers`, `copy_layers`, `duplicate_layers` |
| Design | Select artwork; set zoom, pan, rulers or grid; undo or redo a saved edit | `app_select_layers`, `app_set_canvas`, `app_undo`, `app_redo` |
| Design | View artwork, printed colours or dots, inspect quality and printable fit | `app_set_view`, `render_artwork`, `render_proof`, `check_dots`, `check_print` |
| Order | List data fields; add, select, edit, duplicate, move or remove rows; start a distinct serial series | `list_fields`, `add_variants`, `app_select_variant`, `update_variant`, `duplicate_variant`, `move_variant`, `remove_variant` |
| Order | Read or change a job card; change quantities and finishes or preview and apply replacements | `read_job_card`, `set_job_card`, `bulk_update_variants`, `edit_order_rows`, `find_replace` |
| Order | Import spreadsheet rows, choose the sheet and column mapping, append or replace; export rows | `import_csv`, `export_csv` |
| Order / Press | Review an order, freeze one proof or approve all variants | `review_order`, `approve_variant`, `approve_all` |
| Press | Queue one or all approved rows, choose collation and remove a queue row | `queue_add`, `queue_all_approved`, `queue_all`, `queue_order`, `queue_remove` |
| Press | Check the output virtually, preview extras, prepare extra copies, a repeat or a serial replacement | `virtual_print`, `print_extra`, `prepare_extra_run`, `prepare_repeat`, `prepare_numbered_reprint` |
| Press | Prepare an alignment ruler or a D1–D5 density chart and save material readings | `create_calibration_chart`, `create_density_chart`, `read_media_profile`, `save_media_profile` |
| History | Inspect approvals, timestamps, run segments and counts, record a physically counted interruption | `read_history`, `reconcile_count` |
| History | Save a version and open its artwork as a separate design | `save_version`, `version_copy` |
| Stock | Browse inventory and products, add, update or remove a product | `list_stock`, `list_stock_products`, `add_stock_product`, `update_stock_product`, `remove_stock_product` |
| Stock | Receive rolls and ribbons, load or unload supplies, stocktake | `add_stock`, `set_loaded_roll`, `adjust_stock` |
| Stock | Edit, empty or remove individual rolls and ribbons | `update_roll`, `mark_roll_empty`, `remove_roll`, `update_ribbon`, `mark_ribbon_empty`, `remove_ribbon` |
| Stock | Check order coverage; settle or discard a reservation | `stock_coverage`, `settle_reservation`, `discard_reservation` |
| Templates / Assets | Search templates, create from a template, save a design as a template | `list_templates`, `new_from_template`, `save_as_template` |
| Assets | Browse, place, save, rename or delete reusable artwork | `list_assets`, `place_asset`, `save_asset`, `rename_asset`, `delete_asset` |
| Import / Export | Convert an external label file, export printed dots or a physical-size document | `import_design`, `export_png`, `export_pdf`, `export_svg` |
| Export | Export artwork, a customer contact sheet or an order proof sheet | `export_artwork_png`, `export_artwork_sheet`, `export_proof_sheet` |
| Settings | Inspect settings, change or reset workspace defaults, read diagnostics or the last print log | `read_settings`, `update_settings`, `reset_workspace_settings`, `read_diagnostics`, `read_print_log` |
| Backup | Write and restore a library archive | `backup_library`, `restore_backup` |
| Window | Show a tab, the Library, Assets, Stock or a Settings page; inspect selection and printer state; refresh stores | `app_show`, `app_status`, `app_refresh` |
| Discovery | Inspect the adapter or discover nearby printers | `printer_adapter`, `scan_printers` |
| Press / Settings | Dispatch or stop a physical run, verify hardware, change hardware preferences or grant file access | Operator in the window |

Each tool has a JSON Schema with descriptions, and mistakes come back as plain instructions. For example, an unknown argument lists the ones the tool takes, and an unknown layer lists the layers by index and name.

Use `group_layers` with layer names or indices, or set `ungroup` to release their groups. `arrange_layers` aligns to the selection or, with `to_label`, to the label. Its horizontal and vertical operations distribute equal gaps. Grouped layers move together. `update_layer` accepts `locked` and `hidden`. When artwork is hidden, inspect the visible proof and pass `allow_hidden: true` to approve it.

Choose an `.html` or `.pdf` destination for `export_proof_sheet`. A PDF page has the physical dimensions of one label. Set `approved_only` to use stored masks. For numbered virtual runs, `files` lists every PNG in order.

Use `list_fields` on a design to discover its built-in and custom field names. Pass
`fields: {"lot": "B12", "origin": "Peru"}` with a new variant. Supplying `fields`
to `update_variant` replaces that row’s custom fields. Text and code payloads can use
`{lot}`, `{date+30d:%d %b %Y}` and `{serial}`. Set the variant’s `counter` with
`start`, `step`, `padding`, `prefix` and `suffix`.

For workbook imports, `import_csv` accepts an XLSX, XLSM or ODS path in `csv` and an optional `sheet` name. The first sheet is the default. Pass a source-header mapping such as
`{"Product": "name", "Units": "quantity", "Lot code": "lot", "Notes": null}`.
Unmapped columns keep their default destination. Pass `replace: true` to replace the
variant rows after validation. Replacement refuses rows with numbered approvals. `export_csv` includes every custom field.

Each counter keeps one high-water mark in the design file, and `read_design` reports it on each variant as `last_reserved`. A new run always starts above it, whatever changes in the artwork, prefix, suffix or padding. Raising `counter.start` skips ahead; lowering it has no effect. To count from a lower number, call `update_variant` with `series_choice: "new"` and a `counter.prefix` or `counter.suffix` that no earlier label could read the same. Spaces don't count, and date or time fields match any value. `counter.start` sets the new series' first number, 1 by default. Copied designs with numbering history or a serial report `series_choice_required` on the affected variants. A copy can't continue the original's counter, because neither file sees the other's runs, so `series_choice: "new"` is the only way to number it. `check_print` dry-runs the requested numbered pages with the selected density and offset. Pass `printer_id` to check the loaded roll and ribbon for a particular printer. Otherwise the check uses the selected printer in the running window, then the remembered printer. When checking the selected printer, it also uses the window’s latest verification. A split run reports how many labels fit in its first segment as `segment_copies`. The check leaves reservations untouched.

A dated approval in `read_design` includes its local timestamp and the exact values
used for its date and time expressions. `date_warning` identifies an earlier day's proof.
For dated artwork, pass the `preview_stamp` returned by `render_proof` to `approve_variant`. If a displayed value has changed, render the proof again before approving. Numbered approvals report `numbered`
and each reserved range appears in the corresponding segment. `virtual_print` returns
the complete list of output PNGs in `files`.

`read_design` reports the approval time and origin alongside its frozen proof. New approvals made here are marked `automation` in History and Press.

`approve_variant` takes `print_mode`, `quality` or `speed`. Without it, an approval keeps the mode of the variant's current proof, or Quality. Speed needs the experimental-printer setting, including when an existing Speed proof is approved again. Count outstanding labels before changing mode: the new approval covers only the labels still to print and the earlier proof keeps its counts. `check_print` and `virtual_print` use the frozen mode and refuse another. The virtual printer shows the approved dots in either mode; a physical Speed run also needs a NIIMBOT printer that lists high speed.

A typical session:

1. `list_label_sizes` for the printer, to pick a size that fits.
2. `create_design` with the title, printer, size, variants and first layers.
3. `render_proof`, look, then `update_layer` until it's right.
4. `add_variants` or `import_csv` for the rest of the rows.
5. `approve_variant`, then `virtual_print` to see exactly what the printer would receive.
6. `app_show` with `view: "press"` and the approval, so you can print it.

Use `add_svg` with the design `path` and exactly one of `svg_path` (an SVG or SVGZ file) or `svg_text` (inline SVG). It places the drawing in the centre. Use `update_layer` for position, size, rotation, `flip_horizontal` and `flip_vertical`.

### Rolls and ribbons

`list_stock` returns products, low-stock product IDs, and the individual rolls and ribbons on hand. Stock is shared across designs. Use the product ID to buy rolls and the individual item ID to load or count one.

```json
{"product":{"id":"gold-glitter","name":"Gold glitter","material":"PET","finish":"Glitter","families":["M3"],"colour":"gold","media":"gap","across_mm":40,"along_mm":20,"labels_per_roll":300},"quantity":2}
```

For a custom product, `colour` takes a named colour such as `gold`, `silver` or `white`, or a hex value such as `#be9061`. Set a variant’s `stock_product` to the product ID to use its preview colour and require that exact product for the proof. The product must fit the design’s printer, size and media. Pass `null` to clear the selection, or select a standard `stock` colour.

Pass the example above to `add_stock` to create the product and two sealed rolls. For repeat purchases pass `{"product":"gold-glitter","quantity":2}`. Each roll can carry the same optional purchase `note`. For a single ribbon pass `{"ribbon":{"printer_family":"M3","colour":"black"}}`.

`set_loaded_roll` takes the printer’s device ID (`printer`, the `id` returned by `scan_printers`) and a `roll` or `ribbon` ID, or both. Use an explicit `null` to unload an item. Omit its key to keep the current assignment. It's refused while the window is printing, and while the roll or ribbon being loaded or unloaded still has a run to count: count that run in its design, or settle it from **Stock**. `adjust_stock` records a physical count such as `{"roll":1,"remaining":212}`. For a ribbon use `ribbon` and measure the remaining length in millimetres. A stocktake leaves the design's print ledger intact.

## Watching in the app

When the Peelwell window has a design open with no unsaved edits, it reloads that design whenever another program saves it. Your view, selected variant and selected approval stay as they were. If you do have unsaved edits, Peelwell keeps them and tells you the file changed; it never merges silently.

Edits are refused while any window has unsaved changes to that design or is printing from it. Ask the person to save first, or work on a copy with `duplicate_design`.

`app_open` opens a design in the window, starting Peelwell if it isn't running. Designs join the library when they're opened there. `app_status` reports what the window shows, including the open file, the selected variant and whether there are unsaved edits. Its `notice` is the window's message as the person sees it, so it is in the interface language; refusals and errors from the tools are always English. `app_show` switches between Library, Design, Press, Orders, History and Settings.

Read `app_status` before saving the work on screen. Pass its `document_revision` to `app_save` with `confirm: true`. To save an independent copy, include a new filename in `to`, for example `"to":"labels/night-bake.peelwell"`. An untitled design needs a destination. If `recovery_offered` is true, `app_recover_artwork` opens the snapshot as an unsaved copy. Use its new revision to save it. To delete the offered snapshot, pass the original revision and `confirm: true` to `discard_recovery`. A stale revision requires checking the current window again.

To discard leftover recovery copies of a saved design, pass its `path` with `confirm: true` to `discard_recovery` instead of a revision. If a window has that design open, the window drops its unsaved edits (or the snapshot it offers) and shows the saved file again; the reply carries its status with `window: true`. Otherwise copies left behind by closed windows are deleted and the reply counts them in `discarded`; `in_use` counts copies another running window is still writing. The saved design file is never changed.

### The control socket

On Windows, window control is unavailable. Open designs in Peelwell directly. Close the Peelwell windows before applying edits to saved designs through MCP.

On Linux and macOS the window listens on `$XDG_RUNTIME_DIR/peelwell.sock` (on macOS, `$TMPDIR/peelwell.sock` when `XDG_RUNTIME_DIR` is unset), readable only by you; `PEELWELL_CONTROL_SOCKET` names another path. Additional windows register numbered sockets in the same directory. External edits and restores check each window. Each connection carries one JSON request on one line and gets one JSON reply:

```sh
echo '{"cmd":"status"}' | socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/peelwell.sock
echo '{"cmd":"open","path":"/home/me/Labels/jars.peelwell","variant":0}' | socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/peelwell.sock
echo '{"cmd":"show","view":"press","approval":3}' | socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/peelwell.sock
```

Replies look like `{"ok": true, "status": {…}}`, or `{"ok": false, "error": "…"}` when the window refuses, for example over unsaved edits or a running print. There is no print command.

## Safety

- **No printing.** Tools stop at approval and the virtual printer. The virtual printer runs every check a real job gets, saves the image the printer would receive, and changes no counts.
- **The same rules as the app.** Designs are validated before every save and written atomically. A file that changed since it was read is never overwritten. Approvals freeze the dots exactly as **Save and approve** does.
- **Printer discovery.** `scan_printers` lists printers of the target model's maker: the `printer` argument, or the printer in your settings. NIIMBOT targets listen for Bluetooth advertisements, or list Linux USB serial ports with `"usb": true`. Brother targets list Linux printer-class USB ports. Phomemo targets need the experimental-printer setting; they list advertising printers and, on Linux, printers already paired for Bluetooth serial, or with `"usb": true` printer-class USB ports. Nothing connects, pairs or changes the adapter.
- **Preferences.** The window and MCP share validated, locked preference writes. Hardware choices and permitted folders can only be changed by the operator. An unreadable settings file requires recovery in the window.

### File access

The tools use files in these working folders and the folders inside them:

- the design folder chosen in Settings;
- each folder holding a design in the projects library;
- absolute directories listed in `PEELWELL_MCP_ROOTS`, separated by the platform's path-list separator;
- the folder the server starts in, only when it's started with `--current-folder`.

The filesystem root and your home folder itself are never working folders, however they're
named, so starting the server in your home folder or listing `~` gives no access to it. Use a
folder inside it, such as `~/Labels`.

Paths are checked after resolving the parent directory. File symlinks are refused, including
individual pictures in filename patterns. Just before a design or export is written, its path is
checked again, and the write is refused if a folder on the way has changed or the file has become
a symbolic link since. Designs use `.peelwell` (an omitted extension is
added). Order imports accept CSV, XLSX, XLSM and ODS. Pictures, label imports and output
files must use an extension supported by that operation.

## Preparing a run

Use `review_order` to open the combined proof sheet for the current saved design. After approval, `queue_all` appends outstanding proofs grouped by roll product. Both take an empty object and require the open design to be in a permitted working folder. Queue rows and collation survive a restart. Review the next row in Press to continue.

`queue_add` takes a saved design path, approval number and copy count. It adds the proof to the running window's Press queue. When the selected printer has a known roll balance, `app_status` includes `labels_left`. This reads the window’s latest observation without opening a printer connection. `read_design` includes each proof’s reserved, released and confirmed job segments, and its misprints, test labels and replacements.

`app_status` includes the ordered queue and its collation setting. Use `queue_order` with `collated: true` for one of each proof in turn or `false` for grouped copies. The operator reviews and confirms each job in Press.

For a density comparison, call `create_density_chart` with the source `path`, a new
`to` path, a variant, and optionally one of its reversed text layers as the specimen
(index or name). It makes the same chart as the window's Calibrate ▸ Density chart:
one single-copy variant per density the printer supports, each in Best mode at its own
density, for the variant's stock and ribbon. It only creates the design; nothing prints.
`create_calibration_chart` with `kind: "density"` makes the same chart. Approve through the ordinary approval flow. A diagnostic
approval fixes the density even when a matching profile is active.

`save_media_profile` stores one printer, stock and ribbon combination with its density,
signed X/Y offsets in printhead dots, a note and an optional swatch photo path. Pass `replace: true` to replace an existing profile.
Its optional `measurement` holds `density`, `mode` (quality or speed),
`date` (YYYY-MM-DD), four widths in dots (`x_ink`, `x_gap`, `y_ink`, `y_gap`),
a `spread` column (none, x, y or xy), and optional `stock_id` and `ribbon_id`.
Omitting the measurement on replacement preserves it. Pass null to clear it.
`read_media_profile` retrieves that combination. Pass `use_profile: true` to
`check_print` or `virtual_print` to use it. Without a profile these operations use
the saved printer offset. Positive X moves ink across the head and positive Y advances
it along the feed. Each axis accepts −64 to 64 dots. A job is refused if any approved ink would leave the label.

### Physical-size proofs

`export_pdf` and `export_svg` take a design `path` and a new destination `to`.
Set `selection` to `variant` (with a variant name or index), `all`, or `approved`
for every frozen revision. Each proof appears once. Choose `paper` of `label`,
`a4`, or `letter`. Sheets accept `margin_mm` (default 10) and `cut_marks`
(default false). PDF has individual pages. SVG stacks physical pages vertically
in one document with named views such as `#page-2`. Print at 100% scale.
Both formats embed the same one-bit dots shown in the proof, including styled
and curved text. With `selection` set to `approved`, the export uses the dots
stored at approval.

Use `set_job_card` with `path` and a `card` object to replace the order details. An empty object clears them. `read_design` includes the card and its derived status. Use `edit_order_rows` with zero-based `rows` and any of `quantity`, `stock` or a compatible `stock_product` ID, `ribbon`, or `replace` (an array containing the literal search string and its replacement). Changes apply together to editable rows. Frozen proofs retain their original dots and counts.

Use `prepare_extra_run` with a design `path`, original `approval` and additional `copies` to add extra copies to that approval's own row, with the same frozen dots. The reply gives the `ordered` and `extras` counts, which stay apart in `read_history`. Press confirms dispatch. Numbered extras reserve fresh serials.

### Filing a design while the window is open

1. Call `create_project` with `{"name":"Bakery packaging"}` and keep the returned project ID.
2. For an existing file, call `add_to_library` with its `path` and the project ID in `project`. For a registered design, pass its `id` and the destination `project` to `move_design`. Pass `null` as the destination for Quick labels.
3. Use `list_designs` with `project`, `query` or `status` to check the filing. A duplicate can take the same `project` argument. Project deletion and library removal require `confirm: true` and keep the design files on disk.

The window follows catalogue, stock, preference and asset changes. Use `app_refresh` for an immediate reload. To inspect the result, use `app_show` with `{"view":"stock"}` or `{"view":"settings","page":"library"}`. With a design open, `app_select_variant` takes its zero-based index and `app_set_view` takes `artwork`, `print` or `dots`. Window status includes the canvas view, settings page and observed printer state.

### Preparing and counting an order

Preview `find_replace` with `{"path":"bands.peelwell","find":"June","replacement":"July"}`. Add `"apply":true` to save the replacements. The open design receives one undo step. Use `approve_all` on the saved order, then `queue_all_approved` with the design open. In `read_history`, identify an interrupted approval before sending its counted `printed` quantity and `confirm: true` to `reconcile_count`. `print_extra` takes a saved design, approval number and copy count and produces virtual output.

### Managing supplies and artwork

Run `stock_coverage` with `{"path":"bands.peelwell"}` to compare order quantities against available rolls. Update a roll with `{"roll":1,"note":"Shelf B"}`. To settle an orphaned reservation, supply its token, the physical count in `printed` and `confirm: true`. For a reusable layout, call `save_as_template` with `{"path":"bands.peelwell","name":"Bread band"}`. Use the returned asset ID to rename or delete it.

### Preferences and archives

Call `update_settings` with `{"changes":{"appearance":"dark","units":"millimetres"}}`. Nested changes such as `{"changes":{"label":{"brand":"Bakery"}}}` preserve other defaults. `{"changes":{"lineup_designs":["/home/me/Labels/thanks.peelwell"]}}` replaces the list of line-up designs, given as absolute paths. Use `backup_library` with `{"path":"bakery.zip"}` for a new archive, and `restore_backup` with the archive path and `confirm: true` to restore the library. Restoration checks for active printing and protects changed design files. Hardware and folder choices remain local.

For canvas inspection, send `app_set_canvas` the open design path and `{"zoom_percent":200,"grid_mm":2,"rulers":true}` alongside it. To reuse artwork, pass source and destination paths to `copy_layers` with the layer names or indices. Use `duplicate_layers` for a copy within the original design.

Order imports support a preview before saving. Inspect the headers and samples, then pass `columns` to map each column by position. A null entry skips the column. Supply the preview’s `review_token` when applying that mapping. Replacing order rows, removing a variant and removing a layer require `confirm: true`.

For a selected historical proof, pass its `approval` instead of a `variant` to `export_png`. The PNG contains the saved mask. Use `read_diagnostics` for the English support report and `read_print_log` for the latest recorded session. Neither starts a print.

## Refining a design: measure → check → fix → re-render → dot check

Layout measurements describe editable layers. For a legacy built-in layout, use `update_design` with `convert_template: true` to make its fields editable first. The dot check always runs on the complete proof. A measurement request covering more than one million visible layer pairs can be split by variant.

1. Call `measure_layout` with the design path. Omit `variant` for the whole order, or pass one index or name. Ink rectangles are left, top, width and height on the printed label. Edge, frame and box gaps run left, top, right, bottom. Horizontal and vertical pair gaps are signed.
   - For text, `box_gaps` measures whole dots to the layer’s own left, top, right and bottom edges before clipping. Zero means the ink reaches the last printable row or column. A negative gap means that edge removes ink that would appear on the label at the same fitted size and baseline. A rotated glyph cell counts only if a label-dot centre samples it.
   - Inverted text uses its knocked-out glyph dots for bounds, centres, gaps and optical alignment. When those glyphs overlap visible backing ink, the layer reports `backing.clearance_dots`. It counts complete rings of ink around the glyphs, including diagonals. Adjoining layers can form a continuous backing. Zero means a glyph touches the edge and −1 means some glyph dots cross it.
   - `backing.contributors` maps each underlying layer index to the number of glyph dots over ink it last painted. Built-in artwork contributes to clearance and has no layer index. Each measured pair with a contributing layer reports that count in `overlap_dots` and the combined clearance in `backing_clearance_dots`. For ordinary pairs, `overlap_dots` counts positions shared by the two measured masks.
2. Call `check_layout` for spacing, type and alignment findings. Set `min_edge_dots` to the required text clearance (default 2 dots). This threshold also applies to knockout clearance. A crossing or insufficient clearance produces an `edge_clearance` finding naming the contributing layers and the text, with the backing clearance in `actual_dots`. A frame is the largest qualifying rectangular outline around the label centre. A text measurement reports `overflow: true` when the layer clips a glyph or text decoration after fitting. The corresponding `text_overflow` finding gives the excess in dots on the left, top, right and bottom. A `wrap: fit` edit (with `exact_fit`) is available when it clears clipping across all variants. An `inverted_overhang` finding means an inverted text box prints black past the ink beneath it by `actual_dots[0]` dots; its edit sets `clip_to_backing`.
3. Call `refine_design` for prioritised edits and each variant’s dot check. Apply the chosen entry’s `name` and `arguments`, then measure again. A shared edit affects every variant. Inspect proposals for intentional overlaps or asymmetric layouts before applying them.
4. For variable names use `update_layer` with `uniform_size: true`. To build a centred name and strength, call `compose_line` with the box in mm, a `divider` such as `/`, and `parts` such as `[{"field":"name","font_size_mm":3},{"field":"strength","font_size_mm":2}]`. Fill the custom field on the variants first.
5. Use `arrange_layers` with `target` set to `selection`, `label`, `frame` or `printable`. Set `optical: true` and choose a variant to align its printed text. Horizontal or vertical distribution equalises gaps. Matching width, height or size uses the first selected layer. Snap dots rounds position and dimensions.
6. Check `render_proof` for the affected variants and run `check_dots` before approving the revision.


Pass `use_profile: true` to `refine_design` or `check_dots` to include sustained
features below the measured limits for the matching printer, stock, ribbon, density
and mode. Results identify the axis, ink or gap, observed width, limit and profile.
To apply a compensation column explicitly, set an inverted text layer’s
`knockout_spread` to `none`, `x`, `y` or `xy` with `update_layer`, inspect the
changed proof and approve it again.
