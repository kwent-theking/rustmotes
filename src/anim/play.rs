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
const TOP: [usize; 4] = [RIGHT_ARM, LEFT_ARM, HEAD, CAPE];

pub const RIGHT_ITEM: usize = 7;
pub const LEFT_ITEM: usize = 8;
pub const CAPE: usize = 9;
pub const ELYTRA: usize = 10;

pub const PIVOTS: [[f32; 3]; 11] = [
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

/// An emote's own bones past this many do not move: nobody makes them, and each costs time each frame.
pub const MOST_CUSTOMS: usize = 256;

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
    /// The emote's own bones, in the order of [`Animation::customs`].
    customs: Vec<Own<'a>>,
}

/// A bone the emote adds, as posed.
struct Own<'a> {
    name: &'a str,
    pivot: [f32; 3],
    v: Transform,
    /// The player's bone it is drawn on, when it has a model and its parents lead to one.
    base: Option<usize>,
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
    if anim.player_animator && matches!(anim.loops, Loop::Return(_)) {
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
        let mut customs: Vec<Own<'_>> = anim
            .customs
            .iter()
            .take(MOST_CUSTOMS)
            .map(|(name, c)| Own {
                name,
                pivot: c.pivot,
                v: IDENTITY,
                base: if c.has_model() { base_parent(anim, name) } else { None },
            })
            .collect();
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
            } else if let Some(c) = customs.iter_mut().find(|c| c.name == name) {
                c.v = posed.v;
            }
        }
        if !anim.parents.is_empty() {
            for bone in anim.parents.iter().filter_map(|(c, _)| BONES.iter().position(|b| b == c)) {
                bones[bone].on = (1 << CHANNELS) - 1;
            }
            let done = vec![false; BONES.len() + customs.len()];
            let mut tree = Tree { anim, bones: &mut bones, customs: &mut customs, done };
            // Before the bones above them take their own parents' poses.
            for i in 0..tree.customs.len() {
                if tree.customs[i].base.is_some() {
                    tree.pose_drawn(i);
                }
            }
            for i in 0..tree.done.len() {
                tree.pose(i);
            }
        }
        // Limbs carried by the torso must use its displayed bend, including fade-in and
        // fade-out; a raw keyframe value snaps the arms/head away from the torso at seams.
        let mut frame = Self { anim, tick: m.tick, bones, torso_bend: 0.0, customs };
        frame.torso_bend = frame.unbent(TORSO, IDENTITY)[BEND];
        frame
    }

    /// `bone`, starting from how the game posed it (`PlayerAnimBone` units: y up, from its rest).
    pub fn bone(&self, bone: usize, vanilla: Transform) -> Transform {
        let mut out = self.unbent(bone, vanilla);
        if self.carries(bone) {
            let mut m = Matrix::translation([0.0, 18.0, 0.0]);
            m.turn(0, self.torso_bend);
            m.translate([0.0, -18.0, 0.0]);
            m.apply(&mut out, PIVOTS[bone]);
        }
        out
    }

    /// Whether a bent torso takes `bone` with it.
    fn carries(&self, bone: usize) -> bool {
        self.anim.bend_others && self.torso_bend.abs() > 0.001 && TOP.contains(&bone)
    }

    /// The emote's own bone `i`: how it moves and the player's bone it is drawn on.
    pub fn custom(&self, i: usize) -> Option<(Transform, Option<usize>)> {
        self.customs.get(i).map(|c| (c.v, c.base))
    }

    pub fn pivot(&self, custom: usize) -> [f32; 3] {
        self.customs[custom].pivot
    }

    /// [`bone`](Self::bone), not carried by a bent torso.
    pub fn unbent(&self, bone: usize, vanilla: Transform) -> Transform {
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
        self.bones[bone].active || self.bones[bone].on != 0 || self.carries(bone)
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

/// The player's bone that the parents of an emote's own bone lead to (`findBaseParent`).
fn base_parent(anim: &Animation, name: &str) -> Option<usize> {
    let mut at = name;
    // Parents that loop lead nowhere.
    for _ in 0..=anim.customs.len() {
        let (_, parent) = anim.parents.iter().find(|(c, _)| c == at)?;
        if !anim.customs.iter().any(|(n, _)| n == parent) {
            return BONES.iter().position(|b| b == parent);
        }
        at = parent;
    }
    None
}

/// The bones of a player and then the emote's own, by one index, as they take their parents' poses
/// (`applyCustomPivotPoints`).
struct Tree<'t, 'a> {
    anim: &'a Animation,
    bones: &'t mut [Posed; BONES.len()],
    customs: &'t mut [Own<'a>],
    done: Vec<bool>,
}

