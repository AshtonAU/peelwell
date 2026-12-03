# The `.peelwell` file format

A design is one UTF-8 JSON file with the extension `.peelwell`. It holds everything needed to reproduce what was approved and printed, so it can be moved, backed up or opened on another machine without the library. This page describes format versions 1 through 11.

Peelwell writes files atomically (a temporary file renamed over the old one) while holding a hidden `.<file>.peelwell.lock` beside it, and refuses to overwrite a file that changed on disk since it was opened. Files over 64 MiB are refused when opening.

## Top level

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | integer | Format version, `1` through `12`. Diagnostic density targets and directional knockout spread require version 12. Crisp printed type requires version 11. Shared text sizing requires version 10. A job card or an extra run requires version 9. An exact product selection or tracked consumable reservation requires version 8. Table layers, in the live artwork, a saved version or a numbered proof's master, and any approval frozen in Speed require version 7. Counter identities and their high-water marks require version 6. Fixed numbered approvals, printed serial reservations and fork decisions require version 5. Fixed numbered layouts and serial high-water marks require version 4. Data bindings and dated or numbered production records require version 3. Group containers, lock or visibility flags, additional shape types and stroke options require version 2. |
| `identity` | object, optional | `id`: 16–64 hex characters naming the design. `source`: the `id` of the design it was duplicated from. Files saved before identities existed have none and gain one on the next save. |
| `title` | string | The design's title, up to 160 characters. |
| `master` | object | Artwork shared by every variant. |
| `variants` | array | Rows that differ in their text, finish and quantity. At least one. |
| `approvals` | array | Frozen proofs and their print counts. May be empty. |
| `serial_marks` | array, optional | Earlier files use these counter high-water marks. The reader preserves them as reservation floors. |
| `printed_ledger` | object, optional | Each counter's high-water mark, the series started explicitly, and the printed serial formats with their reserved ranges, plus the inherited marks and numbering choices of a copied design. Omitted when empty. See *Serial counters*. |
| `versions` | array, optional | Saved editable versions, each `{ title, master, variants }`. Omitted when empty. |

## `master`

| Field | Type | Meaning |
| --- | --- | --- |
| `width_mm`, `height_mm` | number | The label as seen on screen, 1–250 mm. Which side crosses the printhead depends on the printer's feed direction. |
| `dpi` | integer | Resolution the artwork is laid out at, 100–1200. |
| `printer` | string, optional | Printer name from the [compatibility table](compatibility.md), such as `"M3"` or `"D110"`. When absent: `"D11"` if `dpi` is 203, otherwise `"M3"`. |
| `media` | string, optional | `"gap"`, `"black_mark"`, `"continuous"` or `"transparent"`. Absent means gap labels. |
| `layout` | string | `"solid_header"` or `"open_header"`, the built-in header style. |
| `brand`, `footer` | string | Text for the built-in layout. |
| `label_font` | string, optional | The font family used for the built-in layout and readable barcode captions. Absent means Barlow Semi Condensed, drawn as it always was. |
| `logo` | object, optional | Header logo as a 1-bit image (see *Bit images*). |
| `logo_source` | object, optional | The picture `logo` was made from (see *Image sources*). Logos from before sources were kept have none. |
| `dynamic_fields` | boolean, optional | Enables date, time and serial substitution in artwork. Omitted when false so old literal braces keep their meaning. |
| `layers` | array | Placed artwork, drawn in order over the built-in layout. |
| `imported` | array, optional | Objects the importer could not convert. XML imports keep the object type, English reason and source XML. A recognized reason also carries a translation identifier in `reason_key` and any literal values in `reason_args`. Older records retain their original reason. An empty array selects free-form artwork. Approval is blocked while any remain. |

### Layers

The built-in brand, variant name, detail and footer can be edited directly without converting a file. Explicitly converting the layout writes ordinary text, shape and image layers beneath existing artwork and selects free-form artwork with `"imported": []`. Name and detail use their variant placeholders. Previously approved masks and counts stay in the file.

Layer names are limited to 80 Unicode characters. On import or when opening an older file, Peelwell removes control characters and shortens longer names. This affects the name shown in the layer list only.

Every layer has `name`, `x`, `y`, `width`, `height` and `rotation` (degrees), in dots at the master's `dpi`, and a `kind` tagged by `type`:

