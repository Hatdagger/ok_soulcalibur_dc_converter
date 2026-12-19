//! `STAGE.DAT`: the stages. Its `olnk` archive has one package per stage, of three parts. Part 1 is a package of
//! the compressed stage model then its 256×256 texture pages (raw, like a fighter's). Part 0 (small compressed
//! textures and tables) is not decoded yet.
//!
//! A decompressed stage model:
//!
//! - `0x00` 20 bytes: an id
//! - `0x14` `u32` 0, `u32` offset of a table not decoded yet, `u16` piece count, `u16`
//! - `0x20` 32 bytes a piece: `u32` strip table offset, `u32` vertex block offset, `u16` vertices, `u16` normals,
//!   8 bytes 0, `f32` x, y, z where the piece stands. A piece with no vertices is empty.
//! - a piece's vertex block: its vertices then its normals, 16 bytes each: `f32` x, y, z, `u16` index, `u16`.
//! - a piece's strip table: as a fighter's ([`crate::model`]), but the state's low 4 bits pick the page.
//!
//! Distances are in the game's unit, as a fighter's (about a metre). Y is up.

use crate::model::{self, Group, f32_at, u16_at, u32_at};
use crate::{nlz, olnk, texture};
use anyhow::{Context, Result, ensure};

/// The largest decompressed stage model accepted.
const MODEL_LIMIT: usize = 4 << 20;

/// One placed piece of a stage.
pub struct Piece {
    /// where the piece stands
    pub offset: [f32; 3],
    pub positions: Vec<[f32; 3]>,
    /// unit normals (up where the data has none)
    pub normals: Vec<[f32; 3]>,
    pub groups: Vec<Group>,
}

/// A stage: its pieces and texture pages (raw 256×256 16-bit video memory; see [`texture::page`]).
pub struct Stage {
    pub index: usize,
    pub id: [u8; 20],
    pub pieces: Vec<Piece>,
    pub pages: Vec<Vec<u8>>,
}

/// The page a strip state draws from.
pub fn page_of(state: u8) -> usize {
    (state & 0xF) as usize
}

fn block(d: &[u8], at: usize, n: usize) -> Result<Vec<[f32; 3]>> {
    (0..n)
        .map(|k| {
            let o = at + 16 * k;
            let i = u16_at(d, o + 12)? as usize;
            ensure!(i == k, "entry {k} of a vertex block says it is {i}");
            Ok([f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?])
        })
        .collect()
}

/// Parses a decompressed stage model.
pub fn parse(d: &[u8]) -> Result<(Vec<Piece>, [u8; 20])> {
    ensure!(d.len() >= 0x20, "a stage model of {} bytes", d.len());
    let mut id = [0; 20];
    id.copy_from_slice(&d[..20]);
    let n = u16_at(d, 0x1C)? as usize;
    ensure!(n > 0 && n <= 256, "a stage of {n} pieces");
    let mut heads = Vec::with_capacity(n);
    for i in 0..n {
        let o = 0x20 + 32 * i;
        let strips = u32_at(d, o)? as usize;
        let verts = u32_at(d, o + 4)? as usize;
        let (nv, nn) = (u16_at(d, o + 8)? as usize, u16_at(d, o + 10)? as usize);
        let offset = [f32_at(d, o + 20)?, f32_at(d, o + 24)?, f32_at(d, o + 28)?];
        heads.push((strips, verts, nv, nn, offset));
    }
    // a strip table runs to the next block that starts after it
    let mut starts: Vec<usize> = heads
        .iter()
        .filter(|h| h.2 > 0)
        .flat_map(|h| [h.0, h.1])
        .chain([u32_at(d, 0x18)? as usize, d.len()])
        .filter(|&o| o > 0)
        .collect();
    starts.sort_unstable();
    let mut pieces = Vec::new();
    for (i, &(strips, verts, nv, nn, offset)) in heads.iter().enumerate() {
        if nv == 0 {
            continue;
        }
        let positions = block(d, verts, nv).with_context(|| format!("piece {i}'s vertices"))?;
        let normals = block(d, verts + 16 * nv, nn)
            .with_context(|| format!("piece {i}'s normals"))?
            .into_iter()
            .map(|n| {
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if l > 0.0 {
                    n.map(|c| c / l)
                } else {
                    [0.0, 1.0, 0.0]
                }
            })
            .collect();
        let end = starts
            .iter()
            .copied()
            .find(|&o| o > strips)
            .unwrap_or(d.len());
        let groups = model::strips(d, strips, end.min(d.len()), nv)
            .with_context(|| format!("piece {i}'s strips"))?;
        pieces.push(Piece {
            offset,
            positions,
            normals,
            groups,
        });
    }
    Ok((pieces, id))
}

/// The stage package `pkg` (stage `index`).
pub fn stage(pkg: &[u8], index: usize) -> Result<Stage> {
    let parts = olnk::parts(pkg)?;
    ensure!(parts.len() >= 2, "a stage package of {} parts", parts.len());
    let inner = olnk::parts(parts[1])?;
    let (packed, pages) = inner
        .split_first()
        .context("an empty stage model package")?;
    let (data, _) =
        nlz::decompress(packed, MODEL_LIMIT).context("the stage model's compressed data")?;
    let (pieces, id) = parse(&data)?;
    for (k, p) in pages.iter().enumerate() {
        ensure!(
            p.len() >= texture::PAGE,
            "texture page {k} has {} bytes",
            p.len()
        );
    }
    Ok(Stage {
        index,
        id,
        pieces,
        pages: pages.iter().map(|p| p.to_vec()).collect(),
    })
}

/// Every stage in `STAGE.DAT` (`d`). A stage that does not read is reported in `bad` and left out.
pub fn stages(d: &[u8], bad: &mut dyn FnMut(usize, anyhow::Error)) -> Result<Vec<Stage>> {
    let mut out = Vec::new();
    for (i, pkg) in olnk::entries(d).context("STAGE.DAT")?.iter().enumerate() {
        match stage(pkg, i) {
            Ok(s) => out.push(s),
            Err(e) => bad(i, e),
        }
    }
    Ok(out)
}
