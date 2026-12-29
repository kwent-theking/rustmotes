//! Emotes: what an animation holds, how it is read and written, and how it moves a player.

pub mod codec;
pub mod easing;
pub mod expr;
pub mod load;
pub mod play;

use crate::wire::Res;
use expr::Expr;
use std::sync::Arc;

pub const ROT: usize = 0;
pub const POS: usize = 3;
pub const SCALE: usize = 6;
pub const BEND: usize = 9;
/// A bone's channels: rotation, position and scale by axis, then the bend.
pub const CHANNELS: usize = 10;

/// A keyframe's value: nearly always a number, else a Molang expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f32),
    Expr(Arc<[Expr]>),
}

impl Value {
    pub fn at(&self, time: f32) -> f32 {
        match self {
            Value::Num(n) => *n,
            Value::Expr(e) => expr::eval_list(e, time),
        }
    }
    /// The value of a turn: a number is radians already, an expression gives degrees.
    fn angle_at(&self, time: f32) -> f32 {
        match self {
            Value::Num(n) => *n,
            Value::Expr(e) => expr::eval_list(e, time).to_radians(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub length: f32,
    pub start: Value,
    pub end: Value,
    pub easing: u8,
    pub args: Vec<Vec<Expr>>,
}

/// One axis of a bone over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub frames: Vec<Keyframe>,
    /// When each keyframe ends, so the one at a tick is found without walking them all.
    ends: Vec<f32>,
}

impl Channel {
    pub fn new(frames: Vec<Keyframe>) -> Self {
        let mut at = 0.0;
        let ends = frames
            .iter()
            .map(|f| {
                at += f.length;
                at
            })
            .collect();
        Self { frames, ends }
    }
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
    pub fn last_time(&self) -> f32 {
        self.ends.last().copied().unwrap_or(0.0)
    }
}

pub type Bone = [Channel; CHANNELS];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loop {
    Once,
    Hold,
    /// Starts over from this tick.
    Return(f32),
}

/// A bone an emote adds (`CustomModelBone`): its pivot, and its model in the wire's form, which
/// [`crate::model`] reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub pivot: [f32; 3],
    pub model: Vec<u8>,
}

impl Custom {
    /// Whether it has elements or a parent model, the two flags [`crate::model`] draws by.
    pub fn has_model(&self) -> bool {
        self.model.first().is_some_and(|flags| flags & 0b1100 != 0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub id: u128,
    pub length: f32,
    pub loops: Loop,
    /// Made by PlayerAnimator (Emotecraft's own files), not Bedrock or GeckoLib.
    pub player_animator: bool,
    pub bend_others: bool,
    pub ease_before: bool,
    pub begin: Option<f32>,
    pub end: Option<f32>,
    pub bones: Vec<(String, Bone)>,
    pub sounds: Vec<(f32, String)>,
    pub particles: Vec<(f32, [String; 3])>,
    pub instructions: Vec<(f32, String)>,
    pub customs: Vec<(String, Custom)>,
    pub parents: Vec<(String, String)>,
}

impl Animation {
    pub fn bone(&self, name: &str) -> Option<&Bone> {
        self.bones.iter().find(|(n, _)| n == name).map(|(_, b)| b)
    }
    pub fn repeats(&self) -> bool {
        self.loops != Loop::Once
    }
    fn return_tick(&self) -> f32 {
        if let Loop::Return(t) = self.loops { t } else { 0.0 }
    }
    /// The tick the wheel shows a still of (`PlayerChooseElement.calculatePreviewTick`).
    pub fn preview_tick(&self) -> f32 {
        let back = self.return_tick();
        if back > 0.0 { (self.length - back) / 2.0 } else { self.length / 2.0 }
    }
    /// Whether an emote that began `tick` ticks ago still runs.
    pub fn playing_at(&self, tick: f32) -> bool {
        self.repeats() || (tick < self.length && tick >= 0.0)
    }
}

/// An emote with what is told about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Emote {
    pub name: String,
    pub description: String,
    pub author: String,
    pub anim: Arc<Animation>,
    /// The song packet of an emote that came with music, as it came.
    pub song: Option<Arc<[u8]>>,
}

impl Emote {
    pub fn id(&self) -> u128 {
        self.anim.id
    }
}

pub fn read_animation(bytes: &[u8], version: u8) -> Res<Animation> {
    codec::read(&mut crate::wire::Reader::new(bytes), version)
}

/// `rightArm` as the library names it, `right_arm`.
pub fn bone_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}
