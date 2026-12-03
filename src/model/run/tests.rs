use super::*;
use crate::{
    link::{Error, Wire},
    niimbot::{
        Job, Rows, Session,
        request::Density,
        session::{PrintControl, Routine},
        simulated::SimulatedPrinter,
    },
};
use std::time::Duration;

struct Worker {
    printer: SimulatedPrinter,
    stage: String,
    awaiting: Option<u8>,
    submitted_image: bool,
}

impl Wire for Worker {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.printer.send(bytes).await?;
        if bytes.starts_with(&[0x55, 0x55]) {
            let cmd = bytes[2];
            self.awaiting = Some(cmd);
            if cmd == 0xa7 {
                self.submitted_image = true;
                if self.stage == "partial" {
                    assert_eq!(bytes.len(), 20);
                    std::process::exit(73);
                }
            }
        }
        Ok(())
    }

    async fn send_with(&mut self, bytes: &[u8], submitted: impl FnOnce()) -> Result<usize, Error> {
        if self.stage == "local" && bytes.starts_with(&[0x55, 0x55, 0xa7]) {
            return Err(Error::Busy);
        }
        submitted();
        self.send(bytes).await?;
        Ok(bytes.len())
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        if matches!(
            (self.stage.as_str(), self.awaiting),
            ("start", Some(0x01)) | ("end", Some(0xf3))
        ) {
            std::process::exit(73);
        }
        self.printer.recv(wait).await
    }

    async fn close(&mut self) -> Option<String> {
        self.printer.close().await
    }
    fn max_write(&self) -> Option<usize> {
        Some(20)
    }
}

#[tokio::test(start_paused = true)]
async fn receipts_survive_worker_death_at_start_partial_image_and_print_end() {
    let Some(path) = std::env::var_os("PEELWELL_DEATH_RECEIPT") else {
        for (stage, sent, confirmed, code) in [
            ("start", 0, 0, 73),
            ("intent", 1, 0, 73),
            ("partial", 1, 0, 73),
            // The last label counts once the job closes cleanly. A worker that dies waiting
            // for the close leaves it sent and uncounted, for the operator to count.
            ("end", 1, 0, 73),
            ("local", 0, 0, 0),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("saved.peelwell");
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env("PEELWELL_DEATH_RECEIPT", &path)
                .env("PEELWELL_DEATH_AT", stage)
                .status()
                .unwrap();
            assert_eq!(result.code(), Some(code), "{stage}");
            let saved = Project::load(&path).unwrap();
            let proof = &saved.approvals[0];
            assert_eq!((proof.sent, proof.confirmed), (sent, confirmed), "{stage}");
            assert_eq!(proof.segments[0].reserved, 1);
        }
        return;
    };
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 1).unwrap();
    let rows = Rows::from_mask(&project.approvals[0].mask, crate::printers::Direction::Top);
    let writer = project.save_for_dispatch(Path::new(&path), id).unwrap();
    let state = std::sync::Mutex::new((writer, project));
    let mut control = PrintControl::new(|_| {});
    control.set_checkpoint(move |counts| {
        let (writer, snapshot) = &mut *state.lock().unwrap();
        writer.checkpoint(snapshot, counts)?;
        if counts.pending > 0 && std::env::var("PEELWELL_DEATH_AT").as_deref() == Ok("intent") {
            std::process::exit(73);
        }
        Ok(())
    });
    let mut session = Session::new(Worker {
        printer: SimulatedPrinter::new("M3", Routine::WholeImage),
        stage: std::env::var("PEELWELL_DEATH_AT").unwrap(),
        awaiting: None,
        submitted_image: false,
    });
    session.set_print_control(Some(control));
    let identity = session.identify().await.unwrap();
    let job = Job {
        rows: &rows,
        copies: 1,
        density: Density::for_model(2, "M3").unwrap(),
        label_type: 1,
        head_dots: 850,
        fast: false,
    };
    let failure = session.print(&identity, &job).await.unwrap_err();
    assert_eq!(
        std::env::var("PEELWELL_DEATH_AT").unwrap(),
        "local",
        "{failure}"
    );
    assert!(!failure.dispatched, "{failure}");
    assert!(!session.into_wire().submitted_image);
}

