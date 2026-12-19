//! `HUMAN.DAT`: the fighters. Its `olnk` archive has ten slots per fighter. Slots 0–3 are costumes (packages of 9
//! parts; part 0 holds the compressed model then its texture pages, part 2 a low-detail copy); slot 4 holds an
//! 8-part package (motions, not decoded yet); slots 5, 6 and 8 are weapons (the compressed model, then its texture
//! pages, if it has its own); the rest are empty.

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

/// A model and its pages from a package of the compressed model then the pages.
fn piece(parts: &[&[u8]], fighter: usize, slot: usize) -> Result<Costume> {
    let (packed, pages) = parts.split_first().context("an empty package")?;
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

/// The costume package `pkg`'s model and pages.
pub fn costume(pkg: &[u8], fighter: usize, slot: usize) -> Result<Costume> {
    let parts = olnk::parts(pkg)?;
    ensure!(
        parts.len() == 9,
        "a costume package of {} parts",
        parts.len()
    );
    piece(&olnk::parts(parts[0])?, fighter, slot)
}

/// The weapon package `pkg`'s model and pages (none when it uses the costume's).
pub fn weapon(pkg: &[u8], fighter: usize, slot: usize) -> Result<Costume> {
    piece(&olnk::parts(pkg)?, fighter, slot)
}

/// Weapon slots.
pub const WEAPONS: [usize; 3] = [5, 6, 8];

/// The fighters' weapons in `HUMAN.DAT` (`d`), as [`costumes`] lists costumes.
pub fn weapons(
    d: &[u8],
    bad: &mut dyn FnMut(usize, usize, anyhow::Error),
) -> Result<Vec<Vec<Costume>>> {
    let entries = olnk::entries(d).context("HUMAN.DAT")?;
    let mut out = Vec::new();
    for (f, slots) in entries.chunks(SLOTS).enumerate() {
        let mut list = Vec::new();
        for s in WEAPONS {
            if NAMES.get(f).is_none_or(|n| n.is_empty()) {
                continue;
            }
            match slots.get(s) {
                Some(pkg) if !pkg.is_empty() => match weapon(pkg, f, s) {
                    Ok(c) => list.push(c),
                    Err(e) => bad(f, s, e),
                },
                _ => {}
            }
        }
        out.push(list);
    }
    Ok(out)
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

/// Motion slot.
pub const MOTIONS: usize = 4;

/// Fighter `f`'s motions in `HUMAN.DAT` (`d`), from slot 4's first part. A motion that does not read is reported
/// in `bad`.
pub fn motions(
    d: &[u8],
    f: usize,
    bad: &mut dyn FnMut(usize, anyhow::Error),
) -> Result<Vec<crate::motion::Motion>> {
    let entries = olnk::entries(d).context("HUMAN.DAT")?;
    let pkg = entries
        .get(f * SLOTS + MOTIONS)
        .with_context(|| format!("fighter {f} has no motion slot"))?;
    let parts = olnk::parts(pkg)?;
    let part = parts.first().context("an empty motion package")?;
    crate::motion::motions(part, bad)
}

/// Where the shared motion bank's numbers start: an action's motion `SHARED + k` is the bank's motion `k`, not the
/// fighter's own.
pub const SHARED: usize = 4096;

/// The shared motion bank in `CINIT.DAT` (`cinit`; entry 0, part 0, the same table as a fighter's own motions), each
/// numbered `SHARED + k`. Every fighter's special throws (`mot_WAZA01_R`, `mot_INFE01_FThrow`, …) come from it, and
/// so do most of Ivy's moves, her standing A, B and K among them (from `SHARED + 512` on). A motion that does not
/// read is reported in `bad`.
pub fn shared_motions(
    cinit: &[u8],
    bad: &mut dyn FnMut(usize, anyhow::Error),
) -> Result<Vec<crate::motion::Motion>> {
    let entries = olnk::entries(cinit).context("CINIT.DAT")?;
    let pkg = entries.first().context("CINIT.DAT is empty")?;
    let parts = olnk::parts(pkg)?;
    let part = parts.first().context("CINIT.DAT has no motion part")?;
    let mut out = crate::motion::motions(part, &mut |k, e| bad(SHARED + k, e))?;
    for m in &mut out {
        m.index += SHARED;
    }
    Ok(out)
}

/// Fighter `f`'s own motions, then those of the shared bank (`cinit`: `CINIT.DAT`, when there is one) that its action
/// tables use.
pub fn motions_with_shared(
    d: &[u8],
    cinit: Option<&[u8]>,
    f: usize,
    bad: &mut dyn FnMut(usize, anyhow::Error),
) -> Result<Vec<crate::motion::Motion>> {
    let mut out = motions(d, f, bad)?;
    let Some(cinit) = cinit else {
        return Ok(out);
    };
    let (own, common) = crate::moves::tables(d, f)?;
    let used: std::collections::BTreeSet<usize> = own
        .actions
        .iter()
        .chain(&common.actions)
        .map(|a| a.motion)
        .filter(|&m| m >= SHARED)
        .collect();
    out.extend(
        shared_motions(cinit, &mut |k, e| {
            if used.contains(&k) {
                bad(k, e)
            }
        })?
        .into_iter()
        .filter(|m| used.contains(&m.index)),
    );
    Ok(out)
}

/// Bytes in a character record of the game program's character table.
const RECORD: usize = 40;
/// Records the table holds: record 0 is no one, record `g + 1` is fighter group `g` (the game's character number is
/// one more than the `HUMAN.DAT` group: record 4 names MAXI, 15 YOSHIMITSU, 19 INFERNO, 20 CERVANTES), then a
/// last one (a variant of Maxi).
const RECORDS: usize = 22;
/// Records whose bytes 9 and 11 hold their own number, which finds the table in the program.
const SELF_NUMBERED: [usize; 13] = [2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15];

/// Where the character table starts in the game program (`1ST_READ.BIN`), found by its shape (records numbering
/// themselves).
fn character_table(program: &[u8]) -> Result<usize> {
    let len = RECORD * RECORDS;
    (0..program.len().saturating_sub(len))
        .step_by(4)
        .find(|&o| {
            SELF_NUMBERED.iter().all(|&k| {
                program[o + RECORD * k + 9] as usize == k
                    && program[o + RECORD * k + 11] as usize == k
            })
        })
        .context("no character table in the game program")
}

/// Each fighter group's alternate flag, from the character table in the game program (`1ST_READ.BIN`): byte 10 of
/// the group's 40-byte record (record `group + 1`), which the game copies into the fighter when a fight starts.
/// Move conditions `0xAF` and `0xB0` test it (see [`crate::moves`]). It is set for Seung Mina, Rock, Hwangseong,
/// Lizardman and Yoshimitsu: the fighters whose tables hold moves only `0xB0` reaches (the `sub` versions).
pub fn alternates(program: &[u8]) -> Result<Vec<bool>> {
    let at = character_table(program)?;
    Ok((1..RECORDS)
        .map(|k| program[at + RECORD * k + 10] != 0)
        .collect())
}

/// Where the game program (`1ST_READ.BIN`) is loaded.
const PROGRAM_BASE: u32 = 0x8c01_0000;

/// Where a weapon piece rests on its fighter when the motion playing does not place it (see
/// [`crate::motion::Item`]): a body slot ([`crate::motion::Item::slot`]), then a rotation and a place relative to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mount {
    /// `None`: the fighter has no such piece
    pub slot: Option<u8>,
    pub rotation: [i16; 3],
    /// game units
    pub position: [f32; 3],
}

/// Each fighter group's resting places for its weapon's first two pieces (weapon bones 0 and 1), from the game
/// program: a table of one pointer per character record (record `group + 1`) to two slot bytes (`0xFF`: none), and
/// beside those slot bytes, one 24-byte record per character record of two pieces' `s16` rotation `x, y, z` and
/// place `x, y, z` (1/1000 game units). This is where sheaths, holsters and shields are worn while a hand holds
/// the blade.
pub fn mounts(program: &[u8]) -> Result<Vec<[Mount; 2]>> {
    let (slots, records) = mount_tables(program)?;
    let i16_at = |o: usize| i16::from_le_bytes([program[o], program[o + 1]]);
    (1..RECORDS)
        .map(|k| {
            let at = slots[k];
            let rec = records + 24 * k;
            ensure!(
                rec + 24 <= program.len(),
                "a weapon mount record past the program's end"
            );
            Ok([0, 1].map(|piece| {
                let r = rec + 12 * piece;
                let slot = program[at + piece];
                Mount {
                    slot: (slot != 0xFF).then_some(slot),
                    rotation: [i16_at(r), i16_at(r + 2), i16_at(r + 4)],
                    position: [i16_at(r + 6), i16_at(r + 8), i16_at(r + 10)]
                        .map(|v| f32::from(v) / 1000.0),
                }
            }))
        })
        .collect()
}

/// The weapon mount tables in the game program, found by their shape: a null pointer (record 0, no one), then
/// `RECORDS - 1` pointers to slot pairs within 16 bytes, each byte a body slot below 22 or `0xFF`. Returns each record's slot pair offset and where
/// record 0 of the 24-byte table lies (8 bytes before the pairs: record 1 follows them).
fn mount_tables(program: &[u8]) -> Result<(Vec<usize>, usize)> {
    let u32_at = |o: usize| {
        program
            .get(o..o + 4)
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let slot_ok = |b: u8| b < 22 || b == 0xFF;
    (0..program.len().saturating_sub(4 * RECORDS))
        .step_by(4)
        .find_map(|o| {
            if u32_at(o) != 0 {
                return None;
            }
            let ptrs: Vec<u32> = (1..RECORDS).map(|k| u32_at(o + 4 * k)).collect();
            let lo = *ptrs.iter().min()?;
            let hi = *ptrs.iter().max()?;
            if lo < PROGRAM_BASE || hi - lo >= 16 || ptrs.iter().any(|p| p % 2 != 0) {
                return None;
            }
            let base = (lo - PROGRAM_BASE) as usize;
            if base < 8 || base + 16 + 24 * RECORDS > program.len() {
                return None;
            }
            let offs: Vec<usize> = std::iter::once(base)
                .chain(ptrs.iter().map(|&p| (p - PROGRAM_BASE) as usize))
                .collect();
            if !offs
                .iter()
                .all(|&a| slot_ok(program[a]) && slot_ok(program[a + 1]))
            {
                return None;
            }
            Some((offs, base - 8))
        })
        .context("no weapon mount table in the game program")
}

/// Which fighter groups borrow another fighter's moves, from the character table in the game program: byte 8 of
/// the group's record is the record whose moves it fights with, `0xFF` when the game picks one for each round
/// (Edge Master and Inferno, who have no motion slot of their own). See [`lenders`] for whom they pick.
pub fn borrowers(program: &[u8]) -> Result<Vec<bool>> {
    let at = character_table(program)?;
    Ok((1..RECORDS)
        .map(|k| program[at + RECORD * k + 8] == 0xFF)
        .collect())
}

/// Whether fighter group `f` has costumes but no motions of its own in `HUMAN.DAT` (`d`): it fights with another
/// fighter's moves, picked each round (Edge Master and Inferno; the same as [`borrowers`] says from the game program).
pub fn borrows(d: &[u8], f: usize) -> Result<bool> {
    let entries = olnk::entries(d).context("HUMAN.DAT")?;
    let slot = |s: usize| entries.get(f * SLOTS + s).is_some_and(|e| !e.is_empty());
    Ok(slot(0) && !slot(MOTIONS))
}

/// The fighter groups a borrowing fighter can take its moves from in `HUMAN.DAT` (`d`): every group with motions
/// of its own. The game's picker (`1ST_READ.BIN` 0x8C095600) draws one of the characters unlocked so far, never
/// Edge Master or Inferno, at random each round; with everyone unlocked that is these groups.
pub fn lenders(d: &[u8]) -> Result<Vec<usize>> {
    let entries = olnk::entries(d).context("HUMAN.DAT")?;
    Ok((0..entries.len() / SLOTS)
        .filter(|&f| {
            let slot = |s: usize| entries.get(f * SLOTS + s).is_some_and(|e| !e.is_empty());
            slot(0) && slot(MOTIONS)
        })
        .collect())
}

/// Lenders the game's picker counts as one when it avoids repeating a recent pick: Siegfried and Nightmare,
/// Rock and Astaroth (who share a style).
pub const SAME_STYLE: [(usize, usize); 2] = [(6, 16), (7, 17)];

/// How many recent picks the game's picker avoids repeating: three quarters of the lenders, at most 32.
pub fn recent(lenders: usize) -> usize {
    (lenders * 3 / 4).min(32)
}
