//! Fighter textures: 256×256 pages of YUV 4:2:2, twiddled (Morton order, as the PowerVR stores them).
//! Each 2×2 block holds four 16-bit words in twiddled order; words 0 and 2 (and 1 and 3) are horizontal pairs that
//! share their chroma: the first word's low byte is U, the second's V, and each high byte is its pixel's Y.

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

fn rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let (y, u, v) = (f32::from(y), f32::from(u) - 128.0, f32::from(v) - 128.0);
    let c = |x: f32| x.round().clamp(0.0, 255.0) as u8;
    [
        c(y + 1.402 * v),
        c(y - 0.344_136 * u - 0.714_136 * v),
        c(y + 1.772 * u),
    ]
}

/// The page `d` as RGBA, row by row from the top.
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
