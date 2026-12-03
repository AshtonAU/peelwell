//! Exercise each reply's payload at its real opcode so random data reaches the parser.
use super::{frame::Frame, reply::*};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    #[test]
    fn arbitrary_information_and_status_payloads_are_bounded(
        data in prop::collection::vec(any::<u8>(), 0..=255),
        level in any::<u8>(),
    ) {
        let at = |op| Frame::new(op, data.clone());
        let transfer = Transfer::parse(&at(0xB5));
        prop_assert_eq!(transfer.is_some(), data.len() >= 6);
        prop_assert_eq!(model_id(&at(0x48)).is_some(), (1..=2).contains(&data.len()));
        prop_assert!(version(&at(0x49)).is_none_or(|v| v.len() <= 7));
        prop_assert!(battery_percent(&at(0x4a), Some(level)).is_none_or(|v| v <= 100));
        prop_assert!(write_size(&at(0xB4)).is_none_or(|v| v > 0));
        prop_assert!(info_block_head(&at(0xde)).is_none_or(|v| data.len() >= 10 && v > 0));

        prop_assert_eq!(LiveState::current(&at(0xd9)).is_some(), data.len() >= 6);
        for (model, min_len) in [(512, 10), (768, 13), (2049, 19), (1025, 20)] {
            prop_assert_eq!(matches!(LiveState::heartbeat(&at(0xdd), model), Ok(Some(_))), data.len() >= min_len);
        }
        if let Ok(Some(roll)) = Roll::parse(&at(0x1b)) {
            prop_assert!(roll.stock_code.is_ascii() && roll.stock_code.len() <= data.len());
        }
        if let Some(progress) = Progress::parse(&at(0xb3)) {
            prop_assert_eq!(progress.fingerprint.len(), data.len().min(8));
        }
        if let Some((last, answer)) = batch_answer(&at(0xd3)) {
            prop_assert_eq!(last, u16::from_be_bytes([data[0], data[1]]));
            prop_assert_eq!(answer, match data[2] { 1 => BatchAnswer::Received, 2 => BatchAnswer::SendAgain, _ => BatchAnswer::NotYet });
        }

        if let Some(caps) = Capabilities::parse(&at(0xbf)) {
            prop_assert!(caps.battery_levels().is_none_or(|n| n > 0));
            let speed = caps.speed_modes();
            prop_assert!(!speed.high_speed || speed.high_quality);
        }
    }

    #[test]
    fn complete_tlv_records_preserve_their_big_endian_values(
        records in prop::collection::btree_map(any::<u8>(), prop::collection::vec(any::<u8>(), 1..=4), 1..=32),
    ) {
        let mut raw = Vec::new();
        for (&key, payload) in &records {
            raw.extend([key, payload.len() as u8]);
            raw.extend_from_slice(payload);
        }
        let caps = Capabilities::parse(&Frame::new(0xbf, raw.clone())).unwrap();
        for (key, payload) in records {
            let mut bytes = [0u8; 4];
            bytes[4-payload.len()..].copy_from_slice(&payload);
            prop_assert_eq!(caps.number(key), Some(u32::from_be_bytes(bytes)));
        }
        raw.pop();
        prop_assert!(Capabilities::parse(&Frame::new(0xbf, raw)).is_none());
    }

    #[test]
    fn image_acknowledgements_require_a_matching_envelope_and_report_the_strip(
        index in any::<u16>(), cache in any::<u16>(), result in 0u8..4, fault in prop_oneof![Just(0), any::<u8>()],
        telemetry in any::<[u8; 4]>(), noise in prop::collection::vec(any::<u8>(), 0..=255),
    ) {
        let mut payload = index.to_be_bytes().to_vec();
        payload.push(result);
        payload.extend(telemetry);
        payload.extend(cache.to_be_bytes());
        payload.extend([fault, 0]);
        payload.extend(noise.iter().take(244));
        let ack = ImageAck::parse(&Frame::new(0x88,payload.clone()));
        let answer = match result {1 => BatchAnswer::Received, 2 => BatchAnswer::SendAgain, _ => BatchAnswer::NotYet};
        prop_assert_eq!(ack, Ok(ImageAck {index, free_rows:cache, answer, printed:u16::from_be_bytes([telemetry[0],telemetry[1]]), fault:(fault!=0).then_some(PrinterFault(fault))}));
        prop_assert!(ImageAck::parse(&Frame::new(0x89,payload)).is_err());
        let parsed = ImageAck::parse(&Frame::new(0x88,noise.clone()));
        if let Ok(ack) = parsed {
            prop_assert!(noise.len() >= 11);
            prop_assert_eq!(ack.index.to_be_bytes(),&noise[..2]);
            prop_assert_eq!(ack.free_rows.to_be_bytes(),&noise[7..9]);
            prop_assert_eq!(ack.fault, (noise[9] != 0).then_some(PrinterFault(noise[9])));
        }
    }
}
