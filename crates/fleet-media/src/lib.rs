#![no_std]
#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Image {
    Jpeg,
    Png,
    WebP,
}

/// Recognizes a still image signature. The caller must validate the rest during decode.
#[must_use]
pub fn sniff(bytes: &[u8]) -> Option<Image> {
    match bytes {
        [0xff, 0xd8, 0xff, ..] => Some(Image::Jpeg),
        _ if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some(Image::Png),
        _ if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => Some(Image::WebP),
        _ => None,
    }
}

fn field<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

fn jpeg_size(mut bytes: &[u8]) -> Option<(u32, u32)> {
    loop {
        bytes = bytes.get(bytes.iter().position(|&b| b == 0xff)? + 1..)?;
        let (&marker, segment) = bytes.split_first()?;
        if marker == 0xff {
            continue;
        }
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            bytes = segment;
            continue;
        }
        if matches!(marker, 0xda | 0xd9) {
            return None;
        }
        let length = usize::from(u16::from_be_bytes(field(segment, 0)?));
        if length < 2 {
            return None;
        }
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let h = u16::from_be_bytes(field(segment, 3)?);
            let w = u16::from_be_bytes(field(segment, 5)?);
            return (length >= 7).then_some((w.into(), h.into()));
        }
        bytes = segment.get(length..)?;
    }
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let chunk = bytes.get(20..)?;
    match bytes.get(12..16)? {
        b"VP8 " if chunk.get(3..6)? == [0x9d, 1, 0x2a] => {
            let side = |at| Some(u32::from(u16::from_le_bytes(field(chunk, at)?) & 0x3fff));
            Some((side(6)?, side(8)?))
        }
        b"VP8L" if chunk.first() == Some(&0x2f) => {
            let bits = u32::from_le_bytes(field(chunk, 1)?);
            Some((1 + (bits & 0x3fff), 1 + ((bits >> 14) & 0x3fff)))
        }
        b"VP8X" => {
            let side = |at| {
                let [a, b, c] = field(chunk, at)?;
                Some(1 + u32::from_le_bytes([a, b, c, 0]))
            };
            Some((side(4)?, side(7)?))
        }
        _ => None,
    }
}

/// Encoded width and height, before applying any orientation metadata.
#[must_use]
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match sniff(bytes)? {
        Image::Jpeg => jpeg_size(bytes.get(2..)?),
        Image::Png if bytes.get(12..16)? == b"IHDR" => Some((
            u32::from_be_bytes(field(bytes, 16)?),
            u32::from_be_bytes(field(bytes, 20)?),
        )),
        Image::Png => None,
        Image::WebP => webp_size(bytes),
    }
}

#[must_use]
pub fn within_pixels(width: u32, height: u32, limit: u64) -> bool {
    width != 0 && height != 0 && u64::from(width) * u64::from(height) <= limit
}

/// Shrink to a width, rounding down to whole pixels with a one-pixel minimum.
#[must_use]
pub fn fit_width(width: u32, height: u32, limit: u32) -> (u32, u32) {
    if width == 0 || height == 0 || limit == 0 {
        return (0, 0);
    }
    if width <= limit {
        return (width, height);
    }
    let scaled = u64::from(height) * u64::from(limit) / u64::from(width);
    (limit, scaled.max(1) as u32)
}

/// Shrink either orientation to a square bound without enlarging the image.
#[must_use]
pub fn fit_long_edge(width: u32, height: u32, limit: u32) -> (u32, u32) {
    if height > width {
        let (h, w) = fit_width(height, width, limit);
        (w, h)
    } else {
        fit_width(width, height, limit)
    }
}
