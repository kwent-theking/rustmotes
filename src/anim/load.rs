//! Emote files: Emotecraft's own JSON (`PlayerAnimatorLoader`) and Bedrock or GeckoLib animations
//! (`AnimationLoader`).

use super::{
    Animation, BEND, Bone, CHANNELS, Channel, Custom, Emote, Keyframe, Loop, POS, ROT, SCALE, Value, bone_name,
    easing, expr,
};
use crate::json::Json;
use crate::wire::parse_uuid;
use expr::Expr;
use std::f32::consts::PI;
use std::sync::Arc;

/// Every emote a JSON file holds. `file` names one whose file gives it no name.
pub fn from_json(text: &str, file: &str) -> Result<Vec<Emote>, String> {
    let json = Json::parse(text)?;
    if let Some(all) = json.get("animations") {
        return all.entries().iter().map(|(key, a)| bedrock(&json, key, a)).collect();
    }
    if json.get("emote").is_none() {
        return Err("not an emote file".into());
    }
    emotecraft(&json, file).map(|e| vec![e])
}

/// A name or text of an emote: plain, or a text component written as JSON.
pub fn plain_text(json: Option<&Json>) -> String {
    match json {
        Some(Json::Str(s)) => {
            let looks = s.trim_start().starts_with(['{', '[', '"']);
            match looks.then(|| Json::parse(s).ok()).flatten() {
                Some(inner) => component_text(&inner),
                None => s.clone(),
            }
        }
        Some(j) => component_text(j),
        None => String::new(),
    }
}

fn component_text(j: &Json) -> String {
    match j {
        Json::Str(s) => s.clone(),
        Json::Arr(a) => a.iter().map(component_text).collect(),
        Json::Obj(_) => {
            let own = ["text", "fallback", "translate"]
                .iter()
                .find_map(|k| j.get(k).and_then(Json::str))
                .unwrap_or("");
            let extra: String = j.get("extra").map(component_text).unwrap_or_default();
            format!("{own}{extra}")
        }
        _ => String::new(),
    }
}

/// An id for an emote whose file has none, the same every time for the same animation.
fn made_id(a: &Animation) -> u128 {
    let mut w = crate::wire::Writer::default();
    super::codec::write(&mut w, a, super::codec::VERSION);
    // FNV-1a, 128 bits.
    w.0.iter().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |h: u128, b| {
        (h ^ u128::from(*b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
    })
}

fn finish(info: &Json, fallback: &str, mut anim: Animation) -> Emote {
    anim.id = match info.get("uuid").and_then(Json::str).and_then(parse_uuid) {
        Some(id) => id,
        None => made_id(&anim),
    };
    let name = plain_text(info.get("name"));
    Emote {
        name: if name.is_empty() { fallback.to_owned() } else { name },
        description: plain_text(info.get("description")),
        author: plain_text(info.get("author")),
        anim: Arc::new(anim),
        song: None,
    }
}

const PLAYER_ANIMATOR_VERSION: i32 = 3;

fn time(node: &Json, key: &str) -> Result<Option<f32>, String> {
    match node.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(v) => v.f32().filter(|t| t.is_finite() && *t >= 0.0).map(Some)
            .ok_or_else(|| format!("invalid animation time: {key}")),
    }
}