- `{"type": "text", "value", "font_size", "bold", "align", "valign", "invert", …}`. Text may contain `{name}` and `{detail}`, replaced by each variant's values, and line breaks (`\n`). `font_size` is the type size in dots. The settings below the first four are optional: each is left out of the file while it holds its default, and a file without them draws exactly as Peelwell always drew text. See *Text layers*.
- `{"type": "code", "value", "code"}`. Codes need right-angle rotation. `code` is one of `"qr"`, `"datamatrix"`, `"pdf417"`, `"aztec"`, `"gs1_datamatrix"`, `"gs1_128"`, `"code128"`, `"ean13"`, `"ean8"`, `"upca"`, `"upce"`, `"code39"`, `"code93"`, `"itf14"`, `"itf"` (Interleaved 2 of 5) or `"codabar"`. `value` may contain `{name}` and `{detail}`. EAN, UPC and ITF-14 values may leave off the check digit, which is calculated; one that's given must be correct. GS1 `value` stores parenthesised element strings such as `(01)09501101530003(17)261231(10)ABC123`. Rendering validates the fields and adds the leading FNC1 and required field separators. Optional fields are omitted at their defaults:
  - `readable` prints a caption under a linear barcode or GS1 DataMatrix when true. New GS1 layers start with this option enabled. An absent value means no caption.
  - `check`: `true` adds the optional check character of Code 39 (modulo 43) or Interleaved 2 of 5 (modulo 10).
  - `ecc`: a QR code's least error correction, `"low"`, `"medium"`, `"quartile"` or `"high"`. Absent means medium.
  - `qr`: the fields of a QR content helper, tagged by `kind`: `{"kind": "url", "url"}`, `{"kind": "text", "text"}`, `{"kind": "wifi", "ssid", "password", "security": "wpa"|"wep"|"none", "hidden"}`, `{"kind": "contact", "name", "phone", "email", "organisation"}`, `{"kind": "phone", "number"}`, `{"kind": "sms", "number", "message"}`, `{"kind": "geo", "latitude", "longitude"}`, `{"kind": "mecard", "name", "phone", "email"}` or `{"kind": "email", "address", "subject", "body"}`. Empty fields and `hidden: false` are left out. When present, each variant's payload is built from these fields after `{name}` and `{detail}` are filled in, so values are escaped correctly; `value` holds the same payload built from the unfilled fields, for reading.
- `{"type": "shape", "shape": "rect"|"rounded_rect"|"ellipse"|"triangle"|"polygon"|"line"|"arrow", "filled", "stroke"}`.
- An `svg` layer stores its complete UTF-8 `svg` source. Optional `flip_horizontal` and `flip_vertical` booleans are omitted when false. The drawing fits proportionally within the layer bounds at the printer resolution. Imported drawings must be self-contained vectors with text outlined. New SVG imports are limited to 4 MiB of XML. Older embedded drawings retain the 32 MiB byte limit. Both picture and vector readers reject document type declarations and limit XML to 200,000 nodes and 256 levels. Vector filters render at the same dot resolution. A filter’s intermediate images may cover at most eight million pixels in total.
- `{"type": "table", "columns", "rows", "cells", …}`. A grid of cells filling the layer's box. See *Tables*.
- `{"type": "image", "logo": <bit image>, "source"}`. `logo` holds the dots that print. `source` is optional (see *Image sources*); images from before sources were kept have only `logo` and print exactly as before.

A layer can carry `locked: true` to protect its geometry and `hidden: true` to omit it from new proofs. Both default to false and are omitted at that value. A stack entry of the form `{"group": 1, "layers": [...]}` holds a run of grouped layers in absolute label coordinates. Runs with the same number belong to the same group, so grouping artwork keeps its paint order even across intervening layers. Groups are local to each master. Saved versions keep their own groups and visibility.

### Shapes

Shape `stroke` is measured in dots. A shape may include an `options` object. It is omitted when empty. A rounded rectangle accepts `radius` in dots, defaulting to one sixth of the shorter side. A regular polygon accepts `sides` from 3 to 32, defaulting to 6. A shape outline accepts `pattern` of `solid` (default), `dashed` or `dotted`. Imported artwork uses the same shape options as canvas artwork. A line or arrow accepts `endpoints` as four fractions of its box, in start-x, start-y, end-x, end-y order. The default runs horizontally through the middle. An arrow has an open head at its end.

### Text layers

