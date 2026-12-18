//! Your own disc, read whole: `OK_SCDC_HUMAN=/path/HUMAN.DAT cargo test -- --ignored`.
#![allow(clippy::unwrap_used)]

use ok_soulcalibur_dc_converter::fighters;

#[test]
#[ignore]
fn every_costume_reads() {
    let Ok(path) = std::env::var("OK_SCDC_HUMAN") else {
        return;
    };
    let d = std::fs::read(path).unwrap();
    let mut bad = Vec::new();
    let all = fighters::costumes(&d, &mut |f, s, e| bad.push(format!("{f}/{s}: {e:#}"))).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(all.len(), 21);
    assert_eq!(all.iter().map(Vec::len).sum::<usize>(), 45);
    for (f, list) in all.iter().enumerate() {
        assert_eq!(
            list.is_empty(),
            fighters::NAMES[f].is_empty(),
            "fighter {f}"
        );
        for c in list {
            let m = c.model.mesh();
            // every vertex's weights sum to about 1, and the fighter stands about 1.5–2.6 m tall
            for v in &c.model.vertices {
                let s: f32 = v.weights.iter().map(|w| w.1).sum();
                assert!(
                    v.weights.is_empty() || (s - 1.0).abs() < 0.02,
                    "fighter {f}: weights sum {s}"
                );
            }
            let (lo, hi) = m
                .positions
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
            assert!(
                (1.4..2.8).contains(&(hi - lo)),
                "fighter {f} costume {}: {} m tall",
                c.slot,
                hi - lo
            );
        }
    }
}
