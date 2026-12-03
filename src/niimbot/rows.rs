//! A proof as the printhead sees it, and the row frames that carry it.
//!
//! A row is one line of dots across the printhead, sent in feed order. Dots are packed most
//! significant bit first, 1 for ink, and a row is padded with white to whole bytes.
use super::frame::{Frame, MAX_PAYLOAD};
use crate::Mask;
use crate::printers::Direction;

/// Identical rows sent as one frame: the count is a single byte.
const LONGEST_RUN: u8 = u8::MAX;

/// The image in printhead order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rows {
    /// Logical dots across the printhead, excluding the last byte’s white padding.
    pub width: u32,
    pub rows: Vec<Vec<u8>>,
}

impl Rows {
    /// Turns a label proof so its rows run across the printhead, as `direction` says.
    ///
    /// The quarter turns follow the vendor's rotation: turning clockwise, printer row `r` is
    /// proof column `r` read from the bottom up; turning anticlockwise, printer row `r` is
    /// proof column `width - 1 - r` read from the top down. Unverified: that the catalogue's
    /// rotation is clockwise is inferred from the field and the label sizes.
    ///
    /// A proof narrower than the printhead is sent at its own width, as both SDKs do, and the
    /// printer places it. Unverified on hardware against padding it to the head.
    pub fn from_mask(mask: &Mask, direction: Direction) -> Rows {
        let (across, along) = match direction {
            Direction::Top => (mask.width, mask.height),
            Direction::Left | Direction::Right => (mask.height, mask.width),
        };
        let row_bytes = across.div_ceil(8) as usize;
        let mut rows = vec![vec![0u8; row_bytes]; along as usize];
        for (r, row) in (0..along).zip(&mut rows) {
            for c in 0..across {
                let (x, y) = direction.source_dot(mask, c, r);
                if mask.ink(x, y) {
                    row[(c / 8) as usize] |= 0x80 >> (c % 8);
                }
            }
        }
        Rows {
            width: across,
            rows,
        }
    }

    /// The virtual paper view includes the final byte’s white padding. Page size uses the logical width.
    pub fn padded_width(&self) -> u32 {
        self.width.div_ceil(8).saturating_mul(8)
    }

    /// The padded rows as a mask whose width runs across the printhead.
    pub fn to_mask(&self, dpi: u16) -> Mask {
        Mask {
            dpi,
            width: self.padded_width(),
            height: u32::try_from(self.rows.len()).expect("row count fits label dimensions"),
            bits: self.rows.concat(),
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The frames for rows `start..end`: runs of identical rows sent once, blank runs as
    /// blank-row frames, and each inked run in whichever of the dot-list and bitmap forms is
    /// shorter. Ink counts are taken against `head_dots`, the physical printhead width.
    pub fn frames(&self, start: usize, end: usize, head_dots: u32) -> Vec<RowFrame> {
        let end = end.min(self.rows.len());
        let mut out = Vec::new();
        let mut at = start;
        while at < end {
            let row = &self.rows[at];
            let mut count = 1;
            while count < LONGEST_RUN
                && at + usize::from(count) < end
                && self.rows[at + usize::from(count)] == *row
            {
                count += 1;
            }
            out.push(RowFrame::encode(
                u16::try_from(at).expect("validated printer row index"),
                count,
                row,
                head_dots,
            ));
            at += usize::from(count);
        }
        out
    }
}

/// How a run of rows is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// `0x84`: white rows.
    Blank,
    /// `0x83`: the positions of the inked dots.
    Dots,
    /// `0x85`: the packed row.
    Bitmap,
}

/// One frame of row data: `count` identical rows starting at row `first`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowFrame {
    pub first: u16,
    pub count: u8,
    pub kind: RowKind,
    /// Ink per third of the printhead, for one row of the run.
    pub ink: [u8; 3],
    /// Dot positions for [`RowKind::Dots`], packed bytes for [`RowKind::Bitmap`].
    body: Vec<u8>,
}