fn emotecraft(root: &Json, file: &str) -> Result<Emote, String> {
    let version = root.get("version").and_then(Json::num).unwrap_or(1.0) as i32;
    if version > PLAYER_ANIMATOR_VERSION {
        return Err(format!("the file is version {version}, newer than Rustmotes reads"));
    }
    let node = root.get("emote").expect("the caller looked");
    let num = |k: &str| time(node, k);
    let flag = |k: &str| node.get(k).and_then(Json::bool);
    let ease_before = flag("easeBeforeKeyframe").unwrap_or(false);
    let begin = num("beginTick")?;
    let mut length = begin.unwrap_or(0.0) + 1.0;
    let mut end = None;
    if let Some(t) = num("endTick")? {
        if begin.is_some_and(|b| t < b) { return Err("endTick is before beginTick".into()); }
        length = t.max(length);
        end = Some(length);
    }
    if !length.is_finite() || length <= 0.0 {
        return Err("endTick must be bigger than 0".into());
    }
    let mut loops = Loop::Once;
    if let (Some(true), Some(back)) = (flag("isLoop"), num("returnTick")?) {
        let back = (back.trunc() - 1.0).max(0.0);
        if back > length {
            return Err("returnTick must be smaller than endTick".into());
        }
        loops = Loop::Return(back);
    }
    if loops == Loop::Once {
        let stop = num("stopTick")?.unwrap_or(0.0);
        length = if stop <= length { length + 3.0 } else { stop };
    }
    let degrees = flag("degrees").unwrap_or(true);

    let mut moves: Vec<_> = node.get("moves").map(Json::items).unwrap_or(&[]).iter()
        .map(|m| Ok((time(m, "tick")?.ok_or("a move has no tick")?, m)))
        .collect::<Result<_, String>>()?;
    moves.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut bones: Vec<(String, [Vec<Keyframe>; CHANNELS])> = Vec::new();
    for (tick, m) in moves {
        if tick > length {
            continue;
        }
        let easing = easing::from_emote_name(m.get("easing").and_then(Json::str).unwrap_or("linear"));
        let turn = m.get("turn").and_then(Json::num).unwrap_or(0.0).trunc() as f32;
        for (key, part) in m.entries() {
            if matches!(key.as_str(), "tick" | "comment" | "easing" | "turn") {
                continue;
            }
            let mut name = bone_name(key);
            if version < 3 && name == "torso" {
                name = "body".into();
            }
            let i = bones.iter().position(|(n, _)| *n == name).unwrap_or_else(|| {
                bones.push((name.clone(), Default::default()));
                bones.len() - 1
            });
            add_part(&mut bones[i].1, &name, part, degrees, tick, easing, turn);
        }
    }
    // The body's bend is the torso's.
    if let Some(i) = bones.iter().position(|(n, b)| n == "body" && !b[BEND].is_empty()) {
        let bend = std::mem::take(&mut bones[i].1[BEND]);
        if bones[i].1.iter().all(Vec::is_empty) {
            bones.remove(i);
        }
        match bones.iter_mut().find(|(n, _)| n == "torso") {
            Some((_, torso)) => torso[BEND].extend(bend),
            None => {
                let mut torso: [Vec<Keyframe>; CHANNELS] = Default::default();
                torso[BEND] = bend;
                bones.push(("torso".into(), torso));
            }
        }
    }
    bones.sort_by(|a, b| a.0.cmp(&b.0));
    let bones = bones
        .into_iter()
        .map(|(name, mut bone)| {
            if !ease_before {
                bone.iter_mut().for_each(shift_easings);
            }
            if matches!(name.as_str(), "right_item" | "left_item") {
                bone.swap(POS + 1, POS + 2);
                bone.swap(ROT + 1, ROT + 2);
            }
            (name, bone.map(Channel::new))
        })
        .collect();
    let particles = match root.get("particleEffects").and_then(Json::str) {
        Some(p) => vec![(begin.unwrap_or(0.0), [p.to_owned(), "body".into(), String::new()])],
        None => Vec::new(),
    };
    let anim = Animation {
        id: 0,
        length,
        loops,
        player_animator: true,
        bend_others: version < 3,
        ease_before,
        begin,
        end,
        bones,
        sounds: Vec::new(),
        particles,
        instructions: Vec::new(),
        customs: Vec::new(),
        parents: Vec::new(),
    };
    Ok(finish(root, file, anim))
}

/// Where a part's x, y and z rest, which an emote file counts from.
pub(super) fn rest_of(bone: &str) -> [f32; 3] {
    match bone {
        "right_arm" => [-5.0, 2.0, 0.0],
        "left_arm" => [5.0, 2.0, 0.0],
        "left_leg" => [1.9, 12.0, 0.1],
        "right_leg" => [-1.9, 12.0, 0.1],
        _ => [0.0; 3],
    }
}

fn add_part(
    bone: &mut [Vec<Keyframe>; CHANNELS],
    name: &str,
    part: &Json,
    degrees: bool,
    tick: f32,
    easing: u8,
    turn: f32,
) {
    let item = matches!(name, "right_item" | "left_item");
    let cape = name == "cape";
    let body = name == "body";
    let rest = rest_of(name);
    let mut add = |channel: usize, key: &str, negate: bool| {
        let Some(mut v) = part.get(key).and_then(Json::f32) else {
            return;
        };
        let moved = (POS..SCALE).contains(&channel);
        if moved && !body {
            v -= rest[channel - POS];
        }
        if negate {
            v = -v;
        }
        if channel < POS {
            if degrees {
                v = v * PI / 180.0;
            }
            v += PI * 2.0 * turn;
        }
        if moved && body {
            v *= 16.0;
        }
        let frames = &mut bone[channel];
        let before: f32 = frames.iter().map(|f| f64::from(f.length)).sum::<f64>() as f32;
        let from = f32::from(u8::from((SCALE..BEND).contains(&channel)));
        frames.push(Keyframe {
            length: (tick - before).max(0.0),
            start: frames.last().map_or(Value::Num(from), |f| f.end.clone()),
            end: Value::Num(v),
            easing,
            args: vec![Vec::new()],
        });
    };
    add(POS, "x", item || cape || body);
    add(POS + 1, "y", !body);
    add(POS + 2, "z", cape);
    add(ROT, "pitch", item || cape || body);
    add(ROT + 1, "yaw", item || body);
    add(ROT + 2, "roll", item || cape);
    add(SCALE, "scaleX", false);
    add(SCALE + 1, "scaleY", false);
    add(SCALE + 2, "scaleZ", false);
    add(BEND, "bend", false);
}

