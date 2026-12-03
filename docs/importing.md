# Importing label artwork

In **Library → All designs**, choose **Import from another app…** (or **Import…** in a narrow window) and select a label. Save the result under a new name. Peelwell opens an editable design with one variant, no approvals and no print history.

| File | Artwork and dimensions |
| --- | --- |
| gLabels (.glabels) | Compressed or plain XML with an embedded stock size. Imports text, rectangles, ellipses, lines, QR and Code 128, and embedded PNG, JPEG, BMP or GdkPixdata images. |
| DYMO Label (.label) | Uses the label outline and object bounds in twips. |
| DYMO Connect (.dymo) | Uses object coordinates in inches and standard Address stock dimensions when identified. For other stock with an inset printable rectangle, the full paper size needs checking and approval stays blocked. |
| P-touch (.lbx) | Reads the selected sheet, physical dimensions in points, placed artwork and embedded PNG, JPEG or BMP images from the archive. Additional sheets are retained as unsupported content. |

Imported layers open unlocked and visible on the canvas. Lines have editable endpoints. Rounded rectangles can carry a corner radius, and regular P-touch polygons keep their side count and rotation. Irregular polygons retain their source XML.

Text keeps its family, supported weight, italics, alignment, line breaks and wrapping. Bundled family names match regardless of case. Other names use installed fonts. When a family is missing, the proof uses the default face and approval waits until you install the font or choose a replacement. Bold or numeric weights, italics, size and underline can vary by character in one editable text box. Whole boxes can carry strikethrough, and vertical DYMO text uses stacked characters. DYMO Connect lines that require separate families or strikethrough settings remain separate layers. Check the proof against the source, particularly text fit, monochrome conversion and barcode readability. Keep the original file or archive, alongside external pictures and any merge data. Imported layers contain embedded monochrome images. Retained XML may refer to resources in the original archive.

The import warning counts objects Peelwell could not convert. Examples include external image links, merge fields, unsupported symbologies, mixed font families or strikethrough settings within a line and flipped P-touch objects. These objects remain in the saved file’s `master.imported` array with their XML and a reason. They are absent from the proof and block approval. To resolve them, simplify or replace those objects in the source application and import the revised file again. The Design workspace shows the warning while retained objects remain.
