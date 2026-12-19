//! What a fighter's motions are for: `HUMAN.DAT` slot 4, parts 2 (the fighter's own actions) and 3 (the actions
//! every fighter shares: hit reactions, downs, throws received; the same layout, with the fighter's own motion
//! numbers). Both are nlz-compressed.
//!
//! A part starts with `u32` counts `h[0..12]`; from byte `0x34` a table of 16 `u32` category starts (category `k`
//! is transitions `t[k]..t[k + 1]`; category 0 is the standing-neutral list). Then, from `0x2B4`:
//!
//! - `h[0]` actions of 32 bytes: `u16` motion at `+0x08`, first transition at `+0x0A` (a list runs to the next
//!   action's), hit record at `+0x10` (`0xFFFF` none; bit 15 set: a throw), ASCII name at `+0x1E` (offset into the
//!   last `h[11]` bytes of the part; names such as `mot_Std_A`);
//! - `h[1]` transitions of 12 bytes: `u8` direction (numpad 1-9, 0 any; 31, 38 and 39 are other operations), `u8` how
//!   many conditions it needs, `u16` buttons (`0x80` A, `0x40` B, `0x20` K, `0x10` G pressed; `0x1000` none), four
//!   bytes, `u16` target action (bit 15: not an action), `u16` first condition. A list is in priority order;
//!   - `h[2]` × 8, `h[3]` × 4 and `h[4]` × 4 bytes (other transitions and the conditions; not needed here);
//! - `h[5]` hit records of 36 bytes: byte 2 the kind (`0x08` the weapon, `0x04` / `0x02`
//!   a kick, by either leg), byte 4 the damage, bytes 6 and 7 the
//!   first and last frames that can hit, byte 30 how it is guarded (`0x02` hits a crouching opponent, `0x08`
//!   standing guard blocks it, `0x10` crouching guard does);
//! - smaller tables, then `h[10]` bytes of Japanese names and `h[11]` bytes of ASCII names.
//!
//! The Mitsurugi and Seung Mina work found this together; the hit record fields were checked against how fast the
//! limbs move.

use crate::{fighters, model, motion, nlz, olnk};
use anyhow::{Context, Result, ensure};
use std::ops::Range;

/// The largest decompressed part accepted.
const LIMIT: usize = 4 << 20;
/// Where the actions start.
const ACTIONS: usize = 0x2B4;

/// The pressed-button bits of a transition.
pub const A: u16 = 0x80;
pub const B: u16 = 0x40;
pub const K: u16 = 0x20;

#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub name: String,
    pub motion: usize,
    pub transitions: Range<usize>,
    /// its hit record (`None`: it does not hit, or it is a throw)
    pub hit: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    pub direction: u8,
    pub conditions: u8,
    pub buttons: u16,
    /// the action it starts (`None`: another operation)
    pub target: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub kind: u8,
    pub damage: u8,
    pub live: [u8; 2],
    pub guard: u8,
}

impl Hit {
    pub fn kick(&self) -> bool {
        self.kind & 0x06 != 0
    }
    /// `high`, `mid`, `low` or `special low`.
    pub fn level(&self) -> &'static str {
        match (
            self.guard & 0x02 != 0,
            self.guard & 0x08 != 0,
            self.guard & 0x10 != 0,
        ) {
            (false, ..) => "high",
            (true, true, true) => "special low",
            (true, false, true) => "low",
            _ => "mid",
        }
    }
}

/// A part's tables.
#[derive(Debug, Clone)]
pub struct Table {
    pub actions: Vec<Action>,
    pub transitions: Vec<Transition>,
    pub categories: Vec<Range<usize>>,
    pub hits: Vec<Hit>,
}

fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    let b = d
        .get(o..o + 2)
        .with_context(|| format!("read past the end at {o:#x}"))?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(d: &[u8], o: usize) -> Result<usize> {
    let b = d
        .get(o..o + 4)
        .with_context(|| format!("read past the end at {o:#x}"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

impl Table {
    /// The tables of a decompressed part 2 or 3.
    pub fn parse(d: &[u8]) -> Result<Table> {
        let h = (0..12)
            .map(|i| u32_at(d, 4 * i))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            h[0] > 0 && h[0] < 0x1000 && h[1] < 0x10000,
            "not an action table ({} actions)",
            h[0]
        );
        let trans_at = ACTIONS + 32 * h[0];
        let hits_at = trans_at + 12 * h[1] + 8 * h[2] + 4 * h[3] + 4 * h[4];
        let names_at = d
            .len()
            .checked_sub(h[11])
            .context("names run past the start")?;
        ensure!(
            hits_at + 36 * h[5] <= names_at,
            "the hit records run into the names"
        );
        let transitions = (0..h[1])
            .map(|j| {
                let o = trans_at + 12 * j;
                let target = u16_at(d, o + 8)?;
                Ok(Transition {
                    direction: d[o],
                    conditions: d[o + 1],
                    buttons: u16_at(d, o + 2)?,
                    target: (target & 0x8000 == 0).then_some(usize::from(target)),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut starts = (0..h[0])
            .map(|i| Ok(usize::from(u16_at(d, ACTIONS + 32 * i + 0x0A)?)))
            .collect::<Result<Vec<_>>>()?;
        starts.push(h[1]);
        let actions = (0..h[0])
            .map(|i| {
                let o = ACTIONS + 32 * i;
                let name_at = names_at + usize::from(u16_at(d, o + 0x1E)?);
                let name = d.get(name_at..).context("a name past the end")?;
                let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
                let hit = u16_at(d, o + 0x10)?;
                ensure!(
                    starts[i] <= starts[i + 1] && starts[i + 1] <= h[1],
                    "action {i}'s transitions are out of order"
                );
                Ok(Action {
                    name: String::from_utf8_lossy(name).into_owned(),
                    motion: usize::from(u16_at(d, o + 0x08)?),
                    transitions: starts[i]..starts[i + 1],
                    hit: (hit & 0x8000 == 0 && usize::from(hit) < h[5]).then_some(usize::from(hit)),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let t = (0..16)
            .map(|k| u32_at(d, 0x34 + 4 * k))
            .collect::<Result<Vec<_>>>()?;
        let categories = t
            .windows(2)
            .take_while(|w| w[0] <= w[1] && w[1] <= h[1])
            .map(|w| w[0]..w[1])
            .collect();
        let hits = (0..h[5])
            .map(|k| {
                let r = &d[hits_at + 36 * k..hits_at + 36 * (k + 1)];
                Hit {
                    kind: r[2],
                    damage: r[4],
                    live: [r[6], r[7]],
                    guard: r[30],
                }
            })
            .collect();
        Ok(Table {
            actions,
            transitions,
            categories,
            hits,
        })
    }

    /// The action named `name`.
    pub fn find(&self, name: &str) -> Option<&Action> {
        self.actions.iter().find(|a| a.name == name)
    }
}

/// Fighter `f`'s own actions (part 2) and its copy of the shared ones (part 3) in `HUMAN.DAT` (`human`).
pub fn tables(human: &[u8], f: usize) -> Result<(Table, Table)> {
    let entries = olnk::entries(human).context("HUMAN.DAT")?;
    let pkg = entries
        .get(f * fighters::SLOTS + fighters::MOTIONS)
        .with_context(|| format!("fighter {f} has no motion slot"))?;
    let parts = olnk::parts(pkg)?;
    let part = |k: usize| -> Result<Table> {
        let packed = parts
            .get(k)
            .with_context(|| format!("fighter {f}'s motion package has no part {k}"))?;
        let (d, _) =
            nlz::decompress(packed, LIMIT).with_context(|| format!("fighter {f} part {k}"))?;
        Table::parse(&d).with_context(|| format!("fighter {f} part {k}"))
    };
    Ok((part(2)?, part(3)?))
}

/// A strike a button press starts from the standing stance.
#[derive(Debug, Clone, PartialEq)]
pub struct Strike {
    /// `a`, `b`, `k` or a `+` join of them
    pub buttons: String,
    pub action: String,
    pub motion: usize,
    pub live: [u32; 2],
    pub damage: i32,
    pub level: &'static str,
    /// the driven bone (a hand or a foot) that travels furthest over the live frames
    pub bone: usize,
}

/// What a fighter's motions are for, as OpenKumite's `sc1/moves/fNN.json` takes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Moves {
    pub stance: usize,
    pub walk_forward: Option<usize>,
    pub walk_back: Option<usize>,
    pub guard: Option<usize>,
    pub hit: Option<usize>,
    pub down: Option<usize>,
    pub strikes: Vec<Strike>,
}

/// Button presses tried, single buttons first.
const PRESSES: [(u16, &str); 6] = [
    (A, "a"),
    (B, "b"),
    (K, "k"),
    (A | B, "a+b"),
    (B | K, "b+k"),
    (A | K, "a+k"),
];
/// Candidate hitting bones: hands for weapons, feet for kicks.
const HANDS: [usize; 2] = [6, 10];
const FEET: [usize; 2] = [14, 17];

/// The world position of each driven bone in a frame (the rig's pose without placement).
fn positions(bones: &[model::Bone], f: &motion::Frame) -> Vec<[f32; 3]> {
    let mut world: Vec<model::Mat> = Vec::with_capacity(motion::BONES);
    for (i, b) in bones.iter().take(motion::BONES).enumerate() {
        let [x, y, z] = f.rotations[i];
        let mut local = model::rotation(x, y, z);
        let at = match b.parent {
            None => f.root,
            Some(_) => b.position.map(|p| f32::from(p) / model::UNITS),
        };
        local[3][..3].copy_from_slice(&at);
        world.push(match b.parent {
            Some(p) if p < world.len() => model::mul(&local, &world[p]),
            _ => local,
        });
    }
    world.iter().map(|m| [m[3][0], m[3][1], m[3][2]]).collect()
}

/// Of `candidates`, the bone that travels furthest from the frame before `live` to its end.
fn hitting_bone(
    bones: &[model::Bone],
    m: &motion::Motion,
    live: [u32; 2],
    candidates: [usize; 2],
) -> usize {
    let first = (live[0] as usize).saturating_sub(1);
    let last = (live[1] as usize).min(m.frames.len().saturating_sub(1));
    let poses: Vec<_> = m
        .frames
        .get(first..=last)
        .unwrap_or_default()
        .iter()
        .map(|f| positions(bones, f))
        .collect();
    let travel = |b: usize| -> f32 {
        poses
            .windows(2)
            .filter_map(|w| Some((w[0].get(b)?, w[1].get(b)?)))
            .map(|(p, q)| {
                ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt()
            })
            .sum()
    };
    let [x, y] = candidates;
    if travel(y) > travel(x) { y } else { x }
}

/// Fighter `f`'s moves from `HUMAN.DAT` (`human`): its stance, walks, guard, a hit reaction, a down pose and the
/// strikes its standing stance's own list gives each button press (the first transition from neutral with no
/// conditions, as the game tries them in order). Only motions in `motions` (the ones that were read) are used.
pub fn moves(human: &[u8], f: usize, motions: &[motion::Motion]) -> Result<Moves> {
    let (own, shared) = tables(human, f)?;
    let costume = fighters::costume(
        olnk::entries(human)?
            .get(f * fighters::SLOTS)
            .context("no costume slot")?,
        f,
        0,
    )?;
    let motion = |i: usize| motions.iter().find(|m| m.index == i);
    let pick = |t: &Table, name: &str| {
        t.find(name)
            .map(|a| a.motion)
            .filter(|&i| motion(i).is_some())
    };
    let stance = pick(&own, "mot_Std_Kamae")
        .with_context(|| format!("fighter {f}: no standing stance read"))?;
    let neutral = own.categories.first().cloned().unwrap_or_default();
    let mut strikes: Vec<Strike> = Vec::new();
    for (press, buttons) in PRESSES {
        let Some(a) = own.transitions[neutral.clone()]
            .iter()
            // direction 0 is any direction: Voldo's, Siegfried's and Nightmare's B+K enter a stance from neutral too
            .find(|t| matches!(t.direction, 0 | 5) && t.buttons == press && t.conditions == 0)
            .and_then(|t| own.actions.get(t.target?))
        else {
            continue;
        };
        // a press of two buttons that falls back on a single button's strike adds nothing
        if strikes.iter().any(|s| s.action == a.name) {
            continue;
        }
        // nor does a stance, which has no hit record (Voldo's B+K Mantis Crawl)
        let (Some(h), Some(m)) = (a.hit.and_then(|k| own.hits.get(k)), motion(a.motion)) else {
            continue;
        };
        let live = [u32::from(h.live[0]), u32::from(h.live[1])];
        strikes.push(Strike {
            buttons: buttons.into(),
            action: a.name.clone(),
            motion: a.motion,
            live,
            damage: i32::from(h.damage),
            level: h.level(),
            bone: hitting_bone(
                &costume.model.bones,
                m,
                live,
                if h.kick() { FEET } else { HANDS },
            ),
        });
    }
    Ok(Moves {
        stance,
        walk_forward: pick(&own, "mot_Std_FWalkStart"),
        walk_back: pick(&own, "mot_Std_BWalkStart"),
        guard: pick(&own, "mot_StdG_Kamae"),
        hit: pick(&shared, "mot_Blw_Std_W01F"),
        down: pick(&shared, "mot_DwA_Kamae"),
        strikes,
    })
}

impl Moves {
    /// As OpenKumite's `sc1/moves/fNN.json`.
    pub fn json(&self) -> String {
        let opt = |v: Option<usize>| v.map_or("null".to_string(), |v| v.to_string());
        let strikes: Vec<String> = self
            .strikes
            .iter()
            .map(|s| {
                format!(
                    "    {{\"buttons\": \"{}\", \"motion\": {}, \"live\": [{}, {}], \"damage\": {}, \"level\": \"{}\", \"bone\": {}}}",
                    s.buttons, s.motion, s.live[0], s.live[1], s.damage, s.level, s.bone
                )
            })
            .collect();
        format!(
            "{{\n  \"stance\": {},\n  \"walk_forward\": {},\n  \"walk_back\": {},\n  \"guard\": {},\n  \"hit\": {},\n  \"down\": {},\n  \"strikes\": [\n{}\n  ]\n}}\n",
            self.stance,
            opt(self.walk_forward),
            opt(self.walk_back),
            opt(self.guard),
            opt(self.hit),
            opt(self.down),
            strikes.join(",\n")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_masks_name_levels() {
        let h = |guard| Hit {
            kind: 8,
            damage: 1,
            live: [1, 2],
            guard,
        };
        assert_eq!(h(0x49).level(), "high");
        assert_eq!(h(0x4b).level(), "mid");
        assert_eq!(h(0x6f).level(), "mid");
        assert_eq!(h(0x37).level(), "low");
        assert_eq!(h(0x13).level(), "low");
        assert_eq!(h(0x1b).level(), "special low");
    }

    #[test]
    fn json_lists_every_field() {
        let m = Moves {
            stance: 3,
            guard: Some(4),
            strikes: vec![Strike {
                buttons: "a".into(),
                action: "x".into(),
                motion: 5,
                live: [6, 7],
                damage: 8,
                level: "mid",
                bone: 6,
            }],
            ..Default::default()
        };
        let j = m.json();
        assert!(
            j.contains("\"stance\": 3")
                && j.contains("\"walk_back\": null")
                && j.contains("\"live\": [6, 7]"),
            "{j}"
        );
    }
}