impl<'a> Tree<'_, 'a> {
    fn parent(&self, i: usize) -> Option<usize> {
        let name = if i < BONES.len() { BONES[i] } else { self.customs[i - BONES.len()].name };
        let (_, parent) = self.anim.parents.iter().find(|(c, _)| c == name)?;
        match self.customs.iter().position(|c| c.name == parent) {
            Some(c) => Some(BONES.len() + c),
            None => BONES.iter().position(|b| b == parent),
        }
    }

    /// Turns bone `i` with the bone it hangs on, that one first.
    fn pose(&mut self, i: usize) {
        if std::mem::replace(&mut self.done[i], true) {
            return;
        }
        let Some(parent) = self.parent(i) else { return };
        self.pose(parent);
        // A drawn parent leaves its base out.
        match parent.checked_sub(BONES.len()).and_then(|c| self.customs[c].base) {
            Some(base) => {
                self.pose(base);
                self.turn(i, &[base, parent]);
            }
            None => self.turn(i, &[parent]),
        }
    }

    /// Turns the emote's own bone `custom` with those of its parents that are the emote's too: the
    /// player's bone above them turns it when it is drawn.
    fn pose_drawn(&mut self, custom: usize) {
        let i = BONES.len() + custom;
        if std::mem::replace(&mut self.done[i], true) {
            return;
        }
        let mut parents = Vec::new();
        let mut at = i;
        while let Some(p) = self.parent(at).filter(|p| *p >= BONES.len()) {
            parents.push(p);
            if self.customs[p - BONES.len()].base.is_some() {
                self.pose_drawn(p - BONES.len());
                break;
            }
            at = p;
        }
        if !parents.is_empty() {
            parents.reverse();
            self.turn(i, &parents);
        }
    }

    fn turn(&mut self, i: usize, parents: &[usize]) {
        let mut m = Matrix::translation([0.0; 3]);
        for p in parents {
            let (v, pivot) = match p.checked_sub(BONES.len()) {
                None => (self.bones[*p].v, PIVOTS[*p]),
                Some(c) => (self.customs[c].v, self.customs[c].pivot),
            };
            m.translate([pivot[0], pivot[1], -pivot[2]]);
            m.pose(&v);
            m.scale([v[SCALE], v[SCALE + 1], v[SCALE + 2]]);
            m.translate([-pivot[0], -pivot[1], pivot[2]]);
        }
        if i < BONES.len() {
            self.bones[i].active = true;
            m.apply(&mut self.bones[i].v, PIVOTS[i]);
        } else {
            let c = &mut self.customs[i - BONES.len()];
            m.apply(&mut c.v, c.pivot);
        }
    }
}

/// A 3 by 3 turn and scale, by column, and a move.
#[derive(Clone, Copy, Debug)]
pub struct Matrix {
    pub c: [[f32; 3]; 3],
    pub t: [f32; 3],
}

