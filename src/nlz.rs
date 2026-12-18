//! The games' LZ compression ("nlz"), as Soulcalibur's arcade and Dreamcast data use it. Ported from spaztron64's
//! decompiled arcade decoder (sc1_model_reader, MIT licence).
//!
//! A flag byte's bits, lowest first, until only its top 1 bit is left: 1 copies a byte; 0 reads a big-endian `u16`
//! `v` and copies `((v >> 11) - 1 & 31) + 1` bytes from `((v - 1) & 0x7FF) + 1` bytes back. Flag 0 ends the data.
//! Flag 0xFF copies 7 bytes, and the 8th byte is the next flag.

use anyhow::{Context, Result, ensure};

/// The data compressed at the start of `src`, and how many bytes of `src` it took. `limit` caps the output.
pub fn decompress(src: &[u8], limit: usize) -> Result<(Vec<u8>, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    let byte = |i: usize| src.get(i).copied().context("compressed data ends early");
    loop {
        let mut flag = byte(i)?;
        i += 1;
        match flag {
            0 => return Ok((out, i)),
            0xFF => {
                out.extend_from_slice(src.get(i..i + 7).context("compressed data ends early")?);
                i += 7;
            }
            _ => {
                while flag != 1 {
                    let bit = flag & 1;
                    flag >>= 1;
                    if bit == 1 {
                        out.push(byte(i)?);
                        i += 1;
                    } else {
                        let v = (u16::from(byte(i)?) << 8) | u16::from(byte(i + 1)?);
                        i += 2;
                        let len = (((v >> 11).wrapping_sub(1)) & 31) as usize + 1;
                        let dist = (v.wrapping_sub(1) & 0x7FF) as usize + 1;
                        ensure!(dist <= out.len(), "a copy from before the data's start");
                        for _ in 0..len {
                            out.push(out[out.len() - dist]);
                        }
                    }
                }
            }
        }
        ensure!(out.len() <= limit, "decompressed data over {limit} bytes");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn literals_runs_and_copies() {
        // 0xFF: 7 literals, then the next flag (0b1_0_1_1: literal, literal, copy, end of flag)
        let len = 5u16; // copy 5 bytes from 3 back (g, x, y, g, x)
        let v = (len << 11) | 3;
        let src = [
            0xFF,
            b'a',
            b'b',
            b'c',
            b'd',
            b'e',
            b'f',
            b'g',
            0b1011,
            b'x',
            b'y',
            (v >> 8) as u8,
            v as u8,
            0,
        ];
        let (out, used) = decompress(&src, 1 << 20).unwrap();
        assert_eq!(out, b"abcdefgxygxygx");
        assert_eq!(used, src.len());
        // distance 1 repeats the last byte; length code 0 means 32
        let v: u16 = 1;
        let (out, _) = decompress(&[0b101, b'z', (v >> 8) as u8, v as u8, 0], 1 << 20).unwrap();
        assert_eq!(out, vec![b'z'; 33]);
    }

    #[test]
    fn bad_data() {
        assert!(decompress(&[0b10, 0, 9], 100).is_err());
        assert!(decompress(&[0b11], 100).is_err());
    }
}
