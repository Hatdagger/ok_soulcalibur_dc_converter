//! `HUMAN.DAT`: the fighters. Its `olnk` archive has ten slots per fighter. Slots 0–3 are costumes (packages of 9
//! parts; part 0 holds the compressed model then its texture pages); slot 4 holds an 8-part package (motions,
//! not decoded yet); slots 5, 6 and 8 hold image packages; the rest are empty.

use crate::{model, nlz, olnk, texture};
use anyhow::{Context, Result, ensure};

/// The fighter in each group of slots, as identified by eye from the decoded models (not yet from the game's own
/// tables). Groups 9 and 20 hold no costumes.
pub const NAMES: [&str; 21] = [
    "Mitsurugi",
    "Seung Mina",
    "Taki",
    "Maxi",
    "Voldo",
    "Sophitia",
    "Siegfried",
    "Rock",
    "Hwangseong",
    "",
    "Ivy",
    "Kilik",
    "Xianghua",
    "Lizardman",
    "Yoshimitsu",
    "Edge Master",
    "Nightmare",
    "Astaroth",
    "Inferno",
    "Cervantes",
    "",
];

/// Slots per fighter.
pub const SLOTS: usize = 10;
/// Costume slots (0..COSTUMES).
pub const COSTUMES: usize = 4;
/// The largest decompressed model accepted.
const MODEL_LIMIT: usize = 4 << 20;

/// A costume: its model and texture pages (raw 256×256 16-bit video memory; see [`texture::page`]).
pub struct Costume {
    pub fighter: usize,
    pub slot: usize,
    pub model: model::Model,
    pub pages: Vec<Vec<u8>>,
}

/// The costume package `pkg`'s model and pages.
pub fn costume(pkg: &[u8], fighter: usize, slot: usize) -> Result<Costume> {
    let parts = olnk::parts(pkg)?;
    ensure!(
        parts.len() == 9,
        "a costume package of {} parts",
        parts.len()
    );
    let first = olnk::parts(parts[0])?;
    let (packed, pages) = first.split_first().context("an empty costume")?;
    let (data, _) = nlz::decompress(packed, MODEL_LIMIT).context("the model's compressed data")?;
    let model = model::parse(&data).context("the model")?;
    for (k, p) in pages.iter().enumerate() {
        ensure!(
            p.len() >= texture::PAGE,
            "texture page {k} has {} bytes",
            p.len()
        );
    }
    let pages = pages.iter().map(|p| p.to_vec()).collect();
    Ok(Costume {
        fighter,
        slot,
        model,
        pages,
    })
}

/// The fighters' costumes in `HUMAN.DAT` (`d`): for each fighter, its costumes in slot order. A costume that does
/// not read is reported in `bad` and left out.
pub fn costumes(
    d: &[u8],
    bad: &mut dyn FnMut(usize, usize, anyhow::Error),
) -> Result<Vec<Vec<Costume>>> {
    let entries = olnk::entries(d).context("HUMAN.DAT")?;
    let mut out = Vec::new();
    for (f, slots) in entries.chunks(SLOTS).enumerate() {
        let mut list = Vec::new();
        for (s, pkg) in slots.iter().enumerate().take(COSTUMES) {
            if pkg.is_empty() {
                continue;
            }
            match costume(pkg, f, s) {
                Ok(c) => list.push(c),
                Err(e) => bad(f, s, e),
            }
        }
        out.push(list);
    }
    Ok(out)
}
