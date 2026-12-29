//! The models emotes put on their own bones (`CustomModelBone`): block model elements with a texture
//! of their own, or a parent out of the game. An [`Animation`](crate::anim::Animation) keeps them in
//! the wire's form; here they are written from an emote's file, read and baked to faces.

use crate::anim::play::Matrix;
use crate::json::Json;
use crate::wire::{Reader, Res, Writer, bad};

const TEXTURE: i32 = 1;
const JXL: i32 = 2;
const ELEMENTS: i32 = 4;
const PARENT: i32 = 8;

const DIRECTIONS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const AXES: [&str; 3] = ["x", "y", "z"];

/// More faces than this are left out: every one is drawn again each frame.
pub const MOST_FACES: usize = 8192;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// The file of the texture, and whether it is a JPEG XL one instead of a PNG.
    pub texture: Option<(Vec<u8>, bool)>,
    pub elements: Vec<Element>,
    pub parent: Option<String>,
}

/// `CuboidModelElement`, in the 16 units a block has.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub turn: Option<Turn>,
    pub light: u8,
    /// By direction: down, up, north, south, west, east.
    pub faces: [Option<Face>; 6],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub origin: [f32; 3],
    /// Degrees about x, y and z; z turns last.
    pub angles: [f32; 3],
    /// Whether the element grows to fill the box it is turned out of.
    pub rescale: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub texture: String,
    pub uv: Option<[f32; 4]>,
    /// Quarter turns of the texture.
    pub turns: u8,
}

/// A face ready to draw: its corners from the texture's top left, down first, in 16ths of a block.
#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    pub corners: [[f32; 3]; 4],
    /// The part of the texture, in 16ths of it.
    pub uv: [f32; 4],
    pub texture: String,
    pub light: u8,
}

pub fn read(bytes: &[u8]) -> Res<Model> {
    let mut r = Reader::new(bytes);
    let mut out = Model::default();
    let flags = r.varint()?;
    if flags & TEXTURE != 0 {
        let n = r.count()?;
        out.texture = Some((r.bytes(n)?.to_vec(), flags & JXL != 0));
    }
    if flags & ELEMENTS != 0 {
        for _ in 0..r.count()? {
            out.elements.push(read_element(&mut r)?);
        }
    }
    if flags & PARENT != 0 {
        out.parent = Some(r.string()?);
    }
    Ok(out)
}

fn floats<const N: usize>(r: &mut Reader<'_>) -> Res<[f32; N]> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = r.f32()?;
        if !v.is_finite() {
            return bad("an element's number is not finite");
        }
    }
    Ok(out)
}

/// `CustomModelUtils.readBlockElement`.
fn read_element(r: &mut Reader<'_>) -> Res<Element> {
    let flags = r.varint()?;
    let from = if flags & 1 != 0 { floats(r)? } else { [0.0; 3] };
    let to = if flags & 2 != 0 { floats(r)? } else { [0.0; 3] };
    if flags & 8 != 0 {
        r.varint()?;
    }
    let mask = r.varint()?;
    let mut faces: [Option<Face>; 6] = Default::default();
    for (_, face) in faces.iter_mut().enumerate().filter(|(d, _)| mask & (1 << d) != 0) {
        let flags = r.varint()?;
        let texture = if flags & 1 != 0 { r.string()? } else { String::new() };
        if flags & 4 != 0 {
            r.varint()?;
        }
        let uv = if flags & 2 != 0 { Some(floats(r)?) } else { None };
        let turned = if flags & 64 != 0 { r.varint()? } else { 0 };
        *face = Some(Face { texture, uv, turns: quarters(turned)? });
    }
    let turn = if flags & 4 != 0 {
        let origin = floats(r)?;
        let flags = r.varint()?;
        let angles = if flags & 1 != 0 {
            floats(r)?
        } else {
            let axis = r.varint()?;
            let [angle] = floats(r)?;
            let mut angles = [0.0; 3];
            match usize::try_from(axis).ok().and_then(|a| angles.get_mut(a)) {
                Some(a) => *a = angle,
                None => return bad("an element turns about no axis"),
            }
            angles
        };
        Some(Turn { origin, angles, rescale: flags & 2 != 0 })
    } else {
        None
    };
    Ok(Element { from, to, turn, light: (flags >> 4 & 15) as u8, faces })
}

