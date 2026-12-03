//! An in-memory, single-page raster receiver with a fixed loaded tape.
use super::{Model, PT};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
};

pub(super) struct Simulated {
    pub model: Model,
    pub width: u8,
    pub kind: u8,
    pub length: u8,
    pub last_page: Vec<u8>,
    pub pages: u32,
    #[cfg(test)]
    pub page_digests: Vec<blake3::Hash>,
    pub fail_after_page: bool,
    input: VecDeque<u8>,
}

impl Simulated {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            width: if model == PT { 12 } else { 29 },
            kind: if model == PT { 1 } else { 0x4a },
            length: 0,
            last_page: Vec::new(),
            pages: 0,
            #[cfg(test)]
            page_digests: Vec::new(),
            fail_after_page: false,
            input: VecDeque::new(),
        }
    }
    fn status(&mut self, kind: u8, phase: u8) {
        let mut data = [0; 32];
        data[..5].copy_from_slice(if self.model == PT {
            b"\x80\x20B0h"
        } else {
            b"\x80\x20B48"
        });
        data[10] = self.width;
        data[11] = self.kind;
        data[17] = self.length;
        data[18] = kind;
        data[19] = phase;
        if kind == 2 {
            data[9] = 1;
        }
        self.input.extend(data);
    }
}

impl Write for Simulated {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes == b"\x1biS" {
            self.status(0, 0);
            return Ok(3);
        }
        let err = || io::Error::new(io::ErrorKind::InvalidData, "Malformed Brother raster page");
        let start = bytes.iter().position(|&b| b != 0).ok_or_else(err)?;
        let pt = self.model == PT;
        if start != if pt { 100 } else { 400 } {
            return Err(err());
        }
        let data = bytes[start..]
            .strip_prefix(b"\x1b@\x1bia\x01")
            .ok_or_else(err)?;
        let data = if pt {
            data
        } else {
            data.strip_prefix(b"\x1bi!\0").ok_or_else(err)?
        };
        let info = data
            .strip_prefix(b"\x1biz")
            .and_then(|d| d.get(..10))
            .ok_or_else(err)?;
        if info[0] & 14 != 14
            || info[1] != (if pt { self.kind } else { self.kind & 0xf })
            || info[2] != self.width
            || info[3] != self.length
        {
            return Err(err());
        }
        let rows = u32::from_le_bytes(info[4..8].try_into().unwrap()) as usize;
        let data = data[13..]
            .strip_prefix(b"\x1biM\x40\x1biA\x01\x1biK\x08\x1bid")
            .ok_or_else(err)?;
        let data = data.get(2..).ok_or_else(err)?;
        let data = if pt {
            data.strip_prefix(b"M\0").ok_or_else(err)?
        } else {
            data
        };
        let data = data.strip_suffix(&[0x1a]).ok_or_else(err)?;
        let stride = if pt { 16 } else { 90 };
        if data.len() != rows * (3 + stride) {
            return Err(err());
        }
        let mut page = Vec::new();
        for row in data.chunks_exact(3 + stride) {
            if row[..3] != if pt { [0x47, 16, 0] } else { [0x67, 0, 90] } {
                return Err(err());
            }
            page.extend_from_slice(&row[3..]);
        }
        #[cfg(test)]
        self.page_digests.push(blake3::hash(&page));
        self.last_page = page;
        self.pages += 1;
        self.status(6, 1);
        self.status(1, 1);
        if self.fail_after_page {
            self.status(2, 0);
        } else {
            self.status(6, 0);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Simulated {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let len = bytes.len().min(self.input.len()).min(11);
        for byte in &mut bytes[..len] {
            *byte = self.input.pop_front().unwrap();
        }
        Ok(len)
    }
}
