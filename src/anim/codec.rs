//! `AnimationBinary`, versions 1 to 7: an animation as Emotecraft 3 and later send it. Version 6 packed it
//! tighter, and version 7 added the models of an emote's own bones.

use super::{Animation, BEND, Bone, CHANNELS, Channel, Custom, Keyframe, Loop, POS, ROT, SCALE, Value, easing, expr};
use crate::wire::{Reader, Res, Writer, bad};
use expr::Expr;

pub const VERSION: u8 = 7;

const PLAY_AGAIN: i32 = 1;
const HOLD: i32 = 2;
const PLAYER_ANIMATOR: i32 = 4;
const APPLY_BEND: i32 = 8;
const EASE_BEFORE: i32 = 16;
const HAS_BEGIN: i32 = 32;
const HAS_END: i32 = 64;

const IS_CONSTANT: i32 = 1;
const HAS_ARGS: i32 = 2;
const LENGTH_ZERO: i32 = 4;
const LENGTH_ONE: i32 = 8;

pub fn read(r: &mut Reader<'_>, version: u8) -> Res<Animation> {
    if version == 0 {
        return bad("there is no animation format 0");
    }
    if version < 6 {
        return read_old(r, version);
    }
    let flags = r.varint()?;
    let on = |f: i32| flags & f != 0;
    let length = r.f32()?;
    let loops = match (on(PLAY_AGAIN), on(HOLD)) {
        (false, _) => Loop::Once,
        (true, true) => Loop::Hold,
        (true, false) => Loop::Return(r.f32()?),
    };
    let begin = on(HAS_BEGIN).then(|| r.f32()).transpose()?;
    let end = on(HAS_END).then(|| r.f32()).transpose()?;
    let id = r.uuid()?;
    let player_animator = on(PLAYER_ANIMATOR);
    let bones = list(r, |r| Ok((r.string()?, read_bone(r, player_animator)?)))?;
    let anim = Animation {
        id,
        length,
        loops,
        player_animator,
        bend_others: on(APPLY_BEND),
        ease_before: on(EASE_BEFORE),
        begin,
        end,
        bones,
        ..EMPTY
    };
    read_rest(r, version, anim)
}

const EMPTY: Animation = Animation {
    id: 0,
    length: 0.0,
    loops: Loop::Once,
    player_animator: false,
    bend_others: false,
    ease_before: true,
    begin: None,
    end: None,
    bones: Vec::new(),
    sounds: Vec::new(),
    particles: Vec::new(),
    instructions: Vec::new(),
    customs: Vec::new(),
    parents: Vec::new(),
};

/// Versions 1 to 5.
fn read_old(r: &mut Reader<'_>, version: u8) -> Res<Animation> {
    let length = r.f32()?;
    let loops = match r.bool()? {
        false => Loop::Once,
        true if r.bool()? => Loop::Hold,
        true => Loop::Return(r.f32()?),
    };
    let player_animator = r.bool()?;
    let mut time = || Res::Ok(Some(r.f32()?).filter(|t| !t.is_nan()));
    let (begin, end) = (time()?, time()?);
    let (bend_others, ease_before) = if version > 1 { (r.bool()?, r.bool()?) } else { (true, true) };
    let id = r.uuid()?;
    let bones = list(r, |r| {
        let name = r.string()?;
        let mut bone = Bone::default();
        for (i, channel) in bone.iter_mut().enumerate() {
            let rest = f32::from(u8::from((SCALE..BEND).contains(&i)));
            *channel = read_old_channel(r, player_animator.then_some(rest))?;
            if negated(&name, i, version) {
                *channel = negate(channel);
            }
        }
        Ok((name, bone))
    })?;
    let anim = Animation { id, length, loops, player_animator, bend_others, ease_before, begin, end, bones, ..EMPTY };
    read_rest(r, version, anim)
}

/// Whether a channel had the other sign: the body's before version 4, an item's y before version 5.
fn negated(bone: &str, channel: usize, version: u8) -> bool {
    match bone {
        "body" => version < 4 && matches!(channel, POS | ROT | 1),
        "right_item" | "left_item" => version < 5 && channel == POS + 1,
        _ => false,
    }
}

