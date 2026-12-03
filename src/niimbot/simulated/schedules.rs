//! A scheduled transport runs the real session against the strict printer. Only deliveries,
//! operator input and link availability change; the printer still judges every command.
use super::*;
use crate::niimbot::session::{Job, JobError, PrintControl, Session};
use crate::niimbot::{Rows, request::Density};
use crate::{Mask, Project};
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::time::{Instant, sleep, timeout};

const ROUTINES: [(&str, Routine); 4] = [
    ("D11", Routine::Paged),
    ("B21S", Routine::Buffered),
    ("M3", Routine::SelfDescribed),
    ("M3", Routine::WholeImage),
];
static PROOFS: LazyLock<BTreeMap<&str, Mask>> = LazyLock::new(|| {
    ROUTINES
        .iter()
        .map(|&(name, _)| {
            let mut document = Project::demo();
            document.master.printer = Some(name.to_owned());
            document.master.dpi = crate::printers::named(name).unwrap().dpi;
            document.master.height_mm = 10.;
            document.variants[0].quantity = 2;
            document.approve(0).unwrap();
            (name, document.approvals.pop().unwrap().mask)
        })
        .collect()
});

// Match actual writes, including a continuation of a row batch or a compressed strip.
const IMAGE: u8 = 0xa7;
const CHECK: u8 = 0x89;
// Host events have no wire opcode.
const WRITABLE: u8 = 0xfe;
const CHECKPOINT: u8 = 0xfd;
const POINTS: &[u8] = &[
    0x23, 0x21, 1, 3, 0x13, 0x15, IMAGE, CHECK, 0xa3, 0xe3, 0xda, 0xf3,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Delay(u16),
    SplitAfter(u16),
    /// The printer generates a second copy of a reply. Its prefix is coalesced
    /// with the original reply; its suffix arrives during the next command.
    SplitEcho(u16),
    ReceiveDisconnect,
    StopDuringWait,
    PrintWhileWaiting,
    Pending,
    Unsolicited,
    DelayedReceipt(u16),
    EarlierStripDuringQuery(u16),
    Drop,
    Duplicate,
    Split(u8),
    Coalesce,
    Fault(u8),
    FaultWhileBlocked,
    FaultWhileSaving,
    Stop,
    Busy,
    Partial,
    Disconnect,
    /// Duplicate a real reply on a later command; a fault can ride that duplicate.
    Across(u8, Option<u8>),
    /// A rejected and an accepted receipt can share one read.
    MixedAck,
    OppositeDecision(bool),
    CrossedCount(bool),
    IsolatedCount(bool),
    SpuriousReceipt,
    SplitFault(u16, u8),
    LateNegative,
    Retired(Option<u8>),
    RefusePage,
    RefuseEnd,
    StatusPush {
        first: bool,
        count: u8,
    },
    BusyThenNotice(u16),
    PushedRoom(u16),
    StaleFaultCount,
    StalePageNotice,
    EchoRefusal,
    EchoRefusalAcrossReplay,
    EmptyReply,
    ZeroReply,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    at: u8,
    skip: u8,
    effect: Effect,
}

fn ordinary_events() -> impl Strategy<Value = Event> {
    let ordinary = (
        prop::sample::select(POINTS),
        0..3u8,
        prop_oneof![
            prop::sample::select(vec![1, 499, 501, 700, 5100]).prop_map(Effect::Delay),
            Just(Effect::Drop),
            (1..32u8).prop_map(Effect::Split),
            (1..750u16).prop_map(Effect::SplitAfter),
            prop::sample::select(vec![1, 2, 3, 7]).prop_map(Effect::Fault),
            Just(Effect::Stop),
            Just(Effect::StopDuringWait),
            Just(Effect::ReceiveDisconnect),
            Just(Effect::Busy),
            Just(Effect::Partial),
            Just(Effect::Disconnect),
        ],
    )
        .prop_map(|(at, skip, mut effect)| {
            // Arrival during the late-answer guard remains attributable. A silent
            // command has no reply; the stream does not invent one after that bound.
            if effect == Effect::Delay(5100)
                && !matches!(at, 1 | 3 | 0x13 | 0x15 | 0xe3 | 0xda | 0xf3)
            {
                effect = Effect::Delay(999);
            }
            let at = if effect == Effect::Busy && at == IMAGE {
                CHECK
            } else {
                at
            };
            Event { at, skip, effect }
        });
    prop_oneof![
        8=>ordinary,
        1=>(0..3u8).prop_map(|skip| Event{at: WRITABLE,skip,effect:Effect::FaultWhileBlocked}),
        1=>Just(Event{at: CHECKPOINT,skip:0,effect:Effect::FaultWhileSaving}),
        1=>(0..3u8).prop_map(|skip|Event{at:IMAGE,skip,effect:Effect::Fault(7)}),
        1=>(1..750u16,1..8u8).prop_map(|(ms,cut)|Event{at:0xf3,skip:0,effect:Effect::SplitFault(ms,cut)}),
        1=>Just(Event{at:0xf3,skip:0,effect:Effect::RefuseEnd}),
        1=>(prop::sample::select(vec![0xd9,0x23,0x21,1,3,0x13,0x15]),any::<bool>(),0..=1u8).prop_map(|(at,first,count)|Event{at,skip:0,effect:Effect::StatusPush{first,count}}),
        1=>prop::sample::select(vec![3,0xe3]).prop_map(|at|Event{at,skip:0,effect:Effect::RefusePage}),
    ]
}

fn spurious_events() -> impl Strategy<Value = Event> {
    let echo = (
        prop::sample::select(POINTS),
        0..3u8,
        prop_oneof![
            Just(Effect::Duplicate),
            Just(Effect::Coalesce),
            (1..750u16).prop_map(Effect::SplitEcho),
            (prop::sample::select(POINTS), any::<bool>())
                .prop_map(|(next, fault)| Effect::Across(next, fault.then_some(7))),
        ],
    )
        .prop_map(|(at, skip, effect)| Event { at, skip, effect });
    prop_oneof![
        3=>echo,
        1=>(prop::sample::select(vec![0x21,0x23,0xf3]),any::<bool>()).prop_map(|(at,first)|Event{ at,skip:0,effect:Effect::OppositeDecision(first) }),
        1=>prop::sample::select(vec![0x23,0x13,0xe3]).prop_map(|at|Event{at,skip:0,effect:Effect::SpuriousReceipt}),
    ]
}

#[derive(Default)]
struct Counts {
    checkpoint_fault: bool,
    physical: u32,
    published: u32,
}

struct Scheduled {
    printer: SimulatedPrinter,
    rules: Vec<Event>,
    applied: Vec<Effect>,
    deliveries: VecDeque<(Instant, Vec<u8>, Option<usize>)>,
    delayed_receipt: Option<u16>,
    /// The ordered byte stream can delay a suffix, never interleave another frame inside it.
    frame_tail: Instant,
    unsolicited: usize,
    held: Vec<(u8, Vec<u8>)>,
    image_writes: usize,
    retired: Option<(Frame, Option<u8>)>,
    prior_printed_status: Option<Frame>,
    // The last request with a reply outstanding and the earliest safe time to retry it.
    outstanding: Option<(u8, Instant, usize)>,
    lockstep_violations: Vec<(u8, u8)>,
    second_job: Option<(Vec<Event>, bool)>,
    setups: usize,
    // Actual receiver decisions grant another write; fabricated wire echoes never do.
    consumed: std::collections::BTreeSet<u8>,
    control: PrintControl,
    counts: Arc<Mutex<Counts>>,
    observed: Reassembler,
    saw_accept: bool,
    wrote_image: bool,
    uncertain_submission: bool,
    broken: bool,
    delivered_faults: Vec<u8>,
    delivered_rejections: Vec<(usize, u16)>,
    fault_arrival: Option<Instant>,
    io_calls: usize,
    receive_event: Option<Effect>,
    closed: bool,
}

impl Scheduled {
    fn io_step(&mut self) {
        // A tight loop of immediately ready polls cannot starve the virtual deadline.
        self.io_calls += 1;
        assert!(
            self.io_calls <= 65_536,
            "job stalled without advancing virtual time"
        );
    }

    fn effect(&mut self, point: u8) -> Option<Effect> {
        let i = self.rules.iter().position(|e| e.at == point)?;
        if self.rules[i].skip > 0 {
            self.rules[i].skip -= 1;
            return None;
        }
        let effect = self.rules.remove(i).effect;
        self.applied.push(effect);
        Some(effect)
    }

    fn queue(&mut self, bytes: Vec<u8>, delay: Duration) {
        if bytes.is_empty() {
            return;
        }
        let due = (Instant::now() + delay).max(self.frame_tail);
        self.frame_tail = due;
        let index = self.deliveries.partition_point(|(t, _, _)| *t <= due);
        self.deliveries.insert(index, (due, bytes, None));
    }

