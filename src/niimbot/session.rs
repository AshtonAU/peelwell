//! One connection to a printer: the read-only handshake, the choice of print routine, and the
//! routines themselves.
//!
//! Received bytes stay in order. Bluetooth backends can lose notifications before delivery.
//! Requests are answered in order or go unanswered;
//! notices and indexed raster receipts can arrive independently. Keep one exchange open,
//! finish split frames before writing, and listen through silence after a missed answer.
//! A solicited status or an accepted indexed strip receipt grants cache space. Print end carries no count.
//! No timeout authorizes a second consuming write. Success requires a quiet terminal boundary.
use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::{Instant, sleep, timeout};

use super::catalog::{self, Entry};
use super::frame::{Frame, MAX_PAYLOAD, Reassembler};
use super::reply::{
    self, BatchAnswer, Capabilities, LiveState, PrinterFault, Progress, Roll, Transfer,
};
use super::request::{Density, Heartbeat, InfoKey, PageSize, PrintStart, Quality, Request};
use super::rows::Rows;
use super::{Error, Wire};

/// How long to wait and how often to try. The defaults sit within the vendor SDKs' own values.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Wait for one answer before asking again.
    pub reply: Duration,
    /// Maximum read attempts; consuming commands instead use a single longer window.
    pub attempts: u32,
    /// Times an optional read is sent before doing without it.
    pub optional_attempts: u32,
    /// Pause after a "not now" answer before asking again, and how many to accept.
    pub refusal_pause: Duration,
    pub refusals: u32,
    /// Listening for an unprompted batch acknowledgement before asking for one.
    pub settle: Duration,
    /// Pause between batch checks while the printer is still taking a batch.
    pub recheck: Duration,
    /// Batch checks before giving up.
    pub rechecks: u32,
    /// Print status interval, and how many identical answers in a row mean it has stalled.
    pub poll: Duration,
    pub idle_polls: u32,
    /// Re-reading an unread roll tag.
    pub tag_retry: Duration,
    pub tag_window: Duration,
    /// Pauses between image chunks on Bluetooth LE.
    pub chunk_pause: Duration,
    pub chunk_pause_paged: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            reply: Duration::from_millis(500),
            attempts: 10,
            optional_attempts: 2,
            refusal_pause: Duration::from_millis(500),
            refusals: 15,
            settle: Duration::from_millis(500),
            recheck: Duration::from_millis(200),
            rechecks: 50,
            poll: Duration::from_millis(500),
            idle_polls: 60,
            tag_retry: Duration::from_millis(200),
            tag_window: Duration::from_secs(3),
            chunk_pause: Duration::from_millis(18),
            chunk_pause_paged: Duration::from_millis(35),
        }
    }
}

impl Timing {
    /// Query silence and explicit pending replies cost different windows.
    fn receipt_limits(self, routine: Routine) -> (u32, u32, Duration) {
        if routine == Routine::WholeImage {
            (self.attempts, self.refusals, self.settle)
        } else {
            (self.rechecks, self.rechecks, self.recheck)
        }
    }
}

/// The print routines, chosen from what the printer reports (see [`Identity::routine`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Routine {
    /// For printers that answer the connection request with 2, and some families that keep
    /// this routine at 3: page start, page size by rows and columns, copies as their own
    /// command, then status polling until every copy is counted.
    Paged,
    /// Older Q printers send rows after page size. Agreement 3 includes the copy
    /// count in the size and reports cache; agreement 2 opens each single-copy page
    /// explicitly and gives only its dimensions.
    Buffered,
    /// For protocol 3.00 and later, which describe themselves through the capability table:
    /// as `Buffered`, with the eight-byte print start carrying the quality choice.
    SelfDescribed,
    /// SAuto whole-image raster strips, mode zero.
    WholeImage,
}

/// Images wider than this can't be carried by one bitmap row frame.
const WIDEST_ROW: usize = (MAX_PAYLOAD - 6) * 8;
/// Fixed grouping for the paged routine, and the buffered fallback when none is reported.
const BATCH_ROWS: u16 = 200;
/// Bytes per Bluetooth write when the printer doesn't ask for another size.
const BLE_WRITE: usize = 220;
/// Keep at most this many queued replies. Overflow during a job is a protocol error.
const INBOX_LIMIT: usize = 64;
/// Allows BLE unsubscribe, disconnect and pairing-state checks to finish.
const CLOSE_LIMIT: Duration = Duration::from_secs(12);

/// What the printer said about itself during the handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The answer to the connection request: 2 or 3.
    pub agreement: u8,
    pub transfer: Transfer,
    pub capabilities: Option<Capabilities>,
    pub model_id: u16,
    /// The first catalogue entry listing the model ID.
    pub model: Option<&'static Entry>,
    pub firmware: Option<String>,
    pub hardware: Option<String>,
    /// Battery charge in percent.
    pub battery: Option<u8>,
    /// The printhead width in the printer's own words: capability 10, or the information
    /// block for printers without a capability table.
    pub reported_head: Option<u16>,
    /// The resolution from the capability table.
    pub reported_dpi: Option<u16>,
    /// The Bluetooth write size the printer asked for.
    pub write_size: Option<u16>,
    pub roll: Option<Roll>,
    /// Cover, paper and battery from a heartbeat, when the printer answered one.
    pub live: Option<LiveState>,
    /// An error notice the printer sent during the handshake.
    pub notice: Option<PrinterFault>,
}

impl Identity {
    pub(crate) fn can_read_tags(&self) -> bool {
        self.capabilities
            .as_ref()
            .and_then(|caps| caps.number(Capabilities::RFID))
            .map_or_else(|| self.model.is_some_and(|m| m.tags), |value| value != 0)
    }

    /// The vendor's protocol generation, 1 to 5: 1 for printers answering 2; for printers
    /// answering 3, 2 refined by the transfer parameters' version.
    pub fn generation(&self) -> u8 {
        match (self.agreement, self.transfer.version) {
            (2, _) => 1,
            (3, Some((major, minor))) => match u16::from(major) * 100 + u16::from(minor) {
                204..=299 => 3,
                300 | 301 => 4,
                302.. => 5,
                _ => 2,
            },
            (3, None) => 2,
            _ => 0,
        }
    }

    /// Whether the printer offers its speed mode: only a self-described printer whose
    /// capability table lists high speed.
    pub fn high_speed(&self) -> bool {
        matches!(
            self.routine(),
            Some(Routine::SelfDescribed | Routine::WholeImage)
        ) && self
            .capabilities
            .as_ref()
            .is_some_and(|c| c.speed_modes().high_speed)
    }

    /// A new transfer is necessary when the device cannot buffer this page for copying.
    pub(crate) fn copies_per_transfer(&self, rows: usize, copies: u16) -> u16 {
        if (self.agreement == 2 && self.routine() == Some(Routine::Buffered))
            || self
                .transfer
                .cached_rows
                .is_some_and(|limit| rows >= usize::from(limit))
        {
            1
        } else {
            copies
        }
    }

    pub fn routine(&self) -> Option<Routine> {
        choose_routine(
            self.agreement,
            &self.transfer,
            self.capabilities.as_ref(),
            self.model_id,
        )
    }

    pub(crate) fn print_routine(&self) -> Result<(Routine, Option<u32>), String> {
        routine_decision(
            self.agreement,
            &self.transfer,
            self.capabilities.as_ref(),
            self.model_id,
        )
        .map_err(|reason| {
            let printer = self
                .model
                .map_or_else(|| self.model_id.to_string(), |entry| entry.name.to_owned());
            crate::diag!(
                "workflow.print.blocker.unknown_protocol",
                printer = printer,
                reason = reason
            )
        })
    }

    /// A stable identifier for a routine whose first physical sample needs inspection.
    pub(crate) fn sample_routine(&self) -> Option<&'static str> {
        (self.routine() == Some(Routine::WholeImage)).then_some("sauto")
    }
}

/// Convenience for catalogue entries that only need to know whether a routine exists.
pub fn choose_routine(
    agreement: u8,
    transfer: &Transfer,
    capabilities: Option<&Capabilities>,
    model_id: u16,
) -> Option<Routine> {
    routine_decision(agreement, transfer, capabilities, model_id)
        .ok()
        .map(|(routine, _)| routine)
}

/// Select once from the read-only handshake. Region updates and compressed row commands
/// need different encoders and must never fall back to a raster transfer.
pub(crate) fn routine_decision(
    agreement: u8,
    transfer: &Transfer,
    capabilities: Option<&Capabilities>,
    model_id: u16,
) -> Result<(Routine, Option<u32>), String> {
    if !matches!(agreement, 2 | 3) {
        return Err(crate::diag!(
            "printer.protocol.unknown_answer",
            agreement = agreement
        ));
    }
    if let Some(version) = transfer.version.filter(|v| v.0 >= 3) {
        if agreement != 3 {
            return Err(crate::diag!("printer.protocol.version_conflict").into());
        }
        let caps = capabilities.ok_or(crate::diag!("printer.protocol.missing_table"))?;
        return match caps.image_budget(version)? {
            None => Ok((Routine::SelfDescribed, None)),
            Some(limit) if transfer.cached_rows.is_some_and(|v| v > 0) => {
                Ok((Routine::WholeImage, Some(limit)))
            }
            Some(_) => Err(crate::diag!("printer.protocol.missing_cache").into()),
        };
    }
    let by_answer = |at_two, at_three| if agreement == 2 { at_two } else { at_three };
    let routine = match Entry::family(model_id) {
        // B3S, D11, B21 and B16 families: their own routine at 2, the buffered one at 3.
        1 | 2 | 3 | 7 => by_answer(Routine::Paged, Routine::Buffered),
        // Families whose SDK class keeps the paged routine at either answer.
        6 | 9 | 10 => Routine::Paged,
        8 | 11 | 16 | 19 => Routine::Buffered,
        _ => {
            return Err(crate::diag!(
                "printer.protocol.unknown_id",
                model_id = model_id
            ));
        }
    };
    Ok((routine, None))
}

/// Read-only identification report, including records not recognised by this driver.
pub(crate) fn details(id: &Identity) -> String {
    let t = &id.transfer;
    let version = t
        .version
        .map_or_else(|| "unreported".to_owned(), |(a, b)| format!("{a}.{b:02}"));
    let reported = |v: Option<u16>| v.map_or_else(|| "unreported".into(), |n| n.to_string());
    let mut lines = vec![
        format!(
            "Printer: {} (ID {:#06x})",
            id.model.map_or("unknown", |v| v.name),
            id.model_id
        ),
        format!(
            "Connection answer: {}, protocol generation: {}, transfer version: {version}",
            id.agreement,
            id.generation()
        ),
        format!(
            "Firmware: {}, hardware: {}",
            id.firmware.as_deref().unwrap_or("unreported"),
            id.hardware.as_deref().unwrap_or("unreported")
        ),
        format!(
            "Cached rows: {}, batch rows: {}, stream write bytes: {}, stream interval ms: {}, preferred BLE bytes: {}",
            reported(t.cached_rows),
            reported(t.batch_rows),
            reported(t.write_bytes),
            reported(t.write_pause_ms.map(u16::from)),
            reported(id.write_size)
        ),
        "Capability table (key, meaning, big-endian value, raw bytes)".into(),
    ];
    if let Some(caps) = &id.capabilities {
        for (key, value) in caps.records() {
            let number = Capabilities::record_number(value).map_or_else(
                || {
                    if value.is_empty() {
                        "invalid (empty)".into()
                    } else {
                        "byte array".into()
                    }
                },
                |n| n.to_string(),
            );
            lines.push(format!(
                "{key:>2}  {:<22} {number}  {value:02x?}",
                reply::capability_name(key)
            ));
        }
        if let Some(height) = caps.number(11) {
            lines.push(format!(
                "Maximum print height (key 11): {height} (unit not documented)"
            ));
        }
        if let Some(damage) = caps.damaged_bytes() {
            lines.push(format!("Malformed capability payload: {damage:02x?}"));
        }
    } else {
        lines.push("No capability table.".into());
    }
    let choice = match routine_decision(id.agreement, t, id.capabilities.as_ref(), id.model_id) {
        Ok((Routine::WholeImage, _)) => "SAuto, whole-image compression, mode 0".into(),
        Ok((other, _)) => format!("{other:?}"),
        Err(reason) => format!("refused: {reason}"),
    };
    lines.push(format!("Routine: {choice}"));
    lines.join("\n") + "\n"
}