#[test]
fn interrupted_base_publications_recognise_only_the_exact_committed_bytes() {
    for opening in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.peelwell");
        let mut project = Project::demo();
        let id = project.approve(0).unwrap();
        project.save(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        let predecessor = std::fs::read(&path).unwrap();
        project.record_sent(id, 1).unwrap();
        let mut writer = project.save_for_dispatch(&path, id).unwrap();
        let reserved = project.saved_revision().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o640);
        }

        let base = std::fs::read(&path).unwrap();
        if opening {
            // The receipt and backup landed while the original design was still current.
            crate::dirs::atomic_write(&path, &predecessor).unwrap();
            crate::dirs::atomic_write(
                &reserved.transition_path().unwrap(),
                blake3::hash(&predecessor).as_bytes(),
            )
            .unwrap();
            drop(writer);
        } else {
            writer
                .checkpoint(
                    &mut project,
                    TransferCounts {
                        confirmed: 0,
                        pending: 1,
                    },
                )
                .unwrap();
            writer
                .checkpoint(
                    &mut project,
                    TransferCounts {
                        confirmed: 1,
                        pending: 0,
                    },
                )
                .unwrap();
            let receipt = project.saved_revision().unwrap().receipt.unwrap();
            writer.finish(&project).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o640);
            }

            // The consolidated design landed before removal of the superseded receipt.
            crate::dirs::atomic_write(&reserved.reserve_path().unwrap(), &base).unwrap();
            receipt.write(&reserved.receipt_path().unwrap()).unwrap();
            crate::dirs::atomic_write(
                &reserved.transition_path().unwrap(),
                project.saved_digest().unwrap().as_bytes(),
            )
            .unwrap();
        }
        let mut recovered = Project::load(&path).unwrap();
        let expected = u32::from(!opening);
        assert_eq!(
            (
                recovered.approvals[0].sent,
                recovered.approvals[0].confirmed
            ),
            (expected, expected)
        );
        assert!(!recovered.has_transfer_receipt());
        recovered.title = "Saved after interruption".into();
        recovered.save(&path).unwrap();
        assert!(!reserved.receipt_path().unwrap().exists());
        assert!(!reserved.reserve_path().unwrap().exists());
        assert!(!reserved.transition_path().unwrap().exists());
        assert_eq!(Project::load(&path).unwrap().title, recovered.title);
    }
}

#[test]
fn exposure_checks_the_file_even_at_the_same_length_and_modified_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("job.peelwell");
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 1).unwrap();
    let mut writer = project.save_for_dispatch(&path, id).unwrap();
    #[cfg(unix)]
    assert!(
        rustix::io::fcntl_getfd(&writer.lock)
            .unwrap()
            .contains(rustix::io::FdFlags::CLOEXEC)
    );
    writer.check_design(&project).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    crate::dirs::atomic_write(&path, &bytes).unwrap();
    // An exact restoration under a new file identity is still the approved reservation.
    writer.check_design(&project).unwrap();
    let modified = path.metadata().unwrap().modified().unwrap();
    let mut changed = bytes.clone();
    changed[0] = b'x';
    std::fs::write(&path, &changed).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let counts = TransferCounts {
        confirmed: 0,
        pending: 1,
    };
    assert!(
        writer
            .checkpoint(&mut project, counts)
            .unwrap_err()
            .contains("0 confirmed and 0 awaiting")
    );
    assert_eq!(std::fs::read(&path).unwrap(), changed);
    std::fs::remove_file(&path).unwrap();
    let message = Project::load(&path).unwrap_err();
    assert!(
        message.contains(".reserved") && message.contains("0 confirmed"),
        "{message}"
    );
    assert!(Project::demo().save(&path).is_err());
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn substituting_a_symlink_cannot_redirect_a_receipt_or_its_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("job.peelwell");
    let other = dir.path().join("unrelated");
    std::fs::write(&other, b"unrelated file").unwrap();
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.save(&path).unwrap();
    project.record_sent(id, 1).unwrap();
    let backup = Revision::reserve_name(&path).unwrap();
    std::os::unix::fs::symlink(&other, &backup).unwrap();
    assert!(project.save_for_dispatch(&path, id).is_err());
    assert_eq!(std::fs::read(&other).unwrap(), b"unrelated file");
}