impl RowFrame {
    fn encode(first: u16, count: u8, row: &[u8], head_dots: u32) -> RowFrame {
        let dots: Vec<u16> = row
            .iter()
            .zip(0u16..)
            .flat_map(|(&byte, i)| {
                (0..8u16)
                    .filter(move |bit| byte & (0x80 >> bit) != 0)
                    .map(move |bit| i * 8 + bit)
            })
            .collect();
        if dots.is_empty() {
            return RowFrame {
                first,
                count,
                kind: RowKind::Blank,
                ink: [0; 3],
                body: Vec::new(),
            };
        }
        let ink = ink_by_third(&dots, head_dots);
        // The dot list wins only while it's no longer than the bitmap and fits a frame.
        let listed = 2 * dots.len();
        if listed <= row.len() && 6 + listed <= MAX_PAYLOAD {
            RowFrame {
                first,
                count,
                kind: RowKind::Dots,
                ink,
                body: dots.iter().flat_map(|d| d.to_be_bytes()).collect(),
            }
        } else {
            RowFrame {
                first,
                count,
                kind: RowKind::Bitmap,
                ink,
                body: row.to_vec(),
            }
        }
    }

    pub fn frame(&self) -> Frame {
        let [hi, lo] = self.first.to_be_bytes();
        match self.kind {
            RowKind::Blank => Frame::new(0x84, vec![hi, lo, self.count]),
            RowKind::Dots | RowKind::Bitmap => {
                let op = if self.kind == RowKind::Dots {
                    0x83
                } else {
                    0x85
                };
                let mut data = vec![hi, lo, self.ink[0], self.ink[1], self.ink[2], self.count];
                data.extend_from_slice(&self.body);
                Frame::new(op, data)
            }
        }
    }

    /// The last row this frame covers.
    #[cfg(test)]
    pub fn last(&self) -> u16 {
        self.first + u16::from(self.count) - 1
    }

    #[cfg(test)]
    pub fn sample(kind: RowKind) -> RowFrame {
        let row: &[u8] = match kind {
            RowKind::Blank => &[0; 12],
            RowKind::Dots => &[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01],
            RowKind::Bitmap => &[0xFF; 12],
        };
        RowFrame::encode(0, 1, row, 96)
    }
}