/// One approved image and how to print it.
#[derive(Debug, Clone, Copy)]
pub struct Job<'a> {
    pub rows: &'a Rows,
    pub copies: u16,
    pub density: Density,
    /// The label type code; 1 for gap labels.
    pub label_type: u8,
    /// The physical printhead width, which the ink counts are taken against.
    pub head_dots: u32,
    /// Ask for the printer's speed mode instead of its quality mode. A printer that doesn't
    /// list high speed refuses the job before anything is sent.
    pub fast: bool,
}

/// A failed job and whether an image write was attempted. A failed write may have
/// delivered a prefix, so the operator must count before deciding to send more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobError {
    pub error: Error,
    pub cleanup: Option<Error>,
    /// Additional distinct device faults coalesced with this failure.
    pub notices: Vec<PrinterFault>,
    pub dispatched: bool,
    /// Labels the printer counted as the roll ran out or failed to feed. They aren't
    /// counted as printed: the operator checks whether they came out whole.
    pub held: u16,
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.cleanup {
            None => self.error.fmt(f),
            Some(cleanup) => f.write_str(&crate::diag!(
                "printer.protocol.cleanup_failed",
                original = self.error,
                cleanup = cleanup
            )),
        }?;
        for fault in &self.notices {
            write!(f, " {}", Error::Printer(*fault))?;
        }
        if self.held > 0 {
            write!(
                f,
                " {}",
                crate::diag!("printer.protocol.check_last_label", count = self.held)
            )?;
        }
        Ok(())
    }
}

impl JobError {
    fn before(error: Error) -> JobError {
        JobError {
            error,
            cleanup: None,
            notices: Vec::new(),
            dispatched: false,
            held: 0,
        }
    }
}

/// Faults that mean the labels ran out or didn't move through: the label the printer was
/// on may not have come out whole, even when its count already advanced.
const MEDIA_FAULTS: [u8; 4] = [0x02, 0x08, 0x09, 0x0B];

fn media_fault(fault: PrinterFault) -> bool {
    MEDIA_FAULTS.contains(&fault.0)
}

/// Whether a failure's words report that the labels ran out or didn't feed.
pub fn names_media_fault(detail: &str) -> bool {
    MEDIA_FAULTS
        .into_iter()
        .any(|code| detail.contains(&PrinterFault(code).words()))
}

/// What a wait for a reply turned up.
enum Heard {
    Reply(Frame),
    /// The not-supported frame, opcode 0.
    NotSupported,
    /// `C4 [0]`.
    Busy,
}

type TransferCheckpoint = dyn Fn(crate::device::TransferCounts) -> Result<(), String> + Send + Sync;

/// Job-scoped control shared by the Press window and the printer worker.
#[derive(Clone)]
pub struct PrintControl {
    checkpoint: Option<std::sync::Arc<TransferCheckpoint>>,
    reservation_check: Option<std::sync::Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    /// Present for a reviewed Press run. A missing accepted routine authorizes only
    /// established routines for a batch, until a physical sample is checked.
    reviewed_sample: Option<(String, Option<(String, crate::preferences::SampleCheck)>)>,
    stop: std::sync::Arc<std::sync::atomic::AtomicU32>,
    stop_after_label: std::sync::Arc<std::sync::atomic::AtomicBool>,
    last: std::sync::Arc<std::sync::atomic::AtomicU32>,
    observe: std::sync::Arc<dyn Fn(u32) + Send + Sync>,
}

impl PrintControl {
    pub fn new(observe: impl Fn(u32) + Send + Sync + 'static) -> Self {
        Self {
            reviewed_sample: None,
            checkpoint: None,
            reservation_check: None,
            stop: Default::default(),
            stop_after_label: Default::default(),
            last: Default::default(),
            observe: std::sync::Arc::new(observe),
        }
    }

    /// Persist exposure just before backend submission and every corroborated physical count.
    pub fn set_checkpoint(
        &mut self,
        save: impl Fn(crate::device::TransferCounts) -> Result<(), String> + Send + Sync + 'static,
    ) {
        self.checkpoint = Some(std::sync::Arc::new(save));
    }

    pub(crate) fn checkpoint(&self, counts: crate::device::TransferCounts) -> Result<(), String> {
        self.checkpoint.as_ref().map_or(Ok(()), |save| save(counts))
    }

    /// Verify that Press still owns the reserved design before another transfer starts.
    pub fn set_reservation_check(
        &mut self,
        check: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    ) {
        self.reservation_check = Some(std::sync::Arc::new(check));
    }

    pub(crate) fn check_reservation(&self) -> Result<(), String> {
        self.reservation_check
            .as_ref()
            .map_or(Ok(()), |check| check())
    }

    pub(crate) fn observed(&self) -> u32 {
        self.last.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Tie a batch to the sample that the operator accepted during review.
    pub fn set_reviewed_sample(
        &mut self,
        model: &str,
        routine: Option<(&str, crate::preferences::SampleCheck)>,
    ) {
        self.reviewed_sample = Some((
            model.to_owned(),
            routine.map(|(name, check)| (name.to_owned(), check)),
        ));
    }

    pub fn request_stop(&self) {
        let next = self
            .last
            .load(std::sync::atomic::Ordering::Acquire)
            .saturating_add(1);
        let _ = self.stop.compare_exchange(
            0,
            next,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        );
    }

    /// The active transfer can wait for another physical label before cancelling.
    pub fn stops_after_label(&self) -> bool {
        self.stop_after_label
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Acquire) != 0
    }
}

pub struct Session<W: Wire> {
    wire: W,
    control: Option<PrintControl>,
    completed: u32,
    active_copies: u16,
    exposure: Exposure,
    /// Copies whose complete page data this job has supplied.
    printable: u16,
    boundary: WriteBoundary,
    assembler: Reassembler,
    inbox: VecDeque<Frame>,
    expected: Option<u8>,
    answer: Option<Frame>,
    conflicting_count: bool,
    pending_until: Option<Instant>,
    free_rows: Option<u16>,
    live: Option<LiveState>,
    timing: Timing,
    phase: Phase,
    routine: Routine,
    agreement: u8,
    model_id: u16,
    notice_only: bool,
    receipt: Option<Receipt>,
    faults: Vec<PrinterFault>,
    /// An accepted page end opens its count slot for E0 notices, including during cleanup.
    noticed_printed: Option<u16>,
    published: u16,
    /// The highest corroborated count of this transfer, including labels not yet published.
    heard: u16,
    /// The transfer's last label is published only once the print end is accepted with no
    /// fault, so running out of labels as it finishes can't count it.
    hold_last: bool,
    /// The published count when the labels ran out or failed to feed. Counts after it wait
    /// for the operator.
    media_cap: Option<u16>,
    previous_status: u16,
    /// Send page start before page size in the buffered routines as well, as the vendor's
    /// classic-Bluetooth SDK does. Off by default; kept for testing on hardware.
    page_start_always: bool,
}

impl<W: Wire> Session<W> {
    pub fn new(wire: W) -> Self {
        Session::with_timing(wire, Timing::default())
    }

    pub fn with_timing(wire: W, timing: Timing) -> Self {
        Session {
            wire,
            control: None,
            completed: 0,
            active_copies: 0,
            exposure: Exposure::None,
            printable: 0,
            boundary: WriteBoundary::Ready,
            assembler: Reassembler::default(),
            inbox: VecDeque::new(),
            expected: None,
            answer: None,
            conflicting_count: false,
            pending_until: None,
            free_rows: None,
            live: None,
            timing,
            phase: Phase::Idle,
            routine: Routine::Paged,
            agreement: 0,
            model_id: 0,
            notice_only: false,
            receipt: None,
            faults: Vec::new(),
            noticed_printed: None,
            published: 0,
            heard: 0,
            hold_last: false,
            media_cap: None,
            previous_status: 0,
            page_start_always: false,
        }
    }

    pub(crate) fn print_control(&self) -> Option<&PrintControl> {
        self.control.as_ref()
    }

    pub fn set_print_control(&mut self, control: Option<PrintControl>) {
        self.control = control;
    }

    pub(crate) fn matches_review(&self, model: &str, routine: Option<&str>, copies: u32) -> bool {
        let review = self
            .control
            .as_ref()
            .and_then(|c| c.reviewed_sample.as_ref());
        match (review, routine) {
            (None, _) => copies == 1 || routine.is_none(),
            (Some((reviewed, None)), None) => reviewed == model,
            (Some((reviewed, Some((name, state)))), Some(live)) => {
                reviewed == model
                    && name == live
                    && (copies == 1 || *state == crate::preferences::SampleCheck::Accepted)
            }
            _ => false,
        }
    }

    /// What may be published of `printed`: nothing past a run-out or feed fault, and the
    /// transfer's last label only after its print end.
    fn countable(&self, printed: u16) -> u16 {
        let mut count = self.media_cap.map_or(printed, |cap| printed.min(cap));
        if self.hold_last {
            count = count.min(self.active_copies.saturating_sub(1));
        }
        count
    }

    fn check_stop_after_count(&self, printed: u16, copies: u16) -> Result<(), Error> {
        if let Some(c) = &self.control {
            let stop = c.stop.load(std::sync::atomic::Ordering::Acquire);
            if stop != 0 && self.completed + u32::from(printed) >= stop && printed < copies {
                return Err(Error::Stopped);
            }
        }
        Ok(())
    }

    fn publish_count(&mut self, printed: u16) -> Result<(), Error> {
        self.check_count(printed)?;
        self.heard = self.heard.max(printed);
        let printed = self.countable(printed);
        if printed <= self.published {
            return Ok(());
        }
        if let Some(c) = &self.control {
            let total = self.completed + u32::from(printed);
            c.checkpoint(crate::device::TransferCounts {
                confirmed: total,
                pending: u32::from(self.active_copies - printed),
            })
            .map_err(Error::Job)?;
            if total > c.last.fetch_max(total, std::sync::atomic::Ordering::AcqRel) {
                (c.observe)(total);
            }
        }
        self.published = printed;
        Ok(())
    }

    fn check_count(&self, printed: u16) -> Result<(), Error> {
        if printed > self.printable {
            return Err(Error::Job(crate::diag!(
                "printer.protocol.count_ahead",
                reported = printed,
                copies = self.active_copies,
                possible = self.printable
            )));
        }
        Ok(())
    }

    pub fn send_page_start_always(&mut self, on: bool) {
        self.page_start_always = on;
    }

    /// Disconnects, passing on any warning the link has about the connection.
    pub async fn close(mut self) -> Option<String> {
        match self.boundary {
            WriteBoundary::Closed(warning) => warning,
            _ => self.close_wire().await,
        }
    }

    async fn close_wire(&mut self) -> Option<String> {
        match timeout(CLOSE_LIMIT, self.wire.close()).await {
            Ok(warning) => warning,
            Err(_) => Some(crate::diag!("workflow.printer.warning.close_timeout").into()),
        }
    }

    #[cfg(test)]
    pub fn into_wire(self) -> W {
        self.wire
    }

    // ---- Receiving -------------------------------------------------------------------------