impl Matrix {
    pub fn translation(t: [f32; 3]) -> Self {
        Self { c: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t }
    }
    pub fn translate(&mut self, v: [f32; 3]) {
        for row in 0..3 {
            self.t[row] += (0..3).map(|col| self.c[col][row] * v[col]).sum::<f32>();
        }
    }
    pub fn turn(&mut self, axis: usize, angle: f32) {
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
    pub fn scale(&mut self, v: [f32; 3]) {
        for col in 0..3 {
            self.c[col].iter_mut().for_each(|x| *x *= v[col]);
        }
    }
    pub fn at(&self, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|row| self.t[row] + (0..3).map(|col| self.c[col][row] * v[col]).sum::<f32>())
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
        let mut c = self.c;
        for (axis, col) in c.iter_mut().enumerate() {
            let length = col[0].hypot(col[1]).hypot(col[2]);
            bone[SCALE + axis] *= length;
            // Columns of a scaled parent's matrix are not unit basis vectors. Extract angles
            // from their directions; otherwise enlarging a parent changes its child's rotation.
            if length > 0.0 && length.is_finite() {
                for value in col { *value /= length; }
            }
        }
        // A single collapsed scale axis still leaves two visible basis vectors. Restore
        // its direction for angle extraction without changing its actual zero scale.
        let mut missing = c.iter().enumerate().filter_map(|(i, v)| (*v == [0.0; 3]).then_some(i));
        if let (Some(i), None) = (missing.next(), missing.next()) {
            let (a, b) = (c[(i+1)%3], c[(i+2)%3]);
            c[i] = [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]];
        }
        // A reflected parent has an improper rotation matrix. Preserve its handedness in
        // the scale (on X) instead of interpreting the reflection as an extra half-turn.
        let cross = [
            c[1][1] * c[2][2] - c[1][2] * c[2][1],
            c[1][2] * c[2][0] - c[1][0] * c[2][2],
            c[1][0] * c[2][1] - c[1][1] * c[2][0],
        ];
        if c[0].iter().zip(cross).map(|(a, b)| a * b).sum::<f32>() < 0.0 {
            c[0] = c[0].map(|v| -v);
            bone[SCALE] = -bone[SCALE];
        }
        bone[ROT] = c[1][2].atan2(c[2][2]);
        bone[ROT + 1] = (-c[0][2]).atan2(c[0][0].hypot(c[0][1]));
        bone[ROT + 2] = c[0][1].atan2(c[0][0]);
    }
}

/// The same animation in fewer keyframes, no value further than `by` from where it was (radians for
/// turns, model pixels for moves). A client may only send so much in one packet.
pub fn simplified(anim: &Animation, by: f32) -> Animation {
    let mut out = anim.clone();
    // Per send attempt, at most this many samples across all channels. Large animations can
    // still play locally rather than allocating an enormous vector on Minecraft's main thread.
    let mut left = 65_536usize;
    for (_, bone) in &mut out.bones {
        for (i, channel) in bone.iter_mut().enumerate() {
            let by = if (POS..super::SCALE).contains(&i) { by * 8.0 } else { by };
            if let Some(fewer) = refit(anim, channel, i < POS || i == BEND, by, &mut left) {
                *channel = fewer;
            }
        }
    }
    out
}

