# Production workflow and compatibility

The unit of work is a saved label design. It carries a master, variable text and quantities, finish choices, and approved rendered artwork. Production decisions belong with that design so a reprint can use the artwork that was actually approved.

## Artwork and approvals

Keep source and output separate. A design describes its label in millimetres and its placed artwork in the dots of its printer. Keep the final monochrome mask with the approval. A green-on-gold colour preview is a representation of one green ribbon on gold stock. Gloss, reflectivity and sparkle depend on the physical stock.

Stock width includes material the printhead may not reach. The M3 has an 851-dot head at 300 dpi. Check the artwork against that limit before submission. For physical acceptance, include a thin border, a broad blank band and repeated short lines to reveal clipping, missing feed and incorrectly merged lines.

## Print completion

Track how many copies were sent and how many have been confirmed. A timeout or disconnect can leave real labels in the output tray. Keep the unresolved count on the order so the operator can inspect the roll. Some printers report progress that lags behind the paper, or report completion while still feeding, so a reported finish is never treated as a count of physical labels.

## Preparing a queue in Press

Choose a saved proof and enter its copy count. Open **Print queue** and choose **Add selected proof**. Open another design from the library to add a proof from that file. Grouped order finishes each proof before the next. Collated order takes one copy of each proof in turn until its requested copies are complete.

**Review next job** opens the source design and checks that the approval, its counts and its material still match. Confirm the displayed job after loading the indicated stock and ribbon. A successful job brings up the next confirmation. Closing the window discards the pending queue. Reservations and confirmed counts stay in the source design files.

If the tag reports fewer labels than the requested batch, review the segment that fits. When that roll is empty, load the next roll, choose **Verify new roll**, then review the remaining copies. An interruption keeps the job outstanding. In Press, record how many labels came out before continuing the queue. History lists the counts and calibration for each reservation.

## When the labels run out

Roll tags can count high, so a run can stop partway when the labels run out or stop feeding. Press then shows **Printed N of M** with the labels confirmed so far. A label the printer counted as the roll ran out is held for you to check: **Record count…** counts it or returns it to the run. Load a new roll and choose **Check the printer**. If stock still has the old roll loaded, **Use the printer’s roll** records the new one.

Before any run, **Print a test label…** prints one copy to check alignment and density. It comes off the roll but doesn't count toward the order: it's recorded as a test, so the labels still to print stay what the order needs. Press then asks **Did it print straight?** **Yes, print the N labels** prints exactly what's left; **No, print another** prints another test label, which doesn't count either. A numbered run prints a counted sample instead, because each label carries its own serial.

**Line-up labels.** To line up a roll with a label of your own instead, such as a promotional label to keep, add its design under Settings ▸ Printers and connections ▸ **Line-up labels**. When the open job's printer model and label size match a line-up design with a current approved proof, Press shows **Print a line-up label…** beside **Print a test label…**, and after **I’ve loaded them** in a roll or ribbon change. It opens the line-up design for the normal print confirmation, with every check a print has, and prints one copy of its proof on the loaded roll. The label is counted on the line-up design's own approval, never on the job's; once that approval's labels are used up, each line-up label adds one extra copy to it. The job's design then opens again and Press asks **Did it print straight?**: **Yes, print the N labels** prints exactly what the job has left, **No, print another line-up label** prints another, and **Print a test label…** stays available. If several line-up designs match, the first in the list is used. Numbered runs keep their counted sample; a line-up label doesn't touch their series.

A queue may mix runs for different rolls and ribbons. When it reaches a run whose roll or ribbon isn't loaded, it stops and asks you to load the ones it names from Stock, then to confirm you have (**I’ve loaded them**). It then asks whether to print a test label first or the whole run, which still goes through the normal print confirmation.

After a roll change, Press likewise offers **Print test label** first, because the first labels on a new roll can print crooked. The test label is one copy of the approved label. It comes off the roll and is recorded as a misprint, so the labels still to print don't change. If it printed straight, **Resume the remaining N** continues the same approval for exactly the labels it has left, with its own roll segment. Nothing is approved or queued again, and every label still goes through the print confirmation and the approval's model, printhead, media and roll checks. If it didn't, print another test label.

**Some came out crooked…** records printed labels that can't be used as misprints of the approval. They stay in its confirmed count, and **Print N replacements** adds that many copies to the same approval with the same frozen dots. Numbered labels are reprinted by serial instead.

## Measuring an offset

From the Press printer panel, open **Calibration and media profile**, then **Open alignment chart**. The temporary chart suggests a filename with the printer and label size. Save and approve it once to reuse it. Use zero offset for the edge-to-edge ruler. Its short ticks are five dots apart. Send it to the virtual printer to inspect the raster or use a measured chart to choose an offset. Positive X moves the image across the printhead and positive Y along the feed. A printer offset applies to that printer type. A selected stock and ribbon profile supplies its own offset and density for the matching material.

## Wider printer support

Printing works from Peelwell's printer catalogue (see the [compatibility table](compatibility.md)); the M3 was the first target. When marking a model verified, record its advertised name and handshake, protocol, head width, feed direction, media, connection type, firmware and physical print evidence. A model identifier can be shared by devices with different head widths. Keep manual stock selection available; a roll's tag doesn't always identify it.

The next useful milestone is one measured order on a real M3, followed by that same order reopened and reprinted. Broader device claims should be tied to repeatable physical examples.
