//! Monochrome raster strips for the whole-image compression routine.
use super::Error;
use crate::units::{MAX_DOTS, MAX_MASK_SIDE};

/// A strip cannot exceed a complete approved mask, including a partial byte per row.
pub const MAX_RAW: usize = (MAX_DOTS as usize).div_ceil(8) + MAX_MASK_SIDE as usize;
/// Largest encoded strip the bounded compressor can return.
pub const MAX_ENCODED: usize = lzokay::compress::compress_worst_size(MAX_RAW);

pub(super) const STRIP_OVERHEAD: u32 = 12;

/// The vendor subtracts twelve from key 35 *before compression* and fits whole rows
/// into what remains. The row cache independently limits the strip height.
pub fn rows_per_block(limit: u32, stride: usize, cache: u16) -> Result<usize, Error> {
    let raw = usize::try_from(limit.saturating_sub(STRIP_OVERHEAD))
        .map_err(|_| Error::Job(crate::diag!("printer.protocol.buffer_range").into()))?;
    let rows = raw
        .min(MAX_RAW)
        .checked_div(stride)
        .ok_or_else(|| Error::Job(crate::diag!("printer.protocol.row_empty").into()))?
        .min(usize::from(cache));
    if rows == 0 {
        return Err(Error::Job(crate::diag!(
            "printer.protocol.strip_fit",
            limit = limit,
            cache = cache,
            stride = stride
        )));
    }
    Ok(rows)
}

/// Compress one strip of complete, MSB-first raster rows as a raw LZO1X stream.
pub fn compress(raw: &[u8]) -> Result<Vec<u8>, Error> {
    if raw.len() > MAX_RAW {
        return Err(Error::Job(
            crate::diag!("printer.protocol.strip_limit").into(),
        ));
    }
    if raw.is_empty() {
        // lzokay 2.0.1 prefixes an empty literal run; an empty LZO1X stream is just EOF.
        return Ok(vec![0x11, 0, 0]);
    }
    lzokay::compress::compress(raw)
        .map_err(|e| Error::Job(crate::diag!("printer.protocol.compression", error = e)))
}

/// Decode exactly the announced number of raster bytes into a bounded buffer.
pub fn decompress(bytes: &[u8], expected: usize) -> Result<Vec<u8>, Error> {
    if expected > MAX_RAW || bytes.len() > MAX_ENCODED {
        return Err(Error::Job(
            crate::diag!("printer.protocol.compressed_limit").into(),
        ));
    }
    let mut raw = vec![0; expected];
    let actual = lzokay::decompress::decompress(bytes, &mut raw)
        .map_err(|_| Error::Garbled(crate::diag!("printer.protocol.step.compressed_strip")))?;
    if actual != expected {
        return Err(Error::Garbled(crate::diag!(
            "printer.protocol.step.strip_length"
        )));
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn check_stream(raw: &[u8]) {
        let encoded = compress(raw).unwrap();
        assert_eq!(decompress(&encoded, raw.len()).unwrap(), raw);
        let mut independent = vec![0; raw.len()];
        assert_eq!(
            lzo::decompress_into(&encoded, &mut independent),
            Ok(raw.len())
        );
        assert_eq!(independent, raw);
    }

    #[test]
    fn limits_apply_to_padded_uncompressed_rows_and_the_reported_cache() {
        assert_eq!(rows_per_block(4096, 59, 20_000), Ok(69));
        assert_eq!(rows_per_block(4096, 59, 31), Ok(31));
        assert!(rows_per_block(0, 59, 20_000).is_err());
        for args in [(12, 1, 1), (0, 0, 1), (30, 19, 1), (4096, 59, 0)] {
            assert!(rows_per_block(args.0, args.1, args.2).is_err());
        }
        assert!(decompress(&[0x11, 0, 0], MAX_RAW + 1).is_err());
        assert!(compress(&vec![0; MAX_RAW + 1]).is_err());
    }

    #[test]
    fn known_streams_include_a_back_reference_and_the_empty_terminator() {
        // One literal A, then a three-byte copy at distance one, then EOF.
        assert_eq!(
            decompress(&[0x12, b'A', 0x40, 0, 0x11, 0, 0], 4).unwrap(),
            b"AAAA"
        );
        assert_eq!(compress(&[]).unwrap(), [0x11, 0, 0]);
        for len in [0, 1, 4083, 4084, 4085] {
            for pattern in [&[0u8][..], &[255], &[0xaa, 0x55]] {
                check_stream(
                    &pattern
                        .iter()
                        .copied()
                        .cycle()
                        .take(len)
                        .collect::<Vec<_>>(),
                );
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(28))]

        #[test]
        fn independent_decoder_recovers_random_and_periodic_bytes(
            raw in prop::collection::vec(any::<u8>(), 0..8193),
            motif in prop::collection::vec(any::<u8>(), 1..33),
            len in 0usize..8193,
        ) {
            check_stream(&raw);
            check_stream(&motif.into_iter().cycle().take(len).collect::<Vec<_>>());
        }

        #[test]
        fn a_short_stream_bad_terminator_and_wrong_output_length_are_rejected(
            raw in prop::collection::vec(any::<u8>(), 1..2049),
            split in any::<usize>(),
        ) {
            let mut encoded = compress(&raw).unwrap();
            let short = &encoded[..split % encoded.len()];
            prop_assert!(decompress(short, raw.len()).is_err());
            prop_assert!(decompress(&encoded, raw.len() - 1).is_err());
            prop_assert!(decompress(&encoded, raw.len() + 1).is_err());
            // Raise the final back-reference distance above the available history.
            *encoded.last_mut().unwrap() = 0xff;
            prop_assert!(decompress(&encoded, raw.len()).is_err());
        }

        #[test]
        fn arbitrary_streams_cannot_expand_beyond_the_expected_slice(
            bytes in prop::collection::vec(any::<u8>(), 0..1025),
            size in 0usize..512,
        ) {
            if let Ok(raw) = decompress(&bytes, size) {
                prop_assert_eq!(raw.len(), size);
            }
        }
    }
}
