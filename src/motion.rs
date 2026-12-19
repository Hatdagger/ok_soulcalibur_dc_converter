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
//! Some motions use another packing, marked by bit `0x10` of the byte at `+8` (`0x14` or `0x1C` there; `+9` is
//! `0x09` only for some fighters, e.g. Mitsurugi, while Maxi's walks have `0x08`); those are reported, not read.
//! About 55 per fighter; read with the delta packing they give root positions tens of metres away.

use anyhow::{Context, Result, ensure};

/// Bones a motion drives.
pub const BONES: usize = 18;
/// The header bit (byte `+8`) of motions in the second packing.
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
}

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

/// A frame's root position and rotations from its channels.
pub fn frame(ch: &[i32]) -> Result<Frame> {
    ensure!(ch.len() >= 50, "a frame of {} channels", ch.len());
    let a = ch[0] as f32 * std::f32::consts::TAU / 65536.0;
    let (h, d) = (ch[1] as f32 / 1000.0, ch[2] as f32 / 1000.0);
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
        root: [d * a.sin(), h, d * a.cos()],
        rotations,
    })
}

/// A motion's frames.
pub fn motion(m: &[u8], index: usize) -> Result<Motion> {
    ensure!(m.len() >= 0x0E, "a motion of {} bytes", m.len());
    ensure!(
        m[8] & SECOND_PACKING == 0,
        "motion {index} uses a packing not read yet ({:#04x} {:#04x})",
        m[8],
        m[9]
    );
    let channels = unpack(m)?;
    let frames = channels
        .iter()
        .map(|c| frame(c))
        .collect::<Result<Vec<_>>>()?;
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
    fn the_second_packing_is_refused_by_its_byte_8_bit() {
        // Maxi's Std_FWalkStart header: 0x1C at +8 but 0x08 (not 0x09) at +9
        let mut m = vec![0u8; 0x40];
        m[..14].copy_from_slice(&[0x19, 0, 0x7c, 0, 0x64, 0x36, 2, 0, 0x1c, 0x08, 0, 0, 1, 1]);
        let packing = |m: &[u8]| motion(m, 133).is_err_and(|e| e.to_string().contains("packing"));
        assert!(packing(&m));
        // a delta-packed motion with 0x09 at +9 is not refused for it
        m[8] = 0x08;
        m[9] = 0x09;
        assert!(!packing(&m));
    }
}
