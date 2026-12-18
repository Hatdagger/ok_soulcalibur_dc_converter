//! The `.DAT` archives: `u32 count`, `olnk`, `u32 payload base`, `u32 payload size`, then `count` entries of
//! (`u32 offset` from the payload base, `u32 size`). Entries have no names; an empty entry (size 0) keeps its slot.
//! Inside, packages list their parts as `u32 n` then `n + 1` offsets from the package's start (part `k` runs from
//! offset `k` to offset `k + 1`).

use anyhow::{Context, Result, ensure};

fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    let b = d
        .get(o..o + 4)
        .with_context(|| format!("read past the end at {o:#x}"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The entries of the `olnk` archive `d`: each one's bytes (empty for an empty slot).
pub fn entries(d: &[u8]) -> Result<Vec<&[u8]>> {
    ensure!(d.get(4..8) == Some(b"olnk"), "not an olnk archive");
    let count = u32_at(d, 0)? as usize;
    ensure!(count <= 4096, "an olnk archive of {count} entries");
    let base = u32_at(d, 8)? as usize;
    (0..count)
        .map(|i| {
            let (off, size) = (
                u32_at(d, 0x10 + 8 * i)? as usize,
                u32_at(d, 0x14 + 8 * i)? as usize,
            );
            let start = base.checked_add(off).context("entry offset overflows")?;
            d.get(start..start + size)
                .with_context(|| format!("olnk entry {i} runs past the archive"))
        })
        .collect()
}

/// Whether `d` is an `olnk` archive.
pub fn is_olnk(d: &[u8]) -> bool {
    d.get(4..8) == Some(b"olnk")
}

/// The parts of the package `d` (`u32 n`, `n + 1` offsets).
pub fn parts(d: &[u8]) -> Result<Vec<&[u8]>> {
    let n = u32_at(d, 0)? as usize;
    ensure!((1..=256).contains(&n), "a package of {n} parts");
    let offs: Vec<usize> = (0..=n)
        .map(|i| u32_at(d, 4 + 4 * i).map(|v| v as usize))
        .collect::<Result<_>>()?;
    (0..n)
        .map(|k| {
            let (a, b) = (offs[k], offs[k + 1]);
            ensure!(a <= b, "package part {k} ends before it starts");
            d.get(a..b)
                .with_context(|| format!("package part {k} runs past the package"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn archive_and_package() {
        // a package of two parts: "ab" and "cde"
        let mut pkg = Vec::new();
        for v in [2u32, 16, 18, 21] {
            pkg.extend_from_slice(&v.to_le_bytes());
        }
        pkg.extend_from_slice(b"abcde");
        let mut d = Vec::new();
        d.extend_from_slice(&2u32.to_le_bytes());
        d.extend_from_slice(b"olnk");
        d.extend_from_slice(&0x20u32.to_le_bytes());
        d.extend_from_slice(&(pkg.len() as u32).to_le_bytes());
        // entry 0: the package; entry 1: empty
        for v in [0u32, pkg.len() as u32, pkg.len() as u32, 0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&pkg);
        assert!(is_olnk(&d));
        let e = entries(&d).unwrap();
        assert_eq!(e.len(), 2);
        assert!(e[1].is_empty());
        assert_eq!(parts(e[0]).unwrap(), vec![&b"ab"[..], b"cde"]);
        d[0x14] = 0xFF;
        assert!(entries(&d).is_err());
    }
}
