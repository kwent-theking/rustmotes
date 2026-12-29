//! An emote playing on a player: PlayerAnimationLibrary's `AnimationController`, evaluated only
//! when the player is drawn.

use super::{Animation, BEND, CHANNELS, Channel, Loop, POS, ROT, SCALE, Value, easing};
use easing::lerp;
use std::sync::Arc;

/// The bones of a player, in the order the library registers them.
pub const BONES: [&str; 11] = [
    "body", "right_arm", "left_arm", "right_leg", "left_leg", "head", "torso", "right_item", "left_item", "cape",
    "elytra",
];
pub const BODY: usize = 0;
pub const RIGHT_ARM: usize = 1;
pub const LEFT_ARM: usize = 2;
pub const RIGHT_LEG: usize = 3;
pub const LEFT_LEG: usize = 4;
pub const HEAD: usize = 5;
pub const TORSO: usize = 6;
/// The bones a bent torso carries.
const TOP: [usize; 4] = [RIGHT_ARM, LEFT_ARM, HEAD, 9];

const PIVOTS: [[f32; 3]; 11] = [
    [0.0, 12.0, 0.0],
    [5.0, 22.0, 0.0],
    [-5.0, 22.0, 0.0],
    [2.0, 12.0, 0.0],
    [-2.0, 12.0, 0.0],
    [0.0, 24.0, 0.0],
    [0.0, 24.0, 0.0],
    [6.0, 12.0, -2.0],
    [-6.0, 12.0, -2.0],
    [0.0, 24.0, 2.0],
    [0.0, 24.0, 2.0],
];

/// Rotation, position, scale and bend, as [`super::Bone`] orders them.
pub type Transform = [f32; CHANNELS];
pub const IDENTITY: Transform = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0];

#[derive(Clone, Copy, Debug)]
struct Posed {
    v: Transform,
    /// The channels the emote moves; the rest stay as the game posed them.
    on: u16,
    /// How long each channel takes to ease in before the begin tick, or out after the end tick.
    fade: [Option<f32>; CHANNELS],
    active: bool,
}

const RESTING: Posed = Posed { v: IDENTITY, on: 0, fade: [None; CHANNELS], active: false };

/// Every bone of a player at one moment of an emote.
pub struct Frame<'a> {
    anim: &'a Animation,
    tick: f32,
    bones: [Posed; BONES.len()],
    torso_bend: f32,
}

/// What of an emote is playing now.
#[derive(Clone, Debug)]
pub struct Playing {
    pub anim: Arc<Animation>,
    /// The game time, in ticks, at which the emote was at tick 0.
    pub since: f64,
}

/// Where an emote is: its tick, and whether it has started over at least once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub tick: f32,
    pub looped: bool,
}

impl Playing {
    pub fn new(anim: Arc<Animation>, now: f64, tick: f32) -> Self {
        Self { anim, since: now - f64::from(tick) }
    }

    /// Where the emote is at `now`, or `None` once it has ended.
    pub fn moment(&self, now: f64) -> Option<Moment> {
        moment(&self.anim, (now - self.since) as f32)
    }
}

pub fn moment(anim: &Animation, tick: f32) -> Option<Moment> {
    let tick = tick.max(0.0);
    if tick < anim.length {
        return Some(Moment { tick, looped: false });
    }
    match anim.loops {
        Loop::Once => None,
        // Paused on the tick it ended on.
        Loop::Hold => Some(Moment { tick: anim.length, looped: false }),
        Loop::Return(back) => {
            let round = anim.length - back;
            let tick = if round > 0.0 { back + (tick - anim.length) % round } else { back };
            Some(Moment { tick, looped: true })
        }
    }
}

/// The keyframe a channel is in, or the seam between the end of a loop and its start.
struct Span<'a> {
    length: f32,
    start: &'a Value,
    end: &'a Value,
    easing: u8,
    args: &'a [Vec<super::expr::Expr>],
    at: f32,
    first: bool,
    last: bool,
}

