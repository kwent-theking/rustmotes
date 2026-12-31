//! Draws a small player doing an emote on a screen, for the wheel and the emote list.
//!
//! `set_player_pose` only poses players in the world, so the model is laid out here: six boxes, each
//! but the head cut in half where it bends.

use crate::anim::play::{self, Frame, Moment};
use crate::anim::{Animation, BEND};
use crate::game::part_pose;
use mod_api::{ClientHost, DrawContext, GuiTexturedVertex, PartPose};

type V3 = [f32; 3];

struct Part {
    bone: usize,
    pivot: V3,
    from: V3,
    size: V3,
    skin: [f32; 2],
    /// Its second layer on the skin, and how much bigger that is.
    over: [f32; 2],
    grow: f32,
}

const fn part(bone: usize, pivot: V3, from: V3, size: V3, skin: [f32; 2], over: [f32; 2]) -> Part {
    Part { bone, pivot, from, size, skin, over, grow: 0.25 }
}

const PARTS: [Part; 6] = [
    Part { grow: 0.5, ..part(play::HEAD, [0.0; 3], [-4.0, -8.0, -4.0], [8.0; 3], [0.0; 2], [32.0, 0.0]) },
    part(play::TORSO, [0.0; 3], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0], [16.0, 16.0], [16.0, 32.0]),
    part(play::RIGHT_ARM, [-5.0, 2.0, 0.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0], [40.0, 16.0], [40.0, 32.0]),
    part(play::LEFT_ARM, [5.0, 2.0, 0.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0], [32.0, 48.0], [48.0, 48.0]),
    part(play::RIGHT_LEG, [-1.9, 12.0, 0.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0], [0.0, 16.0], [0.0, 32.0]),
    part(play::LEFT_LEG, [1.9, 12.0, 0.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0], [16.0, 48.0], [0.0, 48.0]),
];

fn turn(v: V3, axis: usize, angle: f32) -> V3 {
    let (s, c) = angle.sin_cos();
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut out = v;
    out[a] = v[a] * c - v[b] * s;
    out[b] = v[a] * s + v[b] * c;
    out
}

/// Where a part's pose puts `v`: scaled, turned about x, y and z, and moved.
fn place(p: &PartPose, v: V3) -> V3 {
    let v = [v[0] * p.x_scale, v[1] * p.y_scale, v[2] * p.z_scale];
    let v = turn(turn(turn(v, 0, p.x_rot), 1, p.y_rot), 2, p.z_rot);
    [v[0] + p.x, v[1] + p.y, v[2] + p.z]
}

struct Face {
    at: [V3; 4],
    uv: [[f32; 2]; 4],
}

/// The sides of a box, with its joint `bend` turning everything past `middle`.
fn faces(part: &Part, grow: f32, skin: [f32; 2], slim: bool, bend: f32, out: &mut Vec<Face>) {
    let arm = matches!(part.bone, play::RIGHT_ARM | play::LEFT_ARM);
    let mut size = part.size;
    let mut from = part.from;
    if slim && arm {
        size[0] = 3.0;
        from[0] += if part.bone == play::RIGHT_ARM { 1.0 } else { 0.0 };
    }
    let [w, h, d] = size;
    let middle = from[1] + h / 2.0;
    let chest = part.bone == play::TORSO;
    let lo = from.map(|v| v - grow);
    let hi = [0, 1, 2].map(|i| from[i] + size[i] + grow);
    // The joint is cut at half the bend, so the halves meet.
    let bent = |v: V3| {
        let away = v[1] - middle;
        let moves = if chest { away < -0.01 } else { away > 0.01 };
        if away.abs() <= 0.01 {
            let r = turn([0.0, 0.0, v[2] / (bend / 2.0).cos().max(0.3)], 0, bend / 2.0);
            [v[0], middle + r[1], r[2]]
        } else if moves && bend != 0.0 {
            let r = turn([0.0, away, v[2]], 0, bend);
            [v[0], middle + r[1], r[2]]
        } else {
            v
        }
    };
    let u = |n: f32| skin[0] + n;
    let v = |n: f32| skin[1] + n;
    let mut face = |at: [V3; 4], [u0, v0, u1, v1]: [f32; 4]| {
        out.push(Face { at: at.map(bent), uv: [[u1, v0], [u0, v0], [u0, v1], [u1, v1]] });
    };
    let ([x0, y0, z0], [x1, y1, z1]) = (lo, hi);
    face([[x1, y0, z1], [x0, y0, z1], [x0, y0, z0], [x1, y0, z0]], [u(d), v(0.0), u(d + w), v(d)]);
    face([[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]], [u(d + w), v(d), u(d + w + w), v(0.0)]);
    let rows = if part.bone == play::HEAD {
        vec![(y0, y1, 0.0, h)]
    } else {
        vec![(y0, middle, 0.0, h / 2.0), (middle, y1, h / 2.0, h)]
    };
    for (a, b, va, vb) in rows {
        let (va, vb) = (v(d + va), v(d + vb));
        face([[x0, a, z0], [x0, a, z1], [x0, b, z1], [x0, b, z0]], [u(0.0), va, u(d), vb]);
        face([[x1, a, z0], [x0, a, z0], [x0, b, z0], [x1, b, z0]], [u(d), va, u(d + w), vb]);
        face([[x1, a, z1], [x1, a, z0], [x1, b, z0], [x1, b, z1]], [u(d + w), va, u(d + w + d), vb]);
        face([[x0, a, z1], [x1, a, z1], [x1, b, z1], [x0, b, z1]], [u(d + w + d), va, u(d + w + d + w), vb]);
    }
}