/// A file's easing belongs to the keyframe after it: moves each one along, and ends with a sliver
/// that keeps the last (`PlayerAnimatorLoader.correctEasings`).
pub(super) fn shift_easings(frames: &mut Vec<Keyframe>) {
    let mut easing = easing::IN_OUT_SINE;
    let mut args = Vec::new();
    for f in frames.iter_mut() {
        std::mem::swap(&mut f.easing, &mut easing);
        std::mem::swap(&mut f.args, &mut args);
    }
    if let Some(last) = frames.last() {
        let end = last.end.clone();
        frames.push(Keyframe { length: 0.001, start: end.clone(), end, easing, args });
    }
}

fn bedrock(root: &Json, key: &str, a: &Json) -> Result<Emote, String> {
    let empty = Json::Obj(Vec::new());
    let mut bones = Vec::new();
    for (name, b) in a.get("bones").unwrap_or(&empty).entries() {
        let mut bone = Bone::default();
        for (key, first) in [("rotation", ROT), ("position", POS), ("scale", SCALE), ("bend", BEND)] {
            let Some(j) = b.get(key) else { continue };
            let axes = if first == BEND { 1 } else { 3 };
            let built = bedrock_frames(j, first)?;
            for (i, frames) in built.into_iter().take(axes).enumerate() {
                bone[first + i] = Channel::new(frames);
            }
        }
        bones.push((bone_name(name), bone));
    }
    let length = match time(a, "animation_length")? {
        Some(s) => s * 20.0,
        None => bones.iter().flat_map(|(_, b)| b.iter().map(Channel::last_time)).fold(0.0, f32::max),
    };
    if !length.is_finite() || length < 0.0 { return Err("invalid animation length".into()); }
    let loops = if let Some(t) = time(a, "loopTick")? {
        if !(0.0..=length).contains(&(t * 20.0)) {
            return Err("loopTick must be inside the animation".into());
        }
        Loop::Return(t * 20.0)
    } else {
        match a.get("loop") {
            Some(Json::Bool(true)) => Loop::Return(0.0),
            Some(Json::Str(s)) => match s.as_str() {
                "true" | "loop" => Loop::Return(0.0),
                "hold_on_last_frame" => Loop::Hold,
                _ => Loop::Once,
            },
            _ => Loop::Once,
        }
    };
    let own = |k: &str| match a.get(k) {
        Some(j) if !j.entries().is_empty() => j,
        _ => root.get(k).unwrap_or(&empty),
    };
    let customs = own("model")
        .entries()
        .iter()
        .map(|(name, m)| {
            let p = m.get("pivot").map(Json::items).unwrap_or(&[]);
            let at = |i: usize| p.get(i).and_then(Json::f32).unwrap_or(0.0);
            let model = crate::model::from_json(m).map_err(|why| format!("bone {name}: {why}"))?;
            Ok((bone_name(name), Custom { pivot: [at(0), at(1), at(2)], model }))
        })
        .collect::<Result<_, String>>()?;
    let parents = own("parents")
        .entries()
        .iter()
        .filter_map(|(c, p)| Some((bone_name(c), bone_name(p.str()?))))
        .collect();
    let info = a.get("player_animation_library").unwrap_or(&empty);
    let begin = time(info, "beginTick")?;
    let end = time(info, "endTick")?;
    if begin.is_some_and(|b| b > length) || end.is_some_and(|e| e > length)
        || begin.zip(end).is_some_and(|(b, e)| b > e) { return Err("invalid animation transition times".into()); }
    let anim = Animation {
        id: 0,
        length,
        loops,
        player_animator: info.get("format").and_then(Json::str) == Some("PLAYER_ANIMATOR"),
        bend_others: info.get("applyBendToOtherBones").and_then(Json::bool).unwrap_or(false),
        ease_before: info.get("easeBeforeKeyframe").and_then(Json::bool).unwrap_or(true),
        begin,
        end,
        bones,
        sounds: Vec::new(),
        particles: Vec::new(),
        instructions: Vec::new(),
        customs,
        parents,
    };
    Ok(finish(info, key, anim))
}

