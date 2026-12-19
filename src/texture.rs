//! Fighter textures: 256×256 pages of 16-bit texels, twiddled (Morton order, as the PowerVR stores them). A page
//! is video memory shared by textures of different formats: the strip state says which one a triangle reads.
//!
//! - YUV 4:2:2 (opaque): each 2×2 block holds four words in twiddled order; words 0 and 2 (and 1 and 3) are
//!   horizontal pairs that share their chroma: the first word's low byte is U, the second's V, and each high byte
//!   is its pixel's Y.
//! - ARGB 4444 (hair, fringes): 4 bits each of alpha, red, green, blue.
//! - ARGB 1555 (cut out): 1 bit of alpha, 5 bits each of red, green, blue; RGB 565.

use anyhow::{Result, ensure};

/// A page's side.
pub const SIDE: usize = 256;
/// A page's bytes.
pub const PAGE: usize = SIDE * SIDE * 2;

/// The (x, y) of the `i`th texel in twiddled order (y takes the even bits).
pub fn untwiddle(i: usize) -> (usize, usize) {
    let (mut x, mut y) = (0, 0);
    for b in 0..16 {
        y |= ((i >> (2 * b)) & 1) << b;
        x |= ((i >> (2 * b + 1)) & 1) << b;
    }
    (x, y)
}

pub(crate) fn rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let (y, u, v) = (f32::from(y), f32::from(u) - 128.0, f32::from(v) - 128.0);
    let c = |x: f32| x.round().clamp(0.0, 255.0) as u8;
    [
        c(y + 1.402 * v),
        c(y - 0.344_136 * u - 0.714_136 * v),
        c(y + 1.772 * u),
    ]
}

/// How a page's texels are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    Yuv422,
    Argb4444,
    Argb1555,
    Rgb565,
}

impl Format {
    /// The format a strip state selects: bits 4–5 are the PowerVR pixel format (0 ARGB 1555, 1 RGB 565,
    /// 2 ARGB 4444, 3 YUV 4:2:2); bit 6 marks blended strips.
    pub fn of_state(state: u8) -> Format {
        match (state >> 4) & 3 {
            0 => Format::Argb1555,
            1 => Format::Rgb565,
            2 => Format::Argb4444,
            _ => Format::Yuv422,
        }
    }

    /// Whether its texels can be (partly) transparent.
    pub fn has_alpha(self) -> bool {
        matches!(self, Format::Argb4444 | Format::Argb1555)
    }
}

/// The page `d` read as `format`, RGBA, row by row from the top.
pub fn page(d: &[u8], format: Format) -> Result<Vec<u8>> {
    match format {
        Format::Yuv422 => yuv422_page(d),
        Format::Argb4444 | Format::Argb1555 | Format::Rgb565 => {
            ensure!(d.len() >= PAGE, "a texture page of {} bytes", d.len());
            let mut out = vec![0u8; SIDE * SIDE * 4];
            for i in 0..SIDE * SIDE {
                let v = u16::from_le_bytes([d[2 * i], d[2 * i + 1]]);
                let px = if format == Format::Argb4444 {
                    let n = |s: u16| ((v >> s) & 15) as u8 * 17;
                    [n(8), n(4), n(0), n(12)]
                } else if format == Format::Rgb565 {
                    let (r, g, b) = (
                        ((v >> 11) & 31) as u8,
                        ((v >> 5) & 63) as u8,
                        (v & 31) as u8,
                    );
                    [
                        (r << 3) | (r >> 2),
                        (g << 2) | (g >> 4),
                        (b << 3) | (b >> 2),
                        255,
                    ]
                } else {
                    let n = |s: u16| {
                        let c = ((v >> s) & 31) as u8;
                        (c << 3) | (c >> 2)
                    };
                    [n(10), n(5), n(0), if v & 0x8000 != 0 { 255 } else { 0 }]
                };
                let (x, y) = untwiddle(i);
                let o = 4 * (y * SIDE + x);
                out[o..o + 4].copy_from_slice(&px);
            }
            Ok(out)
        }
    }
}

