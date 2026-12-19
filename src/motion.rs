//! Motions: `HUMAN.DAT` slot 4, part 0 of each fighter. The part is `u32` count, then count + 2 `u32` offsets
//! (0, the end, then each motion).
//!
//! A motion:
//!
//! - `u16` frames, `u16` S (bytes per stored frame: `S / 2` `s16` channels), `u16` E (a block's delta budget),
//!   `u16` mode (low 4 bits), 4 more bytes; channel data from `0x0E`
//! - blocks of 8 frames, each S + E bytes: the block's first frame as `S / 2` `s16`s, then an LSB-first bit stream
//!   of the next frames: per frame, per channel, a 2-bit code `c` and a signed `(c + 1) * 4`-bit delta added to the
//!   running value. The last block may be short.
//!
//! Channels, in order: the root position (an angle, 65536 to a turn; a height; a distance: the position is
//! `(d sin a, h, d cos a) / 1000` game units), one scalar, then a rotation for each of the model's first 18 bones
//! (`rx, ry, rz` as a bone's rest rotation), except that bones 5, 9, 13 and 16 (elbows and knees) store `rz` only.
//! Channels after those are not identified yet.
//!
//! Motions with bit `0x10` of the byte at `+8` (`0x14` or `0x1C` there) are keyframed instead, and place the hands
//! and feet rather than rotating the limbs (bit `0x04`, always set with it): see [`keyed`] and [`crate::reach`].
//! About 55 per fighter, among them the walks.

use anyhow::{Context, Result, ensure};

/// Bones a motion drives.
pub const BONES: usize = 18;
/// The header bit (byte `+8`) of keyframed motions.
pub const SECOND_PACKING: u8 = 0x10;
/// Bones that store only `rz`.
pub const HINGES: [usize; 4] = [5, 9, 13, 16];
/// Frames per block.
const BLOCK: usize = 8;

/// One frame: the root position (game units) and each driven bone's rotation.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub root: [f32; 3],
    pub rotations: [[i16; 3]; BONES],
    /// Where a keyframed motion puts the hands and feet: the limbs' rotations are solved from it for a skeleton
    /// ([`crate::reach::solve`]); until then they are zero.
    pub reach: Option<Reach>,
    /// Where the motion holds its weapon pieces this frame: item `k` places weapon bone `k`. Pieces with no item
    /// rest where the fighter wears them ([`crate::fighters::mounts`]).
    pub items: Vec<Item>,
}

/// A weapon piece the motion places: a rotation (as a motion bone's, [`crate::model::motion_rotation`]) and a place
/// relative to a slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    /// the slot it hangs from: 0 the fighter's origin, 1 the root's place, `2 + b` body bone `b` (8: the right
    /// hand, 12 the left, 13 the hips, 3 the chest), `20 + k` weapon bone `k`; `None` its own parent bone in the
    /// weapon (pieces after the second, such as the links of Ivy's whip)
    pub slot: Option<u8>,
    /// game units
    pub position: [f32; 3],
    pub rotation: [i16; 3],
}

/// Body slots in the frame matrices the game builds (root, root place, 18 bones); weapon pieces follow.
pub const SLOTS: u8 = 20;

/// The hands' and feet's places and rotations in a keyframed motion's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// left hand, right hand, left foot, right foot (bones 6, 10, 14, 17): relative to the root, in the model's
    /// axes, game units
    pub targets: [[f32; 3]; 4],
    /// the hands' rotations relative to their forearms, the feet's in the model's axes
    pub rotations: [[i16; 3]; 4],
}

/// The bones a keyframed motion rotates (its channels' order): waist, chest, head, left collar, right collar, hips.
pub const REACH_BONES: [usize; 6] = [0, 1, 2, 3, 7, 11];
/// The bones whose places a keyframed motion gives (hands, then feet).
pub const REACH_ENDS: [usize; 4] = [6, 10, 14, 17];

#[derive(Debug, Clone)]
pub struct Motion {
    pub index: usize,
    pub frames: Vec<Frame>,
    /// the raw channels of each frame
    pub channels: Vec<Vec<i32>>,
}

/// An LSB-first bit reader.
struct Bits<'a> {
    d: &'a [u8],
    at: usize,
    bit: u32,
}