struct Raw<'a> {
    time: f32,
    vector: Vec<&'a Json>,
    easing: Option<&'a str>,
    object: Option<&'a Json>,
}

fn bedrock_keys(j: &Json) -> Result<Vec<Raw<'_>>, String> {
    fn vector(j: &Json) -> Vec<&Json> {
        match j {
            Json::Arr(a) => a.iter().collect(),
            Json::Obj(_) => ["vector", "pre", "post"].iter().find_map(|k| j.get(k)).map_or(vec![], vector),
            _ => vec![j],
        }
    }
    let plain = |time: f32, v: Vec<_>| Raw { time, vector: v, easing: None, object: None };
    let Json::Obj(entries) = j else {
        return Ok(vec![match j {
            Json::Arr(_) => plain(0.0, vector(j)),
            _ => plain(0.0, vec![j, j, j]),
        }]);
    };
    let whole = |time: f32, o: &'_ Json| -> bool { time >= 0.0 && (o.get("vector").is_some() || o.get("value").is_some()) };
    let take = |time: f32, o| -> Raw<'_> {
        let o: &Json = o;
        let v = o.get("vector").or_else(|| o.get("value")).map_or(vec![], vector);
        Raw { time, vector: v, easing: o.get("easing").and_then(Json::str), object: Some(o) }
    };
    if whole(0.0, j) {
        return Ok(vec![take(0.0, j)]);
    }
    let mut out = Vec::new();
    for (key, v) in entries {
        let time: f32 = key.parse().map_err(|_| format!("invalid keyframe time: {key}"))?;
        if !time.is_finite() || time < 0.0 || !(time * 20.0).is_finite() {
            return Err(format!("invalid keyframe time: {key}"));
        }
        if v.entries().is_empty() {
            out.push(plain(time, vector(v)));
        } else if whole(time, v) {
            out.push(take(time, v));
        } else {
            if let Some(pre) = v.get("pre") {
                let at = (time - 0.001).max(0.0);
                let easing = v.get("easing").and_then(Json::str);
                out.push(Raw { time: at, vector: vector(pre), easing, object: easing.map(|_| v) });
            }
            if let Some(post) = v.get("post") {
                let easing = v.get("lerp_mode").and_then(Json::str);
                out.push(Raw { time, vector: vector(post), easing, object: None });
            } else if v.get("pre").is_none() {
                return Err("a keyframe holds no value".into());
            }
        }
    }
    // Keyframes are JSON object members: their textual order is not chronological.
    // Stable sorting also preserves the pre/post order when both have the same time.
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(out)
}

fn bedrock_frames(j: &Json, kind: usize) -> Result<[Vec<Keyframe>; 3], String> {
    let turns = kind == ROT || kind == BEND;
    let mut out: [Vec<Keyframe>; 3] = Default::default();
    let mut before = [0.0f32; 3];
    for raw in bedrock_keys(j)? {
        for (axis, frames) in out.iter_mut().enumerate() {
            let end = match raw.vector.get(axis) {
                None => Value::Num(f32::from(u8::from(kind == SCALE))),
                Some(Json::Str(s)) if matches!(s.trim(), "pal.disabled" | "pal.skip") => continue,
                Some(v) => value(v, turns)?,
            };
            let suffix = ["X", "Y", "Z"][axis];
            let of = |name: &str| {
                let o = raw.object?;
                o.get(&format!("{name}{suffix}")).or_else(|| o.get(name))
            };
            let easing = of("easing").and_then(Json::str).or(raw.easing).map_or(easing::LINEAR, easing::from_name);
            let args = of("easingArgs")
                .map(|a| a.items().iter().filter_map(|n| Some(vec![Expr::Num(n.f32()?)])).collect())
                .unwrap_or_default();
            frames.push(Keyframe {
                length: (raw.time - before[axis]) * 20.0,
                start: frames.last().map_or_else(|| end.clone(), |f: &Keyframe| f.end.clone()),
                end,
                easing,
                args,
            });
            before[axis] = raw.time;
        }
    }
    out.iter_mut().for_each(|f| spline_args(f, kind));
    Ok(out)
}

