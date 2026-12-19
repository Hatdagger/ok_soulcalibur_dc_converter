//! The arcade endings (`KENDING.DAT`): an `olnk` archive whose entry `g + 1` is fighter group `g`'s ending (entry 0
//! is the endings' font; an empty entry: no ending). An ending is two or three illustrations and its pages of text,
//! three lines a page, each illustration standing behind a run of pages:
//!
//! - `u16` illustrations, `u16` pages, `u16` × 3 pages shown over each illustration in turn, `u16` 0;
//! - `u32` × 3 offsets of the illustrations (0: none), `u32` the offset of a block not read here (`u32` 60, `u32`
//!   0x1E008, then 0x1E000 bytes, mostly zero: 640×384 at 4 bits a texel), then `u32` × (pages × 3) offsets of the
//!   lines (NUL-ended ASCII, an empty line a blank one);
//! - each illustration a `PVRT` texture: `u32` size, pixel format 3 (YUV 4:2:2), `u16` width, `u16` height, then the
//!   texels row by row (not twiddled), each pair of pixels `U Y0 V Y1`.

use crate::olnk;
use anyhow::{Context, Result, ensure};

/// An illustration as RGBA, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// A page: the illustration behind it, its three lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub picture: usize,
    pub lines: [String; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ending {
    pub pictures: Vec<Picture>,
    pub pages: Vec<Page>,
}

/// Where the lines' offsets start.
const LINES: usize = 28;

fn u16_at(d: &[u8], o: usize) -> Result<usize> {
    let b = d
        .get(o..o + 2)
        .with_context(|| format!("ending header ends before {o:#x}"))?;
    Ok(usize::from(u16::from_le_bytes([b[0], b[1]])))
}

fn u32_at(d: &[u8], o: usize) -> Result<usize> {
    let b = d
        .get(o..o + 4)
        .with_context(|| format!("ending header ends before {o:#x}"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

/// The `PVRT` illustration at `o`.
fn picture(d: &[u8], o: usize) -> Result<Picture> {
    ensure!(
        d.get(o..o + 4) == Some(b"PVRT"),
        "no PVRT illustration at {o:#x}"
    );
    ensure!(d.get(o + 8) == Some(&3), "an illustration not in YUV 4:2:2");
    let (width, height) = (u16_at(d, o + 12)?, u16_at(d, o + 14)?);
    ensure!(
        width > 0 && height > 0 && width % 2 == 0 && width <= 1024 && height <= 1024,
        "an illustration of {width}x{height}"
    );
    let texels = d
        .get(o + 16..o + 16 + width * height * 2)
        .context("an illustration runs past its ending")?;
    let mut rgba = Vec::with_capacity(width * height * 4);
    for q in texels.chunks_exact(4) {
        let (u, y0, v, y1) = (q[0], q[1], q[2], q[3]);
        for y in [y0, y1] {
            rgba.extend(crate::texture::rgb(y, u, v));
            rgba.push(255);
        }
    }
    Ok(Picture {
        width,
        height,
        rgba,
    })
}

fn line(d: &[u8], o: usize) -> Result<String> {
    let rest = d
        .get(o..)
        .with_context(|| format!("a line past the ending at {o:#x}"))?;
    let end = rest
        .iter()
        .position(|&b| b == 0)
        .context("a line without its end")?;
    Ok(rest[..end].iter().map(|&b| char::from(b)).collect())
}

/// One ending entry.
pub fn parse(d: &[u8]) -> Result<Ending> {
    let (count, pages) = (u16_at(d, 0)?, u16_at(d, 2)?);
    ensure!(
        (1..=3).contains(&count) && pages <= 32,
        "an ending of {count} illustrations, {pages} pages"
    );
    let runs: Vec<usize> = (0..count)
        .map(|i| u16_at(d, 4 + 2 * i))
        .collect::<Result<_>>()?;
    ensure!(
        runs.iter().sum::<usize>() == pages,
        "illustration runs {runs:?} for {pages} pages"
    );
    let pictures = (0..count)
        .map(|i| picture(d, u32_at(d, 12 + 4 * i)?))
        .collect::<Result<Vec<_>>>()?;
    let pictures_of = runs
        .iter()
        .enumerate()
        .flat_map(|(i, &n)| std::iter::repeat_n(i, n));
    let pages = pictures_of
        .enumerate()
        .map(|(p, picture)| {
            let lines =
                [0, 1, 2].map(|k| u32_at(d, LINES + 4 * (3 * p + k)).and_then(|o| line(d, o)));
            let [a, b, c] = lines;
            Ok(Page {
                picture,
                lines: [a?, b?, c?],
            })
        })
        .collect::<Result<_>>()?;
    Ok(Ending { pictures, pages })
}

/// Fighter group `group`'s ending in `KENDING.DAT` (None: it has none).
pub fn ending(kending: &[u8], group: usize) -> Result<Option<Ending>> {
    let entries = olnk::entries(kending)?;
    match entries.get(group + 1) {
        Some(e) if !e.is_empty() => parse(e)
            .with_context(|| format!("ending of fighter {group}"))
            .map(Some),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// An ending of 2 illustrations (2×1 and 4×1) over 1 and 2 pages.
    pub(crate) fn sample() -> Vec<u8> {
        let mut d = vec![0u8; LINES + 9 * 4];
        let put16 =
            |d: &mut Vec<u8>, o: usize, v: u16| d[o..o + 2].copy_from_slice(&v.to_le_bytes());
        for (o, v) in [(0, 2), (2, 3), (4, 1), (6, 2)] {
            put16(&mut d, o, v);
        }
        let mut offsets = Vec::new();
        for w in [2u16, 4] {
            offsets.push(d.len() as u32);
            d.extend(b"PVRT");
            d.extend(8u32.to_le_bytes());
            d.extend([3, 0, 0x34, 0x12]);
            d.extend(w.to_le_bytes());
            d.extend(1u16.to_le_bytes());
            for _ in 0..w / 2 {
                d.extend([128, 255, 128, 0]);
            }
        }
        for (i, o) in offsets.iter().enumerate() {
            d[12 + 4 * i..16 + 4 * i].copy_from_slice(&o.to_le_bytes());
        }
        for k in 0..9 {
            let o = d.len() as u32;
            d[LINES + 4 * k..LINES + 4 + 4 * k].copy_from_slice(&o.to_le_bytes());
            if k % 3 != 2 {
                d.extend(format!("line {k}").bytes());
            }
            d.push(0);
        }
        d
    }

    #[test]
    fn pages_lines_and_illustrations() {
        let e = parse(&sample()).unwrap();
        assert_eq!(e.pictures.len(), 2);
        assert_eq!((e.pictures[1].width, e.pictures[1].height), (4, 1));
        // white then black, opaque
        assert_eq!(e.pictures[0].rgba, [255, 255, 255, 255, 0, 0, 0, 255]);
        assert_eq!(
            e.pages.iter().map(|p| p.picture).collect::<Vec<_>>(),
            [0, 1, 1]
        );
        assert_eq!(
            e.pages[2].lines,
            ["line 6".to_string(), "line 7".into(), String::new()]
        );
    }

    #[test]
    fn archive_entry_by_group() {
        let entry = sample();
        let mut a = vec![0u8; 0x10 + 8 * 3];
        a[0..4].copy_from_slice(&3u32.to_le_bytes());
        a[4..8].copy_from_slice(b"olnk");
        let base = a.len();
        a[8..12].copy_from_slice(&(base as u32).to_le_bytes());
        // entry 0 the font (empty here), 1 group 0's ending, 2 empty
        a[0x18..0x1C].copy_from_slice(&0u32.to_le_bytes());
        a[0x1C..0x20].copy_from_slice(&(entry.len() as u32).to_le_bytes());
        a.extend(&entry);
        assert_eq!(ending(&a, 0).unwrap().unwrap().pages.len(), 3);
        assert!(ending(&a, 1).unwrap().is_none());
        assert!(ending(&a, 7).unwrap().is_none());
        let mut bad = entry.clone();
        bad[2] = 9;
        assert!(parse(&bad).is_err());
    }
}
