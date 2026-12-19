//! A fighter or weapon model, decompressed (layout from coreynguyen/mxs_soul_calibur1 and spaztron64's research,
//! checked against the US disc).
//!
//! - `0x00` 20 bytes: an id (a date and serial)
//! - `0x14` `u16` vertex count, `u16` normal count, `u32` strip table offset, `u16` bone count, `u16` strip count
//! - `0x20` 32 bytes a bone: `u8` ids, `u8`, `u16`, `u32` its vertex block, `u32` its info record (0: none),
//!   `u16` vertices, `u16` normals, `s16` rotation x, y, z (32768 = half a turn, applied Y then X then Z), `s16`,
//!   `s16` position x, y, z, `s16` parent (-1: a root)
//! - a bone's vertex block: its vertices then its normals, 16 bytes each: `f32` x, y, z (scaled by the weight) and
//!   an `f32` weight whose low 12 bits are the shared vertex's index (bit 15 marks the part the console writes
//!   first, which is not always the lowest bone's). The bind pose is the sum over its bones of `(x, y, z, w)`
//!   through each bone's world matrix, as the console transforms it.
//! - the strip table: groups, each a 4-byte state (`u8` texture and flags, ...) and strips of
//!   `u8 _, u8 _, u8 _, u8 count` and `count` corners of `u16` vertex, `u16` normal (low 12 bits), `u16` v,
//!   `u16` u (the high halves of `f32`s). A zero word ends a group.
//!
//! Distances are 1/16000 of the game's unit; a fighter is about 29,000 of them tall. Y is up.

// (matrix maths reads more plainly with indices)
#![allow(clippy::needless_range_loop)]

use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;

/// The model's scale: game units per metre (a fighter is about 1.8 m tall).
pub const UNITS: f32 = 16000.0;

pub(crate) fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    let b = d
        .get(o..o + 2)
        .with_context(|| format!("model read past its end at {o:#x}"))?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}
fn i16_at(d: &[u8], o: usize) -> Result<i16> {
    u16_at(d, o).map(|v| v as i16)
}
pub(crate) fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    let b = d
        .get(o..o + 4)
        .with_context(|| format!("model read past its end at {o:#x}"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
pub(crate) fn f32_at(d: &[u8], o: usize) -> Result<f32> {
    u32_at(d, o).map(f32::from_bits)
}

/// A 4×4 matrix for row vectors (`v' = v · M`, translation in the last row). Written out row by row it is the
/// column-major matrix glTF stores.
pub type Mat = [[f32; 4]; 4];

pub const IDENTITY: Mat = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

pub fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut m = [[0.0; 4]; 4];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

/// `[x, y, z, w] · m`.
pub fn apply(v: [f32; 4], m: &Mat) -> [f32; 3] {
    let c = |j: usize| v[0] * m[0][j] + v[1] * m[1][j] + v[2] * m[2][j] + v[3] * m[3][j];
    [c(0), c(1), c(2)]
}

/// The inverse of a rigid transform (rotation and translation).
pub fn inverse_rigid(m: &Mat) -> Mat {
    let mut r = IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = m[j][i];
        }
    }
    let t = [m[3][0], m[3][1], m[3][2]];
    for j in 0..3 {
        r[3][j] = -(t[0] * r[0][j] + t[1] * r[1][j] + t[2] * r[2][j]);
    }
    r
}

/// The rotation of angles in 1/65536 turns, applied Y then X then Z (checked: other orders break the arms).
pub fn rotation(rx: i16, ry: i16, rz: i16) -> Mat {
    let [x, y, z] = axes(rx, ry, rz);
    mul(&mul(&y, &x), &z)
}

/// A motion frame's bone rotation, as the game builds it: X, then Y, then Z (row vectors), unlike the model's own
/// rest rotations ([`rotation`]: Y, then X, then Z). Stances read with the rest order stand with legs bent sideways
/// and feet off the floor; with this order every fighter's stance stands on both feet.
pub fn motion_rotation(rx: i16, ry: i16, rz: i16) -> Mat {
    let [x, y, z] = axes(rx, ry, rz);
    mul(&mul(&x, &y), &z)
}