fn value(j: &Json, turns: bool) -> Result<Value, String> {
    let number = |n: f32| Value::Num(if turns { n.to_radians() } else { n });
    match j {
        Json::Num(n) => Ok(number(*n as f32)),
        Json::Str(s) => match expr::parse(s)?.as_slice() {
            [Expr::Num(n)] => Ok(number(*n)),
            e => Ok(Value::Expr(e.into())),
        },
        _ => Err("a keyframe's value is not a number".into()),
    }
}

/// Gives catmull-rom keyframes their neighbours and bezier ones both handles
/// (`AnimationLoader.addArgsForKeyframes`).
fn spline_args(frames: &mut [Keyframe], kind: usize) {
    fn exprs(v: &Value) -> Vec<Expr> {
        match v {
            Value::Num(n) => vec![Expr::Num(*n)],
            Value::Expr(e) => e.to_vec(),
        }
    }
    if let [only] = frames {
        only.easing = easing::LINEAR;
        only.args.clear();
        return;
    }
    for i in 0..frames.len() {
        match frames[i].easing {
            easing::CATMULLROM => {
                let before = if i < 2 { &frames[i].start } else { &frames[i - 2].end };
                let after = frames.get(i + 1).map_or(&frames[i].end, |f| &f.end);
                frames[i].args = vec![exprs(before), exprs(after)];
            }
            easing::BEZIER if frames[i].args.len() >= 4 => {
                let mut args = std::mem::take(&mut frames[i].args);
                if kind == ROT {
                    for a in [0, 2] {
                        if let [Expr::Num(n)] = args[a].as_mut_slice() {
                            *n = n.to_radians();
                        }
                    }
                }
                let rest = args.split_off(4);
                let (right_value, right_time) = (args[2].clone(), args[3].clone());
                args.truncate(2);
                args.extend(rest.into_iter().take(2));
                frames[i].args = args;
                if let Some(next) = frames.get_mut(i + 1) {
                    if next.easing != easing::BEZIER {
                        next.easing = easing::BEZIER;
                        next.args = vec![vec![Expr::Num(0.0)], vec![Expr::Num(0.0)]];
                    }
                    next.args.push(right_value);
                    next.args.push(right_time);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod visual_tests {
    use super::*;


    #[test]
    fn rejects_invalid_animation_and_move_times() {
        for length in ["-1", "1e100", "\"NaN\""] {
            let text = format!(r#"{{"animations":{{"bad":{{"animation_length":{length}}}}}}}"#);
            assert!(from_json(&text, "bad").is_err(), "{text}");
        }
        for tick in ["-1", "\"NaN\""] {
            let text = format!(r#"{{"emote":{{"endTick":10,"moves":[{{"tick":{tick},"head":{{"pitch":90}}}}]}}}}"#);
            assert!(from_json(&text, "bad").is_err(), "{text}");
        }
    }

    #[test]
    fn fractional_player_animator_moves_are_sorted() {
        let ordered = r#"{"emote":{"endTick":10,"moves":[{"tick":0.25,"head":{"pitch":10}},{"tick":0.5,"head":{"pitch":20}}]}}"#;
        let shuffled = r#"{"emote":{"endTick":10,"moves":[{"tick":0.5,"head":{"pitch":20}},{"tick":0.25,"head":{"pitch":10}}]}}"#;
        let a = from_json(ordered, "a").unwrap().remove(0);
        let b = from_json(shuffled, "b").unwrap().remove(0);
        assert_eq!(a.anim.bones, b.anim.bones);
    }

    #[test]
    fn bedrock_keyframes_are_sorted_numerically_before_interpolation() {
        let ordered = Json::parse(r#"{"0":[0,0,0], "1":[180,0,0], "2":[90,0,0]}"#).unwrap();
        let shuffled = Json::parse(r#"{"2":[90,0,0], "0":[0,0,0], "1":[180,0,0]}"#).unwrap();
        let sorted = bedrock_frames(&ordered, ROT).unwrap();
        assert_eq!(bedrock_frames(&shuffled, ROT).unwrap(), sorted);
        assert!(sorted.iter().flatten().all(|f| f.length >= 0.0));
        assert!(bedrock_keys(&Json::parse(r#"{"NaN":[0,0,0]}"#).unwrap()).is_err());
        assert!(bedrock_keys(&Json::parse(r#"{"-1":[0,0,0]}"#).unwrap()).is_err());
    }
}
