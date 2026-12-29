//! `LegacyAnimationBinary` versions 1 to 4: an animation as Emotecraft sent it before it moved to
//! PlayerAnimationLibrary's own format. It holds whole ticks and numbers only.

use super::load::{rest_of, shift_easings};
use super::{Animation, BEND, Bone, CHANNELS, Channel, Keyframe, Loop, POS, ROT, SCALE, Value, bone_name, easing};
use crate::wire::{Reader, Res, Writer, bad};
use super::expr::{self, Expr};
use std::borrow::Cow;

pub const VERSION: u8 = 4;

/// The bones version 1 has, with nothing to name them.
const FIXED: [&str; 6] = ["head", "body", "right_arm", "left_arm", "right_leg", "left_leg"];

fn is_item(bone: &str) -> bool {
    matches!(bone, "left_item" | "right_item")
}

fn bends(bone: &str) -> bool {
    bone != "head" && !is_item(bone)
}

/// The channels of a bone in the order they come, with where each rests and what one of theirs is in ours.
/// `None` is the bend's axis, which nothing uses any more.
fn channels(bone: &str, version: u8) -> impl Iterator<Item = Option<(usize, f32, f32)>> {
    let (item, cape, body) = (is_item(bone), bone == "cape", bone == "body");
    let rest = if body { [0.0; 3] } else { rest_of(bone) };
    let bends = bends(bone);
    let sign = |negated: bool| if negated { -1.0 } else { 1.0 };
    // The body moves in blocks here.
    let unit = if body { 16.0 } else { 1.0 };
    let moves = [
        Some((POS, rest[0], unit * sign(item || cape || body))),
        Some((POS + 1, rest[1], unit * sign(!body))),
        Some((POS + 2, rest[2], unit * sign(cape))),
        Some((ROT, 0.0, sign(item || cape || body))),
        Some((ROT + 1, 0.0, sign(item || body))),
        Some((ROT + 2, 0.0, sign(item || cape))),
    ];
    let bend = [None, Some((BEND, 0.0, 1.0))];
    let scale = [0, 1, 2].map(|i| Some((SCALE + i, 0.0, 1.0)));
    moves
        .into_iter()
        .chain(bend.into_iter().filter(move |_| bends))
        .chain(scale.into_iter().filter(move |_| version >= 3))
}

/// An item's y and z are the other way round in this format.
fn swap_item(bone: &str, channel: usize) -> usize {
    match channel {
        _ if !is_item(bone) => channel,
        4 => 5,
        5 => 4,
        1 => 2,
        2 => 1,
        c => c,
    }
}

pub fn read(r: &mut Reader<'_>, version: u8) -> Res<Animation> {
    if !(1..=VERSION).contains(&version) {
        return bad(format!("there is no old animation format {version}"));
    }
    let begin = r.i32()?;
    let end = r.i32()?.max(begin.saturating_add(1));
    if end <= 0 {
        return bad("endTick must be bigger than 0");
    }
    let stop = r.i32()?;
    let repeats = r.bool()?;
    let back = r.i32()?.saturating_sub(1).max(0);
    if repeats && back > end {
        return bad("returnTick must be smaller than endTick");
    }
    let (loops, length) = if repeats {
        (Loop::Return(back as f32), end)
    } else {
        (Loop::Once, if stop <= end { end.saturating_add(3) } else { stop })
    };
    let ease_before = r.bool()?;
    r.bool()?;
    let size = r.u8()?;
    if !(1..128).contains(&size) {
        return bad("the size of a keyframe must be greater than 0");
    }
    let mut bones: Vec<(String, [Vec<Keyframe>; CHANNELS])> = Vec::new();
    let form = Form { version, size: usize::from(size), ease_before };
    if version >= 2 {
        for _ in 0..r.int_count()? {
            let name = bone_name(&r.int_string()?);
            let bone = form.bone(r, &name)?;
            bones.retain(|(n, _)| *n != name);
            bones.push((name, bone));
        }
    } else {
        for name in FIXED {
            bones.push((name.to_owned(), form.bone(r, name)?));
        }
    }
    // The body's bend is the torso's.
    let mut bend_others = false;
    if let Some((_, body)) = bones.iter_mut().find(|(n, b)| n == "body" && !b[BEND].is_empty()) {
        let bend = std::mem::take(&mut body[BEND]);
        bend_others = true;
        match bones.iter_mut().find(|(n, _)| n == "torso") {
            Some((_, torso)) => torso[BEND].extend(bend),
            None => {
                let mut torso: [Vec<Keyframe>; CHANNELS] = Default::default();
                torso[BEND] = bend;
                bones.push(("torso".into(), torso));
            }
        }
    }
    bones.retain(|(_, b)| b.iter().any(|c| !c.is_empty()));
    Ok(Animation {
        id: r.uuid()?,
        length: length as f32,
        loops,
        player_animator: true,
        bend_others,
        ease_before,
        begin: Some(begin as f32),
        end: Some(end as f32),
        bones: bones.into_iter().map(|(name, b)| (name, b.map(Channel::new))).collect(),
        sounds: Vec::new(),
        particles: Vec::new(),
        instructions: Vec::new(),
        customs: Vec::new(),
        parents: Vec::new(),
    })
}

