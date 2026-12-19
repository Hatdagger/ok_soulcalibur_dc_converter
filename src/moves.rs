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
//!   - `h[2]` × 8 bytes (other transitions), then `h[3]` conditions of 4 bytes (`u8` test, `u8` flags, `u16`
//!     argument; a transition's run of them starts at its last `u16`), then `h[4]` × 4 bytes;
//!
//!   The game tries a transition's conditions in order and takes it only if all hold. Tests with flag `0x80` are
//!   kept and checked later in the move (timing: Kilik's `Std_AB` runs on to `Std_AB2` on test `0x1E`). Test `0xAF`
//!   holds for a fighter whose character record's alternate flag is clear, `0xB0` when it is set (see
//!   [`crate::fighters::alternates`]): Seung Mina, Hwangseong, Rock, Lizardman and Yoshimitsu take the `sub`
//!   versions, and Xianghua's and Astaroth's two-button moves need the flag clear.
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
/// A transition that needs no button.
const NO_BUTTON: u16 = 0x1000;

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
    /// its conditions: entries `first..first + conditions` of [`Table::conditions`]
    pub first: usize,
}

/// One condition of a transition: a test of the fighter's state that must hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Condition {
    pub op: u8,
    pub flags: u8,
    pub arg: u16,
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
    pub conditions: Vec<Condition>,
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
                    first: usize::from(u16_at(d, o + 10)?),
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
        let pool_at = trans_at + 12 * h[1] + 8 * h[2];
        let conditions = (0..h[3])
            .map(|k| {
                let o = pool_at + 4 * k;
                Ok(Condition {
                    op: d[o],
                    flags: d[o + 1],
                    arg: u16_at(d, o + 2)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Table {
            actions,
            transitions,
            categories,
            hits,
            conditions,
        })
    }

    /// A transition's conditions.
    pub fn conditions_of(&self, t: &Transition) -> &[Condition] {
        self.conditions
            .get(t.first..t.first + usize::from(t.conditions))
            .unwrap_or_default()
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

/// A later hit of a strike that hits more than once (the same motion runs on into another action).
#[derive(Debug, Clone, PartialEq)]
pub struct FollowHit {
    pub live: [u32; 2],
    pub damage: i32,
    pub level: &'static str,
    pub bone: usize,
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
    /// its later hits, in order (Kilik's five-hit `A+B`, Maxi's `B+K` flurry)
    pub then: Vec<FollowHit>,
    /// the strikes a press during it chains into (strings: Mitsurugi's `A`, `A` runs `Std_A` into `Std_A_A`)
    pub next: Vec<Strike>,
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

/// Test `0xAF`: the fighter's alternate flag is clear; `0xB0`: it is set.
const PLAIN: u8 = 0xAF;
const ALTERNATE: u8 = 0xB0;
/// A condition kept for later in the move rather than tested when the transition is tried.
const LATER: u8 = 0x80;

/// Whether a condition holds for a fighter standing in neutral (`alternate`: its character record's flag, if known).
/// `None`: it tests something this reader does not follow.
fn holds(c: &Condition, alternate: Option<bool>) -> Option<bool> {
    match (c.op, c.flags) {
        (PLAIN, 0) => alternate.map(|a| !a),
        (ALTERNATE, 0) => alternate,
        _ => None,
    }
}

/// Whether a transition is taken from standing neutral: all its conditions are known to hold.
fn taken(t: &Table, tr: &Transition, alternate: Option<bool>) -> bool {
    t.conditions_of(tr)
        .iter()
        .all(|c| holds(c, alternate) == Some(true))
}

/// The actions a strike's motion runs on into without a press: each later hit of a multi-hit strike, in order. The
/// game moves on through a pressless transition whose conditions are all checked later in the move (timing) to an
/// action on the same motion with a later hit.
fn follow_ups<'a>(t: &'a Table, first: &'a Action) -> Vec<&'a Action> {
    let mut out: Vec<&Action> = Vec::new();
    let mut at = first;
    let mut end = at.hit.and_then(|k| t.hits.get(k)).map_or(0, |h| h.live[1]);
    while out.len() < 16 {
        let next = t
            .transitions
            .get(at.transitions.clone())
            .unwrap_or_default()
            .iter()
            .find_map(|tr| {
                let a = t.actions.get(tr.target?)?;
                let h = t.hits.get(a.hit?)?;
                let later = t.conditions_of(tr).iter().all(|c| c.flags & LATER != 0);
                (matches!(tr.buttons, 0 | NO_BUTTON)
                    && later
                    && a.motion == first.motion
                    && h.live[0] > end)
                    .then_some((a, h.live[1]))
            });
        let Some((a, e)) = next else { break };
        out.push(a);
        at = a;
        end = e;
    }
    out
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
        let mut local = model::motion_rotation(x, y, z);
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
    moves_for(human, f, motions, None)
}

/// How deep strings chain (Kilik's longest is four presses).
const CHAIN: usize = 5;

/// Action `a` as a strike `buttons` start, with its later hits and the strikes a press during it chains into (`None`:
/// it does not hit, or its motion was not read). `path`: the actions chained so far, so a loop is not followed.
fn strike(
    t: &Table,
    a: &Action,
    buttons: &str,
    motions: &[motion::Motion],
    bones: &[model::Bone],
    alternate: Option<bool>,
    path: &mut Vec<usize>,
) -> Option<Strike> {
    let h = t.hits.get(a.hit?)?;
    let m = motions.iter().find(|m| m.index == a.motion)?;
    let live = [u32::from(h.live[0]), u32::from(h.live[1])];
    let then = follow_ups(t, a)
        .into_iter()
        .filter_map(|b| t.hits.get(b.hit?))
        .map(|h| {
            let live = [u32::from(h.live[0]), u32::from(h.live[1])];
            FollowHit {
                live,
                damage: i32::from(h.damage),
                level: h.level(),
                bone: hitting_bone(bones, m, live, if h.kick() { FEET } else { HANDS }),
            }
        })
        .filter(|x| (x.live[1] as usize) < m.frames.len())
        .collect();
    let me = t.actions.iter().position(|x| std::ptr::eq(x, a))?;
    path.push(me);
    let mut next: Vec<Strike> = Vec::new();
    if path.len() < CHAIN {
        let list = t.transitions.get(a.transitions.clone()).unwrap_or_default();
        for (press, name) in PRESSES {
            let Some(target) = list
                .iter()
                .find(|tr| {
                    matches!(tr.direction, 0 | 5) && tr.buttons == press && taken(t, tr, alternate)
                })
                .and_then(|tr| tr.target)
            else {
                continue;
            };
            if path.contains(&target) || next.iter().any(|n| n.action == t.actions[target].name) {
                continue;
            }
            if let Some(n) = t
                .actions
                .get(target)
                .and_then(|b| strike(t, b, name, motions, bones, alternate, path))
            {
                next.push(n);
            }
        }
    }
    path.pop();
    Some(Strike {
        buttons: buttons.into(),
        action: a.name.clone(),
        motion: a.motion,
        live,
        damage: i32::from(h.damage),
        level: h.level(),
        bone: hitting_bone(bones, m, live, if h.kick() { FEET } else { HANDS }),
        then,
        next,
    })
}

/// [`moves`], knowing the fighter's alternate flag ([`crate::fighters::alternates`]), so the moves that test it
/// (two-button moves for many fighters) count too.
pub fn moves_for(
    human: &[u8],
    f: usize,
    motions: &[motion::Motion],
    alternate: Option<bool>,
) -> Result<Moves> {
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
            .find(|t| {
                matches!(t.direction, 0 | 5) && t.buttons == press && taken(&own, t, alternate)
            })
            .and_then(|t| own.actions.get(t.target?))
        else {
            continue;
        };
        // a press of two buttons that falls back on a single button's strike adds nothing
        if strikes.iter().any(|s| s.action == a.name) {
            continue;
        }
        // nor does a stance, which has no hit record (Voldo's B+K Mantis Crawl)
        if let Some(st) = strike(
            &own,
            a,
            buttons,
            motions,
            &costume.model.bones,
            alternate,
            &mut Vec::new(),
        ) {
            strikes.push(st);
        }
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

impl Strike {
    /// As one entry of `strikes` (or of a strike's `next`).
    fn json(&self) -> String {
        let then: Vec<String> = self
            .then
            .iter()
            .map(|x| {
                format!(
                    "{{\"live\": [{}, {}], \"damage\": {}, \"level\": \"{}\", \"bone\": {}}}",
                    x.live[0], x.live[1], x.damage, x.level, x.bone
                )
            })
            .collect();
        let next: Vec<String> = self.next.iter().map(Strike::json).collect();
        format!(
            "{{\"buttons\": \"{}\", \"motion\": {}, \"live\": [{}, {}], \"damage\": {}, \"level\": \"{}\", \"bone\": {}, \"then\": [{}], \"next\": [{}]}}",
            self.buttons,
            self.motion,
            self.live[0],
            self.live[1],
            self.damage,
            self.level,
            self.bone,
            then.join(", "),
            next.join(", ")
        )
    }
}

impl Moves {
    /// As OpenKumite's `sc1/moves/fNN.json`.
    pub fn json(&self) -> String {
        let opt = |v: Option<usize>| v.map_or("null".to_string(), |v| v.to_string());
        let strikes: Vec<String> = self
            .strikes
            .iter()
            .map(|s| format!("    {}", s.json()))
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
                then: vec![FollowHit {
                    live: [9, 10],
                    damage: 4,
                    level: "high",
                    bone: 10,
                }],
                next: Vec::new(),
            }],
            ..Default::default()
        };
        let j = m.json();
        assert!(
            j.contains("\"stance\": 3")
                && j.contains("\"walk_back\": null")
                && j.contains("\"live\": [6, 7]")
                && j.contains("\"then\": [{\"live\": [9, 10], \"damage\": 4"),
            "{j}"
        );
    }
}
