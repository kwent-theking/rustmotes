//! What an emote adds to the player and moves with them, drawn: the models of its own bones
//! (`MinecraftCustomBone`) and held items.
//!
//! Everything is in the model's frame, in pixels: y down, the front towards -z, from the top of the
//! body.

use crate::anim::play::{self, Frame, IDENTITY, Matrix, Transform};
use crate::anim::{Animation, BEND, POS, ROT, SCALE};
use crate::game::Game;
use crate::model::{self, Quad};
use mod_api::{
    BlockEntityDrawContext, BlockKey, ClientHost, EntityRef, EntityRenderState, EquipmentSlot, Hand, HumanoidPart,
    Identifier, ItemDisplayContext, ItemStack, MainHand, PackType, PartPose, PlayerBodyPose, PosedParts, RenderTypeRef,
    StockEntityRenderLayer, StockLayer, StockLayerDraw,
};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

/// The most pixels the textures of one emote have (`NetworkUtils.MAX_TEXTURE_PIXELS`), and of all
/// that play.
const MOST_PIXELS: u64 = crate::png::MOST_PIXELS;
const MOST_IN_ALL: u64 = 4 * MOST_PIXELS;

const PARTS: [HumanoidPart; 6] = [
    HumanoidPart::RightArm,
    HumanoidPart::LeftArm,
    HumanoidPart::RightLeg,
    HumanoidPart::LeftLeg,
    HumanoidPart::Head,
    HumanoidPart::Body,
];

/// One layer for each of the two player models.
pub struct Layer {
    pub game: Arc<Mutex<Game>>,
    pub slim: bool,
}

impl StockEntityRenderLayer for Layer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        parts: Option<&PosedParts>,
        draw: &mut dyn BlockEntityDrawContext,
        stock: &mut dyn StockLayerDraw,
    ) -> Result<(), String> {
        let moved = match parts {
            Some(p) => self.game.lock().unwrap_or_else(PoisonError::into_inner).draw(entity, p, self.slim, draw),
            None => [false; 2],
        };
        for (hand, moved) in Hand::BOTH.into_iter().zip(moved) {
            if !moved {
                // Refused only where it was not hidden, and then the game draws it.
                let _ = stock.draw_stock_layer(StockLayer::HeldItem(hand));
            }
        }
        Ok(())
    }
}

/// How one of an emote's own bones looks.
enum Look {
    Nothing,
    /// Faces with the emote's own texture.
    Own(Vec<Quad>, RenderTypeRef),
    /// Faces with the game's sprites.
    Sprites(Vec<Quad>),
    Item(ItemStack),
    Block(BlockKey),
}

/// The looks of one emote's bones, by [`Animation::customs`].
struct Made {
    looks: Vec<Look>,
    /// The textures it made, and the pixels they have.
    textures: Vec<Identifier>,
    pixels: u64,
}

/// The models of the emotes that play now. Emotes with the same models share them.
#[derive(Default)]
pub struct Looks {
    made: HashMap<u64, Made>,
    /// Whether to make all of them again.
    pub stale: bool,
}

impl Looks {
    /// Makes one bone's look a tick, a texture takes its time, and frees those of ended emotes.
    pub fn tick<'a>(&mut self, host: &mut dyn ClientHost, playing: impl Iterator<Item = (&'a Shown, &'a Animation)>) {
        let playing: Vec<_> = playing.filter_map(|(s, anim)| Some((s.look?, anim))).collect();
        let stale = std::mem::take(&mut self.stale);
        self.made.retain(|key, made| {
            let keep = !stale && playing.iter().any(|(k, _)| k == key);
            if !keep {
                for id in &made.textures {
                    if let Err(e) = host.free_dynamic_texture(id) {
                        eprintln!("[rustmotes] {id}: {e:?}");
                    }
                }
            }
            keep
        });
        let used: u64 = self.made.values().map(|m| m.pixels).sum();
        for (key, anim) in playing {
            let made = self.made.entry(key).or_insert(Made { looks: Vec::new(), textures: Vec::new(), pixels: 0 });
            let i = made.looks.len();
            let Some((name, custom)) = anim.customs.get(i).filter(|_| i < play::MOST_CUSTOMS) else { continue };
            let room = (MOST_PIXELS - made.pixels).min(MOST_IN_ALL.saturating_sub(used));
            let look = made.look(host, &custom.model, room, &format!("rustmotes:bone/{key:016x}/{i}"));
            made.looks.push(look.unwrap_or_else(|why| {
                eprintln!("[rustmotes] the model of {name} was left out: {why}");
                Look::Nothing
            }));
            return;
        }
    }
}