| Field | Type | Meaning |
| --- | --- | --- |
| `value` | string | Up to 2,048 characters. `\n` starts a new line. |
| `font_size` | number | Type size (the em) in dots. New size edits accept 1–512. Stored sizes up to 8192 retain their value and the historical 512-dot rendering limit. |
| `bold` | boolean | Weight 700 when true, 400 when false, unless `weight` says otherwise. |
| `align` | string | `"left"`, `"center"`, `"right"` or `"justify"`. Justified lines stretch their spaces to both edges, except the last line of each paragraph. |
| `valign` | string | `"top"`, `"middle"` or `"bottom"`: where the block of lines sits in the box. |
| `invert` | boolean | White text on a black box. |
| `font` | string, optional | The font family, up to 128 characters. Absent means Barlow Semi Condensed. A bundled family draws the same everywhere; another family draws from the fonts installed on the computer. |
| `weight` | integer, optional | 1–1000, when `bold` alone doesn't give the weight wanted. The nearest face the family has draws, as CSS chooses. |
| `italic` | boolean, optional | The family's italic faces. A family without them draws upright. |
| `letter_spacing` | number, optional | Extra space after each character, in dots, −1024 to 1024. |
| `line_height` | number, optional | Baseline to baseline as a multiple of the type size, 0.5–5. Absent means the font's own line spacing. |
| `wrap` | string, optional | `"shrink"` (the default): each line stays whole and the type shrinks until the longest fits the width and, for several lines, the box. `"wrap"`: lines break at spaces at `font_size`, and lines past the box are cut off. `"fit"`: lines break at spaces and the type shrinks until every line fits the box. A word too long for the width breaks between characters. |
| `uppercase` | boolean, optional | Draw in capitals. The stored text keeps its case. |
| `stacked` | boolean, optional | One character per line, top to bottom. |
| `kerning` | boolean, optional | Set with the font's kerning, ligatures and mark positioning. Files from before it existed have none and keep their original spacing; new text layers turn it on. Ligatures are off while `letter_spacing` isn't 0. |
| `underline`, `strikethrough` | booleans, optional | Draw rules at the font's metrics, rounded to whole dots. Both default to false. |
| `outline_dots`, `hollow` | integer and boolean, optional | Grow an outline 0–16 dots outside the letter. Zero disables the outline. With an outline, `hollow: true` removes the original fill. |
| `multilingual` | boolean, optional | Enables bidirectional layout, Unicode wrapping and glyph fallback. New layers enable it. An absent field retains the original layout. |
| `arc` | object, optional | Circular guide centred on the box. Required `radius` is 0.5–8192 dots. Optional `start_angle` is −360 to 360 degrees clockwise from twelve o’clock. Default angle is zero. `counterclockwise` reverses travel and `inside` places letters inside the guide. Both flags default to false. |
| `spans` | array, optional | Sorted, disjoint formatting ranges. `start` is inclusive and `end` exclusive, counting Unicode scalar values in the stored text. Each range overrides one or more of `weight` (1–1000), `italic`, `font_size` (1–512 dots for new edits) and `underline`. An empty array is omitted. |

A substitution inherits the style of its opening brace. For example, a span from 0 to 6 on `{name} tea` styles the entire variant name. Styled text uses the multilingual layout engine. Open a layer in Design and select letters in its text field or inline on the canvas. Use the selected-text controls or Ctrl+B, Ctrl+I and Ctrl+U (Command on macOS).

