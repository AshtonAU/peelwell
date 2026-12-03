use crate::{Mask, Media, device::Job, printers::Direction};

const SET_MEDIA: [u8; 2] = [0x1f, 0x11];
const TAPE_DENSITY: [u8; 3] = [0x1f, 0x11, 0x02];
const TAPE_PADDING: [u8; 3] = [0x1f, 0x11, 0x24];
const INITIALIZE: [u8; 2] = [0x1b, 0x40];
const LABEL_DENSITY: [u8; 3] = [0x1b, 0x4e, 0x04];
const LABEL_SPEED: [u8; 4] = [0x1b, 0x4e, 0x0d, 5];
const RASTER_NORMAL: [u8; 4] = [0x1d, 0x76, 0x30, 0];
const FEED_TAPE: [u8; 3] = [0x1b, 0x64, 0x17];
const FINISH_LABEL: [u8; 8] = [0x1f, 0xf0, 5, 0, 0x1f, 0xf0, 3, 0];

pub(super) fn page(job: &Job, image: &Mask) -> Result<Vec<u8>, String> {
    let media = match job.media {
        Media::Gap => 0x0a,
        Media::Continuous => 0x0b,
        Media::BlackMark => 0x26,
        Media::Transparent => return Err("Transparent stock is unsupported.".into()),
    };
    let mut out = SET_MEDIA.to_vec();
    out.push(media);
    let tape = job.model.direction == Direction::Left;
    if tape {
        out.extend(TAPE_DENSITY);
        out.push(job.density);
        if job.media == Media::Gap {
            let pad = (job.model.head_dots / 8)
                .checked_sub(job.mask.height.div_ceil(8))
                .and_then(|n| u8::try_from(n).ok())
                .ok_or("Tape padding exceeds the printhead.")?;
            out.extend(TAPE_PADDING);
            out.push(pad);
        }
        out.extend(INITIALIZE);
    } else {
        out.extend(LABEL_DENSITY);
        out.push(job.density);
        out.extend(LABEL_SPEED);
    }
    out.extend(RASTER_NORMAL);
    out.extend(
        u16::try_from(image.width.div_ceil(8))
            .map_err(|_| "Image exceeds the printer width limit.")?
            .to_le_bytes(),
    );
    out.extend(
        u16::try_from(image.height)
            .map_err(|_| "Image exceeds the printer height limit.")?
            .to_le_bytes(),
    );
    out.extend(&image.bits);
    if tape {
        if job.media == Media::Continuous {
            out.extend(FEED_TAPE);
        }
    } else {
        out.extend(FINISH_LABEL);
    }
    Ok(out)
}