/// How rough a decoded page is: the mean colour step between neighbouring texels. Read in the wrong format a page
/// turns to noise, so the format that reads smoothest is the page's own.
fn roughness(rgba: &[u8]) -> f64 {
    let mut sum = 0u64;
    let mut n = 0u64;
    for y in 0..SIDE {
        for x in 0..SIDE - 1 {
            let (a, b) = (4 * (y * SIDE + x), 4 * (y * SIDE + x + 1));
            for k in 0..3 {
                sum += u64::from(rgba[a + k].abs_diff(rgba[b + k]));
            }
            n += 1;
        }
    }
    sum as f64 / n as f64
}

/// The format page `d` reads smoothest in. A stage's strip states do not say reliably how its pages are stored.
pub fn detect(d: &[u8]) -> Result<Format> {
    let mut best = (f64::MAX, Format::Yuv422);
    for f in [
        Format::Yuv422,
        Format::Rgb565,
        Format::Argb1555,
        Format::Argb4444,
    ] {
        let r = roughness(&page(d, f)?);
        if r < best.0 {
            best = (r, f);
        }
    }
    Ok(best.1)
}

/// The page `d` as YUV 4:2:2, RGBA, row by row from the top.
pub fn yuv422_page(d: &[u8]) -> Result<Vec<u8>> {
    ensure!(d.len() >= PAGE, "a texture page of {} bytes", d.len());
    let mut out = vec![255u8; SIDE * SIDE * 4];
    let word = |i: usize| (d[2 * i], d[2 * i + 1]);
    for blk in (0..SIDE * SIDE).step_by(4) {
        for (a, b) in [(blk, blk + 2), (blk + 1, blk + 3)] {
            let ((u, y0), (v, y1)) = (word(a), word(b));
            for (i, y) in [(a, y0), (b, y1)] {
                let (px, py) = untwiddle(i);
                let o = 4 * (py * SIDE + px);
                out[o..o + 3].copy_from_slice(&rgb(y, u, v));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn rgb_formats() {
        let mut d = vec![0u8; PAGE];
        d[..2].copy_from_slice(&0x8F21u16.to_le_bytes());
        let p = page(&d, Format::Argb4444).unwrap();
        assert_eq!(&p[..4], [0xFF, 0x22, 0x11, 0x88]);
        let p = page(&d, Format::Argb1555).unwrap();
        // 1 00011 11001 00001
        assert_eq!(&p[..4], [0x18, 0xCE, 0x08, 255]);
        assert_eq!(Format::of_state(0x33), Format::Yuv422);
        assert_eq!(Format::of_state(0x63), Format::Argb4444);
        assert_eq!(Format::of_state(0x23), Format::Argb4444);
        assert_eq!(Format::of_state(0x41), Format::Argb1555);
        assert_eq!(Format::of_state(0x12), Format::Rgb565);
    }

    #[test]
    fn twiddle_order() {
        assert_eq!(untwiddle(0), (0, 0));
        assert_eq!(untwiddle(1), (0, 1));
        assert_eq!(untwiddle(2), (1, 0));
        assert_eq!(untwiddle(3), (1, 1));
        assert_eq!(untwiddle(4), (0, 2));
        assert_eq!(untwiddle(SIDE * SIDE - 1), (255, 255));
    }

    #[test]
    fn grey_and_colour() {
        let mut d = vec![0u8; PAGE];
        // the first block: a grey pair (Y 200) and a red pair
        d[..8].copy_from_slice(&[128, 200, 90, 81, 128, 200, 240, 81]);
        let px = yuv422_page(&d).unwrap();
        let at = |x: usize, y: usize| &px[4 * (y * SIDE + x)..4 * (y * SIDE + x) + 4];
        assert_eq!(at(0, 0), [200, 200, 200, 255]);
        assert_eq!(at(1, 0), [200, 200, 200, 255]);
        let red = at(0, 1);
        assert!(red[0] > 200 && red[1] < 40 && red[2] < 40, "{red:?}");
    }
}