fn refit(anim: &Animation, c: &Channel, turns: bool, by: f32, budget: &mut usize) -> Option<Channel> {
    let n = c.frames.len();
    let plain = |f: &super::Keyframe| {
        matches!(f.end, Value::Num(_))
            && f.args.iter().flatten().all(|e| matches!(e, super::expr::Expr::Num(_)))
    };
    if n < 3 || n > 8192 || n > *budget || !c.frames.iter().all(plain) {
        return None;
    }
    // The first keyframe eases in and the last one out; a loop's seam eases into the one it returns to.
    let into = c.ends.partition_point(|end| *end <= anim.return_tick()).min(n - 1);
    // A last keyframe that only carries the seam's easing keeps it.
    let last = if has_end(anim) || !anim.ease_before { n - 2 } else { n - 1 };
    if into + 1 >= last {
        return None;
    }
    // Do not smear step/constant jumps (or same-tick changes) into a smooth segment.
    // The prefix and suffix below stay byte-identical; unchanged-value steps are safe.
    if c.frames[into+1..=last].iter().any(|f|
        (f.length == 0.0 || matches!(f.easing, easing::CONSTANT | easing::STEP)) && f.start != f.end
    ) { return None; }
    let (from, to) = (c.ends[into], c.ends[last]);
    // Up to 8192 samples per channel, including its original keyframes; reject times that
    // cannot represent each whole tick as an f32. Never cast a huge duration into a tick range.
    if !from.is_finite() || !to.is_finite() || from < 0.0 || to <= from || to >= 16_777_216.0 {
        return None;
    }
    let whole = (to.floor() - from.ceil() + 1.0).max(0.0) as usize;
    let cost = whole.checked_add(last - into + 1)?;
    if cost > 8192 || cost > *budget { return None; }
    *budget -= cost;
    let mut times: Vec<f32> = (from.ceil() as u32..=to as u32).map(|t| t as f32).collect();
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
        let b = fitted_end(&points, a, by);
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

// Every intermediate sample constrains the slope a segment from `a` may have.
// Maintain the intersection of those intervals in one forward scan, rather than
// rescanning the whole segment for every candidate endpoint (quadratic on long clips).
fn fitted_end(points: &[(f32, f32)], a: usize, by: f32) -> usize {
    let (time, value) = (f64::from(points[a].0), f64::from(points[a].1));
    let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut b = a + 1;
    for (i, p) in points.iter().enumerate().skip(a + 1) {
        let dt = f64::from(p.0) - time;
        let dv = f64::from(p.1) - value;
        let slope = dv / dt;
        if i > a + 1 && (!slope.is_finite() || slope < low || slope > high) { break; }
        b = i;
        low = low.max((dv - f64::from(by)) / dt);
        high = high.min((dv + f64::from(by)) / dt);
    }
    b
}

#[cfg(test)]
mod visual_tests {
    use super::*;




    #[test]
    fn simplifier_preserves_discontinuous_step_channels() {
        let frames = (0..5).map(|i| super::super::Keyframe {
            length: 1.0, start: Value::Num(i as f32), end: Value::Num(i as f32 + 1.0),
            easing: easing::CONSTANT, args: Vec::new(),
        }).collect();
        let channel = Channel::new(frames);
        let anim = super::super::load::from_json(r#"{"animations":{"step":{"loop":true,"animation_length":1}}}"#, "step").unwrap().remove(0).anim;
        assert!(refit(&anim, &channel, false, 0.01, &mut 65536).is_none());
    }

    #[test]
    fn parent_reflections_preserve_the_childs_handedness() {
        for scale in [[-1.0, 1.0, 1.0], [1.0, -2.0, 3.0], [1.0, 2.0, -3.0], [-1.0, -2.0, 3.0], [0.0, 2.0, 3.0], [1.0, 0.0, 3.0], [1.0, 2.0, 0.0]] {
            let mut parent = Matrix::translation([0.0; 3]);
            for (axis, angle) in [(2, 0.4), (1, 0.3), (0, 0.2)] { parent.turn(axis, angle); }
            parent.scale(scale);
            let mut child = IDENTITY;
            parent.apply(&mut child, [0.0; 3]);
            let mut actual = Matrix::translation([0.0; 3]);
            actual.pose(&child);
            actual.scale([child[SCALE], child[SCALE+1], child[SCALE+2]]);
            for (have, want) in actual.c.iter().flatten().zip(parent.c.iter().flatten()) {
                assert!((have - want).abs() < 1e-5, "{scale:?}: {have} != {want}");
            }
        }
    }

    #[test]
    fn long_simplification_is_bounded_before_allocating_samples() {
        let frames = (0..5).map(|_| super::super::Keyframe {
            length: 1e9, start: Value::Num(1.0), end: Value::Num(1.0),
            easing: easing::LINEAR, args: Vec::new(),
        }).collect();
        let mut anim = (*super::super::load::from_json(
            r#"{"animations":{"long":{"loop":true,"animation_length":1}}}"#, "long"
        ).unwrap()[0].anim).clone();
        anim.length = 5e9;
        let channel = Channel::new(frames);
        let mut budget = 65_536;
        assert!(refit(&anim, &channel, false, 0.01, &mut budget).is_none());
        assert_eq!(budget, 65_536);
        let points: Vec<_> = (0..8192).map(|i| (i as f32, i as f32 / 8.0)).collect();
        assert_eq!(fitted_end(&points, 0, 0.01), points.len()-1);
    }

    #[test]
    fn slope_fit_never_exceeds_the_sample_tolerance() {
        let points: Vec<_> = (0..1000).map(|i| (i as f32, (i as f32/25.0).sin())).collect();
        let mut a = 0;
        while a+1 < points.len() {
            let b = fitted_end(&points, a, 0.01);
            let first = points[a]; let last = points[b];
            for p in &points[a..=b] {
                let predicted = lerp(first.1, last.1, (p.0-first.0)/(last.0-first.0));
                assert!((predicted-p.1).abs() <= 0.010001);
            }
            a = b;
        }
    }

    #[test]
    fn torso_and_carried_limbs_fade_together() {
        let mut bone = super::super::Bone::default();
        let keyframe = |length| super::super::Keyframe {
            length,
            start: Value::Num(std::f32::consts::FRAC_PI_2),
            end: Value::Num(std::f32::consts::FRAC_PI_2),
            easing: easing::LINEAR,
            args: Vec::new(),
        };
        bone[BEND] = Channel::new(vec![keyframe(10.0), keyframe(13.0)]);
        let anim = Animation {
            id: 1, length: 23.0, loops: Loop::Once, player_animator: true,
            bend_others: true, ease_before: true, begin: Some(10.0), end: Some(20.0),
            bones: vec![("torso".into(), bone)], sounds: Vec::new(),
            particles: Vec::new(), instructions: Vec::new(), customs: Vec::new(), parents: Vec::new(),
        };
        for tick in [0.0, 5.0, 10.0, 20.0, 22.0, 23.0] {
            let frame = Frame::new(&anim, Moment { tick, looped: false });
            let bend = frame.bone(TORSO, IDENTITY)[BEND];
            let head = frame.bone(HEAD, IDENTITY)[ROT];
            assert!((bend - head).abs() < 1e-4, "tick {tick}: torso bend {bend}, head rotation {head}");
            if tick == 0.0 || tick == 23.0 { assert!(head.abs() < 1e-4); }
        }
    }

    #[test]
    fn holding_the_last_pose_does_not_blend_back_to_the_start() {
        let json = r#"{
            "animations": {
                "animation.hold": {
                    "loop": "hold_on_last_frame",
                    "animation_length": 5,
                    "bones": { "head": { "rotation": {"0":[0,0,0], "2":[90,0,0]} } }
                }
            }
        }"#;
        let parsed = super::super::load::from_json(json, "hold").unwrap().remove(0);
        let mut anim = (*parsed.anim).clone();
        anim.player_animator = true;
        assert_eq!(anim.loops, Loop::Hold);
        for tick in [40.0, 60.0, 100.0, 120.0] {
            let frame = Frame::new(&anim, moment(&anim, tick).unwrap());
            assert!((frame.bone(HEAD, IDENTITY)[ROT] - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        }
    }
    #[test]
    fn scaling_a_parent_does_not_change_a_childs_rotation() {
        let mut rotated = Matrix::translation([0.0; 3]);
        let expected = [0.3, std::f32::consts::FRAC_PI_6, -0.2];
        for axis in [2, 1, 0] {
            rotated.turn(axis, expected[axis]);
        }
        for scale in [[1.0; 3], [2.0; 3], [3.0, 0.5, 2.0]] {
            let mut m = rotated;
            m.scale(scale);
            let mut child = IDENTITY;
            m.apply(&mut child, [0.0; 3]);
            for axis in 0..3 {
                assert!((child[ROT + axis] - expected[axis]).abs() < 1e-5);
                assert!((child[SCALE + axis] - scale[axis]).abs() < 1e-5);
            }
        }
    }
}