impl Made {
    /// `BoneModel.load`.
    fn look(&mut self, host: &mut dyn ClientHost, model: &[u8], room: u64, id: &str) -> Result<Look, String> {
        let m = model::read(model).map_err(|e| e.0)?;
        let parent = m.parent.as_deref().filter(|p| model::is_id(p));
        if m.elements.is_empty() && m.texture.is_none() {
            let Some(parent) = parent else { return Ok(Look::Nothing) };
            if let Some(look) = thing(host, parent) {
                return Ok(look);
            }
        }
        if m.elements.is_empty() && parent.is_none() {
            return Ok(Look::Nothing);
        }
        let file = |id: &str| {
            let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
            let id = Identifier::parse(&format!("{space}:models/{path}.json")).ok()?;
            host.resource(PackType::ClientResources, &id)
        };
        let parent = match parent {
            Some(p) => match model::parent(p, file) {
                // An item's flat model: the item itself looks so.
                Some(found) if found.generated && m.elements.is_empty() => {
                    let item = p.strip_prefix("minecraft:").unwrap_or(p).strip_prefix("item/");
                    return match item.and_then(|i| thing(host, i)).filter(|_| m.texture.is_none()) {
                        Some(look) => Ok(look),
                        None => Err(format!("{p} is drawn from the outline of a texture")),
                    };
                }
                None if m.elements.is_empty() => return Err(format!("the game has no model {p}")),
                found => found,
            },
            None => None,
        };
        let elements = match &parent {
            Some(p) if m.elements.is_empty() => &p.elements,
            _ => &m.elements,
        };
        let mut quads = model::bake(elements);
        let Some((file, jxl)) = m.texture else {
            quads.retain_mut(|q| match parent.as_ref().and_then(|p| p.sprite(&q.texture)) {
                Some(sprite) => {
                    q.texture = sprite.strip_prefix("minecraft:").unwrap_or(sprite).to_string();
                    true
                }
                None => false,
            });
            return Ok(Look::Sprites(quads));
        };
        if room == 0 {
            return Err("the textures of emotes have too many pixels".into());
        }
        let image = if jxl { crate::jxl::read(&file)? } else { crate::png::read(&file)? };
        let pixels = u64::from(image.width) * u64::from(image.height);
        if pixels > room {
            // The next ones are not even read.
            self.pixels = MOST_PIXELS;
            return Err("the textures of emotes have too many pixels".into());
        }
        let id = Identifier::parse(id).map_err(|e| format!("{e:?}"))?;
        host.create_dynamic_texture(&id, image.width, image.height, &image.rgba).map_err(|e| format!("{e:?}"))?;
        self.pixels += pixels;
        let kind = host.render_assets().entity_translucent(&id);
        self.textures.push(id);
        Ok(Look::Own(quads, kind))
    }
}

/// The item or the block `id` names, items first.
fn thing(host: &dyn ClientHost, id: &str) -> Option<Look> {
    let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
    let item = Identifier::parse(&id).ok().and_then(|i| host.item_key(&i));
    item.map(|key| Look::Item(ItemStack::of(key))).or_else(|| host.block_key(&id).map(Look::Block))
}

/// What is known of a player whose emote adds or moves more than their body.
pub struct Shown {
    /// The key of the emote's models in [`Looks`].
    look: Option<u64>,
    items: [bool; 2],
    /// The entity the player is drawn as.
    pub entity: Option<u32>,
    /// The body's parts before any animation, by [`PARTS`].
    rest: [PartPose; 6],
    /// What the right and the left arm hold in this frame.
    held: Option<[Option<ItemStack>; 2]>,
    main_left: bool,
}

