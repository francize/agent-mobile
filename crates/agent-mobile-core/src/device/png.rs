//! Minimal image dimension readers (PNG IHDR / JPEG SOF), pure function, no I/O.

/// Read width/height from a PNG or JPEG buffer. Returns (w, h).
pub fn image_dimensions(data: &[u8]) -> Result<(u32, u32), String> {
    if data.len() >= 8 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        return png_dimensions(data);
    }
    if data.len() >= 2 && data[0] == 0xFF && data[1] == 0xD8 {
        return jpeg_dimensions(data);
    }
    Err("unsupported image format (need PNG or JPEG)".into())
}

/// Read width/height from a PNG buffer. Returns (w, h).
pub fn png_dimensions(data: &[u8]) -> Result<(u32, u32), String> {
    // signature 8 + IHDR len 4 + type 4 + width 4 + height 4
    if data.len() < 24 {
        return Err(format!("png too short: {}", data.len()));
    }
    if &data[0..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("not a PNG signature".into());
    }
    // IHDR chunk type at offset 12
    if &data[12..16] != b"IHDR" {
        return Err("missing IHDR".into());
    }
    let w = u32::from_be_bytes(data[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(data[20..24].try_into().unwrap());
    Ok((w, h))
}

/// Read width/height from a JPEG buffer via SOF markers.
pub fn jpeg_dimensions(data: &[u8]) -> Result<(u32, u32), String> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return Err("not a JPEG signature".into());
    }
    let mut i = 2usize;
    while i + 8 < data.len() {
        // Skip fill 0xFF bytes before a marker.
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            break;
        }
        let marker = data[i];
        i += 1;
        // Standalone markers (no length field).
        if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 1 >= data.len() {
            break;
        }
        let seglen = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if seglen < 2 || i + seglen > data.len() {
            return Err("invalid jpeg segment length".into());
        }
        // SOF0–SOF3 / SOF5–SOF7 / SOF9–SOF11 / SOF13–SOF15 (not DHT/DAC/…).
        if matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        ) {
            if seglen < 7 {
                return Err("jpeg SOF segment too short".into());
            }
            let h = u16::from_be_bytes([data[i + 3], data[i + 4]]) as u32;
            let w = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            return Ok((w, h));
        }
        i += seglen;
    }
    Err("jpeg SOF not found".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_1x1_png() {
        // minimal 1x1 PNG (same as FakeDevice)
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00, 0x05, 0xFE,
            0xD4, 0xEF, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        assert_eq!(png_dimensions(png).unwrap(), (1, 1));
        assert_eq!(image_dimensions(png).unwrap(), (1, 1));
    }

    #[test]
    fn read_jpeg_sof0_dimensions() {
        // Minimal JPEG with SOI + SOF0 (8x16) + EOI. Not a valid full image, only headers.
        let jpeg: &[u8] = &[
            0xFF, 0xD8, // SOI
            0xFF, 0xC0, // SOF0
            0x00, 0x0B, // length
            0x08, // precision
            0x00, 0x10, // height 16
            0x00, 0x08, // width 8
            0x01, 0x01, 0x11, 0x00, // 1 component stub
            0xFF, 0xD9, // EOI
        ];
        assert_eq!(jpeg_dimensions(jpeg).unwrap(), (8, 16));
        assert_eq!(image_dimensions(jpeg).unwrap(), (8, 16));
    }

    #[test]
    fn rejects_garbage() {
        assert!(png_dimensions(b"not png").is_err());
        assert!(image_dimensions(b"not image").is_err());
    }
}