    /// A refusal proves the receiver parsed this command without executing it.
    fn refuse(&mut self, bytes: &[u8], response: u8) {
        let [frame]: [Frame; 1] = Reassembler::default().push(bytes).try_into().unwrap();
        self.consumed.remove(&frame.op);
        self.printer.log.push(frame);
        self.queue(Frame::new(response, vec![0]).encode(), Duration::ZERO);
        self.mark_answer();
    }

    // The receiver knows which write generated these bytes. A same-opcode push
    // cannot retire a pending read in this independent lockstep oracle.
    fn mark_answer(&mut self) {
        self.deliveries.back_mut().expect("queued reply").2 = Some(self.io_calls);
    }

    fn deliver(&mut self, point: u8, mut bytes: Vec<u8>, effect: Option<Effect>) {
        if let Some((older, fault)) = &self.retired
            && Reassembler::default()
                .push(&bytes)
                .iter()
                .any(|f| f.op == older.op && f.u16_at(0) > older.u16_at(0))
        {
            let mut prefix = older.encode();
            if let Some(code) = fault {
                prefix.extend(self.printer.fault_notice(*code));
            }
            prefix.extend(bytes);
            bytes = prefix;
            self.retired = None;
        }
        let mut late = Vec::new();
        self.held.retain(|(trigger, frame)| {
            if *trigger == point {
                late.extend(frame);
            }
            *trigger != point
        });
        late.append(&mut bytes);
        let mut bytes = late;
        match effect {
            Some(Effect::SplitAfter(ms) | Effect::SplitEcho(ms)) if bytes.len() >= 2 => {
                let prefix = bytes[..2].to_vec();
                let suffix = bytes[2..].to_vec();
                if matches!(effect, Some(Effect::SplitEcho(_))) {
                    bytes.extend(prefix);
                    self.queue(bytes, Duration::ZERO);
                } else {
                    self.queue(prefix, Duration::ZERO);
                }
                let begins = self.frame_tail.max(Instant::now());
                let ends = begins + Duration::from_millis(ms.into());
                let tail = self
                    .deliveries
                    .partition_point(|(due, _, _)| *due <= begins);
                // Even replies already scheduled for this interval follow the suffix.
                for (due, _, _) in self.deliveries.range_mut(tail..) {
                    *due = (*due).max(ends);
                }
                self.deliveries.insert(tail, (ends, suffix, None));
                self.frame_tail = ends;
            }
            Some(Effect::ReceiveDisconnect | Effect::StopDuringWait) => {
                self.receive_event = effect;
            }
            Some(Effect::PrintWhileWaiting) => {
                self.receive_event = effect;
                self.queue(bytes, Duration::from_millis(100));
            }
            Some(Effect::Pending) => {
                let mut receipt = Reassembler::default().push(&bytes).pop().unwrap();
                assert!(matches!(receipt.op, 0x88 | 0xd3));
                receipt.data[2] = 3;
                self.queue(receipt.encode(), Duration::ZERO);
            }
            Some(Effect::CrossedCount(_) | Effect::IsolatedCount(_)) => {
                let previous = self
                    .prior_printed_status
                    .as_ref()
                    .expect("previous job reported one physical copy")
                    .encode();
                assert_eq!(
                    Reassembler::default().push(&bytes).pop().unwrap().u16_at(0),
                    Some(0)
                );
                if let Some(Effect::IsolatedCount(delay)) = effect {
                    self.queue(previous, Duration::ZERO);
                    if delay {
                        self.queue(bytes, Duration::from_millis(400));
                    }
                } else {
                    let pair = if effect == Some(Effect::CrossedCount(true)) {
                        [previous, bytes]
                    } else {
                        [bytes, previous]
                    };
                    self.queue(pair.concat(), Duration::ZERO);
                }
            }
            Some(Effect::BusyThenNotice(delay)) => {
                let frames = Reassembler::default().push(&bytes);
                assert_eq!(frames[0].op, 0xe4);
                self.queue(frames[0].encode(), Duration::ZERO);
                assert!(frames.len() > 1);
                for notice in &frames[1..] {
                    assert_eq!(notice.op, 0xe0);
                    self.held.push((0xc4, notice.encode()));
                }
                self.rules.push(Event {
                    at: 0xa3,
                    skip: 0,
                    effect: Effect::BusyThenNotice(delay),
                });
            }
            Some(Effect::PushedRoom(delay)) => {
                let mut status = Reassembler::default().push(&bytes).pop().unwrap();
                assert_eq!(status.op, 0xb3);
                assert_eq!(status.u16_at(4), Some(self.printer.profile.cached_rows));
                self.queue(status.encode(), Duration::ZERO);
                // The scheduled printer withholds room on this poll. Its raster
                // validator enforces that grant until a later status restores it.
                self.printer
                    .job
                    .as_mut()
                    .unwrap()
                    .page
                    .as_mut()
                    .unwrap()
                    .available_rows = 0;
                status.data[4..6].fill(0);
                self.queue(status.encode(), Duration::from_millis(delay.into()));
            }
            Some(Effect::EarlierStripDuringQuery(delay)) => {
                let mut earlier = Reassembler::default().push(&bytes).pop().unwrap();
                assert_eq!((earlier.op, earlier.u16_at(0)), (0x88, Some(1)));
                earlier.data[1] = 0;
                self.queue(earlier.encode(), Duration::from_millis(20));
                self.queue(bytes, Duration::from_millis(delay.into()));
            }
            Some(Effect::StaleFaultCount) => {
                assert_eq!(self.printer.job_printed, 0);
                self.printer.fault_code = 7;
                self.queue(
                    Frame::new(0x88, vec![0, 0, 1, 0, 1, 0, 0, 0, 8, 7, 0]).encode(),
                    Duration::ZERO,
                );
            }
            Some(Effect::StalePageNotice) => {
                assert_eq!(self.printer.job_printed, 0);
                assert_eq!(
                    Reassembler::default().push(&bytes),
                    [Frame::new(0xe4, vec![1])]
                );
                let mut stale = Frame::new(0xe0, vec![0, 1]).encode();
                stale.extend(bytes);
                let bytes = stale;
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::StatusPush { first, count }) => {
                let mut status = vec![0, count, 0, 0];
                if self.printer.profile.agreement == 3 {
                    status.extend([0x4e, 0x20, 0, 0]);
                }
                let pushed = Frame::new(0xb3, status).encode();
                self.queue(
                    if first {
                        [pushed, bytes]
                    } else {
                        [bytes, pushed]
                    }
                    .concat(),
                    Duration::ZERO,
                );
            }
            Some(Effect::OppositeDecision(adverse_first)) => {
                let op = Reassembler::default().push(&bytes).last().unwrap().op;
                let mut pair = Frame::new(op, vec![0]).encode();
                if adverse_first {
                    pair.extend(bytes);
                } else {
                    bytes.extend(pair);
                    pair = bytes;
                }
                self.queue(pair, Duration::ZERO);
            }
            Some(Effect::SpuriousReceipt) => {
                let fake = Frame::new(0x88, vec![0x7f, 0xff, 1, 0, 0, 0, 0, 0, 0, 0]).encode();
                bytes.extend(fake);
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::SplitFault(ms, cut)) => {
                let fault = self.printer.fault_notice(7);
                bytes.extend_from_slice(&fault[..usize::from(cut)]);
                self.queue(bytes, Duration::ZERO);
                self.queue(
                    fault[usize::from(cut)..].to_vec(),
                    Duration::from_millis(ms.into()),
                );
            }
            Some(Effect::Drop) => {}
            Some(Effect::Delay(ms)) => self.queue(bytes, Duration::from_millis(ms.into())),
            Some(Effect::Split(piece)) => {
                for part in bytes.chunks(usize::from(piece)) {
                    self.queue(part.to_vec(), Duration::ZERO);
                }
            }
            Some(Effect::Coalesce) => {
                bytes.extend_from_within(..);
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::Duplicate) => {
                self.queue(bytes.clone(), Duration::ZERO);
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::Fault(code)) => {
                bytes.extend(self.printer.fault_notice(code));
                self.queue(bytes, Duration::ZERO);
                self.fault_arrival.get_or_insert(self.frame_tail);
            }
            Some(Effect::Across(next, fault)) => {
                let mut frames = Reassembler::default().push(&bytes);
                let Some(mut late) = frames.pop() else {
                    return;
                };
                let mut notice = Vec::new();
                if let Some(code) = fault {
                    let embedded = match late.op {
                        0xb3 => late.data.get_mut(6),
                        0x88 => late.data.get_mut(9),
                        _ => None,
                    };
                    if let Some(field) = embedded {
                        *field = code;
                    } else {
                        notice = Frame::new(0xdb, vec![code]).encode();
                    }
                }
                let mut duplicate = late.encode();
                duplicate.extend(notice);
                self.held.push((next, duplicate));
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::MixedAck) => {
                let positive = Reassembler::default().push(&bytes).pop().unwrap();
                assert!(matches!(positive.op, 0x88 | 0xd3) && positive.data[2] == 1);
                let mut negative = positive;
                negative.data[2] = 2;
                let mut reply = negative.encode();
                reply.extend(bytes);
                self.queue(reply, Duration::ZERO);
            }
            Some(Effect::LateNegative) => {
                let mut negative = Reassembler::default().push(&bytes).pop().unwrap();
                negative.data[2] = 2;
                self.held.push((0xe3, negative.encode()));
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::Retired(fault)) => {
                let frame = Reassembler::default().push(&bytes).pop().unwrap();
                assert_eq!(frame.data[2], 2);
                self.retired = Some((frame, fault));
                self.queue(bytes, Duration::ZERO);
            }
            Some(Effect::EmptyReply | Effect::ZeroReply) => {
                let mut frame = Reassembler::default().push(&bytes).pop().unwrap();
                frame.data = if effect == Some(Effect::ZeroReply) {
                    vec![0]
                } else {
                    vec![]
                };
                self.queue(frame.encode(), Duration::ZERO);
            }
            _ => self.queue(bytes, Duration::ZERO),
        }
    }
}

