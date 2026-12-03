//! Read-only responses captured from an M3 connected over USB.
pub(super) const CONNECT: &[u8] = include_bytes!("m3_capture/m3-connect.bin");
pub(super) const TRANSFER: &[u8] = include_bytes!("m3_capture/m3-transfer.bin");
pub(super) const CAPS: &[u8] = include_bytes!("m3_capture/m3-caps.bin");
