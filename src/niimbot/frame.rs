//! Frames on the wire: `55 55`, opcode, length, payload, XOR check, `AA AA`.
use std::collections::VecDeque;

const HEAD: [u8; 2] = [0x55, 0x55];
const TAIL: [u8; 2] = [0xAA, 0xAA];
/// Header, opcode, length, check and trailer around a payload.
pub const OVERHEAD: usize = 7;
/// The length field is one byte.
pub const MAX_PAYLOAD: usize = 255;
/// Space for one incomplete candidate and the next input window.
const BUFFER_LIMIT: usize = 2 * (MAX_PAYLOAD + OVERHEAD);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub op: u8,
    pub data: Vec<u8>,
}

impl Frame {
    /// A frame for `op` carrying `data`, which the caller keeps within [`MAX_PAYLOAD`].
    pub(crate) fn new(op: u8, data: Vec<u8>) -> Frame {
        debug_assert!(data.len() <= MAX_PAYLOAD, "payload for {op:#04x} too long");
        Frame { op, data }
    }

    /// The opcode, the length and every payload byte, XORed together.
    pub fn check(op: u8, data: &[u8]) -> u8 {
        data.iter()
            .fold(op ^ data.len().to_le_bytes()[0], |acc, b| acc ^ b)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() + OVERHEAD);
        self.encode_into(&mut out).unwrap();
        out
    }

    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), super::Error> {
        let length = u8::try_from(self.data.len())
            .map_err(|_| super::Error::Job(crate::diag!("printer.protocol.frame_limit").into()))?;
        out.extend_from_slice(&HEAD);
        out.push(self.op);
        out.push(length);
        out.extend_from_slice(&self.data);
        out.push(Frame::check(self.op, &self.data));
        out.extend_from_slice(&TAIL);
        Ok(())
    }

    /// The first payload byte, which most replies use for their answer.
    pub fn first(&self) -> Option<u8> {
        self.data.first().copied()
    }

    /// A big-endian 16-bit field at `at`.
    pub fn u16_at(&self, at: usize) -> Option<u16> {
        let bytes = self.data.get(at..at.checked_add(2)?)?;
        let [hi, lo] = bytes else { return None };
        Some(u16::from_be_bytes([*hi, *lo]))
    }
}

/// Rebuilds frames from a byte stream that splits and joins them arbitrarily.
#[derive(Debug)]
pub struct Reassembler {
    pending: VecDeque<u8>,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self {
            pending: VecDeque::with_capacity(BUFFER_LIMIT),
        }
    }
}