impl Wire for &mut Scheduled {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        (**self).send(bytes).await
    }
    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, crate::link::Error> {
        (**self).send_with(bytes, submitted).await
    }
    async fn wait_after_backpressure(&mut self) -> Result<(), crate::link::Error> {
        (**self).wait_after_backpressure().await
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        (**self).recv(wait).await
    }
    async fn close(&mut self) -> Option<String> {
        (**self).close().await
    }
    fn max_write(&self) -> Option<usize> {
        (**self).max_write()
    }
}

impl Wire for Scheduled {
    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, crate::link::Error> {
        if self.effect(WRITABLE) == Some(Effect::FaultWhileBlocked) {
            let notice = self.printer.fault_notice(7);
            self.queue(notice, Duration::ZERO);
            self.fault_arrival = Some(self.frame_tail);
            return Ok(0);
        }
        submitted();
        self.send(bytes).await?;
        Ok(bytes.len())
    }

    async fn wait_after_backpressure(&mut self) -> Result<(), crate::link::Error> {
        sleep(Duration::from_millis(50)).await;
        Ok(())
    }
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        self.io_step();
        assert!(!self.broken, "another write after a failed transport write");
        let boundary = self.printer.receiver.at_boundary();
        let op = if boundary {
            let chunk = bytes.strip_prefix(&[3]).unwrap_or(bytes);
            match chunk {
                [0x55, 0x55, op, ..] => *op,
                _ => panic!("invalid outgoing prefix"),
            }
        } else {
            // Chunks of an image can contain multiple complete row frames. A standalone
            // control packet here would be parsed as the unfinished frame's payload.
            let control = Reassembler::default().push(bytes).into_iter().any(|f| {
                matches!(f.op, 0x01 | 0x13 | 0xa3 | 0xe3 | 0xda | 0xf3) && f.encode() == bytes
            });
            assert!(!control, "control command inserted into a partial frame");
            IMAGE
        };
        if boundary && !self.delivered_faults.is_empty() {
            assert!(
                matches!(op, 0xa3 | 0xda | 0xf3),
                "ordinary command {op:02x} after a delivered printer fault"
            );
        }
        if matches!(op, 0xe3 | 0xda | 0xf3) {
            assert!(
                self.saw_accept && self.printer.job.is_some() && !self.printer.ended,
                "command {op:02x} without a currently owned job"
            );
        }
        let point = match op {
            0x83..=0x85 => IMAGE,
            0x86 => CHECK,
            0x40 if bytes.get(4) == Some(&9) => 0x49,
            0xdc if matches!(bytes.get(4), Some(1 | 4)) => 0xd9,
            _ => op,
        };
        // An A7 can have many wire writes. An autonomous receipt only exists once
        // the complete compressed frame reaches the receiver.
        if point == IMAGE {
            assert!(
                !self.counts.lock().unwrap().checkpoint_fault
                    && self.fault_arrival.is_none_or(|due| Instant::now() < due)
                    && self.delivered_faults.is_empty(),
                "raster write after fault arrival"
            );
            self.image_writes += 1;
        }
        if point == 0x23 && self.printer.ended && self.printer.job.is_none() {
            self.consumed.clear();
        }
        if matches!(op, 1 | 3 | 0x13 | 0x15 | 0xe3 | 0xda | 0xf3) {
            assert!(
                self.consumed.insert(op),
                "consuming {op:02x} repeated without a receiver refusal"
            );
        }
        if point == 0x23 {
            self.setups += 1;
            if self.setups == 2
                && let Some((events, jammed)) = self.second_job.take()
            {
                self.rules.extend(events);
                self.printer.profile.jammed = jammed;
            }
        }
        if let Some((older, deadline, _)) = self.outstanding.take()
            && (Instant::now() < deadline || !self.observed.at_boundary())
        {
            self.lockstep_violations.push((older, op));
        }
        if point != IMAGE {
            let guard = Duration::from_millis(500);
            let window = match op {
                1 | 3 | 0x13 | 0x15 | 0xe3 | 0xda | 0xf3 => Duration::from_secs(5),
                _ => Duration::from_millis(500),
            };
            self.outstanding = Some((op, Instant::now() + window + guard, self.io_calls));
        }
        if op == 1 {
            self.saw_accept = false;
        }
        let effect = if point == 0xa3 && self.printer.waiting > 0 && self.setups == 2 {
            self.effect(0xb3).or_else(|| self.effect(point))
        } else {
            self.effect(point)
        };
        if let Some(Effect::DelayedReceipt(ms)) = effect {
            self.delayed_receipt = Some(ms);
        }
        if matches!(
            effect,
            Some(Effect::Unsolicited | Effect::DelayedReceipt(_))
        ) {
            self.printer.fault = Some(Fault::UnsolicitedAck);
        }

