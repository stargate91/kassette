use lofty::picture::MimeType;

/// Detects common image MIME types from raw file header bytes.
pub fn detect_image_mime(bytes: &[u8]) -> Option<MimeType> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(MimeType::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(MimeType::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(MimeType::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(MimeType::Unknown("image/webp".to_string()))
    } else {
        None
    }
}

/// Parses `(width, height)` from PNG, JPEG, or WebP headers without decoding full pixels.
pub fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG IHDR
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }

    // WebP RIFF container
    if bytes.len() >= 30 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        match &bytes[12..16] {
            b"VP8 " => {
                let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
                let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            b"VP8L" if bytes.len() >= 25 => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let w = (bits & 0x3FFF) + 1;
                let h = ((bits >> 14) & 0x3FFF) + 1;
                return Some((w, h));
            }
            b"VP8X" => {
                let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
                let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
                return Some((w, h));
            }
            _ => {}
        }
    }

    // JPEG SOF markers
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2_usize;
        while i + 3 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0x00 || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
                continue;
            }
            if marker == 0xDA {
                break;
            }
            if i + 1 >= bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 && i + 7 <= bytes.len() {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_image_mime_recognizes_png_jpeg_and_rejects_garbage() {
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\nxxxx"), Some(MimeType::Png));
        assert_eq!(detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(MimeType::Jpeg));
        assert_eq!(detect_image_mime(b"not an image"), None);
    }

    #[test]
    fn parses_png_jpeg_and_webp_dimensions_from_headers() {
        let mut png = Vec::from(&b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"[..]);
        png.extend_from_slice(&1920_u32.to_be_bytes());
        png.extend_from_slice(&1080_u32.to_be_bytes());
        assert_eq!(parse_image_dimensions(&png), Some((1920, 1080)));

        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8];
        jpg.extend_from_slice(&1440_u16.to_be_bytes());
        jpg.extend_from_slice(&2560_u16.to_be_bytes());
        jpg.extend_from_slice(&[3, 1, 0x11, 0]);
        assert_eq!(parse_image_dimensions(&jpg), Some((2560, 1440)));

        let mut webp = Vec::from(&b"RIFF\x00\x00\x00\x00WEBPVP8X\x0A\x00\x00\x00\x00\x00\x00\x00"[..]);
        let w_m1 = (2000_u32 - 1).to_le_bytes();
        let h_m1 = (2000_u32 - 1).to_le_bytes();
        webp.extend_from_slice(&w_m1[..3]);
        webp.extend_from_slice(&h_m1[..3]);
        assert_eq!(parse_image_dimensions(&webp), Some((2000, 2000)));
    }
}

