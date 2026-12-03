# Syncing and sharing designs

Save the `.peelwell` file in a folder managed by Syncthing, Nextcloud or Dropbox. Wait for the file to finish downloading before opening it on another computer. A saved design carries its artwork, variants, approved masks and print counts. Each computer keeps its own library index, settings and connections. Use **Open** to add the synced design to that computer's library.

Use one machine at a time to edit or print a design. Finish the run, reconcile any outstanding count in Press, save, and wait for sync on both machines before handing it over. Two offline machines can each believe that the same labels are still due.

## Saving safely

While saving, Peelwell holds a local filesystem lock on a hidden sibling such as `.Batch.peelwell.lock`. It compares the current design's contents with the version it opened, then replaces the file atomically. Leave the lock file in place. You can exclude these lock files from sync. Copying one between machines cannot coordinate simultaneous saves.

A clean open design follows changes on disk. If you have unsaved edits, Peelwell keeps them and refuses to overwrite a changed destination. Use **Save as** with a new filename to keep your work, or reopen the latest saved file.

## When a conflict appears

Peelwell shows a notice when it recognises a conflict copy beside the open design. Keep both files while you compare their artwork, approvals and run counts. In folders with more than 10,000 entries, Peelwell keeps the last complete scan. Use the sync client's conflict list for larger folders or other naming conventions. Nextcloud may keep the conflict copy only on the device that created it.

Count any labels already printed before resuming. Choose one working design and bring over any needed edits. A changed proof needs a fresh approval. Peelwell does not merge production ledgers across files.

See [Syncthing's conflict filenames](https://docs.syncthing.net/users/syncing.html#conflicting-changes), [Nextcloud's conflict handling](https://docs.nextcloud.com/server/stable/user_manual/en/desktop/conflicts.html) and [Dropbox's conflicted copies](https://help.dropbox.com/organize/conflicted-copy).