Multilingual layout checks the requested face, the bundled families and installed fonts. Preview the proof on the computer that will approve it. For Chinese and Japanese coverage, install Noto Sans CJK using the system font manager, or install the OFL font files for your writing system and restart Peelwell. The full CJK collection stays outside the application download. The inspector identifies characters that still lack printable glyphs. [Noto CJK releases](https://github.com/notofonts/noto-cjk/releases)

A family that's neither bundled nor installed draws in Barlow Semi Condensed. The file keeps the family's name, Peelwell warns about it, and the design can't be approved until the font is installed or another is chosen. Ordinary approvals store every dot. A numbered template also records the fingerprint of the typefaces used to generate each number.

The bundled families are Barlow Semi Condensed, Oswald, Bebas Neue, Archivo Narrow, Inter, Barlow, IBM Plex Sans, Quicksand, Playfair Display, Source Serif 4, JetBrains Mono and Patrick Hand.

### Tables

| Field | Type | Meaning |
| --- | --- | --- |
| `columns`, `rows` | arrays | One entry per column (1–32) and row (1–64): a width or height in millimetres, 0.1–250, or `null` to share what the fixed tracks leave equally. When every track is fixed, or the fixed ones are more than the layer holds, every track scales in proportion so the grid fills the layer. Edges round to whole dots. |
| `cells` | array of arrays | Row by row, one cell per column. |
| `borders` | object, optional | `outer`, `horizontal` and `vertical` rules, each `true` by default, and `stroke`, their thickness in dots (1–32, default 2). The outer rule lies inside the layer's edge; the others are centred on the edges between tracks and break where a merged cell runs across. Omitted at its defaults. |
| `header` | boolean, optional | The first row prints inverted, paper text on an inked cell, and its cells cover artwork beneath them. Header cells are bold unless they set a weight. |
| `style` | object, optional | Typography for every cell that doesn't set its own, with the cell fields below. Omitted when empty. |

A cell holds `text` (up to 2,048 characters, 8,192 across the table, with `\n` between lines), `row_span` and `col_span` (default 1, omitted at 1) and its own optional typography: `font`, `weight` (1–1000), `italic`, `font_size` (dots, 1–512 for new edits), `align` (`left`, `center`, `right` or `justify`), `valign` (`top`, `middle` or `bottom`), `wrap` (`shrink`, `wrap` or `fit`) and `padding` (dots, 0–1024). An absent setting falls back to the table's `style`, then to the default family at 400 (700 in the header row), upright, 2.5 mm type, left and middle, `fit`, and 0.5 mm of padding at the master's `dpi`. A merged cell's spans cover its neighbours, which keep a span of 1 and draw nothing. Spans may not overlap or run past the table.

Each cell's text is set in the box inside its rules and padding exactly as a text layer of that size with the same settings, kerned and multilingual, so fields, dates and serials resolve the same way and approvals freeze the same dots. A numbered proof freezes each serial-bearing cell's glyph slots under the table's layer index, keyed by row × columns + column. Changing the printer scales `font_size`, `padding` and `stroke` with the resolution; track sizes are already physical.

### Printed type

The optional `renderer` field on each master and approval is `crisp` for new designs. An absent field selects the original drawing rules and remains omitted on save. Saved versions and frozen numbered templates retain their own revision. The Design inspector can upgrade the editable master. This requires fresh approvals for its variants and keeps existing proof masks, counts and numbered pages intact.

### Older readers

A design requires version 11 if any master or approval uses crisp printed type, including saved versions and frozen numbered templates. Earlier readers reject the file when opening it. Peelwell also rejects a file that declares crisp printed type with a version below 11.

Peelwell writes version 2 when the live master or any saved version uses a group, a lock, a hidden layer, an SVG layer, a new shape type or non-default shape options. A version 1 reader refuses these files. Designs using only the earlier artwork features still save as version 1.

Peelwell writes version 7 when any master in the file holds a table or any approval is frozen in Speed, even after a later change back to Quality. Earlier releases refuse the file instead of failing on an unknown layer type or printing a Speed proof in their printer's default mode. With neither, the file keeps the version its other artwork needs.

Text effects, arc guides, spans and multilingual layout use optional fields within the existing version. An older reader that accepts the document can omit those settings when displaying or resaving editable artwork. Stored approval masks are self-contained.

Earlier releases ignore the fields they don't know: they draw text in Barlow Semi Condensed on one line, with `bold` and `italic` as stored. A justified layer draws left-aligned there.

## `variants`

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | integer | Stable once the variant is first approved; `0` until then. Never reused. |
| `name`, `detail` | string | Substituted into `{name}` and `{detail}`. |
| `stock` | string | `"Gold"`, `"Silver"` or `"White"`. Affects previews only. |
| `ribbon` | string | `"Black"`, `"Green"`, `"Gold"`, `"Blue"`, `"Red"`, `"White"` or `"Black+Red"`. Names the ribbon for the proof preview and stock check. |
| `quantity` | integer | Labels wanted. |
| `fields` | object, optional | Case-sensitive field names mapped to single-line string values. Omitted when empty. |
| `counter` | object, optional | Unsigned `start` (default 1), positive `step` (1), `padding` (0 to 20, default 0), `prefix` and `suffix` (empty), and `id`. Omitted with default settings. `id` names the counter: `"default"`, or 32 hex characters for a series started with **Start a new series…**. Absent means `"default"`. |

### Field expressions

`{name}`, `{detail}` and custom names such as `{lot}` can appear anywhere in a text layer or code payload. Unknown names remain literal. Values inserted from a mapped field are literal. The inspector shows the resolved text for the selected row.

| Expression | Result |
| --- | --- |
| `{date}`, `{time}` | Local date as YYYY-MM-DD, local time as HH:MM. |
| `{date+30d:%d %b %Y}` | Thirty calendar days later, with an English abbreviated month. |
| `{date-3mo:%B %Y}` | Three months earlier. A day past the end of that month becomes its final day. |
| `{time:%H:%M:%S}` | Local time including seconds. Date and time patterns use strftime directives. |
| `JAR-{serial:0001}` | Current number padded to at least four digits. Plain `{serial}` uses the variant's padding. Both include any configured prefix and suffix. |

Image layers can also store `binding: {"pattern":"{sku}.png","images":{...}}`. Choose the source folder in the inspector to embed each distinct matching filename as a bit image. The filename is local to that folder. Re-match after adding a row that needs a new image. Rendering and printing read the embedded images. Removing the binding restores the original `logo`.

The writer chooses version 3 when data bindings or calendar fields require it and no later records are present. Earlier releases reject the document rather than printing its serial template as repeated copies.

## `approvals`

An approval freezes the exact dots of one variant so later edits can't change what prints.

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | integer | Unique within the file, never reused. |
| `variant_id`, `name` | integer, string | The variant it was approved from. |
| `mask` | bit image | The exact dots that print, at `dpi`. |
| `width_mm`, `height_mm`, `dpi` | numbers | The label it was approved at. `mask` must be exactly these dimensions in dots. |
| `stock`, `ribbon` | strings | The finish to load. |
| `printer`, `media` | strings, optional | What it was approved for; absent values follow the same rules as `master`. A print only goes to a printer that identifies as this model. |
| `vendor`, `head_dots` | string, integer, optional | The printer's maker (`niimbot`, `brother` or `phomemo`) and the catalogue's printhead width in dots, recorded by new approvals. A proof whose model has since changed either needs approving again. Earlier approvals have neither and are matched by model. |
| `approved_at`, `approved_by` | strings, optional | UTC approval time in RFC 3339 format and origin (`person` or `automation`). Earlier proofs remain undated. |
| `quantity` | integer | Labels approved. |
| `variant_quantity` | integer, optional | The variant's quantity when this approval continues a run in another print mode and so covers only the labels still to print. At least `quantity`. Omitted otherwise. |
| `print_mode` | string, optional | `speed` when the proof is frozen for the printer's experimental high speed mode. Omitted means `quality`, as for every earlier approval. |
| `sent` | integer | Labels handed to a printer, written before each job starts. |
| `confirmed` | integer | Labels the printer confirmed or a person counted. `sent − confirmed` are unconfirmed and must be reconciled before printing again. |

Dated proofs carry `date` with the fixed-offset approval timestamp (`stamp`) and a map of formatted expressions to frozen strings (`values`). Press requires a fresh approval after the local calendar day changes.

Numbered proofs carry `numbered` with the approved master, variant, timestamp and font fingerprint. The approval mask is the initial proof. Version 4 stores the fitted type size and fixed glyph slots on each approved line, plus the QR version and correction level. Serial-bearing linear codes also freeze their module count, scale in dots and horizontal origin. For an earlier fixed layout without a linear entry, Peelwell derives the geometry from its frozen starting serial. Serial text needs a straight, single-style layer. Other layers can use fallback shaping, spans, curves and text effects. Serial payloads can use QR or linear barcodes with the readable caption off. Data Matrix, GS1 DataMatrix, Aztec and PDF417 accept fixed payloads on numbered proofs. Image filenames can use variant fields. Date, time and serial fields cannot select an image.

Before reserving numbers, Peelwell renders the entire range, checks fit against the printhead and media, and decodes each visible code from the output dots. Prepared masks are limited to 128 MiB per run. The printer receives those same checked masks.

Older numbered proofs keep their frozen dots. A proof from before fixed layouts requires fresh approval for new numbered production. Every numbered segment records its first serial, step and reserved count. Releasing an unused label keeps its number spent. A deliberate one-label reprint records its original proof and serial under `reprint`. Virtual production writes images without spending numbers.

### Serial counters

Every serial draws from its variant's counter, named by `counter.id`. Variants that share an id share one counter, and every layer and token that uses it draws from the same numbers. `printed_ledger.counter_high` maps each id to the highest number ever reserved for it, written before the job is sent. A new run starts at the counter's `start` or one step above its mark, whichever is higher. The mark belongs to the counter, not to the artwork, so editing the text around a serial, its prefix, suffix, padding, whitespace, dates or layers never restarts it. Files without counter ids use `"default"`, and on opening their mark is taken from the highest number in their reservations, so it is never lower than an existing one.

Counting from a lower number takes an explicit **Start a new series…**. It gives the variant a new counter id, records the series under `printed_ledger.origins` with its formats and the earlier formats it must stay apart from, and needs a visible prefix or suffix. The overlap check removes whitespace and invisible characters as the label shows them, treats date and time fields as matching any text, and compares the new formats with every format printed in this file and inherited from its source. A later edit that makes the series overlap an earlier format again blocks printing until another choice is made.

`printed_ledger.spent` keeps each printed format with its reserved range (`first`, `step`, `count`) and the counter it came from. A run is also refused when it would print a string that an earlier range already printed, such as `121` from `{serial}1` and `{serial}`. Strings, including barcode check digits, are derived from these ranges when needed; the file doesn't store one per label.

Save As, registered copies, duplicates, saved-version copies and template instances inherit the source's marks, series and formats under `printed_ledger.fork`. When the source has numbering history or artwork with a serial, numbered production in the copy is blocked until it starts a new series of its own, checked against the inherited formats. A copy can't continue the source's counter, because neither file sees the other's runs. Further copies start their own series. A `continue` entry under `printed_ledger.fork.choices` from an earlier build still opens, but no longer permits a run: the copy must start a new series before its next numbered run. A copy with neither is an ordinary design and keeps its earlier format version. A legacy copy that retains only a counter ceiling can still display its proofs and reconcile earlier runs. When reconstruction fails, the optional `printed_ledger.history_error` retains the reason alongside the unreadable-history flag. If the printed history cannot be reconstructed, open the original design and create a new copy from it before producing numbered labels.

In every artwork format version, each new job appends an entry to the optional `segments` array on its approval. The array is omitted when empty. A new segment records its UTC reservation time (`started_at`), the chosen printer name when known (`printer`), and the time all its copies were counted (`settled_at`). Missing fields are omitted when saving older files. Each segment records `reserved`, `confirmed` and `released`. The difference between the reservation and the two settled counts remains outstanding. On a numbered NIIMBOT run, Press saves the confirmed prefix after each transfer and records the exposure of the next one before sending its image. A released suffix retains its original serial reservation. A roll observation, when available, is saved as `roll: {tag, used, total}`, with eight tag bytes and the counts **before** the segment. Optional `settings` records the applied density, the signed dot offset `{x, y}` in printhead and feed coordinates, and the selected profile label when one was used. The original approval mask stays in design coordinates.

During a NIIMBOT run the main design holds the full reservation, including the entire serial range. A small hidden sibling named `.peelwell-<hash>.run` records the active approval ID, confirmed copies and pending copies as bounded JSON. Its name binds it to the basename and BLAKE3 digest of the exact reserved design. Before publishing the reservation, Press writes a zero-exposure receipt and one complete recovery copy of the reserved design to `.peelwell-<basename hash>.reserved`. The usual design lock stays held during dispatch.

Immediately before the first raster is submitted to the backend, Press checks the reservation at its original path and atomically replaces the receipt with the exposed quantity. A process death during setup leaves zero exposed. A death between saving that intent and the first backend write leaves the quantity pending for a physical count. Press records each established physical count before waiting for print end. These checkpoints write only the small receipt, independent of design size. Opening a design checks the digest of its stable recovery copy before adopting its receipt. Windows already showing that reservation apply updated counts in place. Conflicting digests retain both histories for manual recovery. Opening the design with an older reader, or copying only the main file, shows all reserved copies held and the full serial range spent.

#### Storage and concurrency during a run

Peelwell windows, background workers and control clients coordinate through the design, dispatch and inventory locks. The reservation holds the serial range. The matching receipt records how many labels are confirmed and how many still need a physical count, including after a process exits. The inventory applies each confirmed increment once. A copy found elsewhere cannot settle the original's stock, even when its original path has disappeared. Identify the original run directory and restore it, including hidden files, to its recorded path before opening it to settle inventory.

A sync client or another editor can rename the design at any time. Peelwell checks the entry opened by the operator, resolves that entry again and checks the reserved revision before each exposure, and compares the bytes again at settlement. A rename after an exposure check cannot retract a write already submitted to the printer. The checks protect the design name and verify the displaced file again before retiring it. They cannot lock out an editor writing through its own open file handle or protect recovery files that another program edits or deletes. Close such editors and pause sync before restoring files.

To publish a reservation or consolidate its counts, Peelwell moves the current directory entry to a hidden `.previous` sibling with a no-replace rename, compares the displaced contents with the expected revision, then installs the new design only if its destination is still absent. A racing replacement is restored without replacing another file. If publication is interrupted or the filesystem cannot perform a safe rename, the receipt and recovery copy stay available for explicit settlement. The 32-byte `.commit` marker identifies the predecessor during reservation and the successor during consolidation. After a successful publication, Peelwell removes the temporary siblings.

If recovery is requested, pause syncing and keep the files together. Move the replacement and any named `.previous` file somewhere safe. Copy the named `.reserved` design back to the original name beside its `.run` receipt, reopen it, and count any pending labels. The notice identifies the approval, its confirmed and pending counts and the recovery location. If the filesystem lacks safe renames, keep a backup and move the design and its matching hidden files together to a supported local filesystem for settlement. If the design cannot be recovered, count the stock manually with **Stock ▸ Settle or discard…**. Keep the design and receipt for its serial history. A portable backup made during dispatch keeps the conservative reservation. A backup of an abandoned run incorporates its receipt into the archived design.

A change of print mode makes a new approval with the same dots for the labels the latest one hasn't printed; outstanding labels must be counted first. The variant keeps its quantity, recorded on the new approval as `variant_quantity`, and earlier approvals keep their modes, segments and counts. A Speed approval raises the file to version 7 (see *Older readers*).

Older approvals can have settled or outstanding totals without segment history. Peelwell keeps those totals and starts recording segments with the next job. A repeat starts with empty counts and segments.

## Roll products and reservations

A variant or approval may carry `stock_product` with a catalogue or user product's `id`, `name` and `colour`. The approval freezes that selection. A segment sent with tracked supplies stores an opaque `stock_usage` receipt. The corresponding per-user inventory records the original item numbers and confirmed count until settlement. Its optional `released` count records the quantity returned to available stock. It defaults to zero and is omitted at zero. New inventory reservations also record the design path, title, approval ID and, when available, design identity so a missing design’s run can be counted from Stock. Older reservations can be settled without these details. Save As keeps ordinary print history and detaches its inventory tokens. The original design owns those consumable debits. The design contains no local printer address or inventory balance in these fields. All three records (editable selection, approved selection and segment receipt) are optional. Earlier designs omit them and retain their original artwork and version.

## Bit images

`logo` objects and `mask` share one encoding: `width`, `height` and `bits`. A mask also has `dpi` (300 when absent). `bits` is base64 (older files may hold a JSON array of bytes). Each row starts on a byte boundary, so a row is `ceil(width / 8)` bytes; the leftmost dot of a row is the most significant bit, and a set bit is ink.

## Image sources

An image layer's `source` and the master's `logo_source` keep the picture the dots were made from, so its conversion can change without importing it again.

| Field | Type | Meaning |
| --- | --- | --- |
| `width`, `height` | integer | The picture's size in pixels, at most 4096 a side. Imports are scaled to at most 1200 pixels a side. |
| `png` | string | The picture as a base64 8-bit greyscale PNG, with any transparency laid on white. At most 8 MiB. |
| `mask_png` | string, optional | Foreground confidence as a base64 8-bit greyscale PNG at the same dimensions as the picture. Lower levels represent background. |
| `adjust` | object, optional | How the picture becomes dots. Absent, or any field absent, means its default. |

`adjust` holds:

| Field | Default | Meaning |
| --- | --- | --- |
| `dither` | `"threshold"` | `"threshold"`, `"floyd_steinberg"`, `"atkinson"`, `"stucki"`, `"burkes"`, `"bayer4"`, `"bayer8"` or `"blue_noise"`. |
| `threshold` | `128` | 1–254. Grey darker than this prints; the dithers use it as their midpoint. |
| `gamma_percent` | `100` | Gamma in hundredths, from 20 to 500. |
| `mask_threshold` | `128` | 1–254. Mask values below the threshold leave the paper clear, including after inversion. |
| `brightness`, `contrast` | `0` | −100 to 100. |
| `invert` | `false` | Swap ink and paper. |
| `crop` | `[0, 0, 0, 0]` | Pixels trimmed from the picture's left, top, right and bottom. |
| `turns` | `0` | Quarter turns clockwise after cropping, 0–3. |
| `flip_x`, `flip_y` | `false` | Mirror left to right or top to bottom after turning. |

The dots in `logo` are made at the layer's size in printer dots, one per dot, and made again when the layer is resized or the design moves to a printer with another resolution. They are always stored, so a reader that ignores `source` prints the same dots.

## Proof export

PDF embeds a one-bit grayscale image for each label. SVG embeds the same dots as a one-bit PNG. Drafts use the current variant and its resolved fonts, including wrapping and line breaks. Approved pages use the stored mask and physical dimensions even after a font changes or disappears.

For a future vector draft export, reuse the page and label placements from `export::layout`. Each placement identifies the variant and its rectangle in millimetres. Draw layers in order within that rectangle. For text, use the glyph IDs, pen positions, baselines and fitted size from `typeset::set`, applying the same layer clipping and rotation as the raster renderer. Keep the existing mask path for all approved pages.

Version 8 also stores the ribbon colours `Gold`, `Blue`, `Red`, `White` and `Black+Red`. A variant, saved artwork version or approval using one of these colours requires version 8. Existing `Black` and `Green` values keep their encoding.

## Compatibility

- New optional fields are added without a version change and are omitted when they hold their default, so files stay readable by earlier releases where possible.
- A change that older releases would misread raises `version`, and releases that don't know it refuse the file instead of guessing.
- Approvals, their masks and their counts are never rewritten by an upgrade. [Production workflow](production-workflow.md) explains how counts are reconciled after an interrupted print.

Idle recovery stores the editable title, master and variants in a separate state file.
Restoring creates an unsaved copy. The saved design retains its approvals, reservations and counts.

The optional top-level `job_card` object holds `reference`, `due`, `notes`, `posted` and `tracking` strings. Dates use YYYY-MM-DD. Empty fields are omitted. Job details belong to the order and are independent of the label artwork, its versions and frozen approvals. New copies start without job details.

An extra run carries `extra_of`, the original approval ID. It freezes the same dots, serial template and printer settings, and has its own quantity, segments and counts. Ordinary approvals omit this field.

### Shared type sizes

A text layer can store `uniform_size: true`. The live proof fits the field values across variants to one type size, scaling explicit span sizes proportionally. The requested sizes remain in the editable artwork. An absent or false flag retains independent fitting and is omitted on save. A composed line uses ordinary field tokens and character-indexed spans. Measurements and layout findings are derived from the proof and are not stored.

### Density comparisons and reversed lettering

A density comparison is a separate design. Each diagnostic variant has a
`calibration` object with `density`, `mode` and `signature`. The signature binds
its mask, dimensions, dpi and target printer to the density and mode in its legend.
Changing the chart artwork or target requires generating a fresh comparison.
The legend layer's image `binding` stores `calibration: true`, so each variant
draws the legend named by its own `calibration` density rather than by its name
or fields. Every variant of such a design needs a `calibration` object; adding,
importing or replacing rows without one is refused. Ordinary bindings omit the flag.
Approving freezes the dots and `calibration_density`. The reserved segment uses
that density even when a material profile supplies a different value. Ordinary
variants and approvals omit both fields.

A reversed text layer can specify `knockout_spread` as `x`, `y` or `xy`.
The clear lettering gains one total dot toward the positive edge of each selected
local axis before composition. The default `none` is omitted. Saved artwork
versions and numbered masters retain the setting. Previously approved masks
retain their dots and recorded counts.

Media profiles are separate from the design. Their optional `measurement`
stores the date, mode, tested density, optional stock and ribbon identifiers, the
first surviving widths on X and Y for ink and gaps (1–6 native dots), and the
chosen compensation column. A profile without readings omits the object. Its
offsets and density continue to work as before.
