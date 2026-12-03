# Rolls and ribbons

Open **Stock** in the library. **Add stock** receives individual sealed rolls of a catalogue or custom product. Record the number of rolls and an optional note. Each roll has its own number and balance. Edit the product to set its full-roll count and the low-stock threshold in labels. The default threshold is one full roll across all the rolls of that product.

In Order, choose a roll product for a variant before approving it. The product picker uses the design's printer, media and dimensions. Its paper colour appears in the preview. Each approval retains the product and preview colour it was made with. When an approval has no chosen product, any roll that fits its printer, media and size can be used, regardless of its preview colour.

In Press, select the printer and use **Change roll** to choose the roll and ribbon physically loaded. One roll and one ribbon can be loaded per printer. Changing a roll puts the previous roll back into open stock. When a recognised tag identifies a single matching product, Press suggests it. A verified printer count takes precedence for planning the next run. If a batch exceeds the loaded roll, confirm the first segment, load the next roll and review the remaining copies.

In Order, **Ribbons on hand** shows additional cartridge colours recorded for the design's printer. Choose a colour before approving. A black-and-red cartridge uses black ink in the single-colour proof. The M2 and M3 use different cartridges. For the M2, check the cartridge listing against the colour of the printer housing.

A reservation binds the run to its physical supplies and records the design it came from. Confirmation deducts the labels and an estimated ribbon length: each label's length along the feed, plus a 3 mm gap after it on die-cut and transparent rolls. Setup waste can be recorded by editing the balance after a physical count. After an interruption, count the output and reconcile it in Press. Reopening the design or repeating reconciliation cannot deduct the same labels twice. The virtual printer leaves physical stock alone.

While a run is waiting to be counted, its roll and ribbon can't be loaded, unloaded, adjusted or removed, and their row in Stock says which design holds them. If that design has moved or been deleted, use **Settle or discard…** on the row. Enter the labels that printed to take them off the roll and ribbon once, or discard the run, which takes nothing off; the confirmation starts on Cancel. Opening the design later still asks for its count in Press, without deducting stock again.

When the printer reports no count of its own, the stock count limits each run. If it's too low, Press explains the refusal under **Print batch**. The roll balance offers **Adjust count…**, which opens the roll's balance and returns to Press when it's saved.

## When Press can't print

Whenever **Print a test label…** (**Print one sample…** for a numbered run) or **Print batch…** is unavailable, the reason is written under the button, with the fix beside it when there is one: verify the printer, choose the loaded roll or ribbon, correct a ribbon's length, or open Stock to settle a run that still needs counting.

When the approval names a roll product and none is recorded as loaded, and the verified printer reports a roll whose model, media and size suit the approval, **Use the printer's roll** records it as loaded. It picks the roll with that tag, else an unopened roll of the product, else adds a roll. If the product itself isn't in Stock yet, **Add to stock and load** creates it from the approval's product and the roll tag. Only the record of what's loaded changes: the run is still checked against the approved model, printhead, media and size.

A roll takes its full count and starting balance from its tag when the printer reports one, rather than the product's catalogue count. When no ribbon is recorded for an M2 or M3, Press offers to record the approved ribbon colour as loaded.

## Estimates

The labels left on a roll and a ribbon are estimates, and Press says "about". Roll tags can count high: one tag read 85 on a roll that ran out after about 37. Press warns in amber when a batch may run past the end of the roll or the roll is down to a fifth. **Correct count…** in Press records your own count of the roll in the printer. It's kept against the roll's tag, may not exceed the printer's own count, and later prints count down from it.

No printer reports a ribbon's length. A new ribbon starts at NIIMBOT's rated length (up to 24 m for the M2 and 26 m for the M3) and goes down by each label's length and gap. Press shows about how many of the proof's labels the ribbon has left and warns at about a fifth. Correct the length in Stock if a ribbon runs out sooner.

## Where the counts come from

Preset quantities come from NIIMBOT's product options for a specific family, finish and size. The M-series 40 × 20 mm presets include Laser Silver (holographic PET) at 345, Brushed Silver at 260, and white at 325, the lower of NIIMBOT's two white counts. Gap is the editable starting setting for ordinary die-cut stock. Check the media setting against the backing on the roll. The M2 ribbon is 24 m and the M3 ribbon is 26 m. NIIMBOT estimates about three rolls per ribbon. [M-series labels](https://www.niimbot.com/us/products/colorful-thermal-transfer-label-printer-labels-for-m2-m3) · [B-series labels](https://niimbots.com/products/niimbot-white-label-paper-b-series) · [M2 ribbon](https://www.niimbot.com/us/products/niimbot-compatible-m2-labeling-ribbon-replacement-refill-tapes) · [M3 ribbon](https://portal.niimbot.com/us/products/niimbot-m3-compatible-labeling-ribbon)

Inventory is shared across designs in the user's Peelwell state folder. Back up `stock.json` alongside the designs that contain print ledgers.