impl Shown {
    pub fn new(anim: &Animation) -> Self {
        let moves = |i: usize| {
            let name = play::BONES[i];
            anim.bones.iter().any(|(n, b)| n == name && b.iter().any(|c| !c.is_empty()))
                || anim.parents.iter().any(|(c, _)| c == name)
        };
        let scales_arm = |i: usize| {
            let name = play::BONES[i];
            anim.bone(name).is_some_and(|b| b[SCALE..SCALE + 3].iter().any(|c| !c.is_empty()))
                || anim.parents.iter().any(|(c, _)| c == name)
        };
        let look = anim.customs.iter().any(|(_, c)| c.has_model()).then(|| {
            let mut h = DefaultHasher::new();
            anim.customs.iter().for_each(|(_, c)| c.model.hash(&mut h));
            h.finish()
        });
        Self {
            look,
            // A PAL hand follows its scaled arm but the held item keeps its own scale:
            // this requires the emote's hand anchor even if no item bone is animated.
            items: [
                moves(play::RIGHT_ITEM) || scales_arm(play::RIGHT_ARM),
                moves(play::LEFT_ITEM) || scales_arm(play::LEFT_ARM),
            ],
            entity: None,
            rest: [PartPose::default(); 6],
            held: None,
            main_left: false,
        }
    }

    pub fn any(&self) -> bool {
        self.look.is_some() || self.items != [false; 2]
    }

    pub fn posed(&mut self, entity: u32, pose: &PlayerBodyPose) {
        if self.any() {
            self.entity = Some(entity);
            self.rest = PARTS.map(|p| pose.at_rest(p).unwrap_or_default());
        }
    }

    pub fn moves_items(&self) -> bool {
        self.items != [false; 2]
    }

    /// Takes what the player holds in this frame. Where that is not known, the game draws it.
    pub fn hold(&mut self, host: &dyn ClientHost, player: EntityRef) {
        let slots = [EquipmentSlot::MainHand, EquipmentSlot::OffHand];
        // `equipment` of a living entity answers a client for its own player only.
        let worn = host.client_living_snapshot(player).and_then(|s| s.equipment);
        let own = || host.local_player().filter(|p| p.entity() == player).and_then(|_| host.living(player));
        let hands = match worn {
            Some(mut worn) => Some(slots.map(|slot| worn[slot as usize].take())),
            None => own().map(|p| slots.map(|slot| p.equipment(host, slot))),
        };
        let Some(mut hands) = hands else {
            self.held = None;
            return;
        };
        self.main_left = player.main_arm(host) == Some(MainHand::Left);
        if self.main_left {
            hands.reverse();
        }
        self.held = Some(hands);
    }

