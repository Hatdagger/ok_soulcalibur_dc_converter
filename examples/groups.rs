//! Prints a decompressed model's bones and strip groups: `cargo run --example groups -- MODEL.bin`.
use ok_soulcalibur_dc_converter::model;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("give a decompressed model"))?;
    let m = model::parse(&std::fs::read(path)?)?;
    for g in &m.groups {
        let tris = &g.triangles;
        let vs: std::collections::BTreeSet<u16> = tris.iter().flatten().map(|c| c.vertex).collect();
        println!(
            "state {:#04x} page {} triangles {} vertices {}..={}",
            g.state,
            g.texture(),
            tris.len(),
            vs.first().unwrap_or(&0),
            vs.last().unwrap_or(&0)
        );
        let mut bones = std::collections::BTreeMap::new();
        for v in &vs {
            for (b, _) in &m.vertices[*v as usize].weights {
                *bones.entry(*b).or_insert(0) += 1;
            }
        }
        println!("  bones {bones:?}");
        if g.texture() == 0 {
            for v in vs.iter().take(12) {
                let x = &m.vertices[*v as usize];
                let sum: f32 = x.weights.iter().map(|w| w.1).sum();
                println!("    v{v} pos {:?} sum {sum:.3} {:?}", x.position, x.weights);
            }
        }
    }
    for (i, b) in m.bones.iter().enumerate().take(20) {
        println!(
            "bone {i} parent {:?} rot {:?} pos {:?} world origin {:?}",
            b.parent,
            b.rotation,
            b.position,
            &b.world[3][..3]
        );
    }
    Ok(())
}
