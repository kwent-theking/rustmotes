//! PlayerAnimationLibrary's easings, by the numbers they have on the wire.

use std::f32::consts::PI;

pub const LINEAR: u8 = 0;
pub const CONSTANT: u8 = 1;
pub const IN_OUT_SINE: u8 = 8;
pub const CATMULLROM: u8 = 36;
pub const STEP: u8 = 37;
pub const BEZIER: u8 = 38;

const FAMILIES: [&str; 10] =
    ["sine", "cubic", "quad", "quart", "quint", "expo", "circ", "back", "elastic", "bounce"];

/// `EasingType.fromString`: an unknown name is linear.
pub fn from_name(name: &str) -> u8 {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "constant" => return CONSTANT,
        "catmullrom" => return CATMULLROM,
        "step" => return STEP,
        "bezier" => return BEZIER,
        _ => {}
    }
    let Some(rest) = name.strip_prefix("ease") else {
        return LINEAR;
    };
    let (kind, family) = if let Some(f) = rest.strip_prefix("inout") {
        (2, f)
    } else if let Some(f) = rest.strip_prefix("out") {
        (1, f)
    } else if let Some(f) = rest.strip_prefix("in") {
        (0, f)
    } else {
        return LINEAR;
    };
    match FAMILIES.iter().position(|f| *f == family) {
        Some(i) => 6 + 3 * i as u8 + kind,
        None => LINEAR,
    }
}

/// An emote file's easing, whose `ease` may be left out (`PlayerAnimatorLoader`).
pub fn from_emote_name(name: &str) -> u8 {
    match from_name(name) {
        LINEAR => from_name(&format!("ease{name}")),
        id => id,
    }
}

pub fn known(id: u8) -> u8 {
    if matches!(id, 0 | 1 | 6..=38) { id } else { LINEAR }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The curve `id` at `t` in 0..1, with the easing's own argument if it has one.
pub fn curve(id: u8, t: f32, arg: Option<f32>) -> f32 {
    match id {
        CONSTANT => return 0.0,
        STEP => return step(t, arg.unwrap_or(2.0)),
        6..=35 => {}
        _ => return t,
    }
    let f = |t: f32| base((id - 6) / 3, t, arg);
    match (id - 6) % 3 {
        0 => f(t),
        1 => 1.0 - f(1.0 - t),
        _ if t < 0.5 => f(t * 2.0) / 2.0,
        _ => 1.0 - f((1.0 - t) * 2.0) / 2.0,
    }
}

fn base(family: u8, t: f32, arg: Option<f32>) -> f32 {
    match family {
        0 => 1.0 - (t * PI / 2.0).cos(),
        1 => t * t * t,
        2 => t * t,
        3 => t.powi(4),
        4 => t.powi(5),
        5 => 2f32.powf(10.0 * (t - 1.0)),
        6 => 1.0 - (1.0 - t * t).max(0.0).sqrt(),
        7 => {
            let n = arg.unwrap_or(1.0) * 1.70158;
            t * t * ((n + 1.0) * t - n)
        }
        8 => 1.0 - (t * PI / 2.0).cos().powi(3) * (t * arg.unwrap_or(1.0) * PI).cos(),
        _ => {
            let n = arg.unwrap_or(0.5);
            let one = 121.0 / 16.0 * t * t;
            let two = 121.0 / 4.0 * n * (t - 6.0 / 11.0).powi(2) + 1.0 - n;
            let three = 121.0 * n * n * (t - 9.0 / 11.0).powi(2) + 1.0 - n * n;
            let four = 484.0 * n * n * n * (t - 10.5 / 11.0).powi(2) + 1.0 - n * n * n;
            one.min(two).min(three.min(four))
        }
    }
}

/// The start of the step `t` is in, of `n` steps.
fn step(t: f32, n: f32) -> f32 {
    let steps = n.max(2.0).floor();
    if t < 0.0 {
        return 0.0;
    }
    (t * steps).floor().min(steps - 1.0) / steps
}

pub fn catmull_rom(t: f32, p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    0.5 * (2.0 * p1
        + (p2 - p0) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t
        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t * t * t)
}

/// Blockbench's bezier keyframes: the curve's value where its time is `t`. `seconds` is the
/// keyframe's length, `right` the handle after the last keyframe, `left` the one before this.
pub fn bezier(t: f32, seconds: f32, start: f32, end: f32, left: [f32; 2], right: [f32; 2]) -> f32 {
    let handle = |[mut value, time]: [f32; 2], low: f32, high: f32| {
        let at = time / seconds;
        let held = at.clamp(low, high);
        if held != at {
            value /= 1.0 + (held - at).abs();
        }
        [value, held]
    };
    let [right_value, after] = handle(right, 0.0, 1.0);
    let [left_value, before] = handle(left, -1.0, 0.0);
    let x = [0.0, after, before + 1.0, 1.0];
    let y = [start, start + right_value, end + left_value, end];
    let at = |p: [f32; 4], s: f32| {
        let k = 1.0 - s;
        k * k * k * p[0] + 3.0 * k * k * s * p[1] + 3.0 * k * s * s * p[2] + s * s * s * p[3]
    };
    // With both handles held inside the keyframe, time only runs forwards: step along the slope
    // towards it, and halve what is left when a step would leave it.
    let (mut low, mut high) = (0.0f32, 1.0f32);
    let mut s = t;
    for _ in 0..18 {
        let off = at(x, s) - t;
        if off.abs() < 1e-5 {
            break;
        }
        if off < 0.0 {
            low = s;
        } else {
            high = s;
        }
        let k = 1.0 - s;
        let slope = 3.0 * (k * k * x[1] + 2.0 * k * s * (x[2] - x[1]) + s * s * (1.0 - x[2]));
        let next = s - off / slope;
        s = if next > low && next < high { next } else { (low + high) / 2.0 };
    }
    at(y, s)
}
