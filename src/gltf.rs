//! A costume as a binary glTF (`.glb`): its skeleton in the bind pose, the skinned mesh with one primitive per
//! texture state, and its texture pages as PNG; a stage as its placed pieces.

use crate::fighters::Costume;
use crate::model::{self, Mat, inverse_rigid};
use crate::motion::{self, Motion};
use crate::stage::{self, Stage};
use crate::texture::{self, Format, SIDE};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashMap;

struct Bin {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Bin {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
        let mut v = json!({"buffer": 0, "byteOffset": self.data.len(), "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.data.extend_from_slice(bytes);
        self.views.push(v);
        self.views.len() - 1
    }

    fn accessor(
        &mut self,
        bytes: &[u8],
        target: Option<u32>,
        component: u32,
        count: usize,
        ty: &str,
    ) -> usize {
        let view = self.view(bytes, target);
        self.accessors.push(
            json!({"bufferView": view, "componentType": component, "count": count, "type": ty}),
        );
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, v: &[[f32; N]], ty: &str, bounds: bool) -> usize {
        self.floats_for(v, ty, bounds, Some(34962))
    }

    /// Floats for animation samplers (no vertex buffer target).
    fn keys<const N: usize>(&mut self, v: &[[f32; N]], ty: &str, bounds: bool) -> usize {
        self.floats_for(v, ty, bounds, None)
    }

    fn floats_for<const N: usize>(
        &mut self,
        v: &[[f32; N]],
        ty: &str,
        bounds: bool,
        target: Option<u32>,
    ) -> usize {
        let bytes: Vec<u8> = v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let a = self.accessor(&bytes, target, 5126, v.len(), ty);
        if bounds && !v.is_empty() {
            let mut lo = [f32::MAX; N];
            let mut hi = [f32::MIN; N];
            for p in v {
                for k in 0..N {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            self.accessors[a]["min"] = json!(lo.to_vec());
            self.accessors[a]["max"] = json!(hi.to_vec());
        }
        a
    }
}

fn flat(m: &Mat) -> Vec<f32> {
    m.iter().flatten().copied().collect()
}

fn png(rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    image::write_buffer_with_format(
        &mut std::io::Cursor::new(&mut out),
        rgba,
        SIDE as u32,
        SIDE as u32,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(out)
}

/// The costume as a `.glb`, its nodes named `name`.
pub fn glb(c: &Costume, name: &str) -> Result<Vec<u8>> {
    glb_with(c, name, &[])
}

/// A rotation (a row-vector matrix's upper 3×3) as a glTF quaternion `[x, y, z, w]`.
pub fn quat(m: &Mat) -> [f32; 4] {
    // the column-vector matrix glTF means is the transpose: r[i][j] = m[j][i]
    let r = |i: usize, j: usize| m[j][i];
    let t = r(0, 0) + r(1, 1) + r(2, 2);
    let q = if t > 0.0 {
        let s = (t + 1.0).sqrt() * 2.0;
        [
            (r(2, 1) - r(1, 2)) / s,
            (r(0, 2) - r(2, 0)) / s,
            (r(1, 0) - r(0, 1)) / s,
            0.25 * s,
        ]
    } else if r(0, 0) > r(1, 1) && r(0, 0) > r(2, 2) {
        let s = (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).sqrt() * 2.0;
        [
            0.25 * s,
            (r(0, 1) + r(1, 0)) / s,
            (r(0, 2) + r(2, 0)) / s,
            (r(2, 1) - r(1, 2)) / s,
        ]
    } else if r(1, 1) > r(2, 2) {
        let s = (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).sqrt() * 2.0;
        [
            (r(0, 1) + r(1, 0)) / s,
            0.25 * s,
            (r(1, 2) + r(2, 1)) / s,
            (r(0, 2) - r(2, 0)) / s,
        ]
    } else {
        let s = (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).sqrt() * 2.0;
        [
            (r(0, 2) + r(2, 0)) / s,
            (r(1, 2) + r(2, 1)) / s,
            0.25 * s,
            (r(1, 0) - r(0, 1)) / s,
        ]
    };
    let l = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    q.map(|x| x / l)
}

/// Frames a second the motions play at.
pub const FPS: f32 = 60.0;

/// The costume as a `.glb` with `motions` as its animations (bones 0–17 rotate; both roots move).
pub fn glb_with(c: &Costume, name: &str, motions: &[Motion]) -> Result<Vec<u8>> {
    let m = &c.model;
    let mesh = m.mesh();
    let mut bin = Bin {
        data: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let pos = bin.floats(&mesh.positions, "VEC3", true);
    let nrm = bin.floats(&mesh.normals, "VEC3", false);
    let uv = bin.floats(&mesh.uvs, "VEC2", false);
    let joints: Vec<u8> = mesh
        .joints
        .iter()
        .flatten()
        .flat_map(|j| j.to_le_bytes())
        .collect();
    let jnt = bin.accessor(&joints, Some(34962), 5123, mesh.joints.len(), "VEC4");
    let wgt = bin.floats(&mesh.weights, "VEC4", false);
    let ibm: Vec<u8> = m
        .bones
        .iter()
        .flat_map(|b| flat(&inverse_rigid(&b.world)))
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let ibm = bin.accessor(&ibm, None, 5126, m.bones.len(), "MAT4");
    let mut mats = Materials::default();
    let mut prims = Vec::new();
    for (page, state, idx) in &mesh.primitives {
        let bytes: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        let ind = bin.accessor(&bytes, Some(34963), 5125, idx.len(), "SCALAR");
        let mat = mats.get(&mut bin, &c.pages, *page, *state, None)?;
        prims.push(
            json!({"attributes": {"POSITION": pos, "NORMAL": nrm, "TEXCOORD_0": uv, "JOINTS_0": jnt,
            "WEIGHTS_0": wgt}, "indices": ind, "material": mat}),
        );
    }
    let mut nodes = vec![json!({"name": name, "mesh": 0, "skin": 0})];
    let first = nodes.len();
    for (i, b) in m.bones.iter().enumerate() {
        nodes.push(json!({"name": format!("bone{i:02}"),
            "translation": [b.local[3][0], b.local[3][1], b.local[3][2]],
            "rotation": quat(&b.local).to_vec()}));
    }
    let mut roots = vec![0];
    for (i, b) in m.bones.iter().enumerate() {
        match b.parent {
            Some(p) => {
                let kids = nodes[first + p]
                    .as_object_mut()
                    .map(|o| o.entry("children").or_insert(json!([])));
                if let Some(Value::Array(a)) = kids {
                    a.push(json!(first + i));
                }
            }
            None => roots.push(first + i),
        }
    }
    while !bin.data.len().is_multiple_of(4) {
        bin.data.push(0);
    }
    let mut animations = Vec::new();
    let driven = m.bones.len().min(motion::BONES);
    let roots_moved: Vec<usize> = (0..m.bones.len())
        .filter(|&i| m.bones[i].parent.is_none() && i < driven)
        .collect();
    for mo in motions {
        let times: Vec<[f32; 1]> = (0..mo.frames.len()).map(|i| [i as f32 / FPS]).collect();
        let t = bin.keys(&times, "SCALAR", true);
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        for b in 0..driven {
            let q: Vec<[f32; 4]> = mo
                .frames
                .iter()
                .map(|f| {
                    let [x, y, z] = f.rotations[b];
                    quat(&model::motion_rotation(x, y, z))
                })
                .collect();
            let out = bin.keys(&q, "VEC4", false);
            samplers.push(json!({"input": t, "output": out, "interpolation": "LINEAR"}));
            channels.push(json!({"sampler": samplers.len() - 1,
                "target": {"node": first + b, "path": "rotation"}}));
        }
        let p: Vec<[f32; 3]> = mo.frames.iter().map(|f| f.root).collect();
        let out = bin.keys(&p, "VEC3", false);
        samplers.push(json!({"input": t, "output": out, "interpolation": "LINEAR"}));
        for &r in &roots_moved {
            channels.push(json!({"sampler": samplers.len() - 1,
                "target": {"node": first + r, "path": "translation"}}));
        }
        animations.push(
            json!({"name": format!("motion{:03}", mo.index), "samplers": samplers,
            "channels": channels}),
        );
    }
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "ok_soulcalibur_dc_converter"},
        "scene": 0,
        "scenes": [{"nodes": roots}],
        "nodes": nodes,
        "meshes": [{"name": name, "primitives": prims}],
        "skins": [{"joints": (first..first + m.bones.len()).collect::<Vec<_>>(), "inverseBindMatrices": ibm}],
        "materials": mats.materials,
        "textures": mats.textures,
        "images": mats.images,
        "samplers": [{"magFilter": 9729, "minFilter": 9729, "wrapS": 10497, "wrapT": 10497}],
        "buffers": [{"byteLength": bin.data.len()}],
        "bufferViews": bin.views,
        "accessors": bin.accessors,
    });
    if !animations.is_empty() {
        doc["animations"] = json!(animations);
    }
    container(&doc, bin)
}

/// One material per strip state, one image per page and format the strips read.
#[derive(Default)]
struct Materials {
    images: Vec<Value>,
    textures: Vec<Value>,
    made: Vec<(usize, Format)>,
    materials: Vec<Value>,
}

impl Materials {
    /// The material for `state` drawing from `page`, read as `format` (by default the one the state selects).
    fn get(
        &mut self,
        bin: &mut Bin,
        pages: &[Vec<u8>],
        page: usize,
        state: u8,
        format: Option<Format>,
    ) -> Result<usize> {
        let key = format!("state {state:#04x}");
        if let Some(i) = self
            .materials
            .iter()
            .position(|x| x["name"] == key.as_str())
        {
            return Ok(i);
        }
        let format = format.unwrap_or(Format::of_state(state));
        let mut mat = json!({"name": key, "doubleSided": false,
            "pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 0.8}});
        if let Some(raw) = pages.get(page) {
            let tex = match self.made.iter().position(|m| *m == (page, format)) {
                Some(t) => t,
                None => {
                    let view = bin.view(&png(&texture::page(raw, format)?)?, None);
                    self.images
                        .push(json!({"bufferView": view, "mimeType": "image/png"}));
                    self.textures
                        .push(json!({"source": self.images.len() - 1, "sampler": 0}));
                    self.made.push((page, format));
                    self.made.len() - 1
                }
            };
            mat["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": tex});
        }
        if format.has_alpha() {
            mat["alphaMode"] = json!(if state & 0x40 != 0 { "BLEND" } else { "MASK" });
        }
        self.materials.push(mat);
        Ok(self.materials.len() - 1)
    }
}

/// The `.glb` container: `doc` and `bin`'s buffer.
fn container(doc: &Value, mut bin: Bin) -> Result<Vec<u8>> {
    while !bin.data.len().is_multiple_of(4) {
        bin.data.push(0);
    }
    let mut js = serde_json::to_vec(doc)?;
    while !js.len().is_multiple_of(4) {
        js.push(b' ');
    }
    let mut out = Vec::with_capacity(28 + js.len() + bin.data.len());
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((28 + js.len() + bin.data.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&js);
    out.extend_from_slice(&(bin.data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin.data);
    Ok(out)
}

/// The stage as a `.glb`: one node per piece, standing where the piece stands, its nodes named `name`.
pub fn stage_glb(s: &Stage, name: &str) -> Result<Vec<u8>> {
    let mut bin = Bin {
        data: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let mut mats = Materials::default();
    // a stage's strip states do not say reliably how its pages are stored: read each page as it reads smoothest
    let formats = s
        .pages
        .iter()
        .map(|p| texture::detect(p))
        .collect::<Result<Vec<_>>>()?;
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    for (i, piece) in s.pieces.iter().enumerate() {
        // one vertex per distinct (vertex, normal, uv) corner
        let mut seen: HashMap<(u16, u16, u32, u32), u32> = HashMap::new();
        let (mut pos, mut nrm, mut uv) = (Vec::new(), Vec::new(), Vec::new());
        let mut groups = Vec::new();
        for g in &piece.groups {
            let mut idx = Vec::new();
            for t in &g.triangles {
                for c in t {
                    let key = (c.vertex, c.normal, c.uv[0].to_bits(), c.uv[1].to_bits());
                    let n = *seen.entry(key).or_insert_with(|| {
                        pos.push(piece.positions[c.vertex as usize]);
                        nrm.push(
                            piece
                                .normals
                                .get(c.normal as usize)
                                .copied()
                                .unwrap_or([0.0, 1.0, 0.0]),
                        );
                        uv.push(c.uv);
                        (pos.len() - 1) as u32
                    });
                    idx.push(n);
                }
            }
            if !idx.is_empty() {
                groups.push((g.state, idx));
            }
        }
        if groups.is_empty() {
            continue;
        }
        let p = bin.floats(&pos, "VEC3", true);
        let n = bin.floats(&nrm, "VEC3", false);
        let t = bin.floats(&uv, "VEC2", false);
        let mut prims = Vec::new();
        for (state, idx) in groups {
            let bytes: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
            let ind = bin.accessor(&bytes, Some(34963), 5125, idx.len(), "SCALAR");
            let page = stage::page_of(state);
            let format = formats.get(page).copied();
            let mat = mats.get(&mut bin, &s.pages, page, state, format)?;
            prims.push(
                json!({"attributes": {"POSITION": p, "NORMAL": n, "TEXCOORD_0": t},
                "indices": ind, "material": mat}),
            );
        }
        meshes.push(json!({"name": format!("{name}_piece{i:02}"), "primitives": prims}));
        nodes.push(
            json!({"name": format!("{name}_piece{i:02}"), "mesh": meshes.len() - 1,
            "translation": piece.offset.to_vec()}),
        );
    }
    let doc = json!({
        "asset": {"version": "2.0", "generator": "ok_soulcalibur_dc_converter"},
        "scene": 0,
        "scenes": [{"name": name, "nodes": (0..nodes.len()).collect::<Vec<_>>()}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": mats.materials,
        "textures": mats.textures,
        "images": mats.images,
        "samplers": [{"magFilter": 9729, "minFilter": 9729, "wrapS": 10497, "wrapT": 10497}],
        "buffers": [{"byteLength": bin.data.len()}],
        "bufferViews": bin.views,
        "accessors": bin.accessors,
    });
    container(&doc, bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v rotated by the quaternion q (column-vector convention).
    fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        let [x, y, z, w] = q;
        let u = [x, y, z];
        let cross = |a: [f32; 3], b: [f32; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let t = cross(u, v).map(|c| 2.0 * c);
        let c2 = cross(u, t);
        [
            v[0] + w * t[0] + c2[0],
            v[1] + w * t[1] + c2[1],
            v[2] + w * t[2] + c2[2],
        ]
    }

    #[test]
    fn quaternions_match_the_row_matrices() {
        for (rx, ry, rz) in [
            (0, 0, 0),
            (16384, 0, 0),
            (1234, -20000, 9000),
            (-32768, 32767, -32768),
            (25245, -1001, 14415),
        ] {
            let m = model::rotation(rx, ry, rz);
            let q = quat(&m);
            for v in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.3, -0.5, 0.8]] {
                let want = model::apply([v[0], v[1], v[2], 0.0], &m);
                let got = rotate(q, v);
                for k in 0..3 {
                    assert!(
                        (want[k] - got[k]).abs() < 1e-4,
                        "{rx},{ry},{rz}: {want:?} vs {got:?}"
                    );
                }
            }
        }
    }
}
