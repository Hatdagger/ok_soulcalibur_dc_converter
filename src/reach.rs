//! The limbs of a keyframed motion's frame ([`crate::motion::Reach`]): it places the hands and feet, and the arms and
//! legs are bent to reach them. Each limb is solved as two bones in a plane: the upper bone (upper arm, thigh) aims
//! at the elbow or knee, which bends about its own `z` axis only (as the first packing stores it), and the side the
//! joint bends to is the side it bends to in the skeleton's rest pose. The hands then take their own rotations
//! (relative to the forearm), the feet theirs (in the model's axes).
//!
//! Matrices are row-vector ones, as [`crate::model`]'s.

use crate::model::{Model, UNITS, motion_angles, motion_rotation, rotation};
use crate::motion::{BONES, Frame, Reach};

type V = [f32; 3];
type M = [[f32; 3]; 3];

/// The limbs: upper, middle and end bone, and the way the middle bone's `rz` bends it (elbows back, knees forward).
const LIMBS: [(usize, usize, usize, f32); 4] = [
    (4, 5, 6, -1.0),
    (8, 9, 10, -1.0),
    (12, 13, 14, 1.0),
    (15, 16, 17, 1.0),
];

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: V) -> f32 {
    dot(a, a).sqrt()
}
fn unit(a: V) -> V {
    let l = len(a);
    if l > 1e-9 {
        scale(a, 1.0 / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}
/// `v · m`.
fn apply(v: V, m: &M) -> V {
    std::array::from_fn(|j| v[0] * m[0][j] + v[1] * m[1][j] + v[2] * m[2][j])
}
fn mul(a: &M, b: &M) -> M {
    std::array::from_fn(|i| apply(a[i], b))
}
fn transpose(a: &M) -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}
fn rot(r: [i16; 3]) -> M {
    let m = motion_rotation(r[0], r[1], r[2]);
    std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]])
}
fn angle(a: f32) -> i16 {
    (a * 32768.0 / std::f32::consts::PI).round() as i32 as u16 as i16
}
/// The angles `(rx, ry, rz)` of a rotation, as [`motion_rotation`] builds it (X, then Y, then Z).
pub fn euler(m: &M) -> [i16; 3] {
    let y = (-m[0][2]).clamp(-1.0, 1.0).asin();
    let z = m[0][1].atan2(m[0][0]);
    let x = m[1][2].atan2(m[2][2]);
    [angle(x), angle(y), angle(z)]
}

/// A skeleton's rest data the solver needs.
struct Rig {
    parent: Vec<Option<usize>>,
    position: Vec<V>,
    rest: Vec<[i16; 3]>,
}

impl Rig {
    fn new(model: &Model) -> Self {
        let b = &model.bones;
        Self {
            parent: b.iter().map(|b| b.parent).collect(),
            position: b
                .iter()
                .map(|b| b.position.map(|p| f32::from(p) / UNITS))
                .collect(),
            // (in the motions' rotation order, which the solver works in)
            rest: b
                .iter()
                .map(|b| motion_angles(&rotation(b.rotation[0], b.rotation[1], b.rotation[2])))
                .collect(),
        }
    }
    /// Rotations and places of the first `BONES` bones.
    fn pose(&self, rotations: &[[i16; 3]; BONES], root: V) -> (Vec<M>, Vec<V>) {
        let mut w: Vec<M> = Vec::with_capacity(BONES);
        let mut p: Vec<V> = Vec::with_capacity(BONES);
        for (i, &r) in rotations.iter().enumerate() {
            let l = rot(r);
            match self.parent[i] {
                Some(q) => {
                    p.push(add(apply(self.position[i], &w[q]), p[q]));
                    w.push(mul(&l, &w[q]));
                }
                None => {
                    p.push(root);
                    w.push(l);
                }
            }
        }
        (w, p)
    }
    /// The way a limb's middle joint points (in its upper bone's parent's axes) when it bends from the rest pose.
    fn pole(&self, (up, mid, end, way): (usize, usize, usize, f32)) -> V {
        let mut r: [[i16; 3]; BONES] = std::array::from_fn(|i| self.rest[i]);
        r[mid] = [0, 0, (3000.0 * way) as i16];
        let (w, p) = self.pose(&r, [0.0; 3]);
        let d = unit(sub(p[end], p[up]));
        let e = sub(p[mid], p[up]);
        let off = sub(e, scale(d, dot(e, d)));
        let q = self.parent[up].unwrap_or(up);
        apply(unit(off), &transpose(&w[q]))
    }
}

