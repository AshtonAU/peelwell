//! Identification and the print routine. Each copy is sent once, after the printer has
//! identified itself and reported itself ready again, and only its own completion counts it.
use std::time::{Duration, Instant};

pub use super::reply::Status;
use super::{catalog, escpos, image, reply::Frames, tspl};
use crate::{
    Mask,
    device::{Job, LinkError, PrintFailure, Problem},
    link::Wire,
    numbering::FrozenDate,
    printers::{Model, Tier},
};

// A query and its expected notification kind. The opcodes differ for lid,
// temperature, paper, media and battery.
const STATUS_QUERIES: [(u8, u8); 7] = [
    (0x09, 8),    // serial number
    (0x07, 7),    // firmware
    (0x12, 5),    // lid
    (0x13, 3),    // temperature
    (0x11, 6),    // paper
    (0x19, 0x0c), // media type
    (0x08, 4),    // battery
];

const QUERY_WAIT: Duration = Duration::from_secs(3);
const PAGE_WAIT: Duration = Duration::from_secs(60);

async fn send(wire: &mut impl Wire, bytes: &[u8]) -> Result<(), LinkError> {
    crate::print_log::frame("TX", bytes, false);
    wire.send(bytes).await.map_err(LinkError::from)
}

async fn receive(wire: &mut impl Wire, until: Instant) -> Result<Vec<u8>, LinkError> {
    let left = until.saturating_duration_since(Instant::now());
    if !left.is_zero()
        && let Some(bytes) = wire.recv(left).await?
        && !bytes.is_empty()
    {
        crate::print_log::frame("RX", &bytes, false);
        return Ok(bytes);
    }
    Err(LinkError::new(
        Problem::Timeout,
        "The printer did not confirm its status in time.",
    ))
}

async fn expect_frame(
    wire: &mut impl Wire,
    frames: &mut Frames,
    status: &mut Status,
    kind: u8,
    wait: Duration,
) -> Result<(), LinkError> {
    let until = Instant::now() + wait;
    loop {
        let bytes = receive(wire, until).await?;
        if frames.receive(&bytes, status)?.contains(&kind) {
            return Ok(());
        }
    }
}

async fn text_query(wire: &mut impl Wire, command: &str) -> Result<String, LinkError> {
    let key = format!("SSS{command}");
    send(wire, format!("{key}\r\n").as_bytes()).await?;
    let until = Instant::now() + QUERY_WAIT;
    let mut line = Vec::new();
    while line.len() <= 256 {
        line.extend(receive(wire, until).await?);
        if let Some(reply) = line.strip_suffix(b"\r\n") {
            let value = std::str::from_utf8(reply)
                .ok()
                .and_then(|text| text.strip_prefix(&key))
                .and_then(|text| text.strip_prefix(':'))
                .filter(|s| {
                    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_graphic())
                })
                .ok_or("Invalid shipping printer reply.")?;
            return Ok(value.into());
        }
    }
    Err("The shipping printer sent an oversized reply.".into())
}

pub async fn identify(wire: &mut impl Wire, expected: Model) -> Result<Status, LinkError> {
    if expected.tier != Tier::Experimental || !catalog::MODELS.contains(&expected) {
        return Err("This printer has no experimental print routine.".into());
    }
    let status = if expected.shipping() {
        let serial = text_query(wire, "GETSN").await?;
        let fw = text_query(wire, "GETVERSION").await?;
        let lid = text_query(wire, "GETCAP").await?;
        let paper = text_query(wire, "GETPAPER").await?;
        let temp = text_query(wire, "GETTEMP").await?;
        let closed = match lid.as_str() {
            "CLOSE" | "CLOSED" => true,
            "OPEN" => false,
            _ => return Err("The shipping printer did not confirm its lid state.".into()),
        };
        let loaded = match paper.as_str() {
            "YES" => true,
            "NO" => false,
            _ => return Err("The shipping printer did not confirm paper presence.".into()),
        };
        let cool = match temp.as_str() {
            "NORMAL" => true,
            "ALARM" => false,
            _ => return Err("The shipping printer did not confirm its temperature.".into()),
        };
        Status::tspl(fw, serial, closed, loaded, cool)
    } else {
        let mut frames = Frames::default();
        let mut status = Status::default();
        for (query, kind) in STATUS_QUERIES {
            send(wire, &[0x1f, 0x11, query]).await?;
            expect_frame(wire, &mut frames, &mut status, kind, QUERY_WAIT).await?;
        }
        status
    };
    if status.serial.as_deref().and_then(catalog::from_serial) != Some(expected) {
        return Err(format!(
            "The live serial does not identify the selected Phomemo {}.",
            expected.name
        )
        .into());
    }
    status.ready()?;
    Ok(status)
}