fn span<'a>(c: &'a Channel, anim: &Animation, m: Moment) -> Span<'a> {
    let n = c.frames.len();
    let find = |tick: f32| c.ends.partition_point(|end| *end <= tick);
    let i = find(m.tick);
    let whole = |i: usize, at: f32| {
        let f = &c.frames[i];
        Span {
            length: f.length,
            start: &f.start,
            end: &f.end,
            easing: f.easing,
            args: &f.args,
            at,
            first: i == 0,
            last: i == n - 1,
        }
    };
    if anim.player_animator && anim.repeats() {
        let back = anim.return_tick();
        let first = find(back).min(n - 1);
        // PlayerAnimator eases from a loop's last keyframe, over the seam, into the one it returns to.
        if i == n || (m.looped && i == first) {
            let round = anim.length - back;
            let tick = if i == n { m.tick } else { m.tick + round };
            let start = c.last_time().min(anim.length);
            let (into, last) = (&c.frames[first], &c.frames[n - 1]);
            let ease = if anim.ease_before { into } else { last };
            return Span {
                length: c.ends[first] + round - start,
                start: &last.end,
                end: &into.end,
                easing: ease.easing,
                args: &ease.args,
                at: tick - start,
                first: false,
                last: false,
            };
        }
    }
    if i == n {
        return whole(n - 1, m.tick);
    }
    whole(i, m.tick - (c.ends[i] - c.frames[i].length))
}

fn channel_value(c: &Channel, anim: &Animation, m: Moment, turns: bool) -> (f32, Option<f32>) {
    let s = span(c, anim, m);
    let time = m.tick / 20.0;
    let read = |v: &Value| if turns { v.angle_at(time) } else { v.at(time) };
    let (mut start, end) = (read(s.start), read(s.end));
    let mut fade = None;
    let end_tick = anim.end.unwrap_or(anim.length - 1.0);
    if s.first && anim.begin.is_some_and(|b| b > m.tick) {
        start = end;
        fade = Some(s.length);
    } else if s.last && has_end(anim) && end_tick <= m.tick {
        fade = Some(anim.length - end_tick);
    }
    let t = if s.length > 0.0 { s.at / s.length } else { 0.0 };
    let arg = |i: usize| s.args.get(i).map(|a| super::expr::eval_list(a, time));
    let v = if t >= 1.0 {
        end
    } else {
        match s.easing {
            easing::CATMULLROM if s.args.len() >= 2 => {
                easing::catmull_rom(t, arg(0).unwrap_or(0.0), start, end, arg(1).unwrap_or(0.0))
            }
            easing::BEZIER if s.args.len() >= 2 && t > 0.0 => easing::bezier(
                t,
                s.length / 20.0,
                start,
                end,
                [arg(0).unwrap_or(0.0), arg(1).unwrap_or(0.0)],
                if s.args.len() > 3 { [arg(2).unwrap_or(0.0), arg(3).unwrap_or(0.0)] } else { [0.0, 0.1] },
            ),
            id => lerp(start, end, easing::curve(id, t, arg(0))),
        }
    };
    (if v.is_finite() { v } else { 0.0 }, fade)
}

fn has_end(anim: &Animation) -> bool {
    !anim.repeats() && anim.end.is_some()
}