    /// Reads whatever arrives before `until`, and says whether anything did. Error and page
    /// notices are handled here, before any reply is looked at.
    async fn fill(&mut self, until: Instant) -> Result<bool, Error> {
        let wait = until.saturating_duration_since(Instant::now());
        let chunk = match self.wire.recv(wait).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(false), // Keep any partial frame for the next read.
            Err(error) => {
                // Losing the link after a complete status cannot undo that physical count.
                if self.assembler.at_boundary() {
                    self.publish_count(self.observed_count()?)?;
                }
                return Err(error.into());
            }
        };
        crate::print_log::frame("RX", &chunk, false);
        let frames = self.assembler.push(&chunk);
        // A later frame in this read can establish ownership or carry a physical count,
        // even when an earlier one was malformed.
        let mut invalid = None;
        for frame in frames {
            if let Err(error) = self.receive_frame(frame) {
                invalid.get_or_insert(error);
            }
        }
        match invalid {
            Some(error) => Err(error),
            None => Ok(true),
        }
    }

    fn receive_frame(&mut self, frame: Frame) -> Result<(), Error> {
        match frame.op {
            0xdb => {
                if let Some(code) = frame.first().filter(|code| *code != 0) {
                    self.latch(PrinterFault(code));
                }
                if !matches!(frame.data.as_slice(), [1..=u8::MAX]) {
                    return Err(Error::Garbled(crate::diag!(
                        "printer.protocol.step.error_notice"
                    )));
                }
            }
            0xe0 => {
                let count = frame.u16_at(0).ok_or(Error::Garbled(crate::diag!(
                    "printer.protocol.step.page_notice"
                )))?;
                if (self.phase == Phase::Starting || self.phase.owns_job() || self.phase.settling())
                    && self.reports_pages()
                {
                    self.check_count(count)?;
                    let Some(previous) = &mut self.noticed_printed else {
                        return Ok(());
                    };
                    // E0 can advance several times in a read. A decrease within
                    // a job invalidates the higher pending reading.
                    self.conflicting_count |= count < *previous;
                    *previous = if self.conflicting_count {
                        (*previous).min(count)
                    } else {
                        count
                    };
                }
            }
            _ => {
                if frame.op == 0x02 && self.expected == Some(0x02) {
                    let invalid = || Error::Garbled(crate::diag!("printer.protocol.print_start"));
                    let accepted = match frame.data.as_slice() {
                        [1] => true,
                        [0] => false,
                        _ => return Err(invalid()),
                    };
                    if self.phase == Phase::Starting {
                        self.phase = if accepted { Phase::Owned } else { Phase::Setup };
                    } else if (self.phase == Phase::Setup && accepted)
                        || (self.phase.owns_job() && !accepted)
                    {
                        self.phase = Phase::Uncertain;
                        return Err(invalid());
                    }
                }
                if frame.op == 0xe4 && self.expected == Some(0xe4) {
                    if frame.first() == Some(1) {
                        self.noticed_printed.get_or_insert(0);
                    } else if frame.first() == Some(0) {
                        self.printable = 0;
                        self.check_count(self.noticed_printed.unwrap_or(0))?;
                        self.noticed_printed = None;
                    }
                }
                self.read_telemetry(&frame)?;
                if frame.op == 0xb3 && self.expected != Some(frame.op) {
                    // A pushed status can raise a fault, but cannot answer a different command.
                    return Ok(());
                }
                if self.receipt.as_ref().is_some_and(|r| {
                    r.opcode == frame.op && frame.u16_at(0).is_some_and(|i| i < r.index)
                }) {
                    // Its fault and count have been inspected. A retired index cannot
                    // complete or shorten the window of the current indexed query.
                    return Ok(());
                }
                if self.expected == Some(frame.op) {
                    if let Some(previous) = &self.answer
                        && reply::contradict(previous, &frame)
                    {
                        return Err(Error::Job(crate::diag!(
                            "printer.protocol.unexpected_reply",
                            opcode = format!("{:02x} {:02x?}", frame.op, frame.data),
                            expected = format!("{:02x} {:02x?}", previous.op, previous.data)
                        )));
                    }
                    if self.answer.is_some() {
                        self.pending_until.get_or_insert_with(Instant::now);
                    } else {
                        self.pending_until = None;
                    }
                    // Two B3s cannot both be the solicited reading. Keep their
                    // common lower bound, and ask again before crediting more copies.
                    if frame.op == 0xb3
                        && let Some(prior) = self.answer.as_ref().and_then(|f| f.u16_at(0))
                    {
                        let count = self.status(&frame)?.printed;
                        self.conflicting_count |= count != prior;
                        if count <= prior {
                            self.answer = Some(frame.clone());
                        }
                    } else {
                        self.answer = Some(frame.clone());
                    }
                }
                if self.inbox.len() == INBOX_LIMIT {
                    if self.phase != Phase::Idle {
                        return Err(Error::Garbled(crate::diag!(
                            "printer.protocol.step.reply_queue"
                        )));
                    }
                    self.inbox.pop_front();
                }
                self.inbox.push_back(frame);
            }
        }
        Ok(())
    }

    fn latch(&mut self, fault: PrinterFault) {
        if media_fault(fault) && self.phase != Phase::Idle {
            self.media_cap.get_or_insert(self.published);
        }
        if !self.faults.contains(&fault) {
            // At most 255 distinct nonzero wire codes can be reported.
            self.faults.push(fault);
        }
    }

    fn fault(&self) -> Option<PrinterFault> {
        self.faults
            .first()
            .copied()
            .filter(|_| self.phase != Phase::Idle)
    }

    /// Interpret status-bearing replies on arrival, including those that cross a command
    /// boundary. Counts are published only for this job's solicited status or page notices.
    fn read_telemetry(&mut self, frame: &Frame) -> Result<(), Error> {
        let (index, answer, free) = match frame.op {
            0xd9 | 0xdd => {
                if let Some(state) = LiveState::heartbeat(frame, self.model_id)? {
                    // Only the first solicited heartbeat may clear an old reading.
                    // Any adverse reading in the same exchange remains in force.
                    if self.expected == Some(frame.op) && self.answer.is_none() {
                        self.live = Some(state);
                    } else {
                        let live = self.live.get_or_insert_with(LiveState::default);
                        if state.cover_open == Some(true) {
                            live.cover_open = Some(true);
                        }
                        if state.paper_out == Some(true) {
                            live.paper_out = Some(true);
                        }
                    }
                    if !matches!(self.phase, Phase::Idle | Phase::Preflight)
                        && state.cover_open == Some(true)
                    {
                        self.latch(PrinterFault::COVER_OPEN);
                    }
                    if !matches!(self.phase, Phase::Idle | Phase::Preflight)
                        && state.paper_out == Some(true)
                    {
                        self.latch(PrinterFault::NO_PAPER);
                    }
                }
                return Ok(());
            }
            0xb3 => {
                if let Some(code) = frame.data.get(6).copied().filter(|v| *v != 0) {
                    self.latch(PrinterFault(code));
                }
                if self.phase != Phase::Idle {
                    let status = self.status(frame)?;
                    if self.expected != Some(frame.op) {
                        return Ok(());
                    }
                    if let Some(free) = status.free_rows {
                        self.free_rows = Some(self.free_rows.map_or(free, |old| old.min(free)));
                    }
                    self.check_count(status.printed)?;
                    self.conflicting_count |= self
                        .receipt
                        .as_ref()
                        .and_then(|r| r.printed)
                        .is_some_and(|count| count != status.printed);
                }
                return Ok(());
            }
            0x88 => {
                if let Some(code) = frame.data.get(9).copied().filter(|v| *v != 0) {
                    self.latch(PrinterFault(code));
                }
                let ack = reply::ImageAck::parse(frame)?;
                if self.receipt.as_ref().is_some_and(|r| {
                    r.opcode == 0x88
                        && ack.index == r.index
                        && !matches!(r.state, ReceiptState::Unsent)
                }) {
                    self.check_count(ack.printed)?;
                    if self.printable > 0
                        && let Some(r) = &mut self.receipt
                    {
                        self.conflicting_count |=
                            r.printed.is_some_and(|prior| prior != ack.printed)
                                || self
                                    .answer
                                    .as_ref()
                                    .filter(|f| f.op == 0xb3)
                                    .and_then(|f| f.u16_at(0))
                                    .is_some_and(|prior| prior != ack.printed);
                        r.printed = Some(
                            r.printed
                                .map_or(ack.printed, |prior| prior.min(ack.printed)),
                        );
                    }
                }
                (ack.index, ack.answer, ack.free_rows)
            }
            0xd3 => {
                let (index, answer) = reply::batch_answer(frame).ok_or(Error::Garbled(
                    crate::diag!("printer.protocol.step.batch_check"),
                ))?;
                (index, answer, 0)
            }
            _ => return Ok(()), // Ordinary replies are matched against the outstanding command.
        };
        if self.phase == Phase::Idle || self.phase.settling() {
            return Ok(());
        }
        if let Some(receipt) = &mut self.receipt
            && frame.op == receipt.opcode
        {
            if index == receipt.index {
                use ReceiptState::*;
                receipt.state = match (receipt.state, answer) {
                    (Unsent, _)
                    | (Accepted(_), BatchAnswer::SendAgain)
                    | (Rejected, BatchAnswer::Received) => {
                        return Err(strip_conflict());
                    }
                    (Accepted(old), BatchAnswer::Received) => Accepted(old.min(free)),
                    (_, BatchAnswer::Received) => Accepted(free),
                    (_, BatchAnswer::SendAgain) => Rejected,
                    (previous, BatchAnswer::NotYet) => previous,
                };
                if frame.op == 0x88
                    && let ReceiptState::Accepted(free) = receipt.state
                {
                    self.free_rows = Some(self.free_rows.map_or(free, |old| old.min(free)));
                }
            } else if index > receipt.index || answer == BatchAnswer::SendAgain {
                return Err(self.fault().map_or_else(strip_conflict, Error::Printer));
            }
        } else if self.phase.owns_job() && frame.op == 0x88 {
            return Err(strip_conflict());
        }
        Ok(())
    }

    fn stale(&self, frame: &Frame) -> bool {
        self.phase == Phase::Idle
            || matches!(frame.op, 0x02 | 0xf4)
            || matches!(frame.op, 0x04 | 0x14 | 0x16 | 0x31 | 0x33 | 0xe4 | 0xd0)
            || matches!(
                frame.op,
                0x00 | 0xc4
                    | 0xd9
                    | 0xdd
                    | 0x1b
                    | 0x48
                    | 0x49
                    | 0x4a
                    | 0x4c
                    | 0xb4
                    | 0xb5
                    | 0xbf
                    | 0xc2
                    | 0xde
            )
            || (self.receipt.is_some()
                && (frame.op == 0x88 && self.routine == Routine::WholeImage
                    || frame.op == 0xd3 && self.routine != Routine::WholeImage))
    }

    fn unexpected(frame: &Frame, ops: &[u8]) -> Error {
        Error::Job(crate::diag!(
            "printer.protocol.unexpected_reply",
            opcode = format!("{:#04x}", frame.op),
            expected = format!("{ops:02x?}")
        ))
    }

    /// Read the answer slot through its deadline, while servicing independent notices.
    async fn hear(&mut self, op: u8, until: Instant) -> Result<Option<Heard>, Error> {
        self.pending_until = (op != 0x88 || self.phase != Phase::Sending).then_some(until);
        let mut resynchronised = false;
        let mut unexpected = None;
        let mut untagged = None;
        let mut start_error = None;
        loop {
            // A start must resolve ownership before Stop. An outstanding status reply may
            // settle another label alongside a DB notice before fault cleanup.
            let interruptible = op != 0x02
                && (matches!(self.phase, Phase::Setup | Phase::Preflight)
                    || (self.routine == Routine::WholeImage
                        && self.phase.owns_job()
                        && op != 0xb3));
            if interruptible {
                self.check_stop()?;
            }
            if let Some(fault) = self.fault()
                && !self.phase.settling()
                && op != 0x02
                && op != 0xb3
            {
                return Err(Error::Printer(fault));
            }
            while let Some(frame) = self.inbox.pop_front() {
                if op == frame.op {
                    // An explicit refusal rules out ownership even if an unreadable
                    // start reply preceded it. Its busy or fault reason takes priority.
                    if op == 0x02 && self.phase == Phase::Setup {
                        return Ok(Some(Heard::Reply(frame)));
                    }
                    return start_error.map_or(Ok(Some(Heard::Reply(frame))), Err);
                }
                match (frame.op, frame.first()) {
                    // Neither response names the request. A tagged answer already in
                    // this read, or still in flight, decides the outcome of the write.
                    (0x00, _) => {
                        untagged = Some(Heard::NotSupported);
                        self.pending_until = None;
                    }
                    (0xC4, Some(0)) => {
                        untagged = Some(Heard::Busy);
                        self.pending_until = None;
                    }
                    _ if self.stale(&frame) => {}
                    _ => {
                        // An unrelated opcode has no claim on this wait. Keep the diagnostic
                        // if the requested answer never follows it.
                        unexpected.get_or_insert_with(|| Self::unexpected(&frame, &[op]));
                    }
                }
            }
            if Instant::now() >= until {
                if !resynchronised && self.pending_until.is_some() {
                    // Retire a timed-out request before another write.
                    self.quiet(self.timing.reply).await?;
                    resynchronised = true;
                    continue;
                }
                if let Some(fault) = self.fault()
                    && !self.phase.settling()
                {
                    return Err(Error::Printer(fault));
                }
                return start_error.or(unexpected).map_or(Ok(untagged), Err);
            }
            let next = if interruptible && self.control.is_some() {
                until.min(Instant::now() + Duration::from_millis(100))
            } else {
                until
            };
            if let Err(error) = self.fill(next).await {
                if op == 0x02
                    && matches!(self.phase, Phase::Starting | Phase::Owned | Phase::Setup)
                    && !matches!(error, Error::Transport(_))
                {
                    // Invalid telemetry is fatal, but start is already on the wire.
                    // While the transport lives, resolve ownership before cleanup.
                    start_error.get_or_insert(error);
                } else {
                    return Err(error);
                }
            }
        }
    }

    /// A read returning no bytes for the entire gap is quiet. An incomplete frame must
    /// finish first; endless input or a missing suffix costs at most ten reply windows.
    async fn quiet(&mut self, gap: Duration) -> Result<(), Error> {
        let now = Instant::now();
        let outstanding = self.pending_until.unwrap_or(now).max(now);
        let deadline = outstanding + self.timing.reply * self.timing.attempts.clamp(2, 10);
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(crate::link::Error::Timeout.into());
            }
            let until = if !self.assembler.at_boundary() {
                deadline
            } else {
                let silence = if self.pending_until.is_some() {
                    gap.max(self.timing.reply)
                } else {
                    gap
                };
                outstanding.max(now) + silence
            };
            if !self.fill(until.min(deadline)).await? {
                if self.assembler.at_boundary() && until <= deadline {
                    self.pending_until = None;
                    return Ok(());
                }
                return Err(crate::link::Error::Timeout.into());
            }
        }
    }

    /// Retire the previous exchange before assigning the next reply slot. At commit
    /// boundaries allow one notification interval of silence even on a healthy stream.
    async fn prepare_write(&mut self, commit: bool) -> Result<(), Error> {
        let deadline = Instant::now() + Duration::from_millis(250);
        while self.fill(Instant::now()).await? {
            if Instant::now() >= deadline {
                return Err(crate::link::Error::Timeout.into());
            }
        }
        if self.pending_until.is_some()
            || commit
            || !self.assembler.at_boundary()
            || self.observed_count()? > self.heard
        {
            let gap = if self.pending_until.is_some() {
                self.timing.reply
            } else {
                self.timing.reply.min(Duration::from_millis(20))
            };
            self.quiet(gap).await?;
        }
        while let Some(frame) = self.inbox.pop_front() {
            if self.expected != Some(frame.op) && !self.stale(&frame) {
                return Err(Self::unexpected(&frame, &[]));
            }
        }
        self.publish_count(self.observed_count()?)?;
        if let Some(fault) = self.fault()
            && !self.phase.settling()
        {
            return Err(Error::Printer(fault));
        }
        Ok(())
    }

    fn observed_count(&self) -> Result<u16, Error> {
        // Independently requested readings corroborate their common lower bound.
        // Reading the same answer slot twice cannot advance the durable count.
        let status = self.current_count()?;
        Ok(self
            .noticed_printed
            .unwrap_or(0)
            .max(self.previous_status.min(status)))
    }

    fn current_count(&self) -> Result<u16, Error> {
        let Some(frame) = self.answer.as_ref().filter(|frame| frame.op == 0xb3) else {
            return Ok(0);
        };
        let polled = self.status(frame)?.printed;
        let receipt = self.receipt.as_ref().and_then(|r| r.printed);
        Ok(polled.min(receipt.unwrap_or(polled)))
    }

    fn reports_pages(&self) -> bool {
        self.routine == Routine::Paged && matches!(Entry::family(self.model_id), 2 | 6 | 7 | 9 | 10)
    }

    fn expect_reply(&mut self, op: u8) {
        self.expected = Some(op);
        self.answer = None;
        self.conflicting_count = false;
        if let Some(receipt) = &mut self.receipt {
            receipt.printed = None;
        }
        if op == 0xb3 {
            self.free_rows = None;
        }
    }

    async fn write_request(&mut self, request: &Request, op: u8) -> Result<(), Error> {
        self.prepare_write(matches!(
            request,
            Request::PrintStart(_) | Request::PageStart | Request::PageSize(_) | Request::PrintEnd
        ))
        .await?;
        self.write_prepared(request, op).await
    }

    async fn write_prepared(&mut self, request: &Request, op: u8) -> Result<(), Error> {
        if matches!(self.phase, Phase::Preflight | Phase::Setup)
            || (self.routine == Routine::WholeImage && self.phase.owns_job())
        {
            self.check_stop()?;
        }
        if *request == Request::Cancel
            && let Some(fault) = self.fault()
        {
            return Err(Error::Printer(fault));
        }
        let mut bytes = Vec::new();
        request.encode_into(&mut bytes)?;
        crate::print_log::frame("TX", &bytes, matches!(request, Request::Rows(_)));
        self.expect_reply(op);
        match request {
            Request::PrintStart(_) => {
                self.phase = Phase::Starting;
            }
            Request::PageEnd => {
                self.printable = self.active_copies;
            }
            Request::PrintEnd => self.phase = Phase::Ending,
            _ => {}
        }
        self.boundary = WriteBoundary::Writing;
        self.wire.send(&bytes).await?;
        self.boundary = WriteBoundary::Ready;
        Ok(())
    }

    /// Sends `request` until a reply with opcode `op` arrives, at most `attempts` times.
    ///
    /// Two distinct unanswered transmissions must receive the untagged unsupported
    /// response before it can identify a repeatable command as unsupported.
    async fn ask_with(&mut self, request: &Request, op: u8, attempts: u32) -> Result<Frame, Error> {
        let mut unsupported = 0u8;
        // Repeating an unacknowledged start or end can affect another job. A page end
        // likewise consumes the current page. Give one write the full reply window.
        let once = matches!(
            request,
            Request::PrintStart(_)
                | Request::PrintEnd
                | Request::PageEnd
                | Request::PageStart
                | Request::PageSize(_)
                | Request::PageCopies(_)
                | Request::Cancel
        );
        let writes = if once {
            1
        } else if matches!(request, Request::Connect | Request::ReadRoll) {
            attempts.max(1)
        } else {
            attempts.max(2)
        };
        let window = if once {
            self.timing.reply * attempts.clamp(2, 10)
        } else {
            self.timing.reply
        };
        for _ in 0..writes {
            self.write_request(request, op).await?;
            let until = Instant::now() + window;
            let heard = self.hear(op, until).await;
            let drained = if matches!(heard, Ok(Some(Heard::Reply(_)))) {
                // B3 is documented only in answer to A3. Before relying on a positive
                // room reading, allow a delayed conflicting reading to lower the grant.
                if op == 0xb3
                    && matches!(
                        self.phase,
                        Phase::PageOpen | Phase::Sending | Phase::Awaiting
                    )
                    && self.free_rows.is_some_and(|room| room > 0)
                {
                    self.quiet(self.timing.reply.min(Duration::from_millis(100)))
                        .await?;
                }
                self.prepare_write(false).await
            } else {
                Ok(())
            };
            // After the status exchange, later pushes cannot supply either capacity
            // or count, including while a notice-counted printer waits silently for E0.
            let selected = if op == 0xb3 {
                self.previous_status = self.current_count()?;
                self.expected = None;
                self.answer.take()
            } else {
                self.answer.clone()
            };
            drained?;
            match heard? {
                Some(Heard::Reply(frame)) => {
                    if !self.conflicting_count || op == 0xb3 {
                        return Ok(selected.unwrap_or(frame));
                    }
                }
                Some(Heard::NotSupported) => {
                    unsupported += 1;
                    if once || *request == Request::Connect || unsupported == 2 {
                        return Err(Error::NotSupported(request.step()));
                    }
                }
                Some(Heard::Busy) => return Err(Error::Busy),
                None => {}
            }
        }
        if self.conflicting_count {
            Err(Error::Garbled(request.step()))
        } else {
            Err(Error::NoAnswer(request.step()))
        }
    }

    async fn ask(&mut self, request: &Request, op: u8) -> Result<Frame, Error> {
        self.ask_with(request, op, self.timing.attempts).await
    }

    /// Sends a step command until the printer accepts it (answer 1). "Not now" (0, or busy)
    /// is retried after a pause, a limited number of times.
    async fn ask_accepted(&mut self, request: &Request, op: u8) -> Result<(), Error> {
        let consumes = matches!(
            request,
            Request::PageStart | Request::PageEnd | Request::PrintEnd
        );
        for _ in 0..self.timing.refusals.max(1) {
            match self.ask(request, op).await {
                Ok(frame) if *request == Request::PrintEnd && frame.data.len() != 1 => {
                    return Err(Error::Garbled(request.step()));
                }
                Ok(frame) if frame.first() == Some(1) => return Ok(()),
                Ok(frame) if frame.first() == Some(0) => {}
                Ok(frame) if matches!(request, Request::LabelType(_)) && frame.data == [3] => {
                    return Err(Error::StockRefused);
                }
                Ok(_) => return Err(Error::Garbled(request.step())),
                // Only a tagged negative identifies the page operation as refused.
                // A late untagged busy cannot authorize a second page start or end.
                Err(Error::Busy) if !consumes => {}
                Err(e) => return Err(e),
            }
            if consumes {
                self.quiet(self.timing.refusal_pause).await?;
            } else {
                sleep(self.timing.refusal_pause).await;
            }
        }
        Err(Error::Refused(request.step()))
    }

    // ---- Handshake -------------------------------------------------------------------------

    /// Connects, reads who the printer is and what it's loaded with, and changes nothing.
    pub async fn identify(&mut self) -> Result<Identity, Error> {
        if matches!(self.boundary, WriteBoundary::Closed(_)) {
            return Err(crate::link::Error::Disconnected.into());
        }
        self.phase = Phase::Idle;
        self.faults.clear();
        self.live = None;
        self.model_id = 0;
        let agreement = self.connect().await?;
        let transfer = match self.ask(&Request::TransferParameters, 0xB5).await {
            Ok(frame) => Transfer::parse(&frame).ok_or(Error::Garbled(crate::diag!(
                "printer.protocol.step.transfer"
            )))?,
            Err(Error::NotSupported(_)) => Transfer::default(),
            Err(e) => return Err(e),
        };
        let capabilities = if transfer.self_describing() {
            let frame = self.ask(&Request::Capabilities, 0xBF).await?;
            Some(Capabilities::from_reply(&frame))
        } else {
            None
        };
        let model_frame = self.ask(&Request::Info(InfoKey::ModelId), 0x48).await?;
        let model_id = reply::model_id(&model_frame)
            .ok_or(Error::Garbled(crate::diag!("printer.protocol.step.model")))?;
        self.model_id = model_id;
        let firmware = self.read_info(InfoKey::Firmware, 0x49).await?;
        let hardware = self.read_info(InfoKey::Hardware, 0x4C).await?;
        let levels = capabilities.as_ref().and_then(Capabilities::battery_levels);
        let battery = self
            .read_info(InfoKey::Battery, 0x4A)
            .await?
            .and_then(|f| reply::battery_percent(&f, levels));
        let write_size = if agreement == 3 {
            let frame = optional(
                self.ask_with(
                    &Request::PreferredWriteSize,
                    0xB4,
                    self.timing.optional_attempts,
                )
                .await,
            )?;
            frame.as_ref().and_then(reply::write_size)
        } else {
            None
        };
        let reported_head = match capabilities.as_ref() {
            Some(caps) => caps
                .number(Capabilities::HEAD_DOTS)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 0),
            None => {
                let frame = optional(
                    self.ask_with(
                        &Request::Heartbeat(Heartbeat::InfoBlock),
                        0xDE,
                        self.timing.optional_attempts,
                    )
                    .await,
                )?;
                frame.as_ref().and_then(reply::info_block_head)
            }
        };
        let mut identity = Identity {
            agreement,
            transfer,
            capabilities,
            model_id,
            model: catalog::by_id(model_id),
            firmware: firmware.as_ref().and_then(reply::version),
            hardware: hardware.as_ref().and_then(reply::version),
            battery,
            reported_head,
            reported_dpi: None,
            write_size,
            roll: None,
            live: None,
            notice: None,
        };
        identity.reported_dpi = identity
            .capabilities
            .as_ref()
            .and_then(|c| c.number(Capabilities::DPI))
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&n| n > 0);
        identity.live = self.live_state(&identity).await?;
        identity.roll = self.read_roll().await?;
        identity.notice = self.faults.first().copied();
        Ok(identity)
    }

    async fn connect(&mut self) -> Result<u8, Error> {
        let request = Request::Connect;
        match self.ask(&request, 0xc2).await?.first() {
            Some(v @ (2 | 3)) => Ok(v),
            Some(1) => Err(Error::OldProtocol),
            Some(0x5a) => Err(Error::FirmwareRecovery),
            _ => Err(Error::Garbled(request.step())),
        }
    }

    async fn read_info(&mut self, key: InfoKey, op: u8) -> Result<Option<Frame>, Error> {
        let attempts = self.timing.optional_attempts;
        optional(self.ask_with(&Request::Info(key), op, attempts).await)
    }

    /// Cover, paper and battery from the heartbeat that suits the printer's generation.
    async fn live_state(&mut self, id: &Identity) -> Result<Option<LiveState>, Error> {
        // These early models take the connection request as its heartbeat,
        // which says nothing about cover or paper.
        if id.generation() < 3 && matches!(id.model_id, 256 | 257 | 258 | 260 | 262) {
            return Ok(None);
        }
        let attempts = self.timing.optional_attempts;
        let (form, op) = if id.generation() >= 3 {
            (Heartbeat::Current, 0xd9)
        } else {
            (Heartbeat::Classic, 0xdd)
        };
        match optional(self.ask_with(&Request::Heartbeat(form), op, attempts).await)? {
            Some(frame) => LiveState::heartbeat(&frame, id.model_id),
            None => Ok(None),
        }
    }

    /// The roll's tag. A printer still reading it answers "no tag" for a moment, so that is
    /// asked again for a few seconds.
    pub(crate) async fn read_roll(&mut self) -> Result<Option<Roll>, Error> {
        let give_up = Instant::now() + self.timing.tag_window;
        loop {
            match optional(self.roll_request(self.timing.optional_attempts).await)? {
                Some(None) if Instant::now() + self.timing.tag_retry < give_up => {
                    sleep(self.timing.tag_retry).await;
                }
                reading => return Ok(reading.flatten()),
            }
        }
    }

    /// One bounded tag read between independent jobs on this verified connection.
    pub(crate) async fn read_roll_once(&mut self) -> Result<Option<Roll>, Error> {
        Ok(optional(self.roll_request(1).await)?.flatten())
    }

    async fn roll_request(&mut self, attempts: u32) -> Result<Option<Roll>, Error> {
        self.check_stop()?;
        let frame = self.ask_with(&Request::ReadRoll, 0x1b, attempts).await?;
        Roll::parse(&frame).map_err(|()| Error::Garbled(crate::diag!("printer.protocol.step.roll")))
    }

    // ---- Printing --------------------------------------------------------------------------

    /// Prints `job.copies` copies of one image with the routine the printer's own answers
    /// call for. A failed job is never sent again.
    pub async fn print(&mut self, id: &Identity, job: &Job<'_>) -> Result<(), JobError> {
        let (routine, image_budget) = id
            .print_routine()
            .map_err(|why| JobError::before(Error::Job(why)))?;
        check_job(job, id.reported_head).map_err(JobError::before)?;
        if !matches!(self.phase, Phase::Idle | Phase::Ended)
            || id.copies_per_transfer(job.rows.len(), job.copies) != job.copies
        {
            return Err(JobError::before(Error::Job(
                crate::diag!("printers.status.verify_again").into(),
            )));
        }
        if routine == Routine::WholeImage && job.label_type == 2 {
            return Err(JobError::before(Error::Job(
                crate::diag!("printer.protocol.black_mark").into(),
            )));
        }
        let batch_rows = match image_budget {
            Some(limit) => super::image_block::rows_per_block(
                limit,
                job.rows.width.div_ceil(8) as usize,
                id.transfer.cached_rows.unwrap_or(0),
            )
            .map_err(JobError::before)?,
            None if routine == Routine::Paged => usize::from(BATCH_ROWS),
            None => usize::from(id.transfer.batch_rows.unwrap_or(BATCH_ROWS).max(1)),
        };
        if let Some(entry) = id.model
            && Density::for_model(job.density.level(), entry.name).is_none()
        {
            let (min, max, _) = entry.density;
            return Err(JobError::before(Error::Job(crate::diag!(
                "workflow.refusal.density",
                printer = entry.name,
                min = min,
                max = max
            ))));
        }
        if let Some(caps) = &id.capabilities {
            caps.check_job_settings(job.density.level(), job.label_type)
                .map_err(JobError::before)?;
        }
        if job.fast && !id.high_speed() {
            return Err(JobError::before(Error::Job(
                crate::diag!("printer.protocol.quality_only").into(),
            )));
        }
        if self.control.as_ref().is_some_and(PrintControl::stopping) {
            return Err(JobError::before(Error::Stopped));
        }
        if matches!(self.boundary, WriteBoundary::Closed(_)) {
            return Err(JobError::before(crate::link::Error::Disconnected.into()));
        }
        self.prepare_write(true).await.map_err(JobError::before)?;
        self.phase = Phase::Preflight;
        self.expected = None;
        self.answer = None;
        self.free_rows = None;
        self.printable = 0;
        self.active_copies = job.copies;
        self.routine = routine;
        if let Some(control) = &self.control {
            self.completed = control.last.load(std::sync::atomic::Ordering::Acquire);
            control.stop_after_label.store(
                routine != Routine::WholeImage,
                std::sync::atomic::Ordering::Release,
            );
        }
        self.agreement = id.agreement;
        self.model_id = id.model_id;
        self.notice_only = false;
        self.receipt = None;
        self.noticed_printed = None;
        self.published = 0;
        self.heard = 0;
        self.hold_last = true;
        self.media_cap = None;
        self.previous_status = 0;
        self.exposure = Exposure::None;
        let deadline = job_deadline(
            self.timing,
            id,
            job,
            routine,
            batch_rows,
            self.chunking(routine, id),
        );
        let outcome = match timeout(deadline, self.run(routine, id, job, batch_rows)).await {
            Ok(result) => result,
            Err(_) => Err(Error::Overdue),
        };
        match outcome {
            Ok(()) => Ok(()),
            Err(mut error) => {
                let mut cleanup = if self.phase.owns_job()
                    && matches!(self.boundary, WriteBoundary::Ready)
                    && !matches!(error, Error::Transport(_))
                {
                    self.wind_down(&mut error).await.err()
                } else {
                    None
                };
                if matches!(self.boundary, WriteBoundary::Writing)
                    || matches!(error, Error::Transport(_))
                    || matches!(
                        self.phase,
                        Phase::Ending | Phase::Starting | Phase::Cancelling | Phase::Uncertain
                    )
                {
                    self.phase = Phase::Uncertain;
                    let warning = self.close_wire().await;
                    if let Some(detail) = &warning {
                        cleanup = Some(Error::Job(match cleanup {
                            Some(prior) => crate::diag!(
                                "printer.protocol.cleanup_failed",
                                original = prior,
                                cleanup = detail
                            ),
                            None => detail.clone(),
                        }));
                    }
                    self.boundary = WriteBoundary::Closed(warning);
                } else {
                    self.phase = Phase::Idle;
                }
                // Only a run-out or feed fault keeps the labels it may have spoiled
                // uncounted. Any other failure counts what the printer reported.
                self.hold_last = false;
                if self.media_cap.is_none()
                    && self.heard > self.published
                    && let Err(detail) = self.publish_count(self.heard)
                {
                    cleanup = Some(match cleanup {
                        Some(prior) => Error::Job(crate::diag!(
                            "printer.protocol.cleanup_failed",
                            original = prior,
                            cleanup = detail
                        )),
                        None => detail,
                    });
                }
                let held = self.heard.saturating_sub(self.published);
                if self.exposure == Exposure::Saved
                    && let Some(control) = &self.control
                    && let Err(detail) = control.checkpoint(crate::device::TransferCounts {
                        confirmed: self.completed,
                        pending: 0,
                    })
                {
                    cleanup = Some(Error::Job(match cleanup {
                        Some(prior) => crate::diag!(
                            "printer.protocol.cleanup_failed",
                            original = prior,
                            cleanup = detail
                        ),
                        None => detail,
                    }));
                }
                let mut notices = std::mem::take(&mut self.faults);
                notices.retain(|fault| {
                    let report = Error::Printer(*fault);
                    report != error && cleanup.as_ref() != Some(&report)
                });
                Err(JobError {
                    notices,
                    error,
                    cleanup,
                    dispatched: self.exposure == Exposure::Submitted,
                    held: if self.media_cap.is_some() { held } else { 0 },
                })
            }
        }
    }

    /// The fresh heartbeat can clear a resolved cover or paper condition. Error
    /// notices observed during identification survive that updated reading.
    async fn preflight(&mut self, id: &Identity) -> Result<(), Error> {
        self.live_state(id).await?;
        self.phase = Phase::Setup;
        if let Some(state) = &self.live {
            let (cover, paper) = (state.cover_open, state.paper_out);
            if cover == Some(true) {
                self.latch(PrinterFault::COVER_OPEN);
            }
            if paper == Some(true) {
                self.latch(PrinterFault::NO_PAPER);
            }
        }
        match self.fault() {
            Some(fault) => Err(Error::Printer(fault)),
            None => Ok(()),
        }
    }

    async fn end_job(&mut self) -> Result<(), Error> {
        self.phase = Phase::Ending;
        self.ask_accepted(&Request::PrintEnd, 0xf4).await?;
        self.prepare_write(true).await?;
        self.phase = Phase::Ended;
        if let Some(fault) = self.fault() {
            return Err(Error::Printer(fault));
        }
        // The job closed cleanly, so its last label counts now.
        self.hold_last = false;
        self.publish_count(self.heard)
    }

    /// Once cancellation is accepted the printer owns the count, including copies that
    /// finished while DA was in flight. An E0-only printer settles via notices at D0/F4.
    async fn wind_down(&mut self, original: &mut Error) -> Result<(), Error> {
        self.phase = Phase::Cancelling;
        let mut timing = self.timing;
        timing.attempts = timing.attempts.min(3);
        timing.refusals = 1;
        let kept = std::mem::replace(&mut self.timing, timing);
        let mut cancel = Ok(());
        let status = async {
            // Finish any interrupted wait before deciding between cancellation and a fault close.
            self.prepare_write(false).await?;
            let previous_fault = self.fault();
            if *original == Error::Stopped
                && let Some(fault) = previous_fault
            {
                *original = Error::Printer(fault);
            }
            if !matches!(original, Error::Printer(_)) && previous_fault.is_none() {
                cancel = match self.ask(&Request::Cancel, 0xd0).await {
                    Ok(frame) if frame.data == [1] => Ok(()),
                    Ok(_) => Err(Error::Refused(Request::Cancel.step())),
                    Err(Error::Printer(fault)) if *original == Error::Stopped => {
                        *original = Error::Printer(fault);
                        return Ok(());
                    }
                    Err(error @ Error::Transport(_)) => return Err(error),
                    Err(error) => Err(error),
                };
            }
            if !self.notice_only
                && (previous_fault.is_none()
                    || self.conflicting_count
                    || self.previous_status > self.heard
                    || self
                        .receipt
                        .as_ref()
                        .and_then(|r| r.printed)
                        .is_some_and(|n| n > self.heard))
            {
                return match self.settle_status().await {
                    Err(Error::NotSupported(_)) if self.reports_pages() => Ok(()),
                    other => other,
                };
            }
            Ok(())
        }
        .await;
        // DA and status cannot end the owned job. A missing or refused answer still
        // permits one F3 after resynchronisation. A damaged stream cannot carry it.
        let connected = match status {
            Err(Error::Transport(crate::link::Error::Timeout)) => self.assembler.at_boundary(),
            Err(Error::Transport(_)) => false,
            _ => true,
        };
        let settlement = combine_cleanup(cancel, status);
        let finish = if connected && matches!(self.boundary, WriteBoundary::Ready) {
            combine_cleanup(settlement, self.end_job().await)
        } else {
            settlement
        };
        self.timing = kept;
        match finish {
            Err(Error::Printer(fault)) if original == &Error::Printer(fault) => Ok(()),
            other => other,
        }
    }

    /// Cancellation gets a final status, plus one independent reading if it reported
    /// another physical copy. A silent confirmation leaves that balance for counting.
    async fn settle_status(&mut self) -> Result<(), Error> {
        // After a contradictory first pair, two independent readings may be needed
        // to establish the higher count. Never hold the fault-close handshake waiting
        // indefinitely for a final physical count.
        for _ in 0..3 {
            self.ask(&Request::Status, 0xb3).await?;
            if !self.conflicting_count && self.previous_status <= self.heard {
                break;
            }
        }
        Ok(())
    }

    async fn run(
        &mut self,
        routine: Routine,
        id: &Identity,
        job: &Job<'_>,
        batch: usize,
    ) -> Result<(), Error> {
        let rows = u16::try_from(job.rows.len())
            .map_err(|_| Error::Job(crate::diag!("printer.protocol.too_many_rows").into()))?;
        let cols = u16::try_from(job.rows.width)
            .map_err(|_| Error::Job(crate::diag!("printer.protocol.too_many_columns").into()))?;
        let copies = job.copies;
        let quality = if job.fast {
            Quality::Fast
        } else {
            Quality::Best
        };
        let positive = |n| {
            std::num::NonZeroU16::new(n).ok_or(Error::Garbled(crate::diag!(
                "printer.protocol.step.dimension"
            )))
        };
        let start = match routine {
            Routine::Paged | Routine::Buffered if id.agreement != 3 => PrintStart::Plain,
            Routine::Paged | Routine::Buffered => PrintStart::Total(copies),
            Routine::SelfDescribed => PrintStart::Extended(copies, quality),
            Routine::WholeImage => PrintStart::WholeImage(positive(copies)?, quality),
        };
        self.preflight(id).await?;
        self.ask_accepted(&Request::LabelType(job.label_type), 0x33)
            .await?;
        self.ask_accepted(&Request::Density(job.density), 0x31)
            .await?;
        self.ask(&Request::PrintStart(start), 0x02).await?;
        match self.phase {
            Phase::Owned => {}
            Phase::Setup => return Err(self.fault().map_or(Error::Busy, Error::Printer)),
            _ => return Err(Error::Garbled(crate::diag!("printer.protocol.print_start"))),
        }
        if let Some(fault) = self.fault() {
            return Err(Error::Printer(fault));
        }
        self.check_stop()?;
        let mut stall = Stall::default();

        if id.agreement == 2
            || routine == Routine::Paged
            || (self.page_start_always && routine != Routine::WholeImage)
        {
            self.ask_accepted(&Request::PageStart, 0x04).await?;
        }
        let size = match routine {
            Routine::WholeImage => PageSize::WholeImage {
                rows: positive(rows)?,
                cols: positive(cols)?,
                copies: positive(copies)?,
            },
            Routine::Buffered if id.agreement == 2 => PageSize::RowsCols { rows, cols },
            Routine::Paged => PageSize::RowsCols { rows, cols },
            Routine::Buffered | Routine::SelfDescribed => {
                PageSize::WithCopies { rows, cols, copies }
            }
        };
        self.phase = Phase::PageOpen;

        self.receipt = None;
        let size_reply = self.ask(&Request::PageSize(size), 0x14).await?;
        if size_reply.first().is_none() {
            return Err(Error::Garbled(crate::diag!(
                "printer.protocol.step.page_size"
            )));
        }
        if routine == Routine::Paged
            && self
                .ask(&Request::PageCopies(copies), 0x16)
                .await?
                .first()
                .is_none()
        {
            return Err(Error::Garbled(crate::diag!("printer.protocol.step.copies")));
        }
        let chunking = self.chunking(routine, id);
        for (n, part) in job.rows.rows.chunks(batch).enumerate() {
            let start = n * batch;
            let end = start + part.len();
            let need = match routine {
                Routine::WholeImage => part.len(),
                Routine::Buffered | Routine::SelfDescribed if start != 0 => part
                    .len()
                    .min(usize::from(id.transfer.cached_rows.unwrap_or(u16::MAX))),
                _ => 0,
            };
            if need > 0 && (routine != Routine::WholeImage || n == 0) {
                self.wait_for_room(need, &mut stall).await?;
            }
            if routine == Routine::WholeImage {
                let index = u16::try_from(n).map_err(|_| {
                    Error::Garbled(crate::diag!("printer.protocol.step.block_index"))
                })?;
                let strip = super::request::ImageStrip::new(index, &part.concat())?;
                self.raster(
                    strip.bytes(),
                    &[strip.bytes().len()],
                    chunking,
                    index,
                    need,
                    &mut stall,
                )
                .await?;
            } else {
                let index = u16::try_from(end - 1)
                    .map_err(|_| Error::Job(crate::diag!("printer.protocol.row_index").into()))?;
                let mut bytes = Vec::new();
                let mut ends = Vec::new();
                for row in job.rows.frames(start, end, job.head_dots) {
                    Request::Rows(row).encode_into(&mut bytes)?;
                    ends.push(bytes.len());
                }
                self.raster(&bytes, &ends, chunking, index, need, &mut stall)
                    .await?;
            }
        }
        if routine == Routine::Paged {
            sleep(self.timing.settle).await;
        }
        match self.ask_accepted(&Request::PageEnd, 0xe4).await {
            // A physical count can establish that the complete page was consumed
            // even if its acknowledgement never arrived.
            Ok(()) | Err(Error::NoAnswer(_)) => {}
            Err(error) => return Err(error),
        }
        self.phase = Phase::Counting;
        self.wait_until_printed(copies, &mut stall).await?;
        self.end_job().await
    }

    /// The query names the last row for a row batch and the strip number for an image.
    /// Only a rejection of that transmission authorizes replay; silence only authorizes a query.
    async fn raster(
        &mut self,
        bytes: &[u8],
        ends: &[usize],
        chunking: (usize, Duration),
        index: u16,
        need: usize,
        stall: &mut Stall,
    ) -> Result<(), Error> {
        let image = self.routine == Routine::WholeImage;
        let (op, query) = if image {
            (0x88, Request::ImageCheck(index))
        } else {
            (0xd3, Request::BatchCheck { last_row: index })
        };
        // Retire lower-index input while it still names the previous receipt.
        self.prepare_write(false).await?;
        self.receipt = Some(Receipt {
            opcode: op,
            index,
            state: ReceiptState::Unsent,
            printed: None,
        });
        // A rejection retains the slot for this index. Free rows apply to the next index.
        if self.free_rows.is_some_and(|free| usize::from(free) < need) {
            self.wait_for_room(need, stall).await?;
        }
        // Receipts name an index, never an attempt. A second refusal needs a manual count.
        for _ in 0..2 {
            self.phase = Phase::Sending;
            self.write_image(bytes, ends, chunking.0, chunking.1)
                .await?;
            let (silence_limit, pending_limit, pending_pause) =
                self.timing.receipt_limits(self.routine);
            let mut silence = 0;
            let mut pending = 0;
            let mut first = true;
            loop {
                let window = if first {
                    self.timing.settle
                } else {
                    self.timing.reply
                };
                let until = Instant::now() + window;
                let response = self.hear(op, until).await?;
                let state = self.receipt.as_ref().ok_or_else(strip_conflict)?.state;
                match response {
                    Some(Heard::NotSupported) => return Err(Error::NotSupported(query.step())),
                    Some(Heard::Busy) => return Err(Error::Busy),
                    Some(Heard::Reply(_)) if matches!(state, ReceiptState::Awaiting) => {
                        if !first {
                            pending += 1;
                        }
                        sleep(pending_pause).await;
                    }
                    None if !first => silence += 1,
                    Some(Heard::Reply(_)) | None => {}
                }
                self.prepare_write(false).await?;
                match self.receipt.as_ref().ok_or_else(strip_conflict)?.state {
                    ReceiptState::Accepted(_) => {
                        stall.reset();
                        return Ok(());
                    }
                    ReceiptState::Rejected => break,
                    ReceiptState::Awaiting => {
                        if silence >= silence_limit {
                            return Err(Error::NoAnswer(query.step()));
                        }
                        if pending >= pending_limit {
                            return Err(Error::Stalled);
                        }
                        first = false;
                        self.phase = Phase::Awaiting;
                        self.write_prepared(&query, op).await?;
                    }
                    ReceiptState::Unsent => return Err(strip_conflict()),
                }
            }
        }
        Err(Error::Refused(if image {
            crate::diag!("printer.protocol.strip_refused")
        } else {
            crate::diag!("printer.protocol.step.image_rows")
        }))
    }

    fn check_stop(&self) -> Result<(), Error> {
        if self.control.as_ref().is_some_and(PrintControl::stopping) {
            Err(Error::Stopped)
        } else {
            Ok(())
        }
    }

    async fn write_image(
        &mut self,
        bytes: &[u8],
        ends: &[usize],
        chunk: usize,
        pause: Duration,
    ) -> Result<(), Error> {
        if self.routine == Routine::WholeImage && self.phase.owns_job() {
            self.check_stop()?;
        }

        if self.exposure == Exposure::None
            && let Some(c) = &self.control
        {
            c.checkpoint(crate::device::TransferCounts {
                confirmed: self.completed,
                pending: self.active_copies.into(),
            })
            .map_err(Error::Job)?;
            self.exposure = Exposure::Saved;
        }
        let mut sent = 0;
        while sent < bytes.len() {
            let remaining = &bytes[sent..];
            let piece = &remaining[..chunk.min(remaining.len())];
            if sent > 0 && !pause.is_zero() {
                sleep(pause).await;
            }
            let written = timeout(Duration::from_secs(5), async {
                loop {
                    self.prepare_write(false).await?;
                    if self.routine == Routine::WholeImage
                        && matches!(self.boundary, WriteBoundary::Ready)
                    {
                        self.check_stop()?;
                    }
                    if sent == 0 {
                        let receipt = self.receipt.as_ref().ok_or_else(strip_conflict)?;
                        if !matches!(receipt.state, ReceiptState::Unsent | ReceiptState::Rejected) {
                            return Err(strip_conflict());
                        }
                        self.expect_reply(receipt.opcode);
                    }
                    let receipt = self.receipt.as_mut().ok_or_else(strip_conflict)?;
                    let n = self
                        .wire
                        .send_with(piece, || {
                            if sent == 0 {
                                receipt.state = ReceiptState::Awaiting;
                                self.free_rows = None;
                            }
                            self.boundary = WriteBoundary::Writing;
                            self.exposure = Exposure::Submitted;
                        })
                        .await?;
                    if n > piece.len() {
                        return Err(crate::link::Error::Disconnected.into());
                    }
                    if n != 0 {
                        return Ok(n);
                    }
                    self.wire.wait_after_backpressure().await?;
                }
            })
            .await
            .map_err(|_| Error::Transport(crate::link::Error::Timeout))??;
            crate::print_log::frame("TX", &piece[..written], true);
            sent += written;
            if ends.binary_search(&sent).is_ok() {
                self.boundary = WriteBoundary::Ready;
            }
        }
        Ok(())
    }

    /// The write size and pause for image data. Bluetooth LE uses 220 bytes or the
    /// printer's own size, never past the link's limit. Whole-image streams also use the
    /// preferred size and ordinary 18 ms pacing, even at 20 bytes. The SDK's shorter
    /// interval is specific to Feishu on Android after failed MTU negotiation.
    fn chunking(&self, routine: Routine, id: &Identity) -> (usize, Duration) {
        match self.wire.max_write() {
            Some(limit) => {
                let wanted = id.write_size.map_or(BLE_WRITE, usize::from);
                let size = wanted.min(limit).max(1);
                let pause = if routine == Routine::Paged {
                    self.timing.chunk_pause_paged
                } else {
                    self.timing.chunk_pause
                };
                (size, pause)
            }
            None if routine == Routine::WholeImage => (
                id.write_size.map_or(BLE_WRITE, usize::from).max(1),
                self.timing.chunk_pause,
            ),
            None => (
                usize::from(id.transfer.write_bytes.unwrap_or(200)).max(1),
                Duration::from_millis(u64::from(id.transfer.write_pause_ms.unwrap_or(1))),
            ),
        }
    }

    async fn poll(&mut self, stall: &mut Stall) -> Result<Progress, Error> {
        // The mini-program sends A3 with ten retransmissions. The paged printer's
        // optional status endpoint can yield to its independent completion notices.
        let writes = if self.reports_pages() { 5 } else { 11 };
        let frame = self.ask_with(&Request::Status, 0xB3, writes).await?;
        self.checked_status(&frame, stall)
    }

    fn status(&self, frame: &Frame) -> Result<Progress, Error> {
        let progress = Progress::parse(frame).ok_or(Error::Garbled(crate::diag!(
            "printer.protocol.step.print_status"
        )))?;
        if (self.agreement == 3) != progress.free_rows.is_some() {
            return Err(Error::Garbled(crate::diag!(
                "printer.protocol.step.print_status"
            )));
        }
        Ok(progress)
    }

    fn checked_status(&self, frame: &Frame, stall: &mut Stall) -> Result<Progress, Error> {
        let mut progress = self.status(frame)?;
        progress.free_rows = self.free_rows.or(progress.free_rows);
        if let Some(fault) = progress.fault.or(self.fault()) {
            return Err(Error::Printer(fault));
        }
        self.check_stop_after_count(self.heard, self.active_copies)?;
        stall.observe(&progress.fingerprint, self.timing.idle_polls)?;
        Ok(progress)
    }

    /// Waits until the printer's buffer has room for `rows` more rows. Printers giving only
    /// the short status don't report their buffer, so there's nothing to wait for.
    async fn wait_for_room(&mut self, need: usize, stall: &mut Stall) -> Result<(), Error> {
        loop {
            let progress = self.poll(stall).await?;
            match progress.free_rows {
                Some(free) if usize::from(free) < need => sleep(self.timing.poll).await,
                _ => return Ok(()),
            }
        }
    }

    async fn wait_until_printed(&mut self, copies: u16, stall: &mut Stall) -> Result<(), Error> {
        loop {
            if self.reports_pages() {
                self.prepare_write(false).await?;
            }
            if self.heard >= copies {
                return Ok(());
            }
            match self.poll(stall).await {
                Ok(_) => {}
                Err(Error::Busy) if self.reports_pages() => {
                    // Busy does not mean status is unsupported. Give E0 the next
                    // poll interval, then ask again if the printer is still feeding.
                    self.prepare_write(false).await?;
                    if self.heard < copies {
                        self.check_stop_after_count(self.heard, copies)?;
                        stall.observe(&self.heard.to_be_bytes(), self.timing.idle_polls)?;
                        self.fill(Instant::now() + self.timing.poll).await?;
                    }
                    continue;
                }
                Err(error @ (Error::NoAnswer(_) | Error::NotSupported(_)))
                    if self.reports_pages() =>
                {
                    self.notice_only = matches!(error, Error::NotSupported(_));
                    self.prepare_write(false).await?;
                    return self.wait_for_page_notices(copies).await;
                }
                Err(error) => return Err(error),
            }
            self.check_stop_after_count(self.heard, copies)?;
            if self.heard < copies && self.previous_status <= self.heard {
                sleep(self.timing.poll).await;
            }
        }
    }

    /// Waits for page notices (`E0`) to count every copy, giving up when none arrives for as
    /// long as the status poll would allow.
    async fn wait_for_page_notices(&mut self, copies: u16) -> Result<(), Error> {
        let quiet_limit = self.timing.poll * self.timing.idle_polls.max(1);
        let mut counted = self.heard;
        self.check_stop_after_count(self.heard, copies)?;
        let mut since = Instant::now();
        while self.heard < copies {
            if Instant::now() - since >= quiet_limit {
                return Err(Error::Stalled);
            }
            self.fill(Instant::now() + self.timing.poll).await?;
            self.prepare_write(false).await?;
            self.check_stop_after_count(self.heard, copies)?;
            if self.heard != counted {
                counted = self.heard;
                since = Instant::now();
            }
        }
        Ok(())
    }
}