async fn wait_shipping_page(wire: &mut impl Wire) -> Result<(), LinkError> {
    let until = Instant::now() + PAGE_WAIT;
    let mut printing = false;
    while Instant::now() < until {
        match text_query(wire, "GETPRINTING").await?.as_str() {
            "DOING" => printing = true,
            "DONE" if printing => return Ok(()),
            "DONE" => {}
            "PAUSE" => return Err("The shipping printer paused the job.".into()),
            _ => return Err("The shipping printer returned an unknown print state.".into()),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(LinkError::new(
        Problem::Timeout,
        "The shipping printer did not confirm this page.",
    ))
}

/// Prints `job.copies` copies, or one copy of each of `numbered`'s prepared labels.
pub async fn print(
    wire: &mut impl Wire,
    connected: Model,
    job: &Job<'_>,
    numbered: Option<&[Mask]>,
    date: Option<&FrozenDate>,
) -> Result<Status, PrintFailure> {
    print_on(
        wire,
        connected,
        job,
        numbered,
        date,
        crate::device::local_day,
    )
    .await
}

async fn print_on(
    wire: &mut impl Wire,
    connected: Model,
    job: &Job<'_>,
    numbered: Option<&[Mask]>,
    date: Option<&FrozenDate>,
    today: impl Fn() -> chrono::NaiveDate,
) -> Result<Status, PrintFailure> {
    let mut started = false;
    let mut confirmed = 0;
    let result = async {
        if connected != job.model {
            return Err("The selected printer differs from the approved printer.".into());
        }
        if numbered.is_some_and(|masks| masks.len() != job.copies as usize) {
            return Err("The number of prepared labels differs from the approved run.".into());
        }
        let shipping = connected.shipping();
        let page_for = |mask: &Mask| -> Result<Vec<u8>, String> {
            let page_job = Job {
                mask,
                copies: 1,
                ..*job
            };
            let dots = image(&page_job)?;
            if shipping {
                tspl::page(&page_job, &dots)
            } else {
                escpos::page(&page_job, &dots)
            }
        };
        let fixed = match numbered {
            Some(_) => None,
            None => Some(page_for(job.mask)?),
        };
        let mut last = None;
        for index in 0..job.copies as usize {
            let prepared;
            let page = match (&fixed, numbered) {
                (Some(page), _) => page,
                (None, Some(masks)) => {
                    prepared = page_for(&masks[index])?;
                    &prepared
                }
                (None, None) => return Err("The run has no page to send.".into()),
            };
            let mut status = identify(wire, connected).await?;
            crate::print_log::firmware(status.firmware.as_deref());
            if status.media.is_some_and(|m| m != job.media) {
                return Err("The loaded media type differs from the approval.".into());
            }
            if shipping && text_query(wire, "GETPRINTING").await? != "DONE" {
                return Err("The shipping printer is busy.".into());
            }
            // Unsolicited data queued before the first page byte cannot confirm this copy.
            if wire.recv(Duration::from_millis(2)).await?.is_some() {
                return Err("Unexpected pending printer status before the page.".into());
            }
            crate::device::check_page_date(date, &today)?;
            started = true;
            crate::print_log::frame("TX", page, true);
            let replies = if shipping {
                crate::link::PageStatus::Silent
            } else {
                crate::link::PageStatus::Framed
            };
            wire.send_page(page, replies).await?;
            if shipping {
                wait_shipping_page(wire).await?;
            } else {
                expect_frame(wire, &mut Frames::default(), &mut status, 0x0f, PAGE_WAIT).await?;
            }
            confirmed += 1;
            last = Some(status);
        }
        last.ok_or_else(|| "Choose at least one copy.".into())
    }
    .await;
    result.map_err(|error: LinkError| PrintFailure {
        problem: if started && error.problem == Problem::Failed {
            Problem::Interrupted
        } else {
            error.problem
        },
        detail: if confirmed > 0 {
            format!(
                "{error} The printer confirmed {confirmed} of {} copies before the interruption.",
                job.copies
            )
        } else {
            error.detail
        },
        uncertain: started,
        transfers: None,
        refusal: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Error;
    use std::collections::VecDeque;

    struct Replies {
        chunks: VecDeque<Vec<u8>>,
        sent: Vec<Vec<u8>>,
    }
    impl Replies {
        fn new(chunks: &[&[u8]]) -> Self {
            Self {
                chunks: chunks.iter().map(|c| c.to_vec()).collect(),
                sent: Vec::new(),
            }
        }
    }
    impl Wire for Replies {
        async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
            self.sent.push(bytes.to_vec());
            Ok(())
        }
        async fn recv(&mut self, _: Duration) -> Result<Option<Vec<u8>>, Error> {
            Ok(self.chunks.pop_front())
        }
        async fn close(&mut self) -> Option<String> {
            None
        }
    }

    #[tokio::test]
    async fn a_completion_cannot_hide_a_fragmented_fault_or_truncation() {
        for suffix in [vec![0x99], vec![]] {
            let mut replies = Replies::new(&[&[0x1a, 0x0f, 0x0c, 0x1a, 5], &suffix]);
            assert!(
                expect_frame(
                    &mut replies,
                    &mut Frames::default(),
                    &mut Status::default(),
                    0x0f,
                    PAGE_WAIT
                )
                .await
                .is_err()
            );
        }
    }

    #[tokio::test]
    async fn an_expired_page_is_refused_after_live_preflight() {
        let model = crate::printers::named("PM-241-BT").unwrap();
        let mut mask = Mask::blank(240, 240);
        mask.dpi = model.dpi;
        mask.rect(0, 0, 1, 1, true);
        let job = Job {
            model,
            mask: &mask,
            media: crate::Media::Gap,
            copies: 1,
            density: model.density_default,
            print_mode: Default::default(),
            experimental: true,
            offset: Default::default(),
        };
        let mut wire = Replies::new(&[
            b"SSSGETSN:Q10300000000001\r\n",
            b"SSSGETVERSION:1\r\n",
            b"SSSGETCAP:CLOSED\r\n",
            b"SSSGETPAPER:YES\r\n",
            b"SSSGETTEMP:NORMAL\r\n",
            b"SSSGETPRINTING:DONE\r\n",
        ]);
        let date = FrozenDate {
            stamp: "2026-01-01T23:59:59Z".into(),
            values: Default::default(),
        };
        let checked = std::cell::Cell::new(false);
        let failure = print_on(&mut wire, model, &job, None, Some(&date), || {
            checked.set(true);
            chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()
        })
        .await
        .unwrap_err();
        assert!(checked.get());
        assert!(!failure.uncertain);
        assert_eq!(wire.sent.last().unwrap(), b"SSSGETPRINTING\r\n");
    }

    #[tokio::test]
    async fn idle_alone_never_confirms_a_shipping_page() {
        let mut idle = Replies::new(&[b"SSSGETPRINTING:DONE\r\n", b"SSSGETPRINTING:DONE\r\n"]);
        assert!(wait_shipping_page(&mut idle).await.is_err());
        assert!(idle.sent.iter().all(|m| m == b"SSSGETPRINTING\r\n"));
    }

    #[tokio::test]
    async fn unknown_shipping_states_and_wrong_serial_prefixes_refuse_identification() {
        for (serial, lid, paper, temp) in [
            ("Q103SIM", "OK", "YES", "NORMAL"),
            ("Q103SIM", "CLOSED", "?", "NORMAL"),
            ("Q103SIM", "CLOSED", "YES", "OK"),
            ("Q102SIM", "CLOSED", "YES", "NORMAL"),
        ] {
            let mut replies = Replies::new(&[
                format!("SSSGETSN:{serial}\r\n").as_bytes(),
                b"SSSGETVERSION:1.2\r\n",
                format!("SSSGETCAP:{lid}\r\n").as_bytes(),
                format!("SSSGETPAPER:{paper}\r\n").as_bytes(),
                format!("SSSGETTEMP:{temp}\r\n").as_bytes(),
            ]);
            assert!(
                identify(&mut replies, crate::printers::named("PM-241-BT").unwrap())
                    .await
                    .is_err()
            );
            assert!(replies.sent.iter().all(|m| m.starts_with(b"SSSGET")));
        }
    }
}