/// Fills in a keyframed frame's limb rotations (upper arms, forearms, hands, thighs, shins, feet) for `model`'s
/// skeleton. Frames without a [`Reach`] are left as they are.
pub fn solve(frame: &mut Frame, model: &Model) {
    let Some(reach) = frame.reach.clone() else {
        return;
    };
    if model.bones.len() < BONES || LIMBS.iter().any(|l| model.bones[l.0].parent.is_none()) {
        return;
    }
    let rig = Rig::new(model);
    solve_with(&rig, frame, &reach);
}

/// [`solve`] for every frame of every motion.
pub fn solve_all(motions: &mut [crate::motion::Motion], model: &Model) {
    if model.bones.len() < BONES {
        return;
    }
    let rig = Rig::new(model);
    for m in motions {
        for f in &mut m.frames {
            if let Some(reach) = f.reach.clone() {
                solve_with(&rig, f, &reach);
            }
        }
    }
}

fn solve_with(rig: &Rig, frame: &mut Frame, reach: &Reach) {
    let root = frame.root;
    for (k, &limb) in LIMBS.iter().enumerate() {
        let (up, mid, end, way) = limb;
        let Some(q) = rig.parent[up] else { continue };
        let (w, p) = rig.pose(&frame.rotations, root);
        let shoulder = add(apply(rig.position[up], &w[q]), p[q]);
        let (l1, l2) = (len(rig.position[mid]), len(rig.position[end]));
        if l1 < 1e-6 || l2 < 1e-6 {
            continue;
        }
        let target = add(root, reach.targets[k]);
        let to = sub(target, shoulder);
        let reachable = len(to).clamp(1e-4, (l1 + l2) * 0.9999);
        let dn = unit(to);
        let ca =
            ((l1 * l1 + reachable * reachable - l2 * l2) / (2.0 * l1 * reachable)).clamp(-1.0, 1.0);
        let pole = apply(rig.pole(limb), &w[q]);
        let mut side = sub(pole, scale(dn, dot(pole, dn)));
        if len(side) < 1e-6 {
            side = cross(dn, [0.0, 0.0, 1.0]);
        }
        let side = unit(side);
        let joint = add(
            shoulder,
            add(scale(dn, l1 * ca), scale(side, l1 * (1.0 - ca * ca).sqrt())),
        );
        let d1 = unit(sub(joint, shoulder));
        let d2 = unit(sub(add(shoulder, scale(dn, reachable)), joint));
        // the upper bone: its child's offset along d1, its z axis (the hinge's) across the bend's plane; of the
        // two ways round, the one that bends the hinge its natural way
        let om = unit(rig.position[mid]);
        let ez = [0.0, 0.0, 1.0];
        let a: M = [om, ez, unit(cross(om, ez))];
        let oe = rig.position[end];
        let mut best = None;
        for sign in [1.0f32, -1.0] {
            let n = scale(unit(cross(d1, side)), sign);
            let b: M = [d1, n, unit(cross(d1, n))];
            let wu = mul(&transpose(&a), &b);
            let d2l = apply(d2, &transpose(&wu));
            let mut rz = d2l[1].atan2(d2l[0]) - oe[1].atan2(oe[0]);
            rz = (rz + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            let natural = rz * way >= 0.0;
            if best.is_none() || natural {
                best = Some((wu, rz));
            }
            if natural {
                break;
            }
        }
        let Some((wu, rz)) = best else { continue };
        frame.rotations[up] = euler(&mul(&wu, &transpose(&w[q])));
        frame.rotations[mid] = [0, 0, angle(rz)];
        frame.rotations[end] = if k < 2 {
            reach.rotations[k]
        } else {
            let wm = mul(&rot(frame.rotations[mid]), &wu);
            euler(&mul(&rot(reach.rotations[k]), &transpose(&wm)))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euler_inverts_rotation() {
        for r in [
            [1000i16, -2000, 3000],
            [-12000, 5000, 20000],
            [0, 16000, -8000],
        ] {
            let back = euler(&rot(r));
            let (a, b) = (rot(r), rot(back));
            for i in 0..3 {
                for j in 0..3 {
                    assert!((a[i][j] - b[i][j]).abs() < 1e-3, "{r:?} -> {back:?}");
                }
            }
        }
    }
}