struct Form {
    version: u8,
    size: usize,
    ease_before: bool,
}

impl Form {
    fn bone(&self, r: &mut Reader<'_>, name: &str) -> Res<[Vec<Keyframe>; CHANNELS]> {
        let mut bone: [Vec<Keyframe>; CHANNELS] = Default::default();
        for channel in channels(name, self.version) {
            let (to, rest, unit) = channel.unwrap_or((BEND, 0.0, 1.0));
            let first = f32::from(u8::from((SCALE..BEND).contains(&to)));
            let mut frames = self.frames(r, rest, unit, first)?;
            if channel.is_some() {
                if !self.ease_before {
                    shift_easings(&mut frames);
                }
                bone[swap_item(name, to)] = frames;
            }
        }
        Ok(bone)
    }

    fn frames(&self, r: &mut Reader<'_>, rest: f32, unit: f32, first: f32) -> Res<Vec<Keyframe>> {
        let on = self.version < 2 || r.bool()?;
        let n = usize::try_from(r.i32()?).unwrap_or(0);
        if n > r.left() / self.size {
            return bad(format!("{n} keyframes are more than the bytes left hold"));
        }
        if !on {
            r.bytes(n * self.size)?;
            return Ok(Vec::new());
        }
        let mut frames: Vec<Keyframe> = Vec::with_capacity(n + 1);
        let mut last = 0i32;
        for _ in 0..n {
            let mut f = Reader::new(r.bytes(self.size)?);
            let tick = f.i32()?;
            let value = (f.f32()? - rest) * unit;
            let easing = easing::known(f.u8()?);
            let arg = if self.version >= 4 { Some(f.f32()?).filter(|a| !a.is_nan()) } else { None };
            let end = Value::Num(value);
            frames.push(Keyframe {
                length: (tick as f32 - last as f32).max(0.0),
                start: match frames.last() {
                    Some(f) => f.end.clone(),
                    None if self.ease_before => end.clone(),
                    None => Value::Num(first),
                },
                end,
                easing,
                args: vec![arg.map(Expr::Num).into_iter().collect()],
            });
            last = tick.max(last);
        }
        Ok(frames)
    }
}

/// `UniversalAnimLoader.restorePlayerBoneName`: `right_arm` as this format names it, `rightArm`.
fn old_name(name: &str) -> String {
    let mut out = String::new();
    let mut chars = name.chars().flat_map(char::to_lowercase).peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(_) if c == '_' => out.extend(chars.next().into_iter().flat_map(char::to_uppercase)),
            _ => out.push(c),
        }
    }
    out
}

