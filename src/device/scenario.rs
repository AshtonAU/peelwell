//! Scripted printer behaviour selected for one operation.
use crate::phomemo::simulated::Fault;
use crate::roll::RollStatus;

pub const PROGRESS_LINK: &str = "simulated:progress";
pub const CHANGED_ROLL_LINK: &str = "simulated:changed-roll";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    Ok,
    M3,
    M3Disconnect {
        after_pages: usize,
    },
    AdapterOff,
    ScanHang,
    None,
    WrongModel,
    Untagged,
    CountedUntagged,
    WrongRoll,
    Asleep,
    ShortRoll,
    Flaky,
    NoSpeed,
    PairingChanged,
    OldFirmware,
    Unsupported,
    Hang,
    Progress,
    ChangedRoll,
    Counted,
    /// The first roll runs out a few labels into a run though its tag says it's nearly full,
    /// and a new roll is in the printer when it's checked again.
    RunsOut,
    Interrupted,
    WorkerPanic,
    Brother,
    BrotherInterrupted,
    Phomemo(Fault),
    /// The simulated USB serial printer isn't plugged in.
    UsbUnplugged,
    /// A different printer of the same model is plugged into the simulated USB port.
    UsbReplaced,
}

impl Scenario {
    pub fn configured() -> Option<Result<Self, String>> {
        super::simulation().map(|name| Self::parse(&name.to_string_lossy()))
    }

    fn parse(name: &str) -> Result<Self, String> {
        Ok(match name {
            "1" | "ok" => Self::Ok,
            "m3" => Self::M3,
            "m3-disconnect" => Self::M3Disconnect { after_pages: 0 },
            "m3-disconnect-after-one" => Self::M3Disconnect { after_pages: 1 },
            "adapter-off" => Self::AdapterOff,
            "scan-hang" => Self::ScanHang,
            "none" => Self::None,
            "wrong-model" => Self::WrongModel,
            "untagged" => Self::Untagged,
            "counted-untagged" => Self::CountedUntagged,
            "wrong-roll" => Self::WrongRoll,
            "asleep" => Self::Asleep,
            "short-roll" => Self::ShortRoll,
            "flaky" => Self::Flaky,
            "no-speed" => Self::NoSpeed,
            "pairing-changed" => Self::PairingChanged,
            "old-firmware" => Self::OldFirmware,
            "unsupported" => Self::Unsupported,
            "hang" => Self::Hang,
            "progress" => Self::Progress,
            "changed-roll" => Self::ChangedRoll,
            "counted" => Self::Counted,
            "runs-out" => Self::RunsOut,
            "interrupted" => Self::Interrupted,
            "worker-panic" => Self::WorkerPanic,
            "brother" => Self::Brother,
            "brother-interrupted" => Self::BrotherInterrupted,
            "phomemo" => Self::Phomemo(Fault::None),
            "phomemo-lid" => Self::Phomemo(Fault::Lid),
            "phomemo-lid-after-one" => Self::Phomemo(Fault::LidAfterFirst),
            "phomemo-paper" => Self::Phomemo(Fault::Paper),
            "phomemo-overheat" => Self::Phomemo(Fault::Overheat),
            "phomemo-cancel" => Self::Phomemo(Fault::Cancel),
            "phomemo-timeout" => Self::Phomemo(Fault::Timeout),
            "usb-unplugged" => Self::UsbUnplugged,
            "usb-replaced" => Self::UsbReplaced,
            _ => return Err(t!("workflow.printer.simulated.unknown", value = name)),
        })
    }

    pub fn link(self) -> Option<&'static str> {
        match self {
            Self::M3 => Some("simulated:m3"),
            Self::M3Disconnect { after_pages: 0 } => Some("simulated:m3-disconnect"),
            Self::M3Disconnect { after_pages: 1 } => Some("simulated:m3-disconnect-after-one"),
            Self::Progress => Some(PROGRESS_LINK),
            Self::ChangedRoll => Some(CHANGED_ROLL_LINK),
            _ => None,
        }
    }

    pub fn records_run(self) -> bool {
        matches!(
            self,
            Self::Counted
                | Self::RunsOut
                | Self::ShortRoll
                | Self::CountedUntagged
                | Self::Interrupted
                | Self::PairingChanged
                | Self::WorkerPanic
        )
    }
}

/// The `runs-out` printer's first roll. Its tag says 186 of 200 labels are left, but it
/// physically runs out once the tag's used count reaches [`RUNS_OUT_AT`].
pub const RUNS_OUT_ROLL: [u8; 8] = [1; 8];
/// The roll in the `runs-out` printer when it's checked after the first ran out.
pub const NEW_ROLL: [u8; 8] = [3; 8];
const RUNS_OUT_AT: u16 = 17;

/// What the `runs-out` printer does with a job of `copies` on `roll`: `None` prints every
/// label, as the new roll does. On the first roll it prints what physically remains, then
/// fails as a NIIMBOT printer does when the labels run out: the label it was on is held for
/// the owner to check, and a roll with nothing left feeds nothing.
pub fn run_out(roll: Option<RollStatus>, copies: u32) -> Option<super::PrintFailure> {
    let roll = roll.filter(|r| r.tag == RUNS_OUT_ROLL)?;
    let left = u32::from(RUNS_OUT_AT.saturating_sub(roll.used));
    if copies <= left {
        return None;
    }
    let printed = left > 0;
    let error = crate::niimbot::session::JobError {
        error: crate::niimbot::Error::Printer(crate::niimbot::PrinterFault::NO_PAPER),
        cleanup: None,
        notices: Vec::new(),
        dispatched: printed,
        held: u16::from(printed),
    };
    Some(super::PrintFailure {
        problem: if printed {
            super::Problem::Interrupted
        } else {
            super::Problem::Failed
        },
        detail: if printed {
            crate::diag!("printer.protocol.job_interrupted", failure = error)
        } else {
            crate::diag!("printer.protocol.job_unsent", failure = error)
        },
        uncertain: printed,
        transfers: Some(super::TransferCounts {
            confirmed: left,
            pending: u32::from(printed),
        }),
        refusal: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_roll_runs_out_a_few_labels_in_and_the_new_roll_prints_everything() {
        let first = |used| {
            Some(RollStatus {
                tag: RUNS_OUT_ROLL,
                used,
                total: 200,
            })
        };
        assert_eq!(run_out(first(14), 3), None);
        let failure = run_out(first(14), 10).unwrap();
        assert!(crate::device::names_media_fault(&failure.detail));
        assert!(failure.uncertain);
        assert_eq!(
            failure.transfers,
            Some(crate::device::TransferCounts {
                confirmed: 3,
                pending: 1
            })
        );
        // Nothing left: nothing feeds, and nothing is held.
        let empty = run_out(first(17), 1).unwrap();
        assert!(crate::device::names_media_fault(&empty.detail));
        assert!(!empty.uncertain);
        assert_eq!(empty.transfers, Some(Default::default()));
        let new = Some(RollStatus {
            tag: NEW_ROLL,
            used: 0,
            total: 200,
        });
        assert_eq!(run_out(new, 50), None);
        assert_eq!(run_out(None, 50), None);
    }
    #[test]
    fn a_misspelt_scenario_never_starts_a_run() {
        assert_eq!(
            Scenario::parse("countd"),
            Err(t!("workflow.printer.simulated.unknown", value = "countd"))
        );
        assert!(Scenario::parse("counted").unwrap().records_run());
    }
}