/// Inked dots in each third of the printhead. The thirds are cut by byte position against a
/// third of the head's byte width taken as a real number, as the Bluetooth SDK does; for heads
/// a multiple of 24 dots wide that is the same as cutting by dot position. A third holding
/// more than 255 dots (possible only on heads over 765 dots) reports 255; unverified, since
/// neither SDK caps it.
pub fn ink_by_third(dots: &[u16], head_dots: u32) -> [u8; 3] {
    let head_bytes = head_dots.div_ceil(8).max(1);
    let mut counts = [0u32; 3];
    for &dot in dots {
        let byte = u32::from(dot) / 8;
        let third = if 3 * byte < head_bytes {
            0
        } else if 3 * byte < 2 * head_bytes {
            1
        } else {
            2
        };
        counts[third] += 1;
    }
    counts.map(|n| u8::try_from(n).unwrap_or(u8::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(width: u32, height: u32, dots: &[(u32, u32)]) -> Mask {
        let mut m = Mask::blank(width, height);
        for &(x, y) in dots {
            m.set(x as i32, y as i32, true);
        }
        m
    }

    #[test]
    fn the_worked_row_frames_match_the_specification() {
        let mut row = vec![0u8; 12];
        row[0] = 0x80;
        row[11] = 0x01;
        let f = RowFrame::encode(5, 1, &row, 96).frame().encode();
        assert_eq!(
            f,
            [
                0x55, 0x55, 0x83, 0x0A, 0, 5, 1, 0, 1, 1, 0, 0, 0, 0x5F, 0xD2, 0xAA, 0xAA
            ]
        );
        let mut row = vec![0u8; 12];
        row[0] = 0xFF;
        row[1] = 0x01;
        let f = RowFrame::encode(7, 1, &row, 96).frame().encode();
        let mut want = vec![0x55, 0x55, 0x85, 0x12, 0, 7, 9, 0, 0, 1, 0xFF, 0x01];
        want.extend([0; 10]);
        want.extend([0x66, 0xAA, 0xAA]);
        assert_eq!(f, want);
        let blank = RowFrame::encode(0, 10, &[0; 12], 96).frame().encode();
        assert_eq!(
            blank,
            [0x55, 0x55, 0x84, 0x03, 0, 0, 0x0A, 0x8D, 0xAA, 0xAA]
        );
    }

    #[test]
    fn ink_is_counted_against_the_printhead_not_the_image() {
        // On a 96-dot head the first third ends at dot 32, whatever the image's width.
        assert_eq!(ink_by_third(&[0, 31, 39], 96), [2, 1, 0]);
        // The same dots on a 48-dot head reach the second and third parts.
        assert_eq!(ink_by_third(&[0, 31, 39], 48), [1, 1, 1]);
        // 864 dots: 108 bytes, thirds at bytes 36 and 72.
        assert_eq!(ink_by_third(&[287, 288, 575, 576], 864), [1, 2, 1]);
        // 142 dots is 18 bytes, a third of which is 6.
        assert_eq!(ink_by_third(&[47, 48, 95, 96], 142), [1, 2, 1]);
        // An overfull third saturates.
        let crowded: Vec<u16> = (0..288).collect();
        assert_eq!(ink_by_third(&crowded, 864), [255, 0, 0]);
    }

    #[test]
    fn runs_stop_at_255_rows_and_at_the_batch_edge() {
        let rows = Rows {
            width: 8,
            rows: vec![vec![0x80]; 600],
        };
        let frames = rows.frames(0, 600, 8);
        let counts: Vec<u8> = frames.iter().map(|f| f.count).collect();
        assert_eq!(counts, [255, 255, 90]);
        let batch = rows.frames(200, 400, 8);
        assert_eq!(batch[0].first, 200);
        assert_eq!(batch.last().unwrap().last(), 399);
    }

    #[test]
    fn the_shorter_encoding_wins() {
        // 12-byte rows: up to six dots fit the list form.
        let six: Vec<u8> = vec![0xFC, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(RowFrame::encode(0, 1, &six, 96).kind, RowKind::Dots);
        let seven: Vec<u8> = vec![0xFE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(RowFrame::encode(0, 1, &seven, 96).kind, RowKind::Bitmap);
        // A wide head never builds a list frame past 255 bytes.
        let mut wide = vec![0u8; 160];
        for b in wide.iter_mut().take(130) {
            *b = 0x80;
        }
        let f = RowFrame::encode(0, 1, &wide, 1280);
        assert_eq!(f.kind, RowKind::Bitmap);
        assert!(f.frame().data.len() <= MAX_PAYLOAD);
    }

    #[test]
    fn quarter_turns_follow_the_vendor_rotation() {
        // A 4 × 2 proof with ink at its top-left (0,0) and bottom-right (3,1).
        let m = mask(4, 2, &[(0, 0), (3, 1)]);
        let top = Rows::from_mask(&m, Direction::Top);
        assert_eq!(top.width, 4);
        assert_eq!(top.padded_width(), 8);
        assert_eq!(top.rows, vec![vec![0x80], vec![0x10]]);
        // Clockwise: row r is column r from the bottom up.
        let left = Rows::from_mask(&m, Direction::Left);
        assert_eq!(left.rows, vec![vec![0x40], vec![0], vec![0], vec![0x80]]);
        // Anticlockwise: row r is column width-1-r from the top down.
        let right = Rows::from_mask(&m, Direction::Right);
        assert_eq!(right.rows, vec![vec![0x40], vec![0], vec![0], vec![0x80]]);
        let m = mask(4, 2, &[(0, 1)]);
        assert_eq!(Rows::from_mask(&m, Direction::Left).rows[0], vec![0x80]);
        assert_eq!(Rows::from_mask(&m, Direction::Right).rows[3], vec![0x40]);
        // Back to a mask, the padding stays white.
        let back = top.to_mask(203);
        assert_eq!((back.width, back.height), (8, 2));
        assert!(back.ink(0, 0) && back.ink(3, 1) && !back.ink(7, 1));
    }
}