        if effect == Some(Effect::Stop) {
            self.control.request_stop();
        }
        if effect == Some(Effect::Disconnect) {
            self.uncertain_submission |= point == IMAGE;
            self.broken = true;
            return Err(crate::link::Error::Disconnected);
        }
        if effect == Some(Effect::Partial) {
            self.printer.feed(&bytes[..bytes.len().div_ceil(2)]);
            self.wrote_image |= point == IMAGE;
            self.broken = true;
            return Err(crate::link::Error::Timeout);
        }
        // A busy response to a request refuses it. Row/strip bytes are a data stream;
        // a busy notice during that stream does not retract already delivered bytes.
        if point == 0xa3
            && let Some(Effect::BusyThenNotice(delay)) = effect
        {
            self.refuse(bytes, 0xc4);
            for (trigger, notice) in std::mem::take(&mut self.held) {
                assert_eq!(trigger, 0xc4);
                self.queue(notice, Duration::from_millis(delay.into()));
            }
            return Ok(());
        }
        if effect == Some(Effect::Busy) {
            self.refuse(bytes, if op == 1 { 2 } else { 0xc4 });
            return Ok(());
        }
        if matches!(
            effect,
            Some(Effect::RefusePage | Effect::EchoRefusal | Effect::EchoRefusalAcrossReplay)
        ) {
            assert!(matches!(op, 3 | 0xe3));
            let response = if op == 3 { 4 } else { 0xe4 };
            self.refuse(bytes, response);
            let refused = Frame::new(response, vec![0]).encode();
            match effect {
                Some(Effect::EchoRefusal) => self.queue(refused, Duration::from_millis(4)),
                Some(Effect::EchoRefusalAcrossReplay) => self.held.push((op, refused)),
                _ => {}
            }
            return Ok(());
        }
        if effect == Some(Effect::RefuseEnd) {
            assert_eq!(op, 0xf3);
            self.printer.fault = Some(Fault::RefuseEndOnce);
        }
        let printed_before = self.printer.printed();
        self.printer.feed(bytes);
        self.wrote_image |= point == IMAGE;
        self.counts.lock().unwrap().physical += self.printer.printed() - printed_before;
        let reply = self.printer.drain().unwrap_or_default();
        if effect == Some(Effect::RefuseEnd) {
            assert_eq!(reply, Frame::new(0xf4, vec![0]).encode());
            assert!(self.printer.has_active_job());
            self.consumed.remove(&op);
        }
        if point == IMAGE && !reply.is_empty() {
            self.unsolicited += Reassembler::default()
                .push(&reply)
                .into_iter()
                .filter(|f| matches!(f.op, 0x88 | 0xd3) && f.data.get(2) == Some(&1))
                .count();
        }
        let answered = !reply.is_empty() && point != IMAGE;
        let before = self.deliveries.len();
        if point == IMAGE
            && !reply.is_empty()
            && let Some(ms) = self.delayed_receipt.take()
        {
            self.printer.fault = None;
            self.queue(reply, Duration::from_millis(ms.into()));
        } else {
            self.deliver(point, reply, effect);
        }
        if answered && self.deliveries.len() > before {
            self.mark_answer();
        }
        Ok(())
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        self.io_step();
        if std::mem::take(&mut self.counts.lock().unwrap().checkpoint_fault) {
            assert_eq!(self.effect(CHECKPOINT), Some(Effect::FaultWhileSaving));
            let notice = self.printer.fault_notice(7);
            self.queue(notice, Duration::ZERO);
            self.fault_arrival = Some(self.frame_tail);
        }
        let deadline = Instant::now() + wait;
        if !wait.is_zero()
            && let Some(effect) = self.receive_event.take()
        {
            // Virtual time advances even when the operator stops without a
            // printer notification to wake the receive call.
            sleep(wait.min(Duration::from_millis(10))).await;
            match effect {
                Effect::StopDuringWait => self.control.request_stop(),
                Effect::ReceiveDisconnect => {
                    self.broken = true;
                    return Err(crate::link::Error::Disconnected);
                }
                Effect::PrintWhileWaiting => {
                    let before = self.printer.printed();
                    self.printer.finish_waiting_copy();
                    assert_eq!(self.printer.printed(), before + 1);
                    self.counts.lock().unwrap().physical += 1;
                }
                _ => unreachable!(),
            }
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        let delay = self.deliveries.front().map_or(wait, |(due, _, _)| {
            due.saturating_duration_since(Instant::now()).min(wait)
        });
        if !delay.is_zero() {
            sleep(delay).await;
        }
        if self
            .deliveries
            .front()
            .is_none_or(|(due, _, _)| *due > Instant::now())
        {
            return Ok(None);
        }
        let (_, bytes, answered) = self.deliveries.pop_front().unwrap();
        if let Some(id) = answered
            && self
                .outstanding
                .is_some_and(|(_, _, request)| request == id)
        {
            self.outstanding = None;
        }
        for frame in self.observed.push(&bytes) {
            if matches!(frame.op, 0x88 | 0xd3) && frame.data.get(2) == Some(&2) {
                self.delivered_rejections
                    .push((self.printer.log.len(), frame.u16_at(0).unwrap()));
            }
            if self.setups == 1 && frame.op == 0xb3 && frame.u16_at(0) == Some(1) {
                self.prior_printed_status = Some(frame.clone());
            }
            if frame.op == 2 && frame.first() == Some(1) {
                self.saw_accept = true;
            }
            let fault = match frame.op {
                0xdb => frame.first(),
                0xb3 => frame.data.get(6).copied(),
                0x88 => frame.data.get(9).copied(),
                _ => None,
            };
            if let Some(code) = fault.filter(|&code| code != 0) {
                self.printer.fault_code = code;
                self.delivered_faults.push(code);
            }
        }
        Ok(Some(bytes))
    }

    async fn close(&mut self) -> Option<String> {
        self.closed = true;
        self.printer.close().await
    }
    fn max_write(&self) -> Option<usize> {
        Some(32)
    }
}

fn printer(
    name: &str,
    routine: Routine,
    reject: bool,
    cache_rows: Option<u16>,
) -> SimulatedPrinter {
    let mut printer = SimulatedPrinter::new(name, routine);
    printer.profile.batch_rows = 23;
    if let Some(rows) = cache_rows {
        printer.profile.cached_rows = rows;
    }
    if reject {
        if routine == Routine::WholeImage {
            printer.fault = Some(Fault::RejectBlockOnce);
        } else {
            printer.profile.reject_first_batch = true;
        }
    }
    printer
}

fn counting(counts: &Arc<Mutex<Counts>>) -> PrintControl {
    let observer = counts.clone();
    PrintControl::new(move |n| {
        let mut counts = observer.lock().unwrap();
        assert!(
            n >= counts.published && n <= counts.physical,
            "reported {n}, previous {}, physical {}",
            counts.published,
            counts.physical
        );
        counts.published = n;
    })
}

fn scheduled(
    printer: SimulatedPrinter,
    rules: Vec<Event>,
    control: PrintControl,
    counts: Arc<Mutex<Counts>>,
) -> Scheduled {
    Scheduled {
        printer,
        rules,
        control,
        counts,
        applied: Vec::new(),
        deliveries: VecDeque::new(),
        delayed_receipt: None,
        frame_tail: Instant::now(),
        unsolicited: 0,
        held: Vec::new(),
        image_writes: 0,
        retired: None,
        prior_printed_status: None,
        observed: Reassembler::default(),
        saw_accept: false,
        wrote_image: false,
        uncertain_submission: false,
        broken: false,
        delivered_faults: Vec::new(),
        delivered_rejections: Vec::new(),
        fault_arrival: None,
        io_calls: 0,
        closed: false,
        outstanding: None,
        lockstep_violations: Vec::new(),
        second_job: None,
        setups: 0,
        consumed: Default::default(),
        receive_event: None,
    }
}

async fn exercise(
    name: &str,
    routine: Routine,
    rules: Vec<Event>,
    reject: bool,
) -> (Scheduled, Result<(), JobError>) {
    let counts = Arc::new(Mutex::new(Counts::default()));
    let mut control = counting(&counts);
    if rules
        .iter()
        .any(|event| event.effect == Effect::FaultWhileSaving)
    {
        let at_disk = counts.clone();
        control.set_checkpoint(move |saved| {
            if saved.pending > 0 {
                at_disk.lock().unwrap().checkpoint_fault = true;
            }
            Ok(())
        });
    }
    let benign_deliveries = rules.iter().all(|event| match event.effect {
        Effect::Split(_)
        | Effect::Delay(_)
        | Effect::SplitAfter(_)
        | Effect::RefusePage
        | Effect::RefuseEnd
        | Effect::StatusPush { .. } => true,
        Effect::Drop if matches!(event.at, CHECK | 0xa3 | IMAGE) => true,
        _ => false,
    });
    let mut receiver = printer(name, routine, reject, None);
    receiver.profile.notices_instead_of_status = rules
        .iter()
        .any(|r| matches!(r.effect, Effect::BusyThenNotice(_)));
    let mut session = Session::new(scheduled(receiver, rules, control.clone(), counts.clone()));
    session.set_print_control(Some(control));
    let id = session.identify().await.unwrap();
    let mask = &PROOFS[name];
    let direction = crate::printers::named(name).unwrap().direction;
    let rows = Rows::from_mask(mask, direction);
    let job = Job {
        rows: &rows,
        copies: 2,
        density: Density::for_model(2, name).unwrap(),
        label_type: 1,
        head_dots: id.reported_head.unwrap().into(),
        fast: false,
    };
    let result = timeout(Duration::from_secs(180), session.print(&id, &job))
        .await
        .expect("unbounded job wait");
    let wire = session.into_wire();
    if benign_deliveries {
        assert!(
            result.is_ok(),
            "{name} {routine:?} recoverable schedule {:?}: {result:?}",
            wire.applied
        );
    }

    let sim = &wire.printer;
    verify_receiver(&wire, |_| mask, direction, name, routine);
    let counts = counts.lock().unwrap();
    if let Err(failure) = &result {
        assert_eq!(
            failure.dispatched,
            wire.wrote_image || wire.uncertain_submission,
            "live dispatch classification for {:?}",
            wire.applied
        );
    } else {
        assert!(sim.ended && !sim.cancelled);
        assert_eq!((counts.published, sim.printed()), (2, 2));
    }
    if wire
        .applied
        .iter()
        .any(|e| matches!(e, Effect::SplitFault(..) | Effect::OppositeDecision(_)))
    {
        assert!(
            result.is_err(),
            "success with a fault in progress or contradictory command replies"
        );
    }
    for effect in &wire.applied {
        if let Effect::Fault(code) = effect
            && !wire.delivered_faults.contains(code)
        {
            assert!(
                wire.broken && result.is_err(),
                "lost fault {code}: {:?}",
                wire.applied
            );
        }
    }
    for &code in &wire.delivered_faults {
        let failure = result.as_ref().expect_err("delivered fault must surface");
        assert!(
            format!("{failure}").contains(&crate::niimbot::PrinterFault(code).words()),
            "missing fault {code}: {failure:?}"
        );
    }
    (wire, result)
}