fn negate(c: &Channel) -> Channel {
    let turned = |v: &Value| match v {
        Value::Num(n) => Value::Num(-n),
        v => v.clone(),
    };
    let frames = c.frames.iter().map(|f| Keyframe { start: turned(&f.start), end: turned(&f.end), ..f.clone() });
    Channel::new(frames.collect())
}

fn read_old_channel(r: &mut Reader<'_>, rest: Option<f32>) -> Res<Channel> {
    let mut frames: Vec<Keyframe> = Vec::new();
    for _ in 0..r.count()? {
        let length = r.f32()?;
        if !length.is_finite() || length < 0.0 {
            return bad("a keyframe's length makes no sense");
        }
        let end = match expr::read_list(r, 0)?.as_slice() {
            [Expr::Num(n)] => Value::Num(*n),
            e => Value::Expr(e.into()),
        };
        let start = match (frames.last(), rest) {
            (Some(f), _) => f.end.clone(),
            (None, Some(rest)) => Value::Num(rest),
            (None, None) => end.clone(),
        };
        let easing = easing::known(r.u8()?);
        let args = list(r, |r| expr::read_list(r, 0))?;
        frames.push(Keyframe { length, start, end, easing, args });
    }
    Ok(Channel::new(frames))
}

/// What comes after the bones in every version, and whether all of it makes sense.
fn read_rest(r: &mut Reader<'_>, version: u8, mut anim: Animation) -> Res<Animation> {
    let sounds = list(r, |r| Ok((r.f32()?, r.string()?)))?;
    let particles = list(r, |r| Ok((r.f32()?, [r.string()?, r.string()?, r.string()?])))?;
    let instructions = list(r, |r| Ok((r.f32()?, r.string()?)))?;
    let customs = list(r, |r| Ok((r.string()?, read_custom(r, version)?)))?;
    let parents = list(r, |r| Ok((r.string()?, r.string()?)))?;
    let valid_time = |v: Option<f32>| v.is_none_or(|t| t.is_finite() && (0.0..=anim.length).contains(&t));
    let back = if let Loop::Return(t) = anim.loops { t } else { 0.0 };
    if !anim.length.is_finite()
        || anim.length < 0.0
        || !valid_time(anim.begin)
        || !valid_time(anim.end)
        || anim.begin.zip(anim.end).is_some_and(|(b, e)| b > e)
        || !(0.0..=anim.length).contains(&back)
        || anim.bones.iter().flat_map(|(_, b)| b).any(|c| !c.last_time().is_finite())
    {
        return bad("the animation's times make no sense");
    }
    anim.sounds = sounds;
    anim.particles = particles;
    anim.instructions = instructions;
    anim.customs = customs;
    anim.parents = parents;
    Ok(anim)
}

fn list<T>(r: &mut Reader<'_>, mut item: impl FnMut(&mut Reader<'_>) -> Res<T>) -> Res<Vec<T>> {
    let n = r.count()?;
    (0..n).map(|_| item(r)).collect()
}

fn read_bone(r: &mut Reader<'_>, from_rest: bool) -> Res<Bone> {
    let present = r.varint()?;
    let mut bone = Bone::default();
    for (i, channel) in bone.iter_mut().enumerate() {
        if present & (1 << i) != 0 {
            let rest = f32::from(u8::from((SCALE..BEND).contains(&i)));
            *channel = read_channel(r, from_rest.then_some(rest))?;
        }
    }
    Ok(bone)
}

/// The start of a channel's first keyframe is its rest value (`rest`), or its own end without one.
fn read_channel(r: &mut Reader<'_>, rest: Option<f32>) -> Res<Channel> {
    let n = r.count()?;
    let mut frames: Vec<Keyframe> = Vec::with_capacity(n);
    for i in 0..n {
        let packed = r.varint()?;
        let on = |f: i32| packed & f != 0;
        let end = if on(IS_CONSTANT) {
            Value::Num(r.f32()?)
        } else {
            Value::Expr(expr::read_list(r, 0)?.into())
        };
        let length = if on(LENGTH_ZERO) {
            0.0
        } else if on(LENGTH_ONE) {
            1.0
        } else {
            r.f32()?
        };
        if !length.is_finite() || length < 0.0 {
            return bad("a keyframe's length makes no sense");
        }
        let args = if on(HAS_ARGS) {
            list(r, |r| expr::read_list(r, 0))?
        } else if rest.is_some() && i > 0 {
            vec![Vec::new()]
        } else {
            Vec::new()
        };
        let start = match (frames.last(), rest) {
            (Some(f), _) => f.end.clone(),
            (None, Some(rest)) => Value::Num(rest),
            (None, None) => end.clone(),
        };
        let easing = easing::known(((packed as u32) >> 4) as u8);
        frames.push(Keyframe { length, start, end, easing, args });
    }
    Ok(Channel::new(frames))
}

