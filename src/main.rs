//! `okconv-scdc INPUT OUT`: writes each fighter costume of your own Soulcalibur (Dreamcast, USA) disc as a `.glb`
//! with a `catalog.json`. INPUT is the disc image (`.cdi`, `.gdi`, `.chd` …), a folder holding the disc's files,
//! or `HUMAN.DAT` itself.

use anyhow::{Context, Result, bail};
use ok_converter_common::disc::{Disc, Iso};
use ok_soulcalibur_dc_converter::{fighters, gltf};
use serde_json::json;
use std::path::{Path, PathBuf};

/// `HUMAN.DAT` from the input.
fn human(input: &Path) -> Result<Vec<u8>> {
    if input.is_dir() {
        let p = input.join("HUMAN.DAT");
        return std::fs::read(&p).with_context(|| format!("cannot read {}", p.display()));
    }
    if input
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("HUMAN.DAT"))
    {
        return std::fs::read(input).with_context(|| format!("cannot read {}", input.display()));
    }
    let disc = Disc::open_path(input)?;
    eprintln!("{}", disc.summary());
    let mut iso = Iso::open(disc.data()?)?;
    let Some((lba, size)) = iso.find("1ST_READ.BIN").and(iso.find("HUMAN.DAT")) else {
        bail!(
            "{} is not a Soulcalibur disc: no 1ST_READ.BIN and HUMAN.DAT",
            input.display()
        )
    };
    iso.read_file(lba, size)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, out] = &args[..] else {
        bail!("usage: okconv-scdc DISC-IMAGE|FOLDER|HUMAN.DAT OUT-FOLDER");
    };
    let out = PathBuf::from(out);
    let data = human(Path::new(input))?;
    let all = fighters::costumes(&data, &mut |f, s, e| {
        eprintln!("fighter {f} costume {s}: {e:#}")
    })?;
    let dir = out.join("fighters");
    std::fs::create_dir_all(&dir)?;
    let mut catalog = Vec::new();
    for (f, costumes) in all.iter().enumerate() {
        let mut list = Vec::new();
        for c in costumes {
            let name = format!("f{f:02}_c{}", c.slot);
            let file = format!("fighters/{name}.glb");
            std::fs::write(out.join(&file), gltf::glb(c, &name)?)?;
            let mesh = c.model.mesh();
            list.push(
                json!({"slot": c.slot, "file": file, "bones": c.model.bones.len(),
                "vertices": c.model.vertices.len(),
                "triangles": mesh.primitives.iter().map(|p| p.2.len() / 3).sum::<usize>(),
                "pages": c.pages.len()}),
            );
        }
        let name = fighters::NAMES.get(f).copied().unwrap_or("");
        catalog.push(json!({"fighter": f, "name": name, "costumes": list}));
    }
    let weapons = fighters::weapons(&data, &mut |f, s, e| {
        eprintln!("fighter {f} weapon {s}: {e:#}")
    })?;
    for (f, list) in weapons.iter().enumerate() {
        let mut items = Vec::new();
        for c in list {
            let name = format!("f{f:02}_w{}", c.slot);
            let file = format!("fighters/{name}.glb");
            std::fs::write(out.join(&file), gltf::glb(c, &name)?)?;
            items.push(json!({"slot": c.slot, "file": file, "bones": c.model.bones.len(), "pages": c.pages.len()}));
        }
        if let Some(entry) = catalog.get_mut(f) {
            entry["weapons"] = json!(items);
        }
    }
    std::fs::write(
        out.join("catalog.json"),
        serde_json::to_vec_pretty(&json!({"fighters": catalog}))?,
    )?;
    let n: usize = all.iter().map(Vec::len).sum();
    let w: usize = weapons.iter().map(Vec::len).sum();
    eprintln!(
        "wrote {n} costumes and {w} weapons of {} fighter slots to {}",
        all.len(),
        out.display()
    );
    Ok(())
}