fn quarters(degrees: i32) -> Res<u8> {
    if degrees % 90 != 0 {
        return bad("a face's texture is not turned by quarters");
    }
    Ok((degrees.rem_euclid(360) / 90) as u8)
}

/// Writes a bone of an emote's `model` in the wire's form (`CustomModelBone.Deserializer`, then
/// `NetworkUtils.writeCustomBone`), without its pivot.
pub fn from_json(j: &Json) -> Result<Vec<u8>, String> {
    let mut w = Writer::default();
    let mut texture = j.get("texture").map(|t| base64(t.str().ok_or("the texture is no text")?)).transpose()?;
    let elements = j.get("elements").map(Json::items).unwrap_or(&[]);
    let parent = j.get("parent").and_then(Json::str);
    let mut flags = 0;
    if let Some(t) = &mut texture {
        if ![&b"\x89PNG"[..], b"\xff\x0a", b"\0\0\0\x0cJXL "].iter().any(|start| t.starts_with(start)) {
            return Err("the texture is neither a PNG nor a JPEG XL image".into());
        }
        // Java refuses a PNG with more than its picture.
        if let Some(bare) = crate::png::bare(t) {
            *t = bare;
        }
        flags |= TEXTURE | if t.starts_with(b"\x89PNG") { 0 } else { JXL };
    }
    flags |= if elements.is_empty() { 0 } else { ELEMENTS };
    flags |= if parent.is_some() { PARENT } else { 0 };
    w.varint(flags);
    if let Some(t) = texture {
        w.varint(t.len() as i32);
        w.bytes(&t);
    }
    if !elements.is_empty() {
        w.varint(elements.len() as i32);
        for e in elements {
            write_element(&mut w, e)?;
        }
    }
    if let Some(p) = parent {
        w.string(p);
    }
    // What can't be read back is the file's mistake: say so when it loads.
    read(&w.0).map_err(|e| e.0)?;
    Ok(w.0)
}

fn numbers<const N: usize>(j: &Json, what: &str) -> Result<[f32; N], String> {
    let v: Vec<f32> = j.items().iter().filter_map(Json::f32).collect();
    v.try_into().map_err(|_| format!("{what} is not {N} numbers"))
}

fn index(names: &[&str], j: &Json, what: &str) -> Result<i32, String> {
    let name = j.str().unwrap_or_default().to_lowercase();
    names.iter().position(|n| *n == name).map(|i| i as i32).ok_or_else(|| format!("unknown {what} {name:?}"))
}