#[test]
fn consolidation_preserves_a_design_replaced_after_the_locked_comparison() {
    use std::cell::Cell;
    if let Some(path) = std::env::var_os("PEELWELL_REPLACE_AT_SETTLEMENT") {
        crate::dirs::atomic_write(Path::new(&path), b"external edit").unwrap();
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("job.peelwell");
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 3).unwrap();
    let mut writer = project.save_for_dispatch(&path, id).unwrap();
    writer
        .checkpoint(
            &mut project,
            TransferCounts {
                confirmed: 1,
                pending: 1,
            },
        )
        .unwrap();
    let reserved = project.saved_revision().unwrap().reserve_path().unwrap();
    let original = std::fs::read(&path).unwrap();
    let calls = Cell::new(0);
    let changed = project
        .write_project(
            &path,
            |path| {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    // Another writer wins immediately after the last locked comparison.
                    let status = std::process::Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", std::thread::current().name().unwrap()])
                        .env("PEELWELL_REPLACE_AT_SETTLEMENT", path)
                        .status()
                        .unwrap();
                    assert!(status.success());
                }
                Ok(())
            },
            None,
            Some(writer.lock),
        )
        .unwrap_err();
    assert!(changed.contains("1 confirmed and 1 awaiting"), "{changed}");
    assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
    assert_eq!(std::fs::read(&reserved).unwrap(), original);
    assert!(changed.contains(&Project::load(&path).unwrap_err()));
    std::fs::rename(&path, directory.path().join("external")).unwrap();
    std::fs::copy(reserved, &path).unwrap();
    let recovered = Project::load(&path).unwrap();
    assert_eq!(
        (
            recovered.approvals[0].confirmed,
            recovered.approvals[0].unconfirmed()
        ),
        (1, 1)
    );
}

#[cfg(unix)]
#[test]
fn opening_a_symlink_at_the_reserved_name_identifies_the_displaced_run() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("job.peelwell");
    let target = directory.path().join("other.peelwell");
    Project::demo().save(&target).unwrap();
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 2).unwrap();
    let mut writer = project.save_for_dispatch(&path, id).unwrap();
    writer
        .checkpoint(
            &mut project,
            TransferCounts {
                confirmed: 1,
                pending: 1,
            },
        )
        .unwrap();
    let backup = project.saved_revision().unwrap().reserve_path().unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let notice = Project::load(&path).unwrap_err();
    for field in [
        format!("Proof #{id}"),
        backup.display().to_string(),
        "1 confirmed and 1 awaiting".into(),
    ] {
        assert!(notice.contains(&field), "{notice}");
    }
    assert!(Project::load(&target).unwrap().approvals.is_empty());
}

#[test]
fn an_interrupted_no_replace_rename_keeps_counts_and_both_designs_recoverable() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("job.peelwell");
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 3).unwrap();
    let mut writer = project.save_for_dispatch(&path, id).unwrap();
    writer
        .checkpoint(
            &mut project,
            TransferCounts {
                confirmed: 1,
                pending: 1,
            },
        )
        .unwrap();
    drop(writer);
    let reserved = project.saved_revision().unwrap().reserve_path().unwrap();
    let parked = reserved.with_extension("previous");
    crate::dirs::move_without_replacing(&path, &parked).unwrap();
    std::fs::write(&parked, b"late edit").unwrap();
    for missing in [true, false] {
        if !missing {
            crate::dirs::atomic_write(&path, b"second edit").unwrap();
        }
        let notice = Project::load(&path).unwrap_err();
        assert!(
            notice.contains(&parked.display().to_string())
                && notice.contains(&reserved.display().to_string()),
            "{notice}"
        );
        assert!(notice.contains("1 confirmed and 1 awaiting"), "{notice}");
        assert!(Project::demo().save(&path).is_err());
    }
    assert_eq!(std::fs::read(&parked).unwrap(), b"late edit");
    assert_eq!(std::fs::read(&path).unwrap(), b"second edit");
    std::fs::rename(&path, directory.path().join("second")).unwrap();
    std::fs::rename(&parked, directory.path().join("first")).unwrap();
    std::fs::copy(reserved, &path).unwrap();
    let recovered = Project::load(&path).unwrap();
    assert_eq!(
        (
            recovered.approvals[0].confirmed,
            recovered.approvals[0].unconfirmed()
        ),
        (1, 1)
    );
}

