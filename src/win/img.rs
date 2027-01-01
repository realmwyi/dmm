//! Decodes a downloaded thumbnail and shrinks it to fit a row.
pub struct Img {
    pub w: usize,
    pub h: usize,
    /// 0x00RRGGBB
    pub px: Vec<u32>,
}

fn decode(data: &[u8]) -> Option<(usize, usize, Vec<[u8; 3]>)> {
    const MAX: usize = 4096;
    if data.starts_with(&[0xff, 0xd8]) {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB).set_max_width(MAX).set_max_height(MAX);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), opts);
        let px = d.decode().ok()?;
        let (w, h) = d.dimensions()?;
        Some((w, h, px.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()))
    } else if data.starts_with(b"\x89PNG") {
        let mut d = png::Decoder::new(std::io::Cursor::new(data));
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = d.read_info().ok()?;
        let (w, h) = (r.info().width as usize, r.info().height as usize);
        if w > MAX || h > MAX {
            return None;
        }
        let mut buf = vec![0; r.output_buffer_size()?];
        let info = r.next_frame(&mut buf).ok()?;
        let n = info.color_type.samples();
        let px = buf[..info.buffer_size()].chunks_exact(n).map(|c| if n < 3 { [c[0]; 3] } else { [c[0], c[1], c[2]] }).collect();
        Some((w, h, px))
    } else if data.starts_with(b"RIFF") {
        let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).ok()?;
        let (w, h) = d.dimensions();
        let (w, h) = (w as usize, h as usize);
        if w > MAX || h > MAX {
            return None;
        }
        let mut buf = vec![0; d.output_buffer_size()?];
        d.read_image(&mut buf).ok()?;
        let n = if d.has_alpha() { 4 } else { 3 };
        Some((w, h, buf.chunks_exact(n).map(|c| [c[0], c[1], c[2]]).collect()))
    } else {
        None
    }
}

/// Crops to the target shape, then averages each block of source pixels.
pub fn thumbnail(data: &[u8], w: usize, h: usize) -> Option<Img> {
    let _doing = dmm::crash::doing("loading a preview picture", None);
    let (sw, sh, src) = decode(data)?;
    if sw == 0 || sh == 0 || src.len() < sw * sh {
        return None;
    }
    let (cw, ch) = if sw * h > sh * w { ((sh * w / h).max(1), sh) } else { (sw, (sw * h / w).max(1)) };
    let (x0, y0) = ((sw - cw) / 2, (sh - ch) / 2);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (ax, ay) = (x0 + x * cw / w, y0 + y * ch / h);
            let (bx, by) = ((x0 + (x + 1) * cw / w).max(ax + 1), (y0 + (y + 1) * ch / h).max(ay + 1));
            let mut sum = [0u32; 3];
            let mut n = 0;
            for sy in ay..by.min(sh) {
                for sx in ax..bx.min(sw) {
                    let p = src[sy * sw + sx];
                    (0..3).for_each(|i| sum[i] += p[i] as u32);
                    n += 1;
                }
            }
            let n = n.max(1);
            px.push((sum[0] / n) << 16 | (sum[1] / n) << 8 | sum[2] / n);
        }
    }
    Some(Img { w, h, px })
}