fn verify_receiver<'a>(
    wire: &Scheduled,
    mask_at: impl Fn(usize) -> &'a Mask,
    direction: crate::printers::Direction,
    name: &str,
    routine: Routine,
) {
    let sim = &wire.printer;
    assert!(
        sim.violations.is_empty(),
        "{name}/{routine:?} {:?}: {:?}; page commands and indices {:?}",
        wire.applied,
        sim.violations,
        sim.log
            .iter()
            .filter(|f| matches!(f.op, 0x13 | 0x86 | 0x89 | 0xe3))
            .map(|f| (f.op, f.u16_at(0)))
            .collect::<Vec<_>>()
    );
    let decoded_copies: u32 = sim.pages.iter().map(|p| u32::from(p.copies)).sum();
    assert!(sim.printed() <= decoded_copies);
    for (index, page) in sim.pages.iter().enumerate() {
        let mask = mask_at(index);
        assert_eq!(
            u32::from(page.cols),
            if matches!(direction, crate::printers::Direction::Top) {
                mask.width
            } else {
                mask.height
            }
        );
        assert_eq!(
            page.rows,
            frozen_rows(mask, direction),
            "printed dots differ from approved mask"
        );
    }
    let mut transmissions = BTreeMap::<u16, usize>::new();
    let mut page_begin = 0;
    for (i, frame) in sim.log.iter().enumerate() {
        let span = match frame.op {
            0xe3 => {
                transmissions.clear();
                page_begin = i + 1;
                continue;
            }
            IMAGE => 1,
            0x84 => frame.data[2],
            0x83 | 0x85 => frame.data[5],
            _ => continue,
        };
        let first = frame.u16_at(0).unwrap();
        for offset in 0..u16::from(span) {
            let index = first.checked_add(offset).unwrap();
            let writes = transmissions.entry(index).or_default();
            *writes += 1;
            let authorized = sim.rejected.iter().any(|(at, range)| {
                (page_begin..=i).contains(at)
                    && range.contains(&index)
                    && wire
                        .delivered_rejections
                        .iter()
                        .any(|(heard, end)| (*at..=i).contains(heard) && end == range.end())
            });
            assert!(
                *writes == 1 || (*writes == 2 && authorized),
                "{routine:?} raster index {index} sent {writes} times, prior explicit rejection delivered: {authorized}"
            );
        }
    }
}

// Obtain reference bytes directly from frozen artwork, without the row/frame encoders.
fn frozen_rows(mask: &Mask, direction: crate::printers::Direction) -> Vec<Vec<u8>> {
    use crate::printers::Direction;
    let (cols, rows) = if matches!(direction, Direction::Top) {
        (mask.width, mask.height)
    } else {
        (mask.height, mask.width)
    };
    (0..rows)
        .map(|r| {
            let mut bytes = vec![0; cols.div_ceil(8) as usize];
            for c in 0..cols {
                let (x, y) = match direction {
                    Direction::Top => (c, r),
                    Direction::Left => (r, mask.height - 1 - c),
                    Direction::Right => (mask.width - 1 - r, c),
                };
                if mask.ink(x, y) {
                    bytes[(c / 8) as usize] |= 0x80 >> (c % 8);
                }
            }
            bytes
        })
        .collect()
}

fn property<T: Strategy>(strategy: T, run: impl Fn(T::Value)) {
    use proptest::test_runner::{RngSeed, TestRunner, contextualize_config};
    let config = contextualize_config(ProptestConfig {
        cases: 64,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(0x053a_0302),
        ..ProptestConfig::default()
    });
    let seed = config.rng_seed;
    if let Err(failure) = TestRunner::new(config).run(&strategy, |input| {
        run(input);
        Ok(())
    }) {
        panic!("PROPTEST_RNG_SEED={seed} {failure}");
    }
}

fn clock() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap()
}

#[test]
fn ordered_schedules_preserve_lockstep_pixels_and_counts() {
    property(
        (
            prop::collection::vec(ordinary_events(), 0..5),
            prop::sample::select(ROUTINES.to_vec()),
            prop::sample::select(PAIR_CASES),
            (
                prop::sample::select(vec![0xc1, 0xa5, 0x49]),
                1..900u16,
                any::<bool>(),
            )
                .prop_map(|(at, ms, split)| Event {
                    at,
                    skip: 0,
                    effect: if split {
                        Effect::SplitAfter(ms)
                    } else {
                        Effect::Delay(ms)
                    },
                }),
            any::<bool>(),
            (0..2u8, 0..=100u16),
        ),
        |(schedule, (name, routine), case, identification, reject, (delivery, jitter))| {
            clock().block_on(async {
                let (wire, _) = exercise(name, routine, schedule, reject).await;
                assert!(
                    wire.lockstep_violations.is_empty(),
                    "outstanding/op: {:?}",
                    wire.lockstep_violations
                );
                pair(name, routine, case, true, Some(identification)).await;
                if case == HealthyPageNotices {
                    pair("D11", Routine::Paged, case, true, None).await;
                }
                if delivery == 0 {
                    late_notice_after_busy(950 + jitter).await;
                } else {
                    crossing_query(350 + jitter).await;
                }
            })
        },
    );
}

#[test]
fn spurious_replies_never_credit_unprinted_dots_or_replay_accepted_raster() {
    property(
        (
            prop::collection::vec(spurious_events(), 1..5),
            prop::sample::select(ROUTINES.to_vec()),
            any::<bool>(),
            (any::<bool>(), any::<bool>()),
            (0..3u8, 1..=80u16),
        ),
        |(schedule, (name, routine), reject, (prior_first, isolate), (source, delay))| {
            clock().block_on(async {
                let (_receiver, _result) = exercise(name, routine, schedule, reject).await;
                let case = if isolate {
                    JamWithIsolatedCount(prior_first)
                } else {
                    JamWithPriorCount(prior_first)
                };
                pair(name, routine, case, true, None).await;
                match source {
                    0 => pair("M3", Routine::WholeImage, JamWithFaultCount, true, None).await,
                    1 => pair("D11", Routine::Paged, JamWithPageNotice, true, None).await,
                    _ => lower_solicited_room(delay).await,
                }
            })
        },
    );
}