/// The angles `(rx, ry, rz)` of a rotation as [`motion_rotation`] builds it.
pub fn motion_angles(m: &Mat) -> [i16; 3] {
    let angle = |a: f32| (a * 32768.0 / std::f32::consts::PI).round() as i32 as u16 as i16;
    let y = (-m[0][2]).clamp(-1.0, 1.0).asin();
    let z = m[0][1].atan2(m[0][0]);
    let x = m[1][2].atan2(m[2][2]);
    [angle(x), angle(y), angle(z)]
}

/// The three single-axis rotations of `(rx, ry, rz)`.
fn axes(rx: i16, ry: i16, rz: i16) -> [Mat; 3] {
    let a = |r: i16| f32::from(r) * std::f32::consts::PI / 32768.0;
    let (sx, cx) = a(rx).sin_cos();
    let (sy, cy) = a(ry).sin_cos();
    let (sz, cz) = a(rz).sin_cos();
    let x = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, cx, sx, 0.0],
        [0.0, -sx, cx, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let y = [
        [cy, 0.0, -sy, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [sy, 0.0, cy, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let z = [
        [cz, sz, 0.0, 0.0],
        [-sz, cz, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    [x, y, z]
}

#[derive(Debug, Clone)]
pub struct Bone {
    pub parent: Option<usize>,
    /// relative to its parent, in metres
    pub local: Mat,
    /// in the bind pose, in metres
    pub world: Mat,
    pub rotation: [i16; 3],
    pub position: [i16; 3],
}

/// A corner of a triangle, as drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corner {
    pub vertex: u16,
    pub normal: u16,
    pub uv: [f32; 2],
}

/// The triangles drawn with one state (texture page and flags).
#[derive(Debug, Clone)]
pub struct Group {
    /// the state byte: low 2 bits the texture page, the rest flags
    pub state: u8,
    pub triangles: Vec<[Corner; 3]>,
}

impl Group {
    pub fn texture(&self) -> usize {
        (self.state & 3) as usize
    }
}

/// A shared vertex: its bind-pose position (metres), and its bones' weights.
#[derive(Debug, Clone, Default)]
pub struct Vertex {
    pub position: [f32; 3],
    pub weights: Vec<(usize, f32)>,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub id: [u8; 20],
    pub bones: Vec<Bone>,
    pub vertices: Vec<Vertex>,
    /// unit normals in the bind pose
    pub normals: Vec<[f32; 3]>,
    pub groups: Vec<Group>,
}

/// Reads a bone's block of `n` entries at `at`: each entry's (x, y, z, w) and its index and start bit.
fn entries(d: &[u8], at: usize, n: usize) -> Result<Vec<([f32; 4], usize, bool)>> {
    (0..n)
        .map(|j| {
            let o = at + 16 * j;
            let raw = u32_at(d, o + 12)?;
            let v = [
                f32_at(d, o)?,
                f32_at(d, o + 4)?,
                f32_at(d, o + 8)?,
                f32::from_bits(raw),
            ];
            Ok((v, (raw & 0xFFF) as usize, raw & 0x8000 != 0))
        })
        .collect()
}

pub fn parse(d: &[u8]) -> Result<Model> {
    ensure!(d.len() >= 0x20, "a model of {} bytes", d.len());
    let mut id = [0; 20];
    id.copy_from_slice(&d[..20]);
    let (nvert, nnorm) = (u16_at(d, 0x14)? as usize, u16_at(d, 0x16)? as usize);
    let strips_at = u32_at(d, 0x18)? as usize;
    let nbones = u16_at(d, 0x1C)? as usize;
    ensure!(nbones > 0 && nbones <= 256, "a model of {nbones} bones");
    ensure!(
        nvert <= 4096 && nnorm <= 4096,
        "a model of {nvert} vertices and {nnorm} normals"
    );
    let mut bones: Vec<Bone> = Vec::with_capacity(nbones);
    let mut blocks = Vec::with_capacity(nbones);
    let mut info_start = d.len();
    for i in 0..nbones {
        let o = 0x20 + 32 * i;
        let vert_at = u32_at(d, o + 4)? as usize;
        let info = u32_at(d, o + 8)? as usize;
        if info > 0 {
            info_start = info_start.min(info);
        }
        let (nv, nn) = (u16_at(d, o + 12)? as usize, u16_at(d, o + 14)? as usize);
        let rotation = [i16_at(d, o + 16)?, i16_at(d, o + 18)?, i16_at(d, o + 20)?];
        let position = [i16_at(d, o + 24)?, i16_at(d, o + 26)?, i16_at(d, o + 28)?];
        let parent = match i16_at(d, o + 30)? {
            p if p < 0 => None,
            p if (p as usize) < i => Some(p as usize),
            p => bail!("bone {i}'s parent {p} is not before it"),
        };
        let mut local = self::rotation(rotation[0], rotation[1], rotation[2]);
        for (j, &p) in position.iter().enumerate() {
            local[3][j] = f32::from(p) / UNITS;
        }
        let world = match parent {
            Some(p) => mul(&local, &bones[p].world),
            None => local,
        };
        bones.push(Bone {
            parent,
            local,
            world,
            rotation,
            position,
        });
        blocks.push((vert_at, nv, nn));
    }
    let mut vertices = vec![Vertex::default(); nvert];
    let mut normals = vec![[0.0f32; 3]; nnorm];
    for (b, &(at, nv, nn)) in blocks.iter().enumerate() {
        if nv == 0 && nn == 0 {
            continue;
        }
        let world = &bones[b].world;
        // positions: (x, y, z) scaled by the weight, in game units ×16000 = metres
        for (v, i, _) in entries(d, at, nv)? {
            let vert = vertices
                .get_mut(i)
                .with_context(|| format!("bone {b} names vertex {i} of {nvert}"))?;
            let p = apply(v, world);
            for k in 0..3 {
                vert.position[k] += p[k];
            }
            vert.weights.push((b, v[3]));
        }
        let mut rot = *world;
        rot[3] = [0.0, 0.0, 0.0, 1.0];
        for (v, i, _) in entries(d, at + 16 * nv, nn)? {
            let n = normals
                .get_mut(i)
                .with_context(|| format!("bone {b} names normal {i} of {nnorm}"))?;
            let r = apply([v[0], v[1], v[2], 0.0], &rot);
            for k in 0..3 {
                n[k] += r[k];
            }
        }
    }
    for n in &mut normals {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 0.0 {
            n.iter_mut().for_each(|c| *c /= l);
        }
    }
    let groups = strips(d, strips_at, info_start.min(d.len()), nvert)?;
    Ok(Model {
        id,
        bones,
        vertices,
        normals,
        groups,
    })
}

/// The strip table from `at` to `end`.
pub(crate) fn strips(d: &[u8], at: usize, end: usize, nvert: usize) -> Result<Vec<Group>> {
    let mut groups: Vec<Group> = Vec::new();
    let mut o = at;
    let mut state: Option<u8> = None;
    while o + 4 <= end {
        let head = d.get(o..o + 4).context("strip table")?;
        if head == [0, 0, 0, 0] {
            // a group ends; the next strip's first byte starts a new state; two zero words end the table
            if d.get(o + 4..o + 8) == Some(&[0, 0, 0, 0]) {
                break;
            }
            state = None;
            o += 4;
            continue;
        }
        let count = head[3] as usize;
        if count == 0 {
            break;
        }
        let s = *state.get_or_insert(head[0]);
        if groups.last().is_none_or(|g| g.state != s) {
            groups.push(Group {
                state: s,
                triangles: Vec::new(),
            });
        }
        let corners: Vec<Corner> = (0..count)
            .map(|k| {
                let c = o + 4 + 8 * k;
                let vertex = u16_at(d, c)? & 0xFFF;
                ensure!(
                    (vertex as usize) < nvert,
                    "a strip names vertex {vertex} of {nvert}"
                );
                let half = |x: u16| f32::from_bits(u32::from(x) << 16);
                Ok(Corner {
                    vertex,
                    normal: u16_at(d, c + 2)? & 0xFFF,
                    uv: [half(u16_at(d, c + 6)?), half(u16_at(d, c + 4)?)],
                })
            })
            .collect::<Result<_>>()?;
        o += 4 + 8 * count;
        let g = groups.last_mut().context("no group")?;
        for k in 0..count.saturating_sub(2) {
            let (a, b, c) = (corners[k], corners[k + 1], corners[k + 2]);
            if a.vertex == b.vertex || b.vertex == c.vertex || a.vertex == c.vertex {
                continue;
            }
            g.triangles
                .push(if k % 2 == 1 { [a, c, b] } else { [a, b, c] });
        }
    }
    Ok(groups)
}

/// The model's triangles as a glTF-ready mesh: one vertex per distinct (vertex, normal, uv) corner.
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// up to 4 bones and their weights (summing to 1)
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// per group: its texture page, state and triangle indices
    pub primitives: Vec<(usize, u8, Vec<u32>)>,
}

impl Model {
    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            joints: Vec::new(),
            weights: Vec::new(),
            primitives: Vec::new(),
        };
        let mut seen: HashMap<(u16, u16, u32, u32), u32> = HashMap::new();
        for g in &self.groups {
            let mut idx = Vec::with_capacity(g.triangles.len() * 3);
            for t in &g.triangles {
                for c in t {
                    let key = (c.vertex, c.normal, c.uv[0].to_bits(), c.uv[1].to_bits());
                    let n = *seen.entry(key).or_insert_with(|| {
                        let v = &self.vertices[c.vertex as usize];
                        m.positions.push(v.position);
                        m.normals.push(
                            self.normals
                                .get(c.normal as usize)
                                .copied()
                                .unwrap_or([0.0, 1.0, 0.0]),
                        );
                        m.uvs.push(c.uv);
                        let mut w = v.weights.clone();
                        w.sort_by(|a, b| b.1.total_cmp(&a.1));
                        w.truncate(4);
                        let sum: f32 = w.iter().map(|x| x.1).sum();
                        let mut j = [0u16; 4];
                        let mut wt = [0.0f32; 4];
                        for (k, (b, x)) in w.iter().enumerate() {
                            j[k] = *b as u16;
                            wt[k] = if sum > 0.0 {
                                x / sum
                            } else if k == 0 {
                                1.0
                            } else {
                                0.0
                            };
                        }
                        if w.is_empty() {
                            wt[0] = 1.0;
                        }
                        m.joints.push(j);
                        m.weights.push(wt);
                        (m.positions.len() - 1) as u32
                    });
                    idx.push(n);
                }
            }
            if !idx.is_empty() {
                m.primitives.push((g.texture(), g.state, idx));
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn put16(d: &mut [u8], o: usize, v: u16) {
        d[o..o + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(d: &mut [u8], o: usize, v: u32) {
        d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// Two bones (the second a quarter turn about Z, 1 m up), three vertices: two on the root, one shared half
    /// and half; one strip of three corners.
    fn tiny() -> Vec<u8> {
        let mut d = vec![0u8; 0x200];
        put16(&mut d, 0x14, 3);
        put16(&mut d, 0x16, 0);
        put32(&mut d, 0x18, 0x140);
        put16(&mut d, 0x1C, 2);
        // bone 0: root, vertices at 0x60 (2 + the start of vertex 2)
        put32(&mut d, 0x20 + 4, 0x60);
        put16(&mut d, 0x20 + 12, 3);
        put16(&mut d, 0x20 + 30, 0xFFFF);
        // bone 1: rotated, 1 m up, vertex 2's other half
        put32(&mut d, 0x40 + 4, 0x90);
        put16(&mut d, 0x40 + 12, 1);
        put16(&mut d, 0x40 + 20, 16384);
        put16(&mut d, 0x40 + 26, 16000);
        put16(&mut d, 0x40 + 30, 0);
        let vert = |d: &mut Vec<u8>, at: usize, p: [f32; 3], w: f32, index: u32, start: bool| {
            for (k, c) in p.iter().enumerate() {
                put32(d, at + 4 * k, (c * w).to_bits());
            }
            let bits = (w.to_bits() & !0xFFFF) | index | if start { 0x8000 } else { 0 };
            put32(d, at + 12, bits);
        };
        // (the weight's low bits are the index: 1.0 and 0.5 have them clear)
        vert(&mut d, 0x60, [0.0, 0.0, 0.0], 1.0, 0, true);
        vert(&mut d, 0x70, [1.0, 0.0, 0.0], 1.0, 1, true);
        vert(&mut d, 0x80, [0.0, 2.0, 0.0], 0.5, 2, true);
        vert(&mut d, 0x90, [1.0, 0.0, 0.0], 0.5, 2, false);
        // the strip table: one group (texture 1), one strip of 3
        d[0x140] = 0x31;
        d[0x143] = 3;
        for (k, v) in [0u16, 1, 2].iter().enumerate() {
            let c = 0x144 + 8 * k;
            put16(&mut d, c, *v);
            put16(&mut d, c + 4, 0x3F00); // v 0.5
            put16(&mut d, c + 6, 0x3F80); // u 1.0
        }
        d.truncate(0x144 + 24 + 4);
        d
    }

    #[test]
    fn bind_pose_and_strips() {
        let m = parse(&tiny()).unwrap();
        assert_eq!(m.bones.len(), 2);
        assert_eq!(m.bones[1].parent, Some(0));
        // bone 1 turns X to Y: (1, 0, 0) on it is (0, 1, 0) + (0, 1, 0) up
        let p = apply([1.0, 0.0, 0.0, 1.0], &m.bones[1].world);
        assert!((p[0]).abs() < 1e-5 && (p[1] - 2.0).abs() < 1e-5, "{p:?}");
        assert_eq!(m.vertices[1].position, [1.0, 0.0, 0.0]);
        // vertex 2: half (0, 2, 0) on the root, half (0, 2, 0) on bone 1
        let v = &m.vertices[2];
        assert!(
            (v.position[0]).abs() < 1e-5 && (v.position[1] - 2.0).abs() < 1e-5,
            "{:?}",
            v.position
        );
        assert_eq!(
            v.weights.iter().map(|w| w.0).collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert!(v.weights.iter().all(|w| (w.1 - 0.5).abs() < 1e-2));
        assert_eq!(m.groups.len(), 1);
        assert_eq!(m.groups[0].texture(), 1);
        let t = m.groups[0].triangles[0];
        assert_eq!([t[0].vertex, t[1].vertex, t[2].vertex], [0, 1, 2]);
        assert_eq!(t[0].uv, [1.0, 0.5]);
        let mesh = m.mesh();
        assert_eq!(mesh.positions.len(), 3);
        assert!((mesh.weights[2][0] - 0.5).abs() < 1e-2 && mesh.weights[2][2] == 0.0);
        assert_eq!(mesh.primitives[0].2, vec![0, 1, 2]);
    }

    #[test]
    fn rigid_inverse() {
        let mut m = rotation(1000, -2000, 3000);
        m[3] = [1.0, 2.0, 3.0, 1.0];
        let i = mul(&m, &inverse_rigid(&m));
        for (r, row) in i.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn motion_angles_invert_motion_rotation() {
        for r in [
            [1000i16, -2000, 3000],
            [-12000, 5000, 20000],
            [6513, -985, 15989],
        ] {
            let (a, b) = (
                motion_rotation(r[0], r[1], r[2]),
                motion_rotation_of(motion_angles(&motion_rotation(r[0], r[1], r[2]))),
            );
            for i in 0..3 {
                for j in 0..3 {
                    assert!((a[i][j] - b[i][j]).abs() < 1e-3, "{r:?}");
                }
            }
        }
        fn motion_rotation_of([x, y, z]: [i16; 3]) -> Mat {
            motion_rotation(x, y, z)
        }
    }
}