fn read_custom(r: &mut Reader<'_>, version: u8) -> Res<Custom> {
    let pivot = [r.f32()?, r.f32()?, r.f32()?];
    let mut w = Writer::default();
    if version >= 7 {
        let flags = copy_varint(r, &mut w)?;
        if flags & 1 != 0 {
            copy_counted(r, &mut w)?;
        }
        if flags & 4 != 0 {
            let n = r.count()?;
            w.varint(n as i32);
            for _ in 0..n {
                copy_element(r, &mut w)?;
            }
        }
        if flags & 8 != 0 {
            copy_counted(r, &mut w)?;
        }
    } else {
        w.varint(0);
    }
    Ok(Custom { pivot, model: w.0 })
}

fn copy_varint(r: &mut Reader<'_>, w: &mut Writer) -> Res<i32> {
    let v = r.varint()?;
    w.varint(v);
    Ok(v)
}

fn copy_counted(r: &mut Reader<'_>, w: &mut Writer) -> Res<()> {
    let n = r.count()?;
    w.varint(n as i32);
    w.bytes(r.bytes(n)?);
    Ok(())
}

/// A block model element of a custom bone (`CustomModelUtils.readBlockElement`), copied as it is.
fn copy_element(r: &mut Reader<'_>, w: &mut Writer) -> Res<()> {
    let floats = |r: &mut Reader<'_>, w: &mut Writer, n: usize| {
        w.bytes(r.bytes(4 * n)?);
        Res::Ok(())
    };
    let flags = copy_varint(r, w)?;
    for bit in [1, 2] {
        if flags & bit != 0 {
            floats(r, w, 3)?;
        }
    }
    if flags & 8 != 0 {
        copy_varint(r, w)?;
    }
    let faces = copy_varint(r, w)?;
    for _ in 0..(faces & 0x3F).count_ones() {
        let face = copy_varint(r, w)?;
        if face & 1 != 0 {
            copy_counted(r, w)?;
        }
        if face & 4 != 0 {
            copy_varint(r, w)?;
        }
        if face & 2 != 0 {
            floats(r, w, 4)?;
        }
        if face & 64 != 0 {
            copy_varint(r, w)?;
        }
    }
    if flags & 4 != 0 {
        floats(r, w, 3)?;
        if copy_varint(r, w)? & 1 != 0 {
            floats(r, w, 3)?;
        } else {
            copy_varint(r, w)?;
            floats(r, w, 1)?;
        }
    }
    Ok(())
}

/// Versions 1 to 5.
fn write_old(w: &mut Writer, a: &Animation, version: u8) {
    let time = |t: Option<f32>| t.unwrap_or(f32::NAN);
    w.f32(a.length);
    w.bool(a.repeats());
    if a.repeats() {
        w.bool(a.loops == Loop::Hold);
    }
    if let Loop::Return(t) = a.loops {
        w.f32(t);
    }
    w.bool(a.player_animator);
    w.f32(time(a.begin));
    w.f32(time(a.end));
    if version > 1 {
        // A client that old crashes on a torso bend that moves the other bones.
        let safe = version >= 3 || a.bone("torso").is_none_or(|t| t[BEND].is_empty());
        w.bool(a.bend_others && safe);
        w.bool(a.ease_before);
    }
    w.uuid(a.id);
    w.varint(a.bones.len() as i32);
    for (name, bone) in &a.bones {
        w.string(name);
        for (i, channel) in bone.iter().enumerate() {
            let sign = if negated(name, i, version) { -1.0 } else { 1.0 };
            w.varint(channel.frames.len() as i32);
            for f in &channel.frames {
                w.f32(f.length);
                match &f.end {
                    Value::Num(n) => expr::write_list(w, &[Expr::Num(n * sign)]),
                    Value::Expr(e) => expr::write_list(w, e),
                }
                w.u8(f.easing);
                w.varint(f.args.len() as i32);
                f.args.iter().for_each(|a| expr::write_list(w, a));
            }
        }
    }
}