/// `CustomModelUtils.writeBlockElement`.
fn write_element(w: &mut Writer, j: &Json) -> Result<(), String> {
    let (from, to, turn, shade) =
        (j.get("from"), j.get("to"), j.get("rotation"), j.get("shade_direction_override"));
    let light = j.get("light_emission").and_then(Json::f32).unwrap_or(0.0);
    if !(0.0..=15.0).contains(&light) {
        return Err("light_emission is not from 0 to 15".into());
    }
    let on = |j: Option<&Json>, bit: i32| if j.is_some() { bit } else { 0 };
    w.varint(on(from, 1) | on(to, 2) | on(turn, 4) | on(shade, 8) | (light as i32) << 4);
    for (corner, name) in [(from, "from"), (to, "to")] {
        if let Some(c) = corner {
            numbers::<3>(c, name)?.iter().for_each(|v| w.f32(*v));
        }
    }
    if let Some(s) = shade {
        w.varint(index(&DIRECTIONS, s, "direction")?);
    }
    let mut faces: [Option<&Json>; 6] = [None; 6];
    for (name, face) in j.get("faces").map(Json::entries).unwrap_or(&[]) {
        faces[index(&DIRECTIONS, &Json::Str(name.clone()), "face")? as usize] = Some(face);
    }
    w.varint(faces.iter().enumerate().map(|(d, f)| on(*f, 1 << d)).sum());
    for face in faces.into_iter().flatten() {
        let (texture, uv, turned) = (face.get("texture"), face.get("uv"), face.get("rotation"));
        let tint = face.get("tintindex").and_then(Json::num).map(|t| t as i32).filter(|t| *t != -1);
        let cull = face.get("cullface").and_then(|c| index(&DIRECTIONS, c, "direction").ok()).unwrap_or(7);
        w.varint(on(texture, 1) | on(uv, 2) | if tint.is_some() { 4 } else { 0 } | cull << 3 | on(turned, 64));
        if let Some(t) = texture {
            w.string(t.str().ok_or("a face's texture is no text")?);
        }
        if let Some(t) = tint {
            w.varint(t);
        }
        if let Some(uv) = uv {
            numbers::<4>(uv, "uv")?.iter().for_each(|v| w.f32(*v));
        }
        if let Some(t) = turned {
            w.varint(t.num().ok_or("a face's rotation is no number")? as i32);
        }
    }
    let Some(turn) = turn else { return Ok(()) };
    let origin = turn.get("origin").ok_or("a rotation has no origin")?;
    numbers::<3>(origin, "origin")?.iter().for_each(|v| w.f32(*v));
    let rescale = if turn.get("rescale").and_then(Json::bool) == Some(true) { 2 } else { 0 };
    let number = |key: &str| turn.get(key).and_then(Json::f32);
    if turn.get("axis").is_some() || turn.get("angle").is_some() {
        w.varint(rescale);
        w.varint(index(&AXES, turn.get("axis").unwrap_or(&Json::Null), "axis")?);
        w.f32(number("angle").ok_or("a rotation has no angle")?);
    } else if AXES.iter().any(|a| turn.get(a).is_some()) {
        w.varint(rescale | 1);
        AXES.iter().for_each(|a| w.f32(number(a).unwrap_or(0.0)));
    } else {
        return Err("a rotation has no angle".into());
    }
    Ok(())
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for four in text.chunks(4) {
        let mut bits = 0u32;
        for i in 0..4 {
            bits = bits << 6
                | match four.get(i).copied().unwrap_or(b'A') {
                    c @ b'A'..=b'Z' => u32::from(c - b'A'),
                    c @ b'a'..=b'z' => u32::from(c - b'a') + 26,
                    c @ b'0'..=b'9' => u32::from(c - b'0') + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => return Err("the texture is not Base64".into()),
                };
        }
        out.extend(&bits.to_be_bytes()[1..four.len().max(1)]);
    }
    Ok(out)
}

/// The elements and textures of one of the game's own models (`assets/…/models/….json`).
pub struct Parent {
    pub elements: Vec<Element>,
    /// What the model calls its textures, each a sprite's name or `#another`.
    pub textures: Vec<(String, String)>,
    /// Drawn from the outline of its texture (`builtin/generated`), as most items are.
    pub generated: bool,
}

