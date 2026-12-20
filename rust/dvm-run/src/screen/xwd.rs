use super::{Picture, Range};

pub(super) fn draw(bytes: &[u8], changed: Option<Range<usize>>) -> Result<Picture, String> {
    if bytes.len() < 100 {
        return Err(format!(
            "{} bytes, shorter than an XWD header (100)",
            bytes.len()
        ));
    }
    // XWD headers are big-endian even on little-endian displays.
    let field =
        |index: usize| u32::from_be_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap());
    let (width, height, order, stride) = (field(4), field(5), field(7), field(12));
    if field(1) != 7 {
        return Err(format!("XWD version {}, not 7", field(1)));
    }
    if field(0) < 100 {
        return Err(format!("a header of {} bytes", field(0)));
    }
    if field(2) != 2 {
        return Err(format!("pixmap format {}, not ZPixmap", field(2)));
    }
    if field(13) != 4 {
        return Err(format!("visual class {}, not TrueColor", field(13)));
    }
    if (field(3), field(11)) != (24, 32) {
        return Err(format!(
            "depth {} in {} bits per pixel, not 24 in 32",
            field(3),
            field(11)
        ));
    }
    if order > 1 {
        return Err(format!("byte order {order}"));
    }
    if width == 0 || height == 0 {
        return Err(format!("{width} × {height} pixels"));
    }
    if stride / 4 < width {
        return Err(format!(
            "{stride} bytes per line for {width} pixels of 4 bytes"
        ));
    }
    let channel = |mask: u32| {
        let byte = (0..4)
            .find(|i| mask == 0xff << (8 * i))
            .ok_or_else(|| format!("colour mask 0x{mask:x}, not 8 bits on a byte"))?;
        Ok::<usize, String>(if order == 0 { byte } else { 3 - byte })
    };
    let (red, green, blue) = (
        channel(field(14))?,
        channel(field(15))?,
        channel(field(16))?,
    );
    let pixels = u64::from(field(0)) + 12 * u64::from(field(19));
    let end = pixels.saturating_add(u64::from(stride) * u64::from(height));
    if end > bytes.len() as u64 {
        return Err(format!(
            "{} bytes, where its header says {end}",
            bytes.len()
        ));
    }
    let (width, height, pixels, stride) = (
        width as usize,
        height as usize,
        pixels as usize,
        stride as usize,
    );
    let rows = match changed {
        Some(r) if r.is_empty() => 0..0,
        Some(r) if r.start >= pixels => {
            height.min((r.start - pixels) / stride)..height.min((r.end - pixels).div_ceil(stride))
        }
        _ => 0..height,
    };
    let mut rgba = Vec::with_capacity(rows.len() * width * 4);
    for row in rows.clone() {
        let start = pixels + row * stride;
        for pixel in bytes[start..start + width * 4].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[pixel[red], pixel[green], pixel[blue], 255]);
        }
    }
    Ok(Picture {
        width,
        height,
        rows,
        rgba,
    })
}
