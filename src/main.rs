//! `okconv-scdc INPUT OUT`: writes each fighter costume of your own Soulcalibur (Dreamcast, USA) disc as a `.glb`
//! with its weapons and each stage, and a `catalog.json`. INPUT is the disc image (`.cdi`, `.gdi`, `.chd` …), a folder holding the disc's files,
//! or `HUMAN.DAT` itself.

use anyhow::{Context, Result, bail};
use ok_converter_common::disc::{Disc, Iso};
use ok_soulcalibur_dc_converter::{ending, fighters, gltf, moves, stage};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Where the disc's files come from.
enum Source {
    Folder(PathBuf),
    Disc(Iso),
}

impl Source {
    fn open(input: &Path) -> Result<Source> {
        if input.is_dir() {
            return Ok(Source::Folder(input.to_path_buf()));
        }
        if input
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("DAT"))
        {
            return Ok(Source::Folder(
                input.parent().unwrap_or(Path::new(".")).to_path_buf(),
            ));
        }
        let disc = Disc::open_path(input)?;
        eprintln!("{}", disc.summary());
        let iso = Iso::open(disc.data()?)?;
        if iso
            .find("1ST_READ.BIN")
            .and(iso.find("HUMAN.DAT"))
            .is_none()
        {
            bail!(
                "{} is not a Soulcalibur disc: no 1ST_READ.BIN and HUMAN.DAT",
                input.display()
            )
        }
        Ok(Source::Disc(iso))
    }

    /// The disc's file `name`; `None` when a folder lacks it.
    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        match self {
            Source::Folder(dir) => {
                let p = dir.join(name);
                if !p.exists() {
                    return Ok(None);
                }
                Ok(Some(
                    std::fs::read(&p).with_context(|| format!("cannot read {}", p.display()))?,
                ))
            }
            Source::Disc(iso) => match iso.find(name) {
                Some((lba, size)) => Ok(Some(iso.read_file(lba, size)?)),
                None => Ok(None),
            },
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, out] = &args[..] else {
        bail!("usage: okconv-scdc DISC-IMAGE|FOLDER|HUMAN.DAT OUT-FOLDER");
    };
    let out = PathBuf::from(out);
    let mut src = Source::open(Path::new(input))?;
    let data = src.read("HUMAN.DAT")?.context("no HUMAN.DAT")?;
    // the shared motion bank (most of Ivy's moves); without it those motions are left out
    let cinit = src.read("CINIT.DAT")?;
    // the character table in the game program says which fighters take the alternate versions of shared moves
    let alternates = match src.read("1ST_READ.BIN")?.map(|p| fighters::alternates(&p)) {
        Some(Ok(a)) => Some(a),
        Some(Err(e)) => {
            eprintln!("{e:#}: moves that test the alternate flag are left out");
            None
        }
        None => {
            eprintln!("no 1ST_READ.BIN: moves that test the alternate flag are left out");
            None
        }
    };
    if cinit.is_none() {
        eprintln!("no CINIT.DAT: the shared motions are left out");
    }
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
    // each fighter's motions, as animations on its first costume
    let mdir = out.join("motions");
    std::fs::create_dir_all(&mdir)?;
    let mut nmot = 0;
    for (f, costumes) in all.iter().enumerate() {
        let Some(c) = costumes.first() else { continue };
        let mut skipped = 0;
        let mut list =
            match fighters::motions_with_shared(&data, cinit.as_deref(), f, &mut |_, _| {
                skipped += 1
            }) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("fighter {f} motions: {e:#}");
                    continue;
                }
            };
        if skipped > 0 {
            eprintln!("fighter {f}: {skipped} motions not read");
        }
        ok_soulcalibur_dc_converter::reach::solve_all(&mut list, &c.model);
        nmot += list.len();
        let name = format!("f{f:02}_motions");
        let file = format!("motions/{name}.glb");
        std::fs::write(out.join(&file), gltf::glb_with(c, &name, &list)?)?;
        if let Some(entry) = catalog.get_mut(f) {
            entry["motions"] = json!({"file": file, "count": list.len()});
        }
        // what the motions are for, as OpenKumite reads it
        let alternate = alternates.as_ref().and_then(|a| a.get(f).copied());
        match moves::moves_for(&data, f, &list, alternate) {
            Ok(m) => {
                let file = format!("moves/f{f:02}.json");
                std::fs::create_dir_all(out.join("moves"))?;
                std::fs::write(out.join(&file), m.json())?;
                if let Some(entry) = catalog.get_mut(f) {
                    entry["moves"] = json!(file);
                }
            }
            Err(e) => eprintln!("fighter {f} moves: {e:#}"),
        }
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
    let mut stage_list = Vec::new();
    if let Some(d) = src.read("STAGE.DAT")? {
        let dir = out.join("stages");
        std::fs::create_dir_all(&dir)?;
        for s in stage::stages(&d, &mut |i, e| eprintln!("stage {i}: {e:#}"))? {
            let name = format!("s{:02}", s.index);
            let file = format!("stages/{name}.glb");
            std::fs::write(out.join(&file), gltf::stage_glb(&s, &name)?)?;
            stage_list.push(
                json!({"stage": s.index, "file": file, "pieces": s.pieces.len(),
                "pages": s.pages.len()}),
            );
        }
    } else {
        eprintln!("no STAGE.DAT: stages skipped");
    }
    // the arcade endings: each illustration as a PNG, the pages' lines in the catalog
    let mut endings = 0;
    if let Some(d) = src.read("KENDING.DAT")? {
        let dir = out.join("endings");
        std::fs::create_dir_all(&dir)?;
        for (f, entry) in catalog.iter_mut().enumerate() {
            let e = match ending::ending(&d, f) {
                Ok(Some(e)) => e,
                Ok(None) => continue,
                Err(e) => {
                    eprintln!("fighter {f}: {e:#}");
                    continue;
                }
            };
            let mut pictures = Vec::new();
            for (k, p) in e.pictures.iter().enumerate() {
                let file = format!("endings/f{f:02}_{k}.png");
                image::RgbaImage::from_raw(p.width as u32, p.height as u32, p.rgba.clone())
                    .context("illustration size")?
                    .save(out.join(&file))?;
                pictures.push(file);
            }
            let pages: Vec<_> = e
                .pages
                .iter()
                .map(|p| json!({"picture": p.picture, "lines": p.lines}))
                .collect();
            entry["ending"] = json!({"pictures": pictures, "pages": pages});
            endings += 1;
        }
    } else {
        eprintln!("no KENDING.DAT: endings skipped");
    }
    std::fs::write(
        out.join("catalog.json"),
        serde_json::to_vec_pretty(&json!({"fighters": catalog, "stages": stage_list}))?,
    )?;
    let n: usize = all.iter().map(Vec::len).sum();
    let w: usize = weapons.iter().map(Vec::len).sum();
    eprintln!(
        "wrote {n} costumes, {w} weapons, {nmot} motions, {} stages and {endings} endings of {} fighter slots to {}",
        stage_list.len(),
        all.len(),
        out.display()
    );
    Ok(())
}