/// The authority to issue the next command belongs to this phase of this job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Preflight,
    Setup,
    Starting,
    Owned,
    PageOpen,
    Sending,
    Awaiting,
    Counting,
    Cancelling,
    Ending,
    Ended,
    Uncertain,
}

impl Phase {
    fn owns_job(self) -> bool {
        matches!(
            self,
            Self::Owned | Self::PageOpen | Self::Sending | Self::Awaiting | Self::Counting
        )
    }

    fn settling(self) -> bool {
        matches!(self, Self::Cancelling | Self::Ending | Self::Ended)
    }
}

struct Receipt {
    /// Count carried by this index since the last publication boundary.
    printed: Option<u16>,
    opcode: u8,
    index: u16,
    state: ReceiptState,
}

/// Every answer for an index since its latest write must describe the same outcome.
#[derive(Clone, Copy)]
enum ReceiptState {
    Unsent,
    Awaiting,
    Rejected,
    Accepted(u16),
}

fn combine_cleanup(first: Result<(), Error>, next: Result<(), Error>) -> Result<(), Error> {
    match (first, next) {
        (Err(first), Err(next)) => Err(Error::Job(crate::diag!(
            "printer.protocol.cleanup_failed",
            original = first,
            cleanup = next
        ))),
        (first, next) => first.and(next),
    }
}