    pub fn draw(
        &mut self,
        frame: &Frame<'_>,
        looks: &Looks,
        entity: &EntityRenderState,
        parts: &PosedParts,
        slim: bool,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> [bool; 2] {
        let held = self.held.as_ref().filter(|_| self.moves_items());
        let made = self.look.and_then(|k| looks.made.get(&k));
        let shows = |p: HumanoidPart| parts.get(p).filter(|p| p.visible);
        if (held.is_none() && made.is_none()) || !draw.model_frame() {
            return [false; 2];
        }
        let mut handled = if held.is_some() { self.items } else { [false; 2] };
        for (i, look) in made.iter().flat_map(|m| m.looks.iter().enumerate()) {
            if matches!(look, Look::Nothing) || shows(HumanoidPart::Body).is_none() {
                continue;
            }
            if let Some(steps) = self.bone_steps(frame, i, parts) {
                draw_look(look, &steps, draw);
            }
        }
        for (arm, stack) in held.into_iter().flatten().enumerate() {
            let part = shows(PARTS[arm]);
            if let (Some(stack), Some(part), true) = (stack, part, self.items[arm]) {
                let bone = [play::RIGHT_ITEM, play::LEFT_ITEM][arm];
                let bend = frame.bone([play::RIGHT_ARM, play::LEFT_ARM][arm], IDENTITY)[BEND];
                let steps = item_steps(&part.pose, arm == 1, slim, bend, &frame.bone(bone, IDENTITY));
                let (context, order) = match arm {
                    0 => (ItemDisplayContext::ThirdPersonRightHand, 2),
                    _ => (ItemDisplayContext::ThirdPersonLeftHand, 1),
                };
                if whole(&steps) {
                    draw.push();
                    walk(&steps, draw);
                    if !draw.item(&stack, context, Some(entity.yaw), entity.id as i32 + order) {
                        // The custom submission was rejected: let Horizon draw the stock item.
                        handled[arm] = false;
                    }
                    draw.pop();
                }
            }
        }
        if self.main_left { handled.reverse(); }
        handled
    }

    /// `MinecraftCustomBone.translateToBone`: the way from the model's root to bone `i`.
    fn bone_steps(&self, frame: &Frame<'_>, i: usize, parts: &PosedParts) -> Option<Vec<Step>> {
        let (own, base) = frame.custom(i)?;
        let mut steps = Vec::with_capacity(20);
        // Items, capes and elytras hang on a part of the body.
        let on = match base {
            Some(play::RIGHT_ITEM) => Some(play::RIGHT_ARM),
            Some(play::LEFT_ITEM) => Some(play::LEFT_ARM),
            Some(play::CAPE | play::ELYTRA) => Some(play::TORSO),
            Some(play::BODY) | None => None,
            part => part,
        };
        if let Some(on) = on {
            let i = on - play::RIGHT_ARM;
            steps.extend(part_steps(&parts.get(PARTS[i])?.pose));
            let rest = self.rest[i];
            steps.push(Step::Move([-rest.x, -rest.y, -rest.z]));
        }
        // Up from the feet, as elements are placed.
        steps.extend([Step::Move([0.0, 1.501 * 16.0, 0.0]), Step::Scale([-1.0, -1.0, 1.0])]);
        if let Some(layer) = base.filter(|b| Some(*b) != on && *b != play::BODY) {
            pivoted(&mut steps, &frame.bone(layer, IDENTITY), play::PIVOTS[layer]);
        }
        pivoted(&mut steps, &own, frame.pivot(i));
        steps.push(Step::Move([-8.0, 0.0, -8.0]));
        whole(&steps).then_some(steps)
    }
}

/// The way to an item in a hand: `PlayerModel.translateToHand` and `ItemInHandLayer`, both with the
/// library's changes. `bend` is the arm's.
fn item_steps(arm: &PartPose, left: bool, slim: bool, bend: f32, item: &Transform) -> Vec<Step> {
    let side = if left { -1.0 } else { 1.0 };
    let mut steps = vec![Step::Move([arm.x, arm.y, arm.z])];
    let turn = [(2, arm.z_rot), (1, arm.y_rot), (0, arm.x_rot)];
    steps.extend(turn.map(|(axis, by)| Step::Turn(axis, by)));
    if bend != 0.0 {
        let joint = [-side * if slim { 0.5 } else { 1.0 }, 4.0, 0.0];
        steps.extend([Step::Move(joint), Step::Turn(0, bend), Step::Move(joint.map(|v| -v))]);
    }
    if slim {
        // The hand is the middle of the arm, half a pixel in before the arm turns.
        let back = [(0, -arm.x_rot), (1, -arm.y_rot), (2, -arm.z_rot)];
        steps.extend(back.map(|(axis, by)| Step::Turn(axis, by)));
        steps.push(Step::Move([side * 0.5, 0.0, 0.0]));
        steps.extend(turn.map(|(axis, by)| Step::Turn(axis, by)));
    }
    steps.extend([
        Step::Move([0.0, (arm.y_scale - 1.0) * 9.75, arm.z_scale - 1.0]),
        Step::Move([item[POS], -item[POS + 1], item[POS + 2]]),
        Step::Turn(0, -PI / 2.0),
        Step::Turn(1, PI),
        Step::Move([side, 2.0, -10.0]),
        Step::Turn(2, -item[ROT + 1]),
        Step::Turn(1, -item[ROT + 2]),
        Step::Turn(0, -item[ROT]),
        Step::Scale([item[SCALE], item[SCALE + 1], item[SCALE + 2]]),
    ]);
    steps
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Move([f32; 3]),
    /// About an axis, in radians.
    Turn(usize, f32),
    Scale([f32; 3]),
}

/// `ModelPart.translateAndRotate`.
fn part_steps(p: &PartPose) -> [Step; 5] {
    [
        Step::Move([p.x, p.y, p.z]),
        Step::Turn(2, p.z_rot),
        Step::Turn(1, p.y_rot),
        Step::Turn(0, p.x_rot),
        Step::Scale([p.x_scale, p.y_scale, p.z_scale]),
    ]
}

/// `MinecraftCustomBone.applyPose`.
fn pivoted(steps: &mut Vec<Step>, v: &Transform, pivot: [f32; 3]) {
    steps.extend([
        Step::Move([pivot[0] - v[POS], pivot[1] + v[POS + 1], pivot[2] + v[POS + 2]]),
        Step::Turn(2, v[ROT + 2]),
        Step::Turn(1, -v[ROT + 1]),
        Step::Turn(0, -v[ROT]),
        Step::Scale([v[SCALE], v[SCALE + 1], v[SCALE + 2]]),
        Step::Move(pivot.map(|p| -p)),
    ]);
}

fn matrix(steps: &[Step]) -> Matrix {
    let mut m = Matrix::translation([0.0; 3]);
    for step in steps {
        match *step {
            Step::Move(by) => m.translate(by),
            Step::Turn(axis, by) => m.turn(axis, by),
            Step::Scale(by) => m.scale(by),
        }
    }
    m
}

/// Whether what is drawn there has any size, and a place.
fn whole(steps: &[Step]) -> bool {
    let m = matrix(steps);
    let flat = m.c.iter().filter(|c| c.iter().map(|v| v * v).sum::<f32>() < 1e-10).count();
    flat < 2 && m.c.iter().flatten().chain(&m.t).all(|v| v.is_finite())
}

fn walk(steps: &[Step], draw: &mut dyn BlockEntityDrawContext) {
    for step in steps {
        match *step {
            Step::Move(by) => draw.translate(by.map(|v| v / 16.0)),
            Step::Turn(_, 0.0) => {}
            Step::Turn(axis, by) => {
                let mut about = [0.0; 3];
                about[axis] = 1.0;
                draw.rotate_about(about, by.to_degrees(), [0.0; 3]);
            }
            Step::Scale(by) => draw.scale(by),
        }
    }
}

fn draw_look(look: &Look, steps: &[Step], draw: &mut dyn BlockEntityDrawContext) {
    let place = |q: &Quad, m: &Matrix| q.corners.map(|c| m.at(c).map(|v| v / 16.0));
    let light = draw.light();
    let lit = |q: &Quad, draw: &mut dyn BlockEntityDrawContext| {
        let least = u32::from(q.light) * 16;
        draw.set_light((light & 0xFF).max(least) | (light >> 8 & 0xFF).max(least) << 8);
    };
    match look {
        Look::Nothing => {}
        Look::Own(quads, texture) => {
            let m = matrix(steps);
            for q in quads {
                let [u0, v0, u1, v1] = q.uv.map(|v| v / 16.0);
                lit(q, draw);
                draw.textured_quad(*texture, place(q, &m), [[u0, v0], [u0, v1], [u1, v1], [u1, v0]], 0xFF_FFFF);
            }
            draw.set_light(light);
        }
        Look::Sprites(quads) => {
            let m = matrix(steps);
            for q in quads {
                lit(q, draw);
                draw.quad(&q.texture, place(q, &m), q.uv, 0xFF_FFFF);
            }
            draw.set_light(light);
        }
        Look::Item(stack) => {
            draw.push();
            walk(steps, draw);
            draw.translate([0.5; 3]);
            draw.item(stack, ItemDisplayContext::None, None, 0);
            draw.pop();
        }
        Look::Block(key) => {
            draw.push();
            walk(steps, draw);
            draw.block(*key, &[]);
            draw.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::load;
    use crate::anim::play::{Moment, RIGHT_ARM};

    fn emote(body: &str) -> Arc<Animation> {
        let text = format!(r#"{{"animations": {{"e": {{"loop": "hold_on_last_frame", "animation_length": 1, {body}}}}}}}"#);
        load::from_json(&text, "e").unwrap().remove(0).anim
    }

    fn pose(v: [f32; 6]) -> PartPose {
        let mut p = PartPose::default();
        [p.x, p.y, p.z, p.x_rot, p.y_rot, p.z_rot] = v;
        p
    }

    const AT: Moment = Moment { tick: 5.0, looped: false };

    #[test]
    fn leaves_what_no_emote_moves() {
        let anim = emote(r#""bones": {"head": {"rotation": [10, 0, 0]}}"#);
        assert!(!Shown::new(&anim).any());
    }

    #[test]
    fn hangs_bones_on_the_body() {
        let anim = emote(
            r#""bones": {"a": {"position": [0, 1, 0]}, "b": {"position": [0, 2, 0]}},
            "parents": {"a": "right_item", "b": "a", "c": "d", "d": "c"},
            "model": {"a": {"parent": "stone"}, "b": {"parent": "stone"}, "c": {"parent": "stone"}, "d": {}}"#,
        );
        let frame = Frame::new(&anim, AT);
        assert_eq!(frame.custom(0).unwrap().1, Some(play::RIGHT_ITEM));
        // It moves with the one above it.
        let (b, base) = frame.custom(1).unwrap();
        assert_eq!((b[POS + 1], base), (3.0, Some(play::RIGHT_ITEM)));
        assert_eq!(frame.custom(2).unwrap().1, None);
        // Where the arm is, there goes the block.
        let mut shown = Shown::new(&anim);
        let arm = pose([-5.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
        shown.rest[RIGHT_ARM - 1] = arm;
        let mut moved = arm;
        moved.z = -3.0;
        let of = |arm: PartPose| {
            let parts = PosedParts::new(|_| Some(([arm.x, arm.y, arm.z, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0], true))).unwrap();
            matrix(&shown.bone_steps(&frame, 0, &parts).unwrap()).at([8.0, 0.0, 8.0])
        };
        let close = |a: [f32; 3], b: [f32; 3]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3), "{a:?}");
        // At the feet, a pixel up.
        close(of(arm), [0.0, 23.016, 0.0]);
        close(of(moved), [0.0, 23.016, -3.0]);
    }


    #[test]
    fn scaling_an_arm_moves_its_hand_without_stretching_its_held_item() {
        let anim = emote(r#""bones": {"right_arm": {"scale": [2, 2, 2]}}"#);
        assert_eq!(Shown::new(&anim).items, [true, false]);
        let parent = emote(r#""bones": {"torso": {"scale": [2, 2, 2]}}, "parents": {"left_arm": "torso"}"#);
        assert_eq!(Shown::new(&parent).items, [false, true]);
        let mut arm = pose([-5.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
        [arm.x_scale, arm.y_scale, arm.z_scale] = [2.0; 3];
        let m = matrix(&item_steps(&arm, false, false, 0.0, &IDENTITY));
        for col in m.c {
            assert!((col[0].hypot(col[1]).hypot(col[2]) - 1.0).abs() < 1e-5);
        }
        assert!((m.t[1] - 21.75).abs() < 1e-4);
    }
    #[test]
    fn holds_items_as_the_game_does() {
        let arm = pose([-5.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
        let at = |steps: Vec<Step>| matrix(&steps).at([0.0; 3]);
        // A pixel to the middle, ten down the arm and two to the front.
        let [x, y, z] = at(item_steps(&arm, false, false, 0.0, &IDENTITY));
        assert!((x + 6.0).abs() < 1e-3 && (y - 12.0).abs() < 1e-3 && (z + 2.0).abs() < 1e-3, "{x} {y} {z}");
        let [x, ..] = at(item_steps(&arm, false, true, 0.0, &IDENTITY));
        assert!((x + 5.5).abs() < 1e-3, "{x}");
        let mut item = IDENTITY;
        item[POS + 1] = 3.0;
        let [_, y, _] = at(item_steps(&arm, false, false, 0.0, &item));
        assert!((y - 9.0).abs() < 1e-3, "{y}");
    }
}