impl Reassembler {
    /// Adds received bytes and returns every frame they complete, in order.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Frame> {
        let mut frames = Vec::new();
        // At most one incomplete frame survives a window. Even a very large transport
        // read cannot enlarge the scratch buffer.
        for window in chunk.chunks(MAX_PAYLOAD + OVERHEAD) {
            self.pending.extend(window);
            while let Some(frame) = self.next_frame() {
                frames.push(frame);
            }
        }
        frames
    }

    pub(super) fn at_boundary(&self) -> bool {
        self.pending.is_empty()
    }

    fn next_frame(&mut self) -> Option<Frame> {
        loop {
            let first = *self.pending.front()?;
            if first != HEAD[0] || *self.pending.get(1)? != HEAD[1] {
                self.pending.pop_front();
                continue;
            }
            let frame_len = usize::from(*self.pending.get(3)?).checked_add(OVERHEAD)?;
            if self.pending.len() < frame_len {
                return None;
            }
            match self.candidate() {
                Some(frame) => {
                    self.pending.drain(..frame_len);
                    return Some(frame);
                }
                // Payloads may hold 55 and AA, so a bad candidate only costs one byte.
                None => {
                    self.pending.pop_front();
                }
            }
        }
    }

    /// A complete, intact frame at the front of the received bytes.
    fn candidate(&self) -> Option<Frame> {
        let mut cursor = self.pending.iter();
        if [*cursor.next()?, *cursor.next()?] != HEAD {
            return None;
        }
        let op = *cursor.next()?;
        let len = usize::from(*cursor.next()?);
        let mut end = cursor.clone().skip(len);
        let check = *end.next()?;
        if [*end.next()?, *end.next()?] != TAIL {
            return None;
        }
        let data: Vec<u8> = cursor.take(len).copied().collect();
        (check == Frame::check(op, &data)).then_some(Frame { op, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    #[test]
    fn split_headers_inside_a_damaged_candidate_survive_until_the_boundary() {
        let first = Frame::new(2, vec![1]);
        let last = Frame::new(0xf4, vec![1]);
        for cut in 1..first.encode().len() {
            let mut decoder = Reassembler::default();
            let mut prefix = vec![0x55, 0x55, 0, 1];
            prefix.extend(&first.encode()[..cut]);
            assert!(decoder.push(&prefix).is_empty());
            assert!(!decoder.at_boundary());
            let mut rest = first.encode()[cut..].to_vec();
            rest.extend(last.encode());
            assert_eq!(decoder.push(&rest), [first.clone(), last.clone()]);
            assert!(decoder.at_boundary());
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(40))]

        #[test]
        fn any_partition_preserves_complete_frames(
            fields in prop::collection::vec((any::<u8>(), prop::collection::vec(any::<u8>(), 0..=MAX_PAYLOAD)), 1..7),
            cuts in prop::collection::vec(0usize..2048, 0..40),
        ) {
            let expected: Vec<_> = fields.into_iter().map(|(op,data)| Frame::new(op,data)).collect();
            let stream: Vec<_> = expected.iter().flat_map(Frame::encode).collect();
            let mut ends = cuts;
            ends.push(stream.len());
            ends.sort_unstable();
            let mut decoder = Reassembler::default();
            let mut read = Vec::new();
            let mut start = 0;
            for end in ends {
                let end = end.min(stream.len());
                read.extend(decoder.push(&stream[start..end]));
                start = end;
            }
            prop_assert!(decoder.pending.is_empty());
            prop_assert_eq!(read, expected);
        }

        #[test]
        fn long_noisy_reads_cannot_grow_the_receive_buffer(
            bytes in prop::collection::vec(prop_oneof![Just(0x55), Just(0xaa), any::<u8>()], 0..8193),
            window in 1usize..4097,
        ) {
            let mut decoder = Reassembler::default();
            let initial_capacity = decoder.pending.capacity();
            for chunk in bytes.chunks(window) {
                let frames = decoder.push(chunk);
                prop_assert!(frames.iter().all(|f| f.data.len() <= MAX_PAYLOAD));
                prop_assert!(decoder.pending.len() < MAX_PAYLOAD + OVERHEAD);
                prop_assert_eq!(decoder.pending.capacity(), initial_capacity);
            }
            decoder.push(&[0; MAX_PAYLOAD + OVERHEAD]);
            prop_assert!(decoder.pending.is_empty());
        }
    }

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn frames_encode_as_the_specification_shows() {
        let cases = [
            (0x40, vec![0x08], "55 55 40 01 08 49 AA AA"),
            (0xA5, vec![0x01], "55 55 A5 01 01 A5 AA AA"),
            (0x21, vec![0x03], "55 55 21 01 03 23 AA AA"),
            (
                0x13,
                vec![0x00, 0xF0, 0x00, 0x60],
                "55 55 13 04 00 F0 00 60 87 AA AA",
            ),
            (
                0x86,
                vec![0x00, 0xC7, 0x01],
                "55 55 86 03 00 C7 01 43 AA AA",
            ),
            (0x0C, vec![], "55 55 0C 00 0C AA AA"),
        ];
        for (op, data, bytes) in cases {
            assert_eq!(Frame::new(op, data).encode(), hex(bytes));
        }
    }

    #[test]
    fn split_joined_and_noisy_streams_reassemble() {
        let a = Frame::new(0xB3, vec![0, 1, 0, 0]);
        let b = Frame::new(0xDB, vec![0x01]);
        let c = Frame::new(0x31, vec![0x55, 0xAA, 0xAA]);
        let mut stream = vec![0x00, 0x55, 0x13];
        for f in [&a, &b, &c] {
            stream.extend(f.encode());
        }
        // Every way of cutting the stream in two gives the same frames.
        for cut in 0..stream.len() {
            let mut r = Reassembler::default();
            let mut got = r.push(&stream[..cut]);
            got.extend(r.push(&stream[cut..]));
            assert_eq!(got, vec![a.clone(), b.clone(), c.clone()], "cut at {cut}");
        }
        // Byte by byte, too.
        let mut r = Reassembler::default();
        let got: Vec<Frame> = stream.iter().flat_map(|&x| r.push(&[x])).collect();
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn damage_costs_only_the_damaged_frame() {
        let good = Frame::new(0x02, vec![1]).encode();
        let mut bad_check = Frame::new(0x31, vec![1]).encode();
        bad_check[5] ^= 0xFF;
        let mut bad_tail = Frame::new(0x33, vec![1]).encode();
        bad_tail[6] = 0x00;
        let mut r = Reassembler::default();
        let mut stream = bad_check;
        stream.extend(bad_tail);
        stream.extend(&good);
        assert_eq!(r.push(&stream), vec![Frame::new(0x02, vec![1])]);
    }

    #[test]
    fn a_stray_header_does_not_hold_back_the_frame_after_it() {
        // Until the promised 85 bytes arrive, the B3 could be inside a sound outer frame.
        let mut stream = vec![0x55, 0x55, 0x7F];
        let reply = Frame::new(0xB3, vec![0, 1, 0, 0]);
        stream.extend(reply.encode());
        let mut r = Reassembler::default();
        assert!(r.push(&stream).is_empty());
        assert_eq!(r.push(&[0; 85]), vec![reply.clone()]);
        // Once the false outer frame has failed its footer, every split recovers the B3.
        for cut in 1..stream.len() {
            let mut r = Reassembler::default();
            let mut got = r.push(&stream[..cut]);
            got.extend(r.push(&stream[cut..]));
            got.extend(r.push(&[0; 85]));
            assert_eq!(got, vec![reply.clone()], "cut at {cut}");
        }
    }

    #[test]
    fn nested_and_repeated_frames_are_independent_of_chunking() {
        let outer = Frame::new(0xe4, Frame::new(0x31, vec![1]).encode());
        let bytes = [outer.encode(), outer.encode()].concat();
        for cut in 0..=bytes.len() {
            let mut decoder = Reassembler::default();
            let mut frames = decoder.push(&bytes[..cut]);
            frames.extend(decoder.push(&bytes[cut..]));
            assert_eq!(frames, [outer.clone(), outer.clone()]);
        }
    }

    #[test]
    fn the_buffer_stays_bounded_and_never_panics() {
        let mut r = Reassembler::default();
        let mut seed: u32 = 0x1234_5678;
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = (seed >> 24) as usize % 40;
            let chunk: Vec<u8> = (0..len)
                .map(|i| match (seed >> (i % 24)) & 7 {
                    0 | 1 => 0x55,
                    2 => 0xAA,
                    _ => (seed >> 8) as u8 ^ i as u8,
                })
                .collect();
            r.push(&chunk);
            assert!(r.pending.len() <= BUFFER_LIMIT);
        }
        // A real frame still gets through afterwards.
        let f = Frame::new(0xC2, vec![3]);
        let mut stream = vec![0u8; 600];
        stream.extend(f.encode());
        assert!(r.push(&stream).contains(&f));
    }
}

#[test]
fn an_oversized_payload_leaves_the_output_untouched() {
    let frame = Frame {
        op: 0xc1,
        data: vec![0; MAX_PAYLOAD + 1],
    };
    let mut bytes = vec![1, 2];
    assert!(frame.encode_into(&mut bytes).is_err());
    assert_eq!(bytes, [1, 2]);
}