#[test]
fn restoring_an_older_main_and_receipt_preserves_the_newer_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("job.peelwell");
    let mut old = Project::demo();
    let id = old.approve(0).unwrap();
    old.record_sent(id, 1).unwrap();
    let writer = old.save_for_dispatch(&path, id).unwrap();
    let a = old.saved_revision().unwrap();
    let a_main = std::fs::read(&path).unwrap();
    let a_receipt = std::fs::read(a.receipt_path().unwrap()).unwrap();
    writer.finish(&old).unwrap();

    let mut new = Project::load(&path).unwrap();
    let second = new.approve(0).unwrap();
    new.record_sent(second, 2).unwrap();
    let mut writer = new.save_for_dispatch(&path, second).unwrap();
    writer
        .checkpoint(
            &mut new,
            TransferCounts {
                confirmed: 1,
                pending: 1,
            },
        )
        .unwrap();
    drop(writer);
    let b = new.saved_revision().unwrap();
    assert_ne!(a.digest, b.digest);
    let b_main = std::fs::read(b.reserve_path().unwrap()).unwrap();
    let b_receipt = std::fs::read(b.receipt_path().unwrap()).unwrap();

    crate::dirs::atomic_write(&path, &a_main).unwrap();
    crate::dirs::atomic_write(&a.receipt_path().unwrap(), &a_receipt).unwrap();
    for error in [
        Project::load(&path).unwrap_err(),
        old.save(&path).unwrap_err(),
        b.read_change(&path, true).unwrap().unwrap_err(),
    ] {
        assert!(error.contains(&format!("Proof #{second}")), "{error}");
        assert!(error.contains("1 confirmed and 1 awaiting"), "{error}");
        assert!(
            error.contains(&b.reserve_path().unwrap().display().to_string()),
            "{error}"
        );
    }
    assert!(a.retire_siblings().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), a_main);
    assert_eq!(std::fs::read(a.receipt_path().unwrap()).unwrap(), a_receipt);
    assert_eq!(std::fs::read(b.reserve_path().unwrap()).unwrap(), b_main);
    assert_eq!(std::fs::read(b.receipt_path().unwrap()).unwrap(), b_receipt);
}

#[cfg(unix)]
#[test]
fn retargeting_the_opened_alias_stops_before_the_next_exposure() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.peelwell");
    let other = dir.path().join("other.peelwell");
    let alias = dir.path().join("press.peelwell");
    let mut project = Project::demo();
    let id = project.approve(0).unwrap();
    project.save(&target).unwrap();
    Project::demo().save(&other).unwrap();
    symlink(&target, &alias).unwrap();
    let mut project = Project::load(&alias).unwrap();
    project.record_sent(id, 3).unwrap();
    let mut writer = project.save_for_dispatch(&alias, id).unwrap();
    writer
        .checkpoint(
            &mut project,
            TransferCounts {
                confirmed: 0,
                pending: 1,
            },
        )
        .unwrap();
    writer
        .checkpoint(
            &mut project,
            TransferCounts {
                confirmed: 1,
                pending: 0,
            },
        )
        .unwrap();
    let other_before = std::fs::read(&other).unwrap();
    let target_before = std::fs::read(&target).unwrap();
    std::fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    for failure in [
        writer.check_design(&project).unwrap_err(),
        writer
            .checkpoint(
                &mut project,
                TransferCounts {
                    confirmed: 1,
                    pending: 1,
                },
            )
            .unwrap_err(),
    ] {
        assert!(failure.contains("1 confirmed and 0 awaiting"), "{failure}");
    }
    assert_eq!(std::fs::read(&other).unwrap(), other_before);
    assert_eq!(std::fs::read(&target).unwrap(), target_before);
    let receipt = Project::load(&target).unwrap();
    assert_eq!(receipt.approvals[0].confirmed, 1);
    assert_eq!(receipt.approvals[0].unconfirmed(), 0);
}