/// Reads model `id` and the ones it is made from, each through `file`.
pub fn parent(id: &str, mut file: impl FnMut(&str) -> Option<Vec<u8>>) -> Option<Parent> {
    let mut out = Parent { elements: Vec::new(), textures: Vec::new(), generated: false };
    let mut at = id.to_string();
    // The game's own are a few deep; ones that loop end here.
    for depth in 0..32 {
        if at.trim_start_matches("minecraft:") == "builtin/generated" {
            out.generated = out.elements.is_empty();
            break;
        }
        let Some(j) = file(&at).and_then(|b| Json::parse(&String::from_utf8_lossy(&b)).ok()) else {
            if depth == 0 {
                return None;
            }
            break;
        };
        for (name, t) in j.get("textures").map(Json::entries).unwrap_or(&[]) {
            let sprite = t.str().or_else(|| t.get("sprite")?.str());
            if let Some(s) = sprite.filter(|_| !out.textures.iter().any(|(n, _)| n == name)) {
                out.textures.push((name.clone(), s.to_string()));
            }
        }
        if out.elements.is_empty() {
            let mut w = Writer::default();
            let elements = j.get("elements").map(Json::items).unwrap_or(&[]);
            elements.iter().try_for_each(|e| write_element(&mut w, e)).ok()?;
            let mut r = Reader::new(&w.0);
            for _ in elements {
                out.elements.push(read_element(&mut r).ok()?);
            }
        }
        match j.get("parent").and_then(Json::str) {
            Some(p) => at = p.to_string(),
            None => break,
        }
    }
    Some(out)
}

impl Parent {
    /// The sprite a face's texture leads to.
    pub fn sprite(&self, texture: &str) -> Option<&str> {
        let find = |name: &str| self.textures.iter().find(|(n, _)| n == name).map(|(_, t)| t.as_str());
        // A face may leave the `#` out.
        let mut at = find(texture.strip_prefix('#').unwrap_or(texture))?;
        for _ in 0..=self.textures.len() {
            match at.strip_prefix('#') {
                None => return Some(at),
                Some(name) => at = find(name)?,
            }
        }
        None
    }
}

/// `UnbakedCuboidGeometry.bake` with `FaceBakery`: the faces to draw.
pub fn bake(elements: &[Element]) -> Vec<Quad> {
    let mut out = Vec::new();
    for e in elements {
        let turned = e.turn.as_ref().map(turn_matrix);
        let flat = |axis: usize| e.from[axis] == e.to[axis];
        for (d, face) in e.faces.iter().enumerate() {
            let Some(face) = face else { continue };
            // A face with no width is not drawn.
            if (0..3).any(|axis| axis != [1, 1, 2, 2, 0, 0][d] && flat(axis)) || out.len() >= MOST_FACES {
                continue;
            }
            let mut corners = corners(e.from, e.to, d);
            if let Some(m) = &turned {
                corners = corners.map(|c| m.at(c));
            }
            // The corner a turned texture starts from.
            corners.rotate_right(usize::from(face.turns) % 4);
            out.push(Quad {
                corners,
                uv: face.uv.unwrap_or_else(|| default_uv(e.from, e.to, d)),
                texture: face.texture.clone(),
                light: e.light,
            });
        }
    }
    out
}

fn turn_matrix(t: &Turn) -> Matrix {
    let mut m = Matrix::translation(t.origin);
    for axis in [2, 1, 0] {
        m.turn(axis, t.angles[axis].to_radians());
    }
    if t.rescale {
        let by = m.c.map(|c| 1.0 / c.iter().fold(0.0f32, |most, v| most.max(v.abs())));
        m.scale(by);
    }
    m.translate(t.origin.map(|v| -v));
    m
}