impl Bits<'_> {
    /// `n` bits as a signed number.
    fn signed(&mut self, n: u32) -> Result<i32> {
        let mut v: u32 = 0;
        let mut got = 0;
        while got < n {
            let byte = *self.d.get(self.at).context("a motion's bits run out")?;
            let take = (8 - self.bit).min(n - got);
            v |= ((u32::from(byte) >> self.bit) & ((1 << take) - 1)) << got;
            got += take;
            self.bit += take;
            if self.bit == 8 {
                self.bit = 0;
                self.at += 1;
            }
        }
        Ok(((v << (32 - n)) as i32) >> (32 - n))
    }
}

fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    let b = d.get(o..o + 2).context("a motion header")?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

/// Unpacks a motion's channels, frame by frame.
pub fn unpack(m: &[u8]) -> Result<Vec<Vec<i32>>> {
    let frames = u16_at(m, 0)? as usize;
    let stride = u16_at(m, 2)? as usize;
    let budget = u16_at(m, 4)? as usize;
    ensure!(
        stride > 0 && stride.is_multiple_of(2) && stride <= 0x200,
        "a motion of {stride} bytes a frame"
    );
    let n = stride / 2;
    let mut out = Vec::with_capacity(frames);
    let mut base = 0x0E;
    while out.len() < frames && base + stride <= m.len() {
        let mut cur: Vec<i32> = (0..n)
            .map(|c| u16_at(m, base + 2 * c).map(|v| i32::from(v as i16)))
            .collect::<Result<_>>()?;
        out.push(cur.clone());
        let mut bits = Bits {
            d: &m[..m.len().min(base + stride + budget)],
            at: base + stride,
            bit: 0,
        };
        for _ in 1..BLOCK {
            if out.len() >= frames {
                break;
            }
            let mut next = cur.clone();
            let mut ok = true;
            for v in next.iter_mut() {
                match bits
                    .signed(2)
                    .and_then(|c| bits.signed(((c as u32 & 3) + 1) * 4))
                {
                    Ok(delta) => *v += delta,
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                break;
            }
            out.push(next.clone());
            cur = next;
        }
        base += stride + budget;
    }
    ensure!(!out.is_empty(), "a motion with no frames");
    Ok(out)
}

/// A key's value: bits 16–30, doubled (bit 31 says which way an angle wraps on the way to it).
fn key_value(w: u32) -> i32 {
    i32::from((((w >> 16) & 0x7fff) << 1) as u16 as i16)
}

/// A key's slope per frame: its low 16 bits as a sign, a 5-bit exponent (bias 16) and a 10-bit mantissa.
fn key_slope(w: u32) -> f32 {
    let lo = w & 0xffff;
    if lo == 0 {
        return 0.0;
    }
    let m = 1.0 + (lo & 0x3ff) as f32 / 1024.0;
    let v = m * 2f32.powi(((lo >> 10) & 31) as i32 - 16);
    if lo & 0x8000 != 0 { -v } else { v }
}

/// Unpacks a keyframed motion's channels, frame by frame. After the header, each channel in turn: a count `n` of
/// keys, `n - 1` frame spans between them (a byte each, padded to an even length), then `n` `u32` keys. Between
/// keys the value follows a cubic Hermite curve through both keys' values and slopes.
pub fn keyed(m: &[u8]) -> Result<Vec<Vec<i32>>> {
    let frames = u16_at(m, 0)? as usize;
    let n = u16_at(m, 2)? as usize / 2;
    ensure!(
        frames > 0 && (50..=0x100).contains(&n),
        "a keyframed motion of {frames} frames, {n} channels"
    );
    let mut out = vec![vec![0i32; n]; frames];
    let mut p = 0x0E;
    for c in 0..n {
        let count = *m.get(p).context("a keyframed motion's channels run out")? as usize;
        ensure!(count > 0, "a channel of no keys");
        let spans = m.get(p + 1..p + count).context("a channel's spans")?;
        let at = p + count.div_ceil(2) * 2;
        let keys: Vec<u32> = (0..count)
            .map(|k| {
                let b = m
                    .get(at + 4 * k..at + 4 * k + 4)
                    .context("a channel's keys")?;
                Ok(u32::from_le_bytes(b.try_into()?))
            })
            .collect::<Result<_>>()?;
        p = at + 4 * count;
        for (f, row) in out.iter_mut().enumerate() {
            // (as the game: walk the spans while the time left reaches the next key)
            let mut t = f as f32;
            let mut k = 0;
            while k < spans.len() && f32::from(spans[k]) <= t {
                t -= f32::from(spans[k]);
                k += 1;
                if t <= 1e-6 {
                    break;
                }
            }
            if t <= 1e-6 || k + 1 >= count {
                row[c] = key_value(keys[k.min(count - 1)]);
                continue;
            }
            let d = f32::from(spans[k]);
            let (s, w0, w1) = (t / d, keys[k], keys[k + 1]);
            let (s2, s3) = (s * s, s * s * s);
            let p0 = key_value(w0) as f32;
            let mut p1 = key_value(w1) as f32;
            if w1 & 0x8000_0000 != 0 {
                if p1 > p0 {
                    p1 -= 65536.0;
                }
            } else if p0 > p1 {
                p1 += 65536.0;
            }
            let v = (s3 - 2.0 * s2 + s) * key_slope(w0) * d
                + p0 * (2.0 * s3 - 3.0 * s2 + 1.0)
                + p1 * (3.0 * s2 - 2.0 * s3)
                + d * (s3 - s2) * key_slope(w1);
            row[c] = i32::from(v as i32 as u16 as i16);
        }
    }
    Ok(out)
}

fn root(ch: &[i32]) -> [f32; 3] {
    let a = ch[0] as f32 * std::f32::consts::TAU / 65536.0;
    let (h, d) = (ch[1] as f32 / 1000.0, ch[2] as f32 / 1000.0);
    [d * a.sin(), h, d * a.cos()]
}

/// A keyframed frame from its channels: the root, the scalar, the six rotated bones, then the hands and feet (each a
/// place in 1/16000 game units and a rotation).
pub fn reach_frame(ch: &[i32]) -> Result<Frame> {
    ensure!(ch.len() >= 46, "a frame of {} channels", ch.len());
    let mut rotations = [[0i16; 3]; BONES];
    let three = |c: usize| [ch[c] as i16, ch[c + 1] as i16, ch[c + 2] as i16];
    for (k, &b) in REACH_BONES.iter().enumerate() {
        rotations[b] = three(4 + 3 * k);
    }
    let mut reach = Reach {
        targets: [[0.0; 3]; 4],
        rotations: [[0; 3]; 4],
    };
    for k in 0..4 {
        let c = 22 + 6 * k;
        reach.targets[k] = [ch[c], ch[c + 1], ch[c + 2]].map(|v| v as f32 / 16000.0);
        reach.rotations[k] = three(c + 3);
    }
    Ok(Frame {
        root: root(ch),
        rotations,
        reach: Some(reach),
        items: Vec::new(),
    })
}

/// A frame's root position and rotations from its channels.
pub fn frame(ch: &[i32]) -> Result<Frame> {
    ensure!(ch.len() >= 50, "a frame of {} channels", ch.len());
    let mut rotations = [[0i16; 3]; BONES];
    let mut c = 4;
    for (b, r) in rotations.iter_mut().enumerate() {
        if HINGES.contains(&b) {
            *r = [0, 0, ch[c] as i16];
            c += 1;
        } else {
            *r = [ch[c] as i16, ch[c + 1] as i16, ch[c + 2] as i16];
            c += 3;
        }
    }
    Ok(Frame {
        root: root(ch),
        rotations,
        reach: None,
        items: Vec::new(),
    })
}

/// A motion's weapon items: their count is the byte at `+6`, the first two items' slots the bytes at `+12` and
/// `+13`; each item is the frame's last channels, six an item: place `x, y, z` (1/1000 game units), then rotation
/// `x, y, z`.
fn items(m: &[u8], ch: &[i32]) -> Vec<Item> {
    let n = usize::from(m[6]);
    let first = ch.len().saturating_sub(6 * n);
    (0..n)
        .filter_map(|k| {
            let c = ch.get(first + 6 * k..first + 6 * k + 6)?;
            Some(Item {
                slot: if k < 2 { Some(m[12 + k]) } else { None },
                position: [c[0], c[1], c[2]].map(|v| v as f32 / 1000.0),
                rotation: [c[3] as i16, c[4] as i16, c[5] as i16],
            })
        })
        .collect()
}

/// A motion's frames.
pub fn motion(m: &[u8], index: usize) -> Result<Motion> {
    ensure!(m.len() >= 0x0E, "a motion of {} bytes", m.len());
    let (channels, frames) = if m[8] & SECOND_PACKING != 0 {
        let channels = keyed(m).with_context(|| format!("motion {index}"))?;
        let frames = channels
            .iter()
            .map(|c| {
                reach_frame(c).map(|f| Frame {
                    items: items(m, c),
                    ..f
                })
            })
            .collect::<Result<Vec<_>>>()?;
        (channels, frames)
    } else {
        let channels = unpack(m)?;
        let frames = channels
            .iter()
            .map(|c| {
                frame(c).map(|f| Frame {
                    items: items(m, c),
                    ..f
                })
            })
            .collect::<Result<Vec<_>>>()?;
        (channels, frames)
    };
    Ok(Motion {
        index,
        frames,
        channels,
    })
}

/// The motions in a fighter's motion part (slot 4, part 0). One that does not read is reported in `bad`.
pub fn motions(part: &[u8], bad: &mut dyn FnMut(usize, anyhow::Error)) -> Result<Vec<Motion>> {
    let count = u32::from_le_bytes(part.get(..4).context("a motion table")?.try_into()?) as usize;
    ensure!(count < 4096, "a motion table of {count}");
    let off = |i: usize| -> Result<usize> {
        let o = 4 + 4 * i;
        let b = part.get(o..o + 4).context("a motion table entry")?;
        Ok(u32::from_le_bytes(b.try_into()?) as usize)
    };
    let end = off(1)?.min(part.len());
    let mut out = Vec::new();
    for k in 0..count {
        let start = off(k + 2)?;
        let stop = if k + 1 < count { off(k + 3)? } else { end };
        let Some(m) = part.get(start..stop.max(start)) else {
            bad(k, anyhow::anyhow!("motion {k} lies outside its part"));
            continue;
        };
        if m.len() < 0x0E {
            continue;
        }
        match motion(m, k) {
            Ok(x) => out.push(x),
            Err(e) => bad(k, e),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn items_are_the_last_channels() {
        // header: 2 items, slots 8 and 13
        let mut m = vec![0u8; 14];
        m[6] = 2;
        m[12] = 8;
        m[13] = 13;
        let ch: Vec<i32> = (0..62).collect();
        let it = items(&m, &ch);
        assert_eq!(it.len(), 2);
        assert_eq!((it[0].slot, it[1].slot), (Some(8), Some(13)));
        assert_eq!(it[0].position, [0.05, 0.051, 0.052]);
        assert_eq!(it[1].rotation, [59, 60, 61]);
    }

    #[test]
    fn bits_are_lsb_first_and_signed() {
        let d = [0b1011_0110u8, 0b0000_0001];
        let mut b = Bits {
            d: &d,
            at: 0,
            bit: 0,
        };
        assert_eq!(b.signed(2).unwrap(), -2); // 10
        assert_eq!(b.signed(4).unwrap(), -3); // 1101
        assert_eq!(b.signed(4).unwrap(), 6); // 0110: bits 6..7 then 0..1 of the next byte
    }

    #[test]
    fn a_keyframe_then_deltas() {
        // 2 frames of 2 channels: keyframe (100, -5), then deltas: code 0 (4 bits) +1, code 0 -2
        let mut m = vec![0u8; 0x0E];
        m[0] = 2;
        m[2] = 4; // 2 channels
        m[4] = 2; // budget
        m.extend_from_slice(&100i16.to_le_bytes());
        m.extend_from_slice(&(-5i16).to_le_bytes());
        // bits LSB first: 00, 0001, 00, 1110
        #[allow(clippy::unusual_byte_groupings)]
        let bits: u16 = 0b1110_00_0001_00;
        m.extend_from_slice(&bits.to_le_bytes());
        let f = unpack(&m).unwrap();
        assert_eq!(f, vec![vec![100, -5], vec![101, -7]]);
    }

    #[test]
    fn keyframes_follow_a_hermite_curve() {
        // 3 frames, 50 channels: channel 0 goes from 100 to 300 over 2 frames with flat slopes, the rest hold 0
        let mut m = vec![0u8; 0x0E];
        m[0] = 3;
        m[2] = 100;
        m[8] = SECOND_PACKING | 4;
        m.extend_from_slice(&[2, 2]);
        for v in [100u32, 300] {
            m.extend_from_slice(&((v / 2) << 16).to_le_bytes());
        }
        for _ in 1..50 {
            m.extend_from_slice(&[1, 0xff]);
            m.extend_from_slice(&0u32.to_le_bytes());
        }
        let f = keyed(&m).unwrap();
        assert_eq!([f[0][0], f[1][0], f[2][0]], [100, 200, 300]);
        assert!(f.iter().all(|r| r[1..].iter().all(|&v| v == 0)));
        // a slope of 1.0 per frame: exponent 16, no mantissa
        assert_eq!(key_slope(16 << 10), 1.0);
        assert_eq!(key_slope(0x8000 | (17 << 10) | 512), -3.0);
        assert_eq!(key_value(0x8001_0000), 2);
    }
}