impl<'a> Frame<'a> {
    pub fn new(anim: &'a Animation, m: Moment) -> Self {
        let mut bones = [RESTING; BONES.len()];
        let mut customs: Vec<(&str, [f32; 3], Transform)> =
            anim.customs.iter().map(|(n, c)| (n.as_str(), c.pivot, IDENTITY)).collect();
        for (name, bone) in &anim.bones {
            let mut posed = Posed { active: true, ..RESTING };
            for (i, c) in bone.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                let (v, fade) = channel_value(c, anim, m, i < POS || i == BEND);
                posed.v[i] = v;
                posed.fade[i] = fade;
                posed.on |= 1 << i;
            }
            if let Some(i) = BONES.iter().position(|b| b == name) {
                bones[i] = posed;
            } else if let Some(c) = customs.iter_mut().find(|c| c.0 == name) {
                c.2 = posed.v;
            }
        }
        if !anim.parents.is_empty() {
            for bone in anim.parents.iter().filter_map(|(c, _)| BONES.iter().position(|b| b == c)) {
                bones[bone].on = (1 << CHANNELS) - 1;
            }
            let mut done = vec![false; BONES.len() + customs.len()];
            for i in 0..done.len() {
                apply_parents(anim, i, &mut bones, &mut customs, &mut done);
            }
        }
        let torso_bend = bones[TORSO].v[BEND];
        Self { anim, tick: m.tick, bones, torso_bend }
    }

    /// `bone`, starting from how the game posed it (`PlayerAnimBone` units: y up, from its rest).
    pub fn bone(&self, bone: usize, vanilla: Transform) -> Transform {
        let mut out = vanilla;
        let posed = &self.bones[bone];
        if posed.active {
            let end = if has_end(self.anim) { self.anim.end } else { None };
            for i in (0..CHANNELS).filter(|i| posed.on & (1 << i) != 0) {
                out[i] = if self.anim.begin.is_some_and(|b| b > self.tick) {
                    match posed.fade[i] {
                        Some(length) => lerp(out[i], posed.v[i], ease(easing::IN_OUT_SINE, self.tick / length)),
                        None => posed.v[i],
                    }
                } else if let Some(end) = end.filter(|e| *e <= self.tick) {
                    let length = posed.fade[i].unwrap_or(self.anim.length - end);
                    let id = self.last_easing(bone, i);
                    lerp(posed.v[i], out[i], ease(id, (self.tick - end) / length))
                } else {
                    posed.v[i]
                };
            }
        }
        if self.anim.bend_others && self.torso_bend.abs() > 0.001 && TOP.contains(&bone) {
            let mut m = Matrix::translation([0.0, 18.0, 0.0]);
            m.turn(0, self.torso_bend);
            m.translate([0.0, -18.0, 0.0]);
            m.apply(&mut out, PIVOTS[bone]);
        }
        out
    }

    /// The easing a channel fades out with: its last keyframe's in an emote whose easings follow
    /// their keyframes.
    fn last_easing(&self, bone: usize, channel: usize) -> u8 {
        if self.anim.ease_before {
            return easing::IN_OUT_SINE;
        }
        // The library looks a bend's easing up like the rest.
        let last = self.anim.bone(BONES[bone]).and_then(|b| b[channel].frames.last());
        match last.map(|f| f.easing) {
            None | Some(easing::BEZIER | easing::CATMULLROM) => easing::IN_OUT_SINE,
            Some(id) => id,
        }
    }

    /// Whether the emote moves `bone` at all.
    pub fn moves(&self, bone: usize) -> bool {
        self.bones[bone].active
            || self.bones[bone].on != 0
            || (self.anim.bend_others && self.torso_bend.abs() > 0.001 && TOP.contains(&bone))
    }
}

fn ease(id: u8, t: f32) -> f32 {
    if t.is_nan() {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        easing::curve(id, t, None)
    }
}

/// Turns bone `i` (the player's, then the emote's own) with the bone it hangs on, that one first.
fn apply_parents(
    anim: &Animation,
    i: usize,
    bones: &mut [Posed; BONES.len()],
    customs: &mut [(&str, [f32; 3], Transform)],
    done: &mut [bool],
) {
    if std::mem::replace(&mut done[i], true) {
        return;
    }
    let name = if i < BONES.len() { BONES[i] } else { customs[i - BONES.len()].0 };
    let Some((_, parent)) = anim.parents.iter().find(|(c, _)| c == name) else {
        return;
    };
    let index = match customs.iter().position(|c| c.0 == parent) {
        Some(c) => BONES.len() + c,
        None => match BONES.iter().position(|b| b == parent) {
            Some(b) => b,
            None => return,
        },
    };
    apply_parents(anim, index, bones, customs, done);
    let (parent, pivot) = if index < BONES.len() {
        (bones[index].v, PIVOTS[index])
    } else {
        let c = &customs[index - BONES.len()];
        (c.2, c.1)
    };
    let mut m = Matrix::translation([pivot[0], pivot[1], -pivot[2]]);
    m.pose(&parent);
    m.scale([parent[SCALE], parent[SCALE + 1], parent[SCALE + 2]]);
    m.translate([-pivot[0], -pivot[1], pivot[2]]);
    if i < BONES.len() {
        bones[i].active = true;
        m.apply(&mut bones[i].v, PIVOTS[i]);
    } else {
        // The library gives an emote's own bone no pivot of its own here.
        let c = &mut customs[i - BONES.len()];
        m.apply(&mut c.2, c.1);
    }
}

/// A 3 by 3 turn and scale, by column, and a move.
struct Matrix {
    c: [[f32; 3]; 3],
    t: [f32; 3],
}