/// Top left, bottom left, bottom right and top right, seen from outside.
fn corners(from: [f32; 3], to: [f32; 3], direction: usize) -> [[f32; 3]; 4] {
    let far = match direction {
        0 => [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]],
        1 => [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
        2 => [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
        3 => [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
        4 => [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
        _ => [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
    };
    far.map(|c| std::array::from_fn(|i| if c[i] == 0 { from[i] } else { to[i] }))
}

/// The part of the texture a face without one of its own shows: where it lies in the block.
fn default_uv(from: [f32; 3], to: [f32; 3], direction: usize) -> [f32; 4] {
    match direction {
        0 => [from[0], 16.0 - to[2], to[0], 16.0 - from[2]],
        1 => [from[0], from[2], to[0], to[2]],
        2 => [16.0 - to[0], 16.0 - to[1], 16.0 - from[0], 16.0 - from[1]],
        3 => [from[0], 16.0 - to[1], to[0], 16.0 - from[1]],
        4 => [from[2], 16.0 - to[1], to[2], 16.0 - from[1]],
        _ => [16.0 - to[2], 16.0 - to[1], 16.0 - from[2], 16.0 - from[1]],
    }
}

/// Whether `id` names something of the game's (`Identifier.tryParse`).
pub fn is_id(id: &str) -> bool {
    let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let fits = |s: &str, more: &str| s.chars().all(|c| matches!(c, 'a'..='z' | '0'..='9') || more.contains(c));
    !path.is_empty() && fits(space, "_.-") && fits(path, "_.-/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(text: &str) -> Element {
        let mut w = Writer::default();
        write_element(&mut w, &Json::parse(text).unwrap()).unwrap();
        let mut r = Reader::new(&w.0);
        let e = read_element(&mut r).unwrap();
        assert_eq!(r.left(), 0);
        e
    }

    #[test]
    fn writes_what_emotecraft_writes() {
        let j = r##"{"texture": "iVBORw0KGgo=", "parent": "minecraft:block/stone", "elements": [{"from": [1, 2, 3],
            "to": [4, 5, 6], "light_emission": 5, "shade_direction_override": "up",
            "rotation": {"origin": [8, 8, 8], "axis": "Y", "angle": 45, "rescale": true},
            "faces": {"up": {"uv": [0, 1, 2, 3], "texture": "#t", "rotation": 90, "cullface": "north"}}}]}"##;
        let bytes = from_json(&Json::parse(j).unwrap()).unwrap();
        let mut w = Writer::default();
        w.varint(0b1101);
        w.varint(8);
        w.bytes(b"\x89PNG\r\n\x1a\n");
        w.varint(1);
        w.varint(0b1111 | 5 << 4);
        [1.0, 2.0, 3.0, 4.0, 5.0, 6.0].iter().for_each(|v| w.f32(*v));
        w.varint(1);
        w.varint(2);
        w.varint(1 | 2 | 2 << 3 | 64);
        w.string("#t");
        [0.0, 1.0, 2.0, 3.0].iter().for_each(|v| w.f32(*v));
        w.varint(90);
        [8.0; 3].iter().for_each(|v| w.f32(*v));
        w.varint(2);
        w.varint(1);
        w.f32(45.0);
        w.string("minecraft:block/stone");
        assert_eq!(bytes, w.0);
        let m = read(&bytes).unwrap();
        assert_eq!(m.parent.as_deref(), Some("minecraft:block/stone"));
        assert_eq!(m.texture, Some((b"\x89PNG\r\n\x1a\n".to_vec(), false)));
        let e = &m.elements[0];
        assert_eq!((e.from, e.to, e.light), ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0], 5));
        assert_eq!(e.turn, Some(Turn { origin: [8.0; 3], angles: [0.0, 45.0, 0.0], rescale: true }));
        let up = Face { texture: "#t".into(), uv: Some([0.0, 1.0, 2.0, 3.0]), turns: 1 };
        assert_eq!(e.faces, [None, Some(up), None, None, None, None]);
        // No byte of it can be missing.
        assert!((0..bytes.len()).all(|n| read(&bytes[..n]).is_err()));
    }

    #[test]
    fn refuses_wrong_elements() {
        for wrong in [
            r#"{"from": [1, 2]}"#,
            r#"{"faces": {"left": {}}}"#,
            r#"{"faces": {"up": {"rotation": 45}}}"#,
            r#"{"light_emission": 16}"#,
            r#"{"rotation": {"origin": [0, 0, 0]}}"#,
            r#"{"rotation": {"origin": [0, 0, 0], "axis": "w", "angle": 1}}"#,
        ] {
            let j = Json::parse(&format!(r#"{{"elements": [{wrong}]}}"#)).unwrap();
            assert!(from_json(&j).is_err(), "{wrong}");
        }
        assert!(from_json(&Json::parse(r#"{"texture": "§"}"#).unwrap()).is_err());
    }

    #[test]
    fn reads_base64() {
        for (text, bytes) in [("", &b""[..]), ("Zg==", b"f"), ("Zm8=", b"fo"), ("Zm9v", b"foo"), ("+/+/", b"\xfb\xff\xbf")] {
            assert_eq!(base64(text).unwrap(), bytes);
        }
    }

    #[test]
    fn bakes_faces_as_the_game_does() {
        let quads = bake(&[element(
            r#"{"from": [4, 32, 8], "to": [12, 44, 8], "faces": {"north": {"uv": [0, 4, 8, 16]}, "south": {}, "east": {}}}"#,
        )]);
        // The east face has no width.
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].corners, [[12.0, 44.0, 8.0], [12.0, 32.0, 8.0], [4.0, 32.0, 8.0], [4.0, 44.0, 8.0]]);
        assert_eq!(quads[1].uv, [4.0, -28.0, 12.0, -16.0]);
        // A quarter turn: the first corner shows what the second showed.
        let turned = bake(&[element(
            r#"{"from": [4, 32, 8], "to": [12, 44, 8], "faces": {"north": {"uv": [0, 4, 8, 16], "rotation": 90}}}"#,
        )]);
        assert_eq!(turned[0].corners[1], quads[0].corners[0]);
    }

    #[test]
    fn turns_elements() {
        let e = element(
            r#"{"from": [0, 0, 8], "to": [16, 16, 8], "faces": {"south": {}},
                "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45, "rescale": true}}"#,
        );
        let near = |a: [f32; 3], b: [f32; 3]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4), "{a:?} {b:?}");
        // Rescaled, a flower's cross reaches the block's corners.
        let q = &bake(&[e])[0];
        near(q.corners[0], [0.0, 16.0, 16.0]);
        near(q.corners[2], [16.0, 0.0, 0.0]);
        let e = element(
            r#"{"from": [0, 0, 0], "to": [1, 1, 0], "faces": {"north": {}},
                "rotation": {"origin": [0, 0, 0], "x": 90, "z": 90}}"#,
        );
        // About x first: up turns to the south, then right turns up.
        near(bake(&[e])[0].corners[0], [0.0, 1.0, 1.0]);
    }

    #[test]
    fn follows_parents() {
        let file = |id: &str| {
            Some(
                match id {
                    "minecraft:block/a" => r##"{"parent": "block/b", "textures": {"all": "block/dirt"}}"##,
                    "block/b" => {
                        r##"{"parent": "block/b", "textures": {"up": "#all", "all": "x"}, "elements": [
                        {"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"up": {"texture": "#up"}}}]}"##
                    }
                    "item/c" => r##"{"parent": "minecraft:builtin/generated", "textures": {"layer0": {"sprite": "item/c"}}}"##,
                    _ => return None,
                }
                .as_bytes()
                .to_vec(),
            )
        };
        let p = parent("minecraft:block/a", file).unwrap();
        assert_eq!(p.elements.len(), 1);
        assert_eq!(p.sprite("#up"), Some("block/dirt"));
        assert_eq!(p.sprite("#down"), None);
        let p = parent("item/c", file).unwrap();
        assert!(p.generated);
        assert_eq!(p.sprite("layer0"), Some("item/c"));
        assert!(parent("item/d", file).is_none());
    }

    #[test]
    fn knows_ids() {
        assert!(["minecraft:item/a_b", "stone", "a.b-c:d/e.f"].iter().all(|i| is_id(i)));
        assert!(["", "a:", "A", "a:b:c", "a/b:c", "a b"].iter().all(|i| !is_id(i)));
    }
}