/// The direction of the outside of a transformed face. Odd reflections reverse the winding
/// of a quad, but its outer side (and skin face) still faces the same direction on the model.
fn visible_normal(at: &[V3; 4], mirrored: bool) -> Option<(V3, f32)> {
    if !at.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let side = |a: V3, b: V3| [0, 1, 2].map(|i| b[i] - a[i]);
    let (a, b) = (side(at[0], at[1]), side(at[1], at[2]));
    let mut n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    if mirrored { n = n.map(|v| -v); }
    let long = n[0].hypot(n[1]).hypot(n[2]);
    (long.is_finite() && long >= 1e-4 && n[2] < 0.0).then_some((n, long))
}

fn mirrored(p: &PartPose) -> bool {
    p.x_scale.is_sign_negative() ^ p.y_scale.is_sign_negative() ^ p.z_scale.is_sign_negative()
}

/// How a figure stands: its middle and size on the screen, and which way it looks.
pub struct Stand {
    pub at: [f32; 2],
    /// GUI pixels a block.
    pub size: f32,
    pub yaw: f32,
    pub pitch: f32,
}

pub fn draw(
    d: &mut dyn DrawContext,
    host: &dyn ClientHost,
    emote: Option<(&Animation, Moment)>,
    stand: &Stand,
) {
    let Some((skin, slim)) = host.local_player_arm_skin().map(|(s, slim)| (s.to_owned(), slim)) else { return };
    let frame = emote.map(|(a, m)| Frame::new(a, m));
    let pose = |bone: usize| frame.as_ref().map_or(play::IDENTITY, |f| f.bone(bone, play::IDENTITY));
    let root = part_pose(pose(play::BODY), [0.0; 3], 0.0);
    let mut all: Vec<(f32, [GuiTexturedVertex; 4])> = Vec::new();
    let mut sides = Vec::new();
    // A player is drawn a sixteenth smaller than its model.
    let scale = stand.size / 16.0 * 0.9375;
    for p in &PARTS {
        let t = pose(p.bone);
        let own = part_pose(t, p.pivot, 0.0);
        let reflected = mirrored(&root) ^ mirrored(&own);
        for (grow, skin) in [(0.0, p.skin), (p.grow, p.over)] {
            sides.clear();
            faces(p, grow, skin, slim, t[BEND], &mut sides);
            for f in &sides {
                let at = f.at.map(|v| {
                    let v = place(&own, v);
                    // The whole body turns about its middle, 12 pixels above the feet.
                    let v = place(&root, [v[0], v[1] - 12.0, v[2]]);
                    turn(turn([v[0], v[1] + 4.0, v[2]], 1, stand.yaw), 0, stand.pitch)
                });
                // Away from the viewer, who looks along z.
                let Some((n, long)) = visible_normal(&at, reflected) else { continue };
                let light = 0.55 + 0.45 * ((-n[2] * 0.8 - n[1] * 0.5 - n[0] * 0.2) / long).clamp(0.0, 1.0);
                let l = (light * 255.0) as u32;
                let tint = 0xFF00_0000 | l << 16 | l << 8 | l;
                let depth = at.iter().map(|v| v[2] / 4.0).sum::<f32>();
                let projected = at.map(|v| [stand.at[0] + v[0] * scale, stand.at[1] + v[1] * scale]);
                if !depth.is_finite() || !projected.iter().flatten().all(|v| v.is_finite()) {
                    continue;
                }
                let mut corners = [GuiTexturedVertex::default(); 4];
                for (c, (on, uv)) in corners.iter_mut().zip(projected.into_iter().zip(f.uv)) {
                    *c = GuiTexturedVertex::new(on, uv, tint);
                }
                all.push((depth, corners));
            }
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let triangles: Vec<_> = all.iter().flat_map(|(_, [a, b, c, d])| [[*a, *b, *c], [*a, *c, *d]]).collect();
    d.sprite_triangles(&skin, &triangles);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirrored_skin_still_shows_its_front_face() {
        let mut sides = Vec::new();
        faces(&PARTS[0], 0.0, PARTS[0].skin, false, 0.0, &mut sides);
        let front = sides.iter().find(|f| f.at.iter().all(|v| v[2] < 0.0)).unwrap();
        let back = sides.iter().find(|f| f.at.iter().all(|v| v[2] > 0.0)).unwrap();
        let mut p = PartPose::default();
        p.x_scale = -1.0;
        for (p, is_front) in [(PartPose::default(), true), (p, true)] {
            assert_eq!(visible_normal(&front.at.map(|v| place(&p, v)), mirrored(&p)).is_some(), is_front);
            assert!(visible_normal(&back.at.map(|v| place(&p, v)), mirrored(&p)).is_none());
        }
        let mut p = PartPose::default();
        p.x_scale = f32::MAX;
        assert!(visible_normal(&front.at.map(|v| place(&p, v)), mirrored(&p)).is_none());
    }
}