/// Writes it as `version`, of the ones up to [`VERSION`].
pub fn write(w: &mut Writer, a: &Animation, version: u8) {
    if version < 6 {
        write_old(w, a, version);
    } else {
        write_packed(w, a);
    }
    write_rest(w, a, version);
}

fn write_packed(w: &mut Writer, a: &Animation) {
    let flag = |on: bool, f: i32| if on { f } else { 0 };
    w.varint(
        flag(a.repeats(), PLAY_AGAIN)
            | flag(a.loops == Loop::Hold, HOLD)
            | flag(a.player_animator, PLAYER_ANIMATOR)
            | flag(a.bend_others, APPLY_BEND)
            | flag(a.ease_before, EASE_BEFORE)
            | flag(a.begin.is_some(), HAS_BEGIN)
            | flag(a.end.is_some(), HAS_END),
    );
    w.f32(a.length);
    if let Loop::Return(t) = a.loops {
        w.f32(t);
    }
    a.begin.into_iter().chain(a.end).for_each(|t| w.f32(t));
    w.uuid(a.id);
    w.varint(a.bones.len() as i32);
    for (name, bone) in &a.bones {
        w.string(name);
        w.varint((0..CHANNELS).map(|i| flag(!bone[i].is_empty(), 1 << i)).sum());
        for channel in bone.iter().filter(|c| !c.is_empty()) {
            write_channel(w, channel);
        }
    }
}

fn write_rest(w: &mut Writer, a: &Animation, version: u8) {
    w.varint(a.sounds.len() as i32);
    for (at, sound) in &a.sounds {
        w.f32(*at);
        w.string(sound);
    }
    w.varint(a.particles.len() as i32);
    for (at, texts) in &a.particles {
        w.f32(*at);
        texts.iter().for_each(|t| w.string(t));
    }
    w.varint(a.instructions.len() as i32);
    for (at, text) in &a.instructions {
        w.f32(*at);
        w.string(text);
    }
    w.varint(a.customs.len() as i32);
    for (name, custom) in &a.customs {
        w.string(name);
        custom.pivot.iter().for_each(|v| w.f32(*v));
        if version >= 7 {
            w.bytes(&custom.model);
        }
    }
    w.varint(a.parents.len() as i32);
    for (child, parent) in &a.parents {
        w.string(child);
        w.string(parent);
    }
}

fn write_channel(w: &mut Writer, channel: &Channel) {
    w.varint(channel.frames.len() as i32);
    for f in &channel.frames {
        let has_args = f.args.iter().any(|a: &Vec<Expr>| !a.is_empty());
        let mut packed = i32::from(f.easing) << 4;
        if matches!(f.end, Value::Num(_)) {
            packed |= IS_CONSTANT;
        }
        if has_args {
            packed |= HAS_ARGS;
        }
        if f.length == 0.0 {
            packed |= LENGTH_ZERO;
        } else if f.length == 1.0 {
            packed |= LENGTH_ONE;
        }
        w.varint(packed);
        match &f.end {
            Value::Num(n) => w.f32(*n),
            Value::Expr(e) => expr::write_list(w, e),
        }
        if packed & (LENGTH_ZERO | LENGTH_ONE) == 0 {
            w.f32(f.length);
        }
        if has_args {
            w.varint(f.args.len() as i32);
            f.args.iter().for_each(|a| expr::write_list(w, a));
        }
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    #[test]
    fn malformed_wire_animation_times_are_rejected() {
        for (length, begin, end) in [(-1.0, None, None), (10.0, Some(-1.0), None),
            (10.0, Some(9.0), Some(2.0)), (10.0, None, Some(11.0))] {
            let anim = Animation { length, begin, end, ..EMPTY };
            let mut w = Writer::default();
            write(&mut w, &anim, VERSION);
            assert!(read(&mut Reader::new(&w.0), VERSION).is_err());
        }
    }
}
