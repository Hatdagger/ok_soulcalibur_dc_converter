//! A costume as a binary glTF (`.glb`): its skeleton in the bind pose, the skinned mesh with one primitive per
//! texture state, and its texture pages as PNG.

use crate::fighters::Costume;
use crate::model::{Mat, inverse_rigid};
use crate::texture::{self, Format, SIDE};
use anyhow::Result;
use serde_json::{Value, json};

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
        let bytes: Vec<u8> = v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let a = self.accessor(&bytes, Some(34962), 5126, v.len(), ty);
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
    // one image per page and format the strips read
    let mut images = Vec::new();
    let mut textures = Vec::new();
    let mut made: Vec<(usize, Format)> = Vec::new();
    let mut materials = Vec::new();
    let mut prims = Vec::new();
    for (page, state, idx) in &mesh.primitives {
        let bytes: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        let ind = bin.accessor(&bytes, Some(34963), 5125, idx.len(), "SCALAR");
        let key = format!("state {state:#04x}");
        let format = Format::of_state(*state);
        let mat = match materials
            .iter()
            .position(|x: &Value| x["name"] == key.as_str())
        {
            Some(i) => i,
            None => {
                let mut mat = json!({"name": key, "doubleSided": false,
                    "pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 0.8}});
                if let Some(raw) = c.pages.get(*page) {
                    let tex = match made.iter().position(|m| *m == (*page, format)) {
                        Some(t) => t,
                        None => {
                            let view = bin.view(&png(&texture::page(raw, format)?)?, None);
                            images.push(json!({"bufferView": view, "mimeType": "image/png"}));
                            textures.push(json!({"source": images.len() - 1, "sampler": 0}));
                            made.push((*page, format));
                            made.len() - 1
                        }
                    };
                    mat["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": tex});
                }
                if format.has_alpha() {
                    mat["alphaMode"] = json!(if state & 0x40 != 0 { "BLEND" } else { "MASK" });
                }
                materials.push(mat);
                materials.len() - 1
            }
        };
        prims.push(
            json!({"attributes": {"POSITION": pos, "NORMAL": nrm, "TEXCOORD_0": uv, "JOINTS_0": jnt,
            "WEIGHTS_0": wgt}, "indices": ind, "material": mat}),
        );
    }
    let mut nodes = vec![json!({"name": name, "mesh": 0, "skin": 0})];
    let first = nodes.len();
    for (i, b) in m.bones.iter().enumerate() {
        nodes.push(json!({"name": format!("bone{i:02}"), "matrix": flat(&b.local)}));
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
    let doc = json!({
        "asset": {"version": "2.0", "generator": "ok_soulcalibur_dc_converter"},
        "scene": 0,
        "scenes": [{"nodes": roots}],
        "nodes": nodes,
        "meshes": [{"name": name, "primitives": prims}],
        "skins": [{"joints": (first..first + m.bones.len()).collect::<Vec<_>>(), "inverseBindMatrices": ibm}],
        "materials": materials,
        "textures": textures,
        "images": images,
        "samplers": [{"magFilter": 9729, "minFilter": 9729, "wrapS": 10497, "wrapT": 10497}],
        "buffers": [{"byteLength": bin.data.len()}],
        "bufferViews": bin.views,
        "accessors": bin.accessors,
    });
    let mut js = serde_json::to_vec(&doc)?;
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