impl Matrix {
    fn translation(t: [f32; 3]) -> Self {
        Self { c: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t }
    }
    fn translate(&mut self, v: [f32; 3]) {
        for row in 0..3 {
            self.t[row] += (0..3).map(|col| self.c[col][row] * v[col]).sum::<f32>();
        }
    }
    fn turn(&mut self, axis: usize, angle: f32) {
        if angle == 0.0 {
            return;
        }
        let (s, c) = angle.sin_cos();
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let (ca, cb) = (self.c[a], self.c[b]);
        for row in 0..3 {
            self.c[a][row] = ca[row] * c + cb[row] * s;
            self.c[b][row] = cb[row] * c - ca[row] * s;
        }
    }
    fn scale(&mut self, v: [f32; 3]) {
        for col in 0..3 {
            self.c[col].iter_mut().for_each(|x| *x *= v[col]);
        }
    }
    /// A bone's own move and turn (`translateMatrixForBone`, `rotateMatrixAroundBone`).
    fn pose(&mut self, v: &Transform) {
        self.translate([-v[POS], v[POS + 1], -v[POS + 2]]);
        for axis in [2, 1, 0] {
            self.turn(axis, v[ROT + axis]);
        }
    }
    /// `MatrixUtil.applyMatrixToBone`.
    fn apply(mut self, bone: &mut Transform, pivot: [f32; 3]) {
        self.translate([pivot[0], pivot[1], -pivot[2]]);
        self.pose(bone);
        bone[POS] = pivot[0] - self.t[0];
        bone[POS + 1] = self.t[1] - pivot[1];
        bone[POS + 2] = -self.t[2] - pivot[2];
        let c = &self.c;
        bone[ROT] = c[1][2].atan2(c[2][2]);
        bone[ROT + 1] = (-c[0][2]).atan2((1.0 - c[0][2] * c[0][2]).max(0.0).sqrt());
        bone[ROT + 2] = c[0][1].atan2(c[0][0]);
        for (axis, col) in c.iter().enumerate() {
            bone[SCALE + axis] *= col.iter().map(|x| x * x).sum::<f32>().sqrt();
        }
    }
}

/// The same animation in fewer keyframes, no value further than `by` from where it was (radians for
/// turns, model pixels for moves). A client may only send so much in one packet.
pub fn simplified(anim: &Animation, by: f32) -> Animation {
    let mut out = anim.clone();
    for (_, bone) in &mut out.bones {
        for (i, channel) in bone.iter_mut().enumerate() {
            let by = if (POS..super::SCALE).contains(&i) { by * 8.0 } else { by };
            if let Some(fewer) = refit(anim, channel, i < POS || i == BEND, by) {
                *channel = fewer;
            }
        }
    }
    out
}

fn refit(anim: &Animation, c: &Channel, turns: bool, by: f32) -> Option<Channel> {
    let n = c.frames.len();
    let plain = |f: &super::Keyframe| {
        matches!(f.end, Value::Num(_))
            && f.args.iter().flatten().all(|e| matches!(e, super::expr::Expr::Num(_)))
    };
    if n < 3 || !c.frames.iter().all(plain) {
        return None;
    }
    // The first keyframe eases in and the last one out; a loop's seam eases into the one it returns to.
    let into = c.ends.partition_point(|end| *end <= anim.return_tick()).min(n - 1);
    // A last keyframe that only carries the seam's easing keeps it.
    let last = if has_end(anim) || !anim.ease_before { n - 2 } else { n - 1 };
    if into + 1 >= last {
        return None;
    }
    let (from, to) = (c.ends[into], c.ends[last]);
    let mut times: Vec<f32> = (from.ceil() as i32..=to as i32).map(|t| t as f32).collect();
    times.extend(&c.ends[into..=last]);
    times.sort_by(f32::total_cmp);
    times.dedup();
    let points: Vec<(f32, f32)> = times
        .into_iter()
        .map(|t| {
            let v = if t >= to {
                c.frames[last].end.at(0.0)
            } else {
                channel_value(c, anim, Moment { tick: t, looped: false }, turns).0
            };
            (t, v)
        })
        .collect();
    let mut frames = c.frames[..=into].to_vec();
    let mut a = 0;
    while a + 1 < points.len() {
        let mut b = a + 1;
        while b + 1 < points.len() && fits(&points[a..=b + 1], by) {
            b += 1;
        }
        let start = frames.last().map(|f| f.end.clone())?;
        frames.push(super::Keyframe {
            length: points[b].0 - points[a].0,
            start,
            end: Value::Num(points[b].1),
            easing: easing::LINEAR,
            args: Vec::new(),
        });
        a = b;
    }
    frames.extend_from_slice(&c.frames[last + 1..]);
    (frames.len() < n || c.frames.iter().any(|f| !f.args.is_empty())).then(|| Channel::new(frames))
}

fn fits(points: &[(f32, f32)], by: f32) -> bool {
    let (a, b) = (points[0], points[points.len() - 1]);
    points.iter().all(|p| (lerp(a.1, b.1, (p.0 - a.0) / (b.0 - a.0)) - p.1).abs() <= by)
}