/// The bones as this format has them: a torso bend that moves the other bones is the body's.
fn old_bones(a: &Animation) -> Vec<(&str, Cow<'_, Bone>)> {
    let mut bones: Vec<_> = a.bones.iter().map(|(n, b)| (n.as_str(), Cow::Borrowed(b))).collect();
    let bend = a.bone("torso").map(|t| &t[BEND]).filter(|b| a.bend_others && !b.is_empty());
    let Some(bend) = bend.cloned() else { return bones };
    match bones.iter_mut().find(|(n, _)| *n == "body") {
        Some((_, body)) => body.to_mut()[BEND] = bend,
        None => {
            let mut body = Bone::default();
            body[BEND] = bend;
            bones.push(("body", Cow::Owned(body)));
        }
    }
    if let Some((_, torso)) = bones.iter_mut().find(|(n, _)| *n == "torso") {
        torso.to_mut()[BEND] = Channel::default();
    }
    bones.retain(|(n, b)| *n != "torso" || b.iter().any(|c| !c.is_empty()));
    bones
}

/// Writes it as `version`, of the ones up to [`VERSION`].
pub fn write(w: &mut Writer, a: &Animation, version: u8) {
    // These two easings came later, and take more arguments than fit here.
    let spline = |e: u8| matches!(e, easing::BEZIER | easing::CATMULLROM);
    let new = a.bones.iter().flat_map(|(_, b)| b).flat_map(|c| &c.frames).any(|f| spline(f.easing));
    let plain = new.then(|| super::play::simplified(a, 0.002));
    let a = plain.as_ref().unwrap_or(a);
    let bones = old_bones(a);
    let end = a.end.unwrap_or(a.length) as i32;
    w.i32(a.begin.unwrap_or(0.0) as i32);
    w.i32(end);
    w.i32(a.length as i32);
    w.bool(a.repeats());
    w.i32(match a.loops {
        Loop::Hold => end,
        Loop::Return(back) => back as i32 + 1,
        Loop::Once => 1,
    });
    w.bool(a.ease_before);
    w.bool(false);
    w.u8(if version < 4 { 9 } else { 13 });
    if version >= 2 {
        w.i32(bones.len() as i32);
        for (name, bone) in &bones {
            w.int_string(&old_name(name));
            write_bone(w, name, bone, version, a.ease_before);
        }
    } else {
        let none = Bone::default();
        for name in FIXED {
            let bone = bones.iter().find(|(n, _)| *n == name).map_or(&none, |(_, b)| b.as_ref());
            write_bone(w, name, bone, version, a.ease_before);
        }
    }
    w.uuid(a.id);
}

fn write_bone(w: &mut Writer, name: &str, bone: &Bone, version: u8, ease_before: bool) {
    let none = Channel::default();
    for channel in channels(name, version) {
        let Some((from, rest, unit)) = channel else {
            write_frames(w, &none, (0.0, 1.0, false), version, ease_before);
            continue;
        };
        write_frames(w, &bone[swap_item(name, from)], (rest, unit, from < POS || from == BEND), version, ease_before);
    }
}

fn write_frames(
    w: &mut Writer,
    channel: &Channel,
    (rest, unit, turns): (f32, f32, bool),
    version: u8,
    ease_before: bool,
) {
    let frames = &channel.frames;
    // Without `ease_before` the last keyframe is only there to carry the easing of the one before.
    let n = if ease_before { frames.len() } else { frames.len().saturating_sub(1) };
    if version >= 2 {
        w.bool(!frames.is_empty());
        w.i32(n as i32);
    } else {
        w.i32(if frames.is_empty() { -1 } else { n as i32 });
    }
    let mut at = 0.0f32;
    for (i, f) in frames[..n].iter().enumerate() {
        at += f.length;
        let value = if turns { f.end.angle_at(0.0) } else { f.end.at(0.0) };
        let ease = if ease_before { f } else { &frames[i + 1] };
        w.i32(at.floor() as i32);
        w.f32(value / unit + rest);
        let late = matches!(ease.easing, easing::BEZIER | easing::CATMULLROM);
        w.u8(if late { easing::LINEAR } else { ease.easing });
        if version >= 4 {
            let arg = ease.args.first().filter(|a| !a.is_empty() && !late);
            w.f32(arg.map_or(f32::NAN, |a| expr::eval_list(a, 0.0)));
        }
    }
}