#[tokio::test(start_paused = true)]
async fn a_fault_during_exposure_or_backpressure_precedes_the_next_raster_submission() {
    for (at, skip, effect) in [
        (CHECKPOINT, 0, Effect::FaultWhileSaving),
        (WRITABLE, 0, Effect::FaultWhileBlocked),
        (WRITABLE, 1, Effect::FaultWhileBlocked),
    ] {
        let (wire, result) = exercise(
            "M3",
            Routine::WholeImage,
            vec![Event { at, skip, effect }],
            false,
        )
        .await;
        let failure = result.unwrap_err();
        assert!(wire.applied.contains(&effect));
        assert_eq!(
            failure.error,
            crate::niimbot::Error::Printer(crate::niimbot::PrinterFault(7))
        );
        assert_eq!(wire.image_writes, usize::from(skip));
        assert_eq!(failure.dispatched, skip > 0);
        if skip > 0 {
            assert!(wire.closed && !wire.consumed.contains(&0xf3));
        } else {
            assert!(wire.printer.ended);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn accepted_strip_is_never_replayed_when_negatives_cross_the_status_probe() {
    for effect in [Effect::MixedAck, Effect::LateNegative] {
        // The last case crosses E3 and therefore targets the final strip.
        let skip = u8::from(effect == Effect::LateNegative);
        let (wire, result) = exercise(
            "M3",
            Routine::WholeImage,
            vec![Event {
                at: CHECK,
                skip,
                effect,
            }],
            false,
        )
        .await;
        assert!(wire.applied.contains(&effect));
        let frames = &wire.printer.log;
        assert_eq!(
            frames
                .iter()
                .filter(|f| f.op == IMAGE && f.u16_at(0) == Some(u16::from(skip)))
                .count(),
            1
        );
        let failure = result.unwrap_err();
        assert!(failure.dispatched);
        assert_eq!(
            failure.error,
            crate::niimbot::Error::Job(crate::diag!("printer.protocol.strip_conflict").into())
        );
    }
}

#[tokio::test(start_paused = true)]
async fn late_positive_and_cache_status_keep_their_faults_across_phase_changes() {
    for (op, skip, next) in [(CHECK, 1, 0xe3), (0xa3, 0, IMAGE)] {
        for fault in [None, Some(7)] {
            let effect = Effect::Across(next, fault);
            let (wire, result) = exercise(
                "M3",
                Routine::WholeImage,
                vec![Event {
                    at: op,
                    skip,
                    effect,
                }],
                false,
            )
            .await;
            assert!(wire.applied.contains(&effect));
            if fault.is_none() {
                result.unwrap();
            } else {
                assert!(result.unwrap_err().dispatched);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn retired_rejections_cannot_authorize_more_raster_and_still_surface_faults() {
    for (name, routine) in ROUTINES {
        for fault in [None, Some(7)] {
            let event = Event {
                at: CHECK,
                skip: 0,
                effect: Effect::Retired(fault),
            };
            let (wire, result) = exercise(name, routine, vec![event], true).await;
            assert!(wire.applied.contains(&event.effect) && wire.retired.is_none());
            let failure = result.unwrap_err();
            assert!(failure.dispatched);
            if fault.is_none() {
                assert_eq!(
                    failure.error,
                    crate::niimbot::Error::Job(
                        crate::diag!("printer.protocol.strip_conflict").into()
                    )
                );
            }
            assert_eq!(wire.printer.printed(), 0);
            assert_eq!(wire.printer.rejected.len(), 1);
            assert_eq!(
                wire.printer
                    .log
                    .iter()
                    .filter(|f| matches!(f.op, IMAGE | 0x83..=0x85) && f.u16_at(0) == Some(0))
                    .count(),
                2
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_positive_receipt_recovers_by_index_for_every_routine() {
    for (name, routine) in ROUTINES {
        let (wire, result) = exercise(
            name,
            routine,
            vec![Event {
                at: CHECK,
                skip: 0,
                effect: Effect::Drop,
            }],
            false,
        )
        .await;
        result.unwrap();
        assert_eq!(wire.applied, [Effect::Drop]);
        let checks: Vec<_> = wire
            .printer
            .log
            .iter()
            .filter(|frame| matches!(frame.op, CHECK | 0x86))
            .collect();
        assert_eq!(checks[0], checks[1], "{name}/{routine:?}");
        assert!(wire.printer.rejected.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_split_final_conflict_survives_the_page_end_boundary() {
    let (wire, result) = exercise(
        "M3",
        Routine::WholeImage,
        vec![
            Event {
                at: CHECK,
                skip: 1,
                effect: Effect::LateNegative,
            },
            Event {
                at: 0xe3,
                skip: 0,
                effect: Effect::Split(1),
            },
        ],
        false,
    )
    .await;
    assert_eq!(wire.applied, [Effect::LateNegative, Effect::Split(1)]);
    let failure = result.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(
        failure.error,
        crate::niimbot::Error::Job(crate::diag!("printer.protocol.strip_conflict").into())
    );
    assert!(wire.printer.rejected.is_empty());
}

#[tokio::test(start_paused = true)]
async fn contradictory_row_decisions_stop_before_replaying_a_batch() {
    for (name, routine) in ROUTINES
        .into_iter()
        .filter(|(_, r)| *r != Routine::WholeImage)
    {
        let event = Event {
            at: CHECK,
            skip: 0,
            effect: Effect::MixedAck,
        };
        let (wire, result) = exercise(name, routine, vec![event], false).await;
        let failure = result.unwrap_err();
        assert!(failure.dispatched);
        assert_eq!(
            failure.error,
            crate::niimbot::Error::Job(crate::diag!("printer.protocol.strip_conflict").into())
        );
        assert_eq!(wire.applied, [event.effect]);
        assert!(wire.printer.rejected.is_empty());
        assert_eq!(
            wire.printer
                .log
                .iter()
                .filter(|f| matches!(f.op, 0x83..=0x85) && f.u16_at(0) == Some(0))
                .count(),
            1
        );
    }
}

#[tokio::test(start_paused = true)]
async fn delayed_first_page_receipt_cannot_acknowledge_the_same_batch_on_the_next_page() {
    for (name, routine) in ROUTINES {
        pair(name, routine, PairCase::DelayFirstCheck, true, None).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_page_size_echo_beside_print_end_cannot_cancel_a_finished_job() {
    let late = Event {
        at: 0x13,
        skip: 0,
        effect: Effect::Across(0xf3, None),
    };
    for (name, routine) in ROUTINES {
        let (wire, result) = exercise(name, routine, vec![late], false).await;
        result.unwrap();
        assert_eq!(wire.applied, [late.effect]);
        assert_eq!(wire.printer.log.last().unwrap().op, 0xf3);
    }
}

fn numbered_project(name: &str) -> Project {
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.dynamic_fields = true;
    p.master.printer = Some(name.into());
    p.master.dpi = crate::printers::named(name).unwrap().dpi;
    p.master.height_mm = 10.;
    p.master.layers.push(crate::Layer {
        name: "Serial".into(),
        hidden: false,
        locked: false,
        group: None,
        x: 5.,
        y: 4.,
        width: 110.,
        height: 40.,
        rotation: 0.,
        kind: crate::LayerKind::text("S-{serial:0001}", 18., true, "left"),
    });
    p.variants[0].counter.start = 1;
    p.variants[0].quantity = 2;
    p.approve(0).unwrap();
    p
}

// Each transfer has independent frozen artwork. Rendering it once keeps the
// randomized run's cost in the wire protocol rather than font loading.
static NUMBERED: LazyLock<BTreeMap<&str, [Mask; 2]>> = LazyLock::new(|| {
    ROUTINES
        .iter()
        .map(|&(name, _)| {
            let mut p = numbered_project(name);
            let approval = p.approvals.pop().unwrap();
            let second = approval.numbered.unwrap().mask(2).unwrap();
            assert_ne!(approval.mask, second);
            (name, [approval.mask, second])
        })
        .collect()
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairCase {
    DelayFirstCheck,
    LoseFirstCheck,
    RejectSecondStrip,
    LoseSecondStart,
    BusySecondStart,
    LoseSecondEnd,
    SecondCountStaysZero,
    JamWithPriorCount(bool),
    JamWithIsolatedCount(bool),
    JamWithFaultCount,
    JamWithPageNotice,
    HealthyPageNotices,
    SplitReceipt,
    ReceiveDisconnect,
    StopInSilence,
    StopAtSetup,
    UnsolicitedReceipt,
    DelayedUnsolicitedReceipt,
    PendingReceipt,
    PhysicalCopyDuringWait,
}
use PairCase::*;
const PAIR_CASES: &[PairCase] = &[
    DelayFirstCheck,
    LoseFirstCheck,
    RejectSecondStrip,
    LoseSecondStart,
    BusySecondStart,
    LoseSecondEnd,
    SecondCountStaysZero,
    SplitReceipt,
    ReceiveDisconnect,
    StopInSilence,
    StopAtSetup,
    UnsolicitedReceipt,
    DelayedUnsolicitedReceipt,
    PendingReceipt,
    PhysicalCopyDuringWait,
    HealthyPageNotices,
];

/// Independent numbered starts use the same strictly ordered receive stream,
/// printer cache, persisted receipt and lifetime physical count.
async fn pair(
    name: &str,
    routine: Routine,
    case: PairCase,
    numbered: bool,
    identification: Option<Event>,
) {
    let masks = &NUMBERED[name];
    let counts = Arc::new(Mutex::new(Counts::default()));
    let mut control = counting(&counts);
    control.set_reviewed_sample(
        name,
        (routine == Routine::WholeImage)
            .then_some(("sauto", crate::preferences::SampleCheck::Accepted)),
    );
    let action = match case {
        DelayFirstCheck => Some((CHECK, Effect::Delay(700))),
        LoseFirstCheck => Some((CHECK, Effect::Drop)),
        LoseSecondStart => Some((1, Effect::Drop)),
        BusySecondStart => Some((1, Effect::Busy)),
        LoseSecondEnd => Some((0xf3, Effect::Drop)),
        SplitReceipt => Some((CHECK, Effect::SplitAfter(501))),
        ReceiveDisconnect => Some((CHECK, Effect::ReceiveDisconnect)),
        StopInSilence => Some((0x21, Effect::StopDuringWait)),
        StopAtSetup => Some((0x23, Effect::Stop)),
        UnsolicitedReceipt if routine == Routine::WholeImage => Some((IMAGE, Effect::Unsolicited)),
        DelayedUnsolicitedReceipt if routine == Routine::WholeImage => {
            Some((IMAGE, Effect::DelayedReceipt(700)))
        }
        PendingReceipt => Some((CHECK, Effect::Pending)),
        JamWithPriorCount(first) => Some((0xb3, Effect::CrossedCount(first))),
        JamWithIsolatedCount(delay) => Some((0xb3, Effect::IsolatedCount(delay))),
        JamWithFaultCount => Some((0xb3, Effect::StaleFaultCount)),
        JamWithPageNotice => Some((0xe3, Effect::StalePageNotice)),
        PhysicalCopyDuringWait => Some((0xe3, Effect::PrintWhileWaiting)),
        _ => None,
    };
    let events: Vec<_> = action
        .into_iter()
        .map(|(at, effect)| Event {
            at,
            skip: 0,
            effect,
        })
        .collect();
    let first = matches!(case, DelayFirstCheck | LoseFirstCheck);
    let mut port = scheduled(
        printer(
            name,
            routine,
            case == RejectSecondStrip,
            (!numbered).then_some(64),
        ),
        if first { events.clone() } else { vec![] },
        control.clone(),
        counts.clone(),
    );
    port.printer.profile.notices_instead_of_status =
        routine == Routine::Paged && matches!(case, JamWithPageNotice | HealthyPageNotices);
    port.rules.extend(identification);
    port.second_job = Some((
        if first { vec![] } else { events.clone() },
        matches!(
            case,
            SecondCountStaysZero
                | JamWithPriorCount(_)
                | JamWithIsolatedCount(_)
                | JamWithFaultCount
                | JamWithPageNotice
        ),
    ));
    let model = crate::printers::named(name).unwrap();
    let job = crate::device::Job {
        model,
        print_mode: Default::default(),
        media: crate::Media::Gap,
        mask: &masks[0],
        copies: 2,
        density: 2,
        offset: Default::default(),
        experimental: true,
    };
    let session = Session::new(&mut port);
    let result = timeout(
        Duration::from_secs(180),
        crate::device::print_transfers(
            &job,
            None,
            numbered.then_some(&masks[..]),
            None,
            Some(control),
            move || std::future::ready(Ok(session)),
        ),
    )
    .await
    .expect("unbounded numbered run");
    let expected = match case {
        LoseSecondStart
        | BusySecondStart
        | ReceiveDisconnect
        | StopAtSetup
        | StopInSilence
        | SecondCountStaysZero
        | JamWithPriorCount(_)
        | JamWithIsolatedCount(_)
        | JamWithFaultCount
        | JamWithPageNotice => 1,
        _ => 2,
    };
    assert_eq!(
        result.is_ok(),
        expected == 2 && case != LoseSecondEnd,
        "{name} {case:?}: {result:?}"
    );
    if matches!(case, JamWithFaultCount | JamWithPageNotice) {
        assert_eq!(
            result.as_ref().unwrap_err().transfers.unwrap(),
            crate::device::TransferCounts {
                confirmed: 1,
                pending: 1
            }
        );
        if case == JamWithFaultCount {
            assert!(port.printer.ended);
            assert_eq!(port.printer.log.last().unwrap().op, 0xf3);
        }
    }
    let counts = counts.lock().unwrap();
    assert_eq!(
        (counts.published, counts.physical, port.printer.printed()),
        (expected, expected, expected),
        "{name} {case:?}"
    );
    assert!(port.closed && port.receive_event.is_none() && port.rules.is_empty());
    assert_eq!(port.printer.connects, 1);
    assert_eq!(port.setups, 2);
    // A forged answer that arrives alone makes the host believe A3 has settled.
    // Until the genuine reply arrives, the only safe follow-up is another read.
    if case == JamWithIsolatedCount(true) {
        assert_eq!(port.lockstep_violations, [(0xa3, 0xa3)]);
    } else {
        assert!(
            port.lockstep_violations.is_empty(),
            "{case:?}: {:?}",
            port.lockstep_violations
        );
    }
    if action.is_some_and(|(_, e)| e == Effect::Unsolicited) {
        assert!(port.unsolicited > 0);
    }
    if let Some(event) = events.first() {
        assert!(port.applied.contains(&event.effect));
    }
    verify_receiver(
        &port,
        |i| &masks[if numbered { i } else { 0 }],
        model.direction,
        name,
        routine,
    );
    if case == RejectSecondStrip {
        assert_eq!(port.printer.rejected.len(), 2);
    }
    if matches!(case, StopInSilence | StopAtSetup) {
        let tail = port
            .printer
            .log
            .rsplit(|frame| frame.op == 0x23)
            .next()
            .unwrap();
        assert!(tail.iter().all(|f| !matches!(f.op, 1 | 0x13 | 0xda | 0xf3)));
    }
}

#[tokio::test(start_paused = true)]
async fn a_numbered_successor_only_credits_its_own_physical_copy() {
    for (name, routine) in ROUTINES {
        for case in [
            BusySecondStart,
            LoseSecondStart,
            SecondCountStaysZero,
            LoseSecondEnd,
        ] {
            pair(name, routine, case, true, None).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_query_and_an_explicit_rejection_do_not_poison_the_next_page() {
    for (name, routine) in ROUTINES {
        for case in [LoseFirstCheck, RejectSecondStrip] {
            pair(name, routine, case, false, None).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn every_ordered_condition_reaches_its_selected_wire_boundary() {
    for &case in PAIR_CASES {
        pair("M3", Routine::WholeImage, case, true, None).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_refused_page_start_or_end_has_at_most_one_write_per_refusal() {
    for op in [3, 0xe3] {
        for effect in [
            Effect::RefusePage,
            Effect::EchoRefusal,
            Effect::EchoRefusalAcrossReplay,
        ] {
            let (wire, result) = exercise(
                "D11",
                Routine::Paged,
                vec![Event {
                    at: op,
                    skip: 0,
                    effect,
                }],
                false,
            )
            .await;
            assert_eq!(wire.applied, [effect]);
            assert_eq!(
                wire.printer
                    .log
                    .iter()
                    .filter(|frame| frame.op == op)
                    .count(),
                2
            );
            if effect == Effect::RefusePage {
                result.unwrap();
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn empty_page_size_and_copies_replies_cannot_authorize_rows() {
    for (name, routine) in ROUTINES {
        for op in [0x13, 0x15] {
            if op == 0x15 && routine != Routine::Paged {
                continue;
            }
            for effect in [Effect::EmptyReply, Effect::ZeroReply] {
                let (wire, result) = exercise(
                    name,
                    routine,
                    vec![Event {
                        at: op,
                        skip: 0,
                        effect,
                    }],
                    false,
                )
                .await;
                assert_eq!(wire.applied, [effect]);
                if effect == Effect::EmptyReply {
                    assert!(!result.unwrap_err().dispatched);
                    assert_eq!(wire.image_writes, 0);
                } else {
                    result.unwrap();
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn three_hundred_numbered_labels_identify_once_and_stop_before_the_next_setup() {
    for (tagged, stop_after_first, push_receipts) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, false, true),
    ] {
        let masks: Vec<_> = (1u16..=300)
            .map(|n| {
                let mut m = Mask::blank(32, 16);
                m.bits[..2].copy_from_slice(&n.to_be_bytes());
                m
            })
            .collect();
        let model = crate::printers::named("M3").unwrap();
        let counts = Arc::new(Mutex::new(Counts::default()));
        let mut control = counting(&counts);
        control.set_reviewed_sample(
            "M3",
            Some(("sauto", crate::preferences::SampleCheck::Accepted)),
        );
        let mut printer = printer("M3", Routine::WholeImage, false, None);
        if push_receipts {
            printer.fault = Some(Fault::UnsolicitedAck);
        }
        if tagged {
            printer = printer.with_roll(0, 500, 1);
            printer.profile.roll.as_mut().unwrap().code.clear();
        }
        let mut wire = scheduled(
            printer,
            if stop_after_first {
                vec![Event {
                    at: 0xf3,
                    skip: 0,
                    effect: Effect::Stop,
                }]
            } else {
                vec![]
            },
            control.clone(),
            counts.clone(),
        );
        let job = crate::device::Job {
            model,
            print_mode: Default::default(),
            media: crate::Media::Gap,
            mask: &masks[0],
            copies: 300,
            density: 2,
            offset: Default::default(),
            experimental: true,
        };
        let start = Instant::now();
        let session = Session::new(&mut wire);
        let result =
            crate::device::print_transfers(&job, None, Some(&masks), None, Some(control), || {
                std::future::ready(Ok(session))
            })
            .await;
        let total = if stop_after_first { 1 } else { 300 };
        assert_eq!(result.is_ok(), !stop_after_first, "{result:?}");
        assert_eq!(wire.printer.printed(), total);
        assert_eq!(wire.setups, total as usize);
        assert_eq!(wire.printer.connects, 1);
        assert_eq!(counts.lock().unwrap().published, total);
        let tag_reads = wire.printer.log.iter().filter(|f| f.op == 0x1a).count();
        if tagged {
            assert_eq!(tag_reads, total as usize);
        } else {
            let first_setup = wire.printer.log.iter().position(|f| f.op == 0x23).unwrap();
            assert_eq!(
                wire.printer.log[first_setup..]
                    .iter()
                    .filter(|f| f.op == 0x1a)
                    .count(),
                total as usize - 1
            );
        }
        let elapsed = start.elapsed();
        eprintln!(
            "{total} numbered labels, tagged={tagged}, pushed receipts={push_receipts}, one identification, {tag_reads} tag reads, {elapsed:?} simulated"
        );
        // The first 89 is due 500 ms after the final strip write.
        let queries = wire
            .printer
            .log
            .iter()
            .filter(|frame| frame.op == CHECK)
            .count();
        assert_eq!(queries, if push_receipts { 0 } else { total as usize });
        let limit = Duration::from_secs(if stop_after_first { 6 } else { 72 })
            + Duration::from_millis(500 * queries as u64);
        assert!(elapsed < limit, "{elapsed:?} exceeded {limit:?}");
        verify_receiver(
            &wire,
            |i| &masks[i],
            model.direction,
            "M3",
            Routine::WholeImage,
        );
    }
}

#[tokio::test(start_paused = true)]
async fn late_status_and_strip_query_replies_arrive_inside_the_timeout_guard() {
    for op in [0xa3, CHECK] {
        let event = Event {
            at: op,
            skip: 0,
            effect: Effect::Delay(700),
        };
        let (wire, result) = exercise("M3", Routine::WholeImage, vec![event], false).await;
        result.unwrap();
        assert_eq!(wire.applied, [event.effect]);
        assert!(
            wire.lockstep_violations.is_empty(),
            "{:?}",
            wire.lockstep_violations
        );
        assert_eq!(wire.printer.printed(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn d11_stop_keeps_a_physical_page_notice_while_status_is_silent_or_lagging() {
    for fault in [Fault::SilentStatus, Fault::LaggingStatus] {
        let counts = Arc::new(Mutex::new(Counts::default()));
        let control = counting(&counts);
        let mut printer = SimulatedPrinter::new("D11", Routine::Paged).with_fault(fault);
        printer.profile.notices_instead_of_status = true;
        printer.hold_after(1, control.clone());
        let wire = scheduled(
            printer,
            vec![Event {
                at: 0xe3,
                skip: 0,
                effect: Effect::Stop,
            }],
            control.clone(),
            counts.clone(),
        );
        let mut session = Session::new(wire);
        session.set_print_control(Some(control));
        let id = session.identify().await.unwrap();
        let rows = Rows::from_mask(
            &PROOFS["D11"],
            crate::printers::named("D11").unwrap().direction,
        );
        let job = Job {
            rows: &rows,
            copies: 3,
            density: Density::for_model(2, "D11").unwrap(),
            label_type: 1,
            head_dots: id.reported_head.unwrap().into(),
            fast: false,
        };
        let error = session.print(&id, &job).await.unwrap_err();
        let wire = session.into_wire();
        assert!(error.dispatched);
        assert!(
            wire.printer.cancelled && wire.printer.ended,
            "{fault:?}: {error:?}"
        );
        assert_eq!(wire.printer.printed(), 1);
        assert_eq!(counts.lock().unwrap().published, 1);
        assert_eq!(
            wire.printer
                .log
                .iter()
                .filter(|f| matches!(f.op, 0xda | 0xf3))
                .map(|f| f.op)
                .collect::<Vec<_>>(),
            [0xda, 0xf3]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn contradictory_density_and_stock_replies_stop_before_image_data() {
    for at in [0x21, 0x23] {
        for adverse_first in [false, true] {
            let event = Event {
                at,
                skip: 0,
                effect: Effect::OppositeDecision(adverse_first),
            };
            let (wire, result) = exercise("M3", Routine::WholeImage, vec![event], false).await;
            assert!(!result.unwrap_err().dispatched);
            assert_eq!(wire.applied, [event.effect]);
            assert_eq!(wire.image_writes, 0);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_unsolicited_copy_of_a_rejection_during_retransmission_cannot_grant_another_write() {
    for (name, routine) in ROUTINES {
        let event = Event {
            at: CHECK,
            skip: 0,
            effect: Effect::Across(IMAGE, None),
        };
        let (wire, result) = exercise(name, routine, vec![event], true).await;
        assert_eq!(wire.applied, [event.effect]);
        assert!(wire.held.is_empty());
        assert_eq!(wire.printer.rejected.len(), 1);
        assert_eq!(
            wire.printer
                .log
                .iter()
                .filter(
                    |frame| matches!(frame.op, IMAGE | 0x83..=0x85) && frame.u16_at(0) == Some(0)
                )
                .count(),
            2,
            "{name}: {result:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_prior_jobs_count_beside_a_jammed_successors_zero_never_reaches_the_ledger() {
    for first in [true, false] {
        for (name, routine) in ROUTINES {
            pair(name, routine, JamWithPriorCount(first), true, None).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_identical_same_strip_receipt_in_the_query_slot_cannot_be_distinguished() {
    for (receipt_delay, answer_delay) in [(700, 450), (700, 200)] {
        let events = vec![
            Event {
                at: IMAGE,
                skip: 0,
                effect: Effect::DelayedReceipt(receipt_delay),
            },
            Event {
                at: CHECK,
                skip: 0,
                effect: Effect::Delay(answer_delay),
            },
        ];
        let (wire, result) = exercise("M3", Routine::WholeImage, events, false).await;
        result.unwrap();
        assert_eq!(wire.unsolicited, 1);
        assert_eq!(wire.printer.printed(), 2);
        // Only the receiver knows which matching 88 was solicited. In both cases
        // it accepted strip zero once and independently verified the complete dots.
        assert_eq!(
            wire.lockstep_violations,
            if answer_delay == 450 {
                vec![(CHECK, IMAGE)]
            } else {
                vec![]
            }
        );
        assert_eq!(
            wire.printer
                .log
                .iter()
                .filter(|f| f.op == CHECK)
                .map(|f| f.u16_at(0).unwrap())
                .collect::<Vec<_>>(),
            [0, 1]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_isolated_previous_status_cannot_credit_a_jammed_numbered_successor() {
    for genuine_zero_delayed in [false, true] {
        pair(
            "M3",
            Routine::WholeImage,
            JamWithIsolatedCount(genuine_zero_delayed),
            true,
            None,
        )
        .await;
    }
}

async fn late_notice_after_busy(delay: u16) {
    let event = Event {
        at: 0xe3,
        skip: 0,
        effect: Effect::BusyThenNotice(delay),
    };
    let (wire, result) = exercise("D11", Routine::Paged, vec![event], false).await;
    result.unwrap();
    assert_eq!(wire.applied, [event.effect, event.effect]);
    assert!(!wire.printer.cancelled && wire.held.is_empty());
    assert!(wire.lockstep_violations.is_empty());
}

async fn lower_solicited_room(delay: u16) {
    let event = Event {
        at: 0xa3,
        skip: 0,
        effect: Effect::PushedRoom(delay),
    };
    let (wire, result) = exercise("M3", Routine::WholeImage, vec![event], false).await;
    result.unwrap();
    assert_eq!(wire.applied, [event.effect]);
    let requests: Vec<_> = wire.printer.log.iter().map(|f| f.op).collect();
    let before_image = requests.iter().position(|op| *op == IMAGE).unwrap();
    assert!(
        requests[..before_image]
            .iter()
            .filter(|op| **op == 0xa3)
            .count()
            >= 2
    );
    assert!(wire.lockstep_violations.is_empty());
}

async fn crossing_query(delay: u16) {
    let effect = Effect::EarlierStripDuringQuery(delay);
    let (wire, result) = exercise(
        "M3",
        Routine::WholeImage,
        vec![Event {
            at: CHECK,
            skip: 1,
            effect,
        }],
        false,
    )
    .await;
    result.unwrap();
    assert_eq!(wire.applied, [effect]);
    assert!(
        wire.lockstep_violations.is_empty(),
        "{:?}",
        wire.lockstep_violations
    );
}

#[tokio::test(start_paused = true)]
async fn a_strip_receipt_crosses_a_query_without_releasing_the_next_strip() {
    crossing_query(450).await;
}

#[tokio::test(start_paused = true)]
async fn a_pushed_high_room_reading_waits_for_the_lower_solicited_reading() {
    lower_solicited_room(50).await;
}

#[tokio::test(start_paused = true)]
async fn a_lone_stale_count_cannot_settle_the_second_jammed_label() {
    pair("D11", Routine::Paged, JamWithPageNotice, true, None).await;
    pair("M3", Routine::WholeImage, JamWithFaultCount, true, None).await;
}

#[tokio::test(start_paused = true)]
async fn a_refused_post_cancel_status_is_received_before_the_owned_job_closes() {
    let events = vec![
        Event {
            at: 1,
            skip: 0,
            effect: Effect::Stop,
        },
        Event {
            at: 0xa3,
            skip: 0,
            effect: Effect::Busy,
        },
    ];
    let (wire, result) = exercise("D11", Routine::Paged, events, false).await;
    let failure = result.unwrap_err();
    assert_eq!(failure.error, crate::niimbot::Error::Stopped);
    assert_eq!(failure.cleanup, Some(crate::niimbot::Error::Busy));
    let trace: Vec<_> = wire
        .printer
        .log
        .iter()
        .map(|f| f.op)
        .skip_while(|op| *op != 0xda)
        .collect();
    assert_eq!(trace, [0xda, 0xa3, 0xf3]);
    assert!(wire.printer.ended && wire.printer.cancelled);
    assert_eq!(wire.counts.lock().unwrap().published, 0);
}
