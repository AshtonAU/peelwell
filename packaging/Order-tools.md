# Order files and proofs

Open a project in Peelwell to edit its master artwork. The companion command can import spreadsheet rows or export one self-contained HTML proof sheet to share. Work stays local. Every proof image uses the label's exact printer dots with an approximate material palette. The exported sheet includes all images and opens in a browser without an Internet connection.

| Task | Command |
|---|---|
| Write a sample order CSV | `peelwell-order template order.csv` |
| Append variants to a copy of a project | `peelwell-order import master.peelwell order.csv run.peelwell` |
| Export editable order rows | `peelwell-order export run.peelwell quantities.csv` |
| Export a proof sheet of the current designs | `peelwell-order proof run.peelwell proof.html` |
| Export the saved approvals, including their approval numbers | `peelwell-order approved-proof run.peelwell approved.html` |

The CSV header must include `name` and `quantity`. Optional columns are `detail`, `stock` and `ribbon`. Values for stock are Gold, Silver and White; ribbon values are Black and Green. Omitted finishes default to black on gold. CSV import keeps existing variants and approvals. Quantities must be positive whole numbers and each row must include a name. A bad row leaves the existing order intact. To render an HTML proof at the listed physical size, open the sheet and print at 100% scale on paper large enough for the label.