fn strip_conflict() -> Error {
    Error::Job(crate::diag!("printer.protocol.strip_conflict").into())
}

/// A crash after saving intent is uncertain. A live zero-byte failure can release it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Exposure {
    None,
    Saved,
    Submitted,
}

/// Dropping a timed-out write future can leave the transport between frame boundaries.
enum WriteBoundary {
    Ready,
    Writing,
    Closed(Option<String>),
}

/// Counts status answers that didn't change.
#[derive(Debug, Default)]
struct Stall {
    last: Vec<u8>,
    same: u32,
}

impl Stall {
    fn reset(&mut self) {
        self.same = 0;
    }

    fn observe(&mut self, fingerprint: &[u8], limit: u32) -> Result<(), Error> {
        if self.last == fingerprint {
            self.same += 1;
            if self.same >= limit {
                return Err(Error::Stalled);
            }
        } else {
            self.last = fingerprint.to_vec();
            self.same = 0;
        }
        Ok(())
    }
}

/// Printer-level failures mean an optional reading isn't available; link failures still end
/// the session.
fn optional<T>(result: Result<T, Error>) -> Result<Option<T>, Error> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoAnswer(_) | Error::NotSupported(_) | Error::Refused(_) | Error::Busy) => {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn check_job(job: &Job, reported_head: Option<u16>) -> Result<(), Error> {
    if job.rows.is_empty() || job.rows.len() > usize::from(u16::MAX) {
        return Err(Error::Job(
            crate::diag!("printer.protocol.page_rows").into(),
        ));
    }
    if job.rows.width == 0 || job.rows.width as usize > WIDEST_ROW {
        return Err(Error::Job(crate::diag!(
            "printer.protocol.page_width",
            max = WIDEST_ROW
        )));
    }
    if job
        .rows
        .rows
        .iter()
        .any(|row| row.len() != job.rows.width.div_ceil(8) as usize)
    {
        return Err(Error::Job(
            crate::diag!("printer.protocol.row_width").into(),
        ));
    }
    if job.copies == 0 {
        return Err(Error::Job(
            crate::diag!("printer.protocol.zero_copies").into(),
        ));
    }
    if job.label_type == 0 {
        return Err(Error::Job(
            crate::diag!("printer.protocol.choose_type").into(),
        ));
    }
    let head = reported_head.map_or(job.head_dots, |head| job.head_dots.min(u32::from(head)));
    if job.rows.width > head {
        return Err(Error::Job(crate::diag!(
            "printer.protocol.head_width",
            width = job.rows.width,
            head = head
        )));
    }
    Ok(())
}

/// The longest a job may take: generous for transfer and printing, and growing with rows,
/// copies and how many times the page is sent. Transfer allows each write its pause and
/// 10 ms more, so small Bluetooth writes don't run out the clock.
fn job_deadline(
    timing: Timing,
    id: &Identity,
    job: &Job,
    routine: Routine,
    batch: usize,
    (chunk, pause): (usize, Duration),
) -> Duration {
    let bytes = if routine == Routine::WholeImage {
        let stride = job.rows.width.div_ceil(8) as usize;
        job.rows
            .rows
            .chunks(batch)
            .map(|part| lzokay::compress::compress_worst_size(part.len() * stride) + 14)
            .sum::<usize>()
    } else {
        job.rows
            .frames(0, job.rows.len(), job.head_dots)
            .iter()
            .map(|f| f.frame().data.len() + super::frame::OVERHEAD)
            .sum()
    };
    let writes = bytes.div_ceil(chunk.max(1)) as u64;
    let transfer_ms = writes.saturating_mul(
        u64::try_from(pause.as_millis())
            .unwrap_or(u64::MAX)
            .saturating_add(10),
    );
    let rows = job.rows.len() as u64;
    let copies = u64::from(job.copies);
    let repeat = id
        .transfer
        .cached_rows
        .is_some_and(|cache| rows >= u64::from(cache));
    let sends = if repeat { copies } else { 1 };
    // A long page may get fourteen timely "pending" answers on *each* image
    // strip. A page-wide timeout must leave room for those valid exchanges.
    let (silence, pending, pause) = timing.receipt_limits(routine);
    let receipt_wait = timing.settle
        + timing.reply
        + timing.reply * 2 * silence
        + (timing.reply + pause) * pending;
    let receipt_ms = u64::try_from(receipt_wait.as_millis()).unwrap_or(u64::MAX);
    let per_send_ms = transfer_ms + rows * 12 + rows.div_ceil(batch as u64) * receipt_ms;
    let per_copy_ms = 4_000 + rows * 3;
    Duration::from_millis(30_000 + sends * per_send_ms + copies * per_copy_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(version: Option<(u8, u8)>) -> Transfer {
        Transfer {
            version,
            ..Transfer::default()
        }
    }

    fn caps(records: &[u8]) -> Capabilities {
        Capabilities::parse(&Frame::new(0xBF, records.to_vec())).unwrap()
    }

    #[test]
    fn routines_follow_the_family_and_the_connection_answer() {
        let old = transfer(None);
        let cases = [
            (2, 512, Some(Routine::Paged)),    // D11 at 2
            (3, 512, Some(Routine::Buffered)), // D11 at 3
            (3, 2304, Some(Routine::Paged)),   // D110 keeps the paged routine
            (3, 2560, Some(Routine::Paged)),   // D101 too
            (2, 768, Some(Routine::Paged)),    // B21 at 2
            (3, 777, Some(Routine::Buffered)), // B21S at 3
            (2, 2049, Some(Routine::Buffered)),
            (3, 4096, Some(Routine::Buffered)),
            (3, 4864, Some(Routine::Buffered)),
            (3, 1025, None), // P1S needs the capability table
            (3, 6400, None), // so does the M3
            (1, 512, None),  // the oldest protocol is refused
        ];
        for (agreement, id, want) in cases {
            assert_eq!(
                choose_routine(agreement, &old, None, id),
                want,
                "{agreement} {id}"
            );
        }
        let modern = transfer(Some((3, 1)));
        let plain = caps(&[10, 2, 0x03, 0x60]);
        assert_eq!(
            choose_routine(3, &modern, Some(&plain), 6400),
            Some(Routine::SelfDescribed)
        );
        // A self-describing printer is routed by its table, whatever its family.
        assert_eq!(
            choose_routine(3, &modern, Some(&plain), 512),
            Some(Routine::SelfDescribed)
        );
        for key in [29, 30, 34] {
            let compressed = caps(&[key, 1, 1]);
            assert_eq!(choose_routine(3, &modern, Some(&compressed), 6400), None);
        }
        // Without its table, a modern printer can't be driven.
        assert_eq!(choose_routine(3, &modern, None, 6400), None);
    }

    #[test]
    fn modern_routine_refusals_identify_the_conflicting_record() {
        let transfer = Transfer {
            cached_rows: Some(20000),
            version: Some((3, 2)),
            ..Default::default()
        };
        let geometry = [4, 2, 1, 44, 10, 2, 3, 82];
        let decide = |bytes: Vec<u8>| {
            let caps = Capabilities::parse(&Frame::new(0xbf, bytes));
            routine_decision(3, &transfer, caps.as_ref(), 6400).map(|(routine, _)| routine)
        };
        let cases = [
            (vec![34, 1, 0], Ok(Routine::SelfDescribed)),
            (vec![], Ok(Routine::SelfDescribed)),
            (
                vec![34, 1, 1],
                Err("Image compression requires a budget in key 35.".into()),
            ),
            (vec![34, 1, 1, 35, 4, 0, 0, 16, 0], Ok(Routine::WholeImage)),
            (
                vec![30, 2, 0, 1],
                Err(
                    "Key 30 requests compressed rows. Peelwell has no matching print routine."
                        .into(),
                ),
            ),
            (
                vec![29, 1, 1],
                Err("Key 29 requests region updates.".into()),
            ),
            (
                vec![34, 1, 0, 35, 4, 0, 0, 16, 0],
                Err("Key 35 lists an image budget without image support in key 34.".into()),
            ),
            (
                vec![34, 1, 1, 34, 1, 0],
                Err("Capability key 34 occurs twice.".into()),
            ),
        ];
        for (tail, want) in cases {
            assert_eq!(decide([geometry.as_slice(), &tail].concat()), want);
        }
        assert_eq!(
            decide(geometry[..4].to_vec()),
            Err("Key 10 must report a positive value.".into())
        );
        assert_eq!(
            decide(geometry[4..].to_vec()),
            Err("Key 4 must report a positive value.".into())
        );
        assert_eq!(
            decide(vec![34, 2, 1]),
            Err("The printer did not supply its capability table.".into())
        );
    }

    #[test]
    fn generations_follow_the_version() {
        let id = |agreement, version| Identity {
            agreement,
            transfer: transfer(version),
            capabilities: None,
            model_id: 512,
            model: None,
            firmware: None,
            hardware: None,
            battery: None,
            reported_head: None,
            reported_dpi: None,
            write_size: None,
            roll: None,
            live: None,
            notice: None,
        };
        assert_eq!(id(2, None).generation(), 1);
        assert_eq!(id(3, None).generation(), 2);
        assert_eq!(id(3, Some((2, 4))).generation(), 3);
        assert_eq!(id(3, Some((3, 1))).generation(), 4);
        assert_eq!(id(3, Some((3, 2))).generation(), 5);
        assert_eq!(id(3, Some((1, 0))).generation(), 2);
    }

    #[test]
    fn the_deadline_grows_with_rows_and_copies() {
        let rows = Rows {
            width: 8,
            rows: vec![vec![0]; 1000],
        };
        let job = |copies| Job {
            rows: &rows,
            copies,
            density: Density::for_model(2, "D11").unwrap(),
            label_type: 1,
            head_dots: 8,
            fast: false,
        };
        let id = Identity {
            agreement: 3,
            transfer: Transfer::default(),
            capabilities: None,
            model_id: 512,
            model: None,
            firmware: None,
            hardware: None,
            battery: None,
            reported_head: None,
            reported_dpi: None,
            write_size: None,
            roll: None,
            live: None,
            notice: None,
        };
        let ble = (220, Duration::from_millis(18));
        let one = job_deadline(
            Timing::default(),
            &id,
            &job(1),
            Routine::SelfDescribed,
            usize::from(BATCH_ROWS),
            ble,
        );
        let many = job_deadline(
            Timing::default(),
            &id,
            &job(50),
            Routine::SelfDescribed,
            usize::from(BATCH_ROWS),
            ble,
        );
        assert!(one >= Duration::from_secs(40));
        assert!(many > one + Duration::from_secs(150));
        assert!(check_job(&job(0), None).is_err());
    }

    #[test]
    fn the_deadline_covers_a_dense_page_over_small_writes() {
        // Every row different and inked: nothing shortens, so 4,000 bitmap frames go out.
        let rows = Rows {
            width: 864,
            rows: (0..4000u32)
                .map(|r| (0..108u32).map(|i| (r * 7 + i * 13) as u8 | 1).collect())
                .collect(),
        };
        let job = Job {
            rows: &rows,
            copies: 1,
            density: Density::for_model(3, "M3").unwrap(),
            label_type: 1,
            head_dots: 864,
            fast: false,
        };
        let id = Identity {
            agreement: 3,
            transfer: Transfer::default(),
            capabilities: None,
            model_id: 6400,
            model: None,
            firmware: None,
            hardware: None,
            battery: None,
            reported_head: Some(864),
            reported_dpi: Some(300),
            write_size: None,
            roll: None,
            live: None,
            notice: None,
        };
        let bytes = 4000 * (6 + 108 + 7);
        // The ordinary interval also applies when the negotiated write holds only 20 bytes.
        let small = (20, Duration::from_millis(18));
        let transfer = Duration::from_millis((bytes / 20) as u64 * 28);
        let deadline = job_deadline(
            Timing::default(),
            &id,
            &job,
            Routine::SelfDescribed,
            usize::from(BATCH_ROWS),
            small,
        );
        assert!(
            deadline > transfer + Duration::from_secs(60),
            "{deadline:?}"
        );
        assert!(
            deadline
                > job_deadline(
                    Timing::default(),
                    &id,
                    &job,
                    Routine::SelfDescribed,
                    usize::from(BATCH_ROWS),
                    (220, Duration::from_millis(18))
                )
        );
        // An image wider than the printhead is refused before anything is sent.
        let narrow_head = Job {
            head_dots: 576,
            ..job
        };
        assert!(
            check_job(&narrow_head, None)
                .unwrap_err()
                .to_string()
                .contains("576-dot")
        );
    }

    #[test]
    fn a_link_limit_sets_the_write_size_and_lengthens_the_deadline() {
        struct Link(Option<usize>);
        impl Wire for Link {
            async fn send(&mut self, _: &[u8]) -> Result<(), crate::link::Error> {
                Ok(())
            }
            async fn recv(&mut self, _: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
                Ok(None)
            }
            async fn close(&mut self) -> Option<String> {
                None
            }
            fn max_write(&self) -> Option<usize> {
                self.0
            }
        }
        let rows = Rows {
            width: 384,
            rows: (0..600u32)
                .map(|r| (0..48u32).map(|i| (r * 5 + i * 11) as u8 | 1).collect())
                .collect(),
        };
        let job = Job {
            rows: &rows,
            copies: 1,
            density: Density::for_model(3, "M3").unwrap(),
            label_type: 1,
            head_dots: 384,
            fast: false,
        };
        let id = Identity {
            agreement: 3,
            transfer: Transfer::default(),
            capabilities: None,
            model_id: 6400,
            model: None,
            firmware: None,
            hardware: None,
            battery: None,
            reported_head: None,
            reported_dpi: None,
            write_size: None,
            roll: None,
            live: None,
            notice: None,
        };
        let small = Session::new(Link(Some(20))).chunking(Routine::SelfDescribed, &id);
        assert_eq!(small.0, 20);
        let stream = Session::new(Link(None)).chunking(Routine::SelfDescribed, &id);
        assert!(stream.0 > 20);
        assert!(
            job_deadline(
                Timing::default(),
                &id,
                &job,
                Routine::SelfDescribed,
                usize::from(BATCH_ROWS),
                small
            ) > job_deadline(
                Timing::default(),
                &id,
                &job,
                Routine::SelfDescribed,
                usize::from(BATCH_ROWS),
                stream
            )
        );
    }
}

#[cfg(test)]
mod diagnostics {
    use super::*;
    use crate::niimbot::simulated::SimulatedPrinter;

    #[tokio::test(start_paused = true)]
    async fn read_only_details_explain_both_supported_and_refused_tables() {
        let mut session = Session::new(SimulatedPrinter::new("M3", Routine::WholeImage));
        let mut id = session.identify().await.unwrap();
        let report = details(&id);
        for value in [
            "3.02",
            "20000",
            "printhead width",
            "850",
            "Maximum print height (key 11): 3540 (unit not documented)",
            "image compression",
            "image budget",
            "4096",
            "SAuto, whole-image compression, mode 0",
        ] {
            assert!(report.contains(value), "{value}: {report}");
        }
        id.capabilities = Some(Capabilities::from_reply(&Frame::new(0xbf, vec![29, 1, 1])));
        assert!(details(&id).contains("refused: Key 29 requests region updates."));
        id.capabilities = Some(Capabilities::from_reply(&Frame::new(0xbf, vec![34, 2, 1])));
        let damaged = details(&id);
        assert!(damaged.contains("[22, 02, 01]") && damaged.contains("truncated"));
        let records = (100..141u8)
            .flat_map(|key| [key, 1, key])
            .chain([141, 0])
            .collect();
        let caps = Capabilities::from_reply(&Frame::new(0xbf, records));
        assert_eq!(caps.number(140), Some(140));
        assert_eq!(caps.number(141), None);
        id.capabilities = Some(caps);
        let report = details(&id);
        assert!(
            report.lines().any(|l| l.starts_with("141 ")
                && l.contains("invalid (empty)")
                && l.ends_with("[]"))
        );
        let printer = session.into_wire();
        assert!(
            printer
                .log
                .iter()
                .all(|f| matches!(f.op, 0xc1 | 0xa5 | 0xaf | 0x40 | 0xa4 | 0xdc | 0x1a))
        );
    }
}

#[cfg(test)]
mod safety;

#[cfg(test)]
mod recovery;
