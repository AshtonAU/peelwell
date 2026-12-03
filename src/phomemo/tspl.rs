use crate::{Mask, Media, device::Job, units::dots_to_mm};

pub(super) fn page(job: &Job, image: &Mask) -> Result<Vec<u8>, String> {
    let sensor = match job.media {
        Media::Gap => "GAP 3 mm,0 mm",
        Media::BlackMark => "BLINE 3 mm,0 mm",
        Media::Continuous => "GAP 0 mm,0 mm",
        Media::Transparent => return Err("Transparent stock is unsupported.".into()),
    };
    let mm = |dots| dots_to_mm(dots, image.dpi);
    let mut data = format!(
        "SIZE {:.3} mm,{:.3} mm\r\n{sensor}\r\nDIRECTION 0,0\r\nREFERENCE 0,0\r\nDENSITY {}\r\nSPEED 4\r\nCLS\r\nBITMAP 0,0,{},{},1,",
        mm(job.mask.width), mm(job.mask.height), job.density, image.width.div_ceil(8), image.height
    ).into_bytes();
    data.extend(image.bits.iter().map(|b| !b));
    data.extend(b"\r\nPRINT 1,1\r\n");
    Ok(data)
}
