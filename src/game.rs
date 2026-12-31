//! What Rustmotes knows while playing: who plays which emote, and what the server can do.

use crate::anim::play::{self, Playing, Transform};
use crate::anim::{BEND, Emote, POS, ROT, SCALE};
use crate::layer::{Looks, Shown};
use crate::library::{From, Library};
use crate::proto::{self, Peer, Received};
use crate::song::{Music, Singer, Song, Voice};
use crate::wire::Writer;
use mod_api::{
    BlockEntityDrawContext, CameraType, ClientHost, EntityRef, EntityRenderState, HumanoidPart, Identifier, ModToast,
    PartPose, PlayerBodyPose, PosedParts, ServerboundPlayPacket, Text,
};
use std::collections::HashMap;
use std::sync::Arc;

/// How long a server has to answer, in ticks.
const PATIENCE: u32 = 100;
/// Remote tracking can resume, but absent players' looping emotes and textures must not
/// accumulate forever. A 20-minute window matches the upstream pending-animation limit.
const DETACHED_TICKS: f64 = 24_000.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Server {
    /// Not in a world.
    #[default]
    None,
    /// Joined, and not asked yet.
    Joined,
    /// Asked this many ticks ago.
    Asked(u32),
    Has(Peer),
    Missing,
}

struct Active {
    playing: Playing,
    /// The server makes the player play it: only the server stops it.
    forced: bool,
    voice: Option<Voice>,
    /// The player in the world, once drawn.
    entity: Option<EntityRef>,
    shown: Shown,
    last_seen: f64,
}

impl Active {
    fn new(playing: Playing, song: Option<Arc<Song>>, forced: bool, now: f64) -> Self {
        let shown = Shown::new(&playing.anim);
        Self { playing, forced, voice: song.map(Voice::new), entity: None, shown, last_seen: now }
    }
}

#[derive(Default)]
struct RemotePlay {
    /// The emote the server is known to have: sent by us, or explicitly started by it.
    sent: Option<u128>,
    pending_stop: bool,
}

impl RemotePlay {
    fn sent(&mut self, id: u128) { self.sent = Some(id); self.pending_stop = false; }
    fn server_play(&mut self, id: u128, forced: bool) -> bool {
        if forced { self.clear(); }
        else if self.pending_stop && self.sent == Some(id) {
            // A delayed echo of the emote we are retiring must not undo a local-only
            // replacement or cancel the pending stop.
            return false;
        } else { self.sent(id); }
        true
    }
    fn stop(&mut self) { self.pending_stop = self.sent.is_some(); }
    fn clear(&mut self) { *self = Self::default(); }
    fn flush(&mut self, send: impl FnOnce(u128) -> bool) {
        if self.pending_stop && let Some(id) = self.sent && send(id) { self.clear(); }
    }
}

#[derive(Default)]
pub struct Game {
    /// Ticks the game has run, without the paused ones.
    pub ticks: f64,
    pub server: Server,
    pub library: Library,
    me: u128,
    remote: RemotePlay,
    players: HashMap<u128, Active>,
    music: Music,
    /// The camera the player had before an emote, and the one Rustmotes gave it.
    camera: Option<(CameraType, CameraType)>,
    looks: Looks,
}

pub enum Refused {
    Moving,
    Forced,
}

fn toast(host: &dyn ClientHost, key: &str) {
    let toast = ModToast::new(Text::literal("Rustmotes")).description(Text::translate(key, Vec::new()));
    if let Err(e) = host.add_toast(toast.token(key)) {
        eprintln!("[rustmotes] {key}: {e:?}");
    }
}

fn send(host: &mut dyn ClientHost, channel: &str, data: &[u8]) -> Result<(), mod_api::SendPacketError> {
    let mut w = Writer::default();
    w.string(channel);
    w.bytes(data);
    let id = Identifier::parse("minecraft:custom_payload").expect("a fixed id");
    host.send_packet(ServerboundPlayPacket::new(id, w.0))
}

impl Game {
    pub fn joined(&mut self, host: &dyn ClientHost, uuid: u128) {
        // Reconfiguration/respawn can create a new session before an old logout callback.
        self.restore_camera(host);
        self.library.left_server();
        self.remote.clear();
        self.me = uuid;
        self.players.clear();
        self.server = Server::Joined;
    }

    pub fn left(&mut self, host: &dyn ClientHost) {
        self.restore_camera(host);
        self.remote.clear();
        self.players.clear();
        self.library.left_server();
        self.server = Server::None;
    }

    /// The game's own models may have changed.
    pub fn reload(&mut self) {
        self.looks.stale = true;
    }

    pub fn has_server(&self) -> bool {
        matches!(self.server, Server::Has(_))
    }

    pub fn tick(&mut self, host: &mut dyn ClientHost) {
        self.greet(host);
        self.looks.tick(host, self.players.values().map(|a| (&a.shown, &*a.playing.anim)));
        if host.is_paused() {
            return;
        }
        self.ticks += 1.0;
        self.expire_players();
        self.sing(host);
        if self.playing_self().is_some() {
            if !may_play(host) {
                self.stop(host);
            }
        } else {
            self.restore_camera(host);
            self.remote.stop();
        }
        if self.remote.pending_stop && (self.ticks as u64).is_multiple_of(20) {
            self.flush_remote_stop(host);
        }
    }

    fn expire_players(&mut self) {
        let (now, me) = (self.ticks, self.me);
        self.players.retain(|id, a| a.playing.moment(now).is_some()
            && (*id == me || a.entity.is_some() || now - a.last_seen <= DETACHED_TICKS));
    }

    /// Asks the server whether it has Emotecraft, and tells the player.
    fn greet(&mut self, host: &mut dyn ClientHost) {
        match &mut self.server {
            Server::Joined => {
                let asked = send(host, "minecraft:register", proto::CHANNEL.as_bytes())
                    .and_then(|()| send(host, proto::CHANNEL, &proto::config()));
                match asked {
                    Ok(()) => self.server = Server::Asked(0),
                    // Too early: again next tick.
                    Err(mod_api::SendPacketError::NotInPlay) => {}
                    Err(e) => {
                        eprintln!("[rustmotes] could not ask the server about Emotecraft: {e:?}");
                        self.server = Server::Missing;
                    }
                }
            }
            Server::Asked(ticks) => {
                *ticks += 1;
                if *ticks > PATIENCE {
                    self.server = Server::Missing;
                    tell(host, "rustmotes.server.missing", "gray");
                }
            }
            _ => {}
        }
    }

    pub fn received(&mut self, host: &mut dyn ClientHost, data: &[u8]) {
        let packet = match proto::read(data) {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(why) => return eprintln!("[rustmotes] a packet of the server was left out: {why}"),
        };
        match packet {
            Received::Config(peer) => {
                let first = !self.has_server();
                let old = peer.outdated();
                self.server = Server::Has(peer);
                if first {
                    let (key, colour) = if old {
                        ("emotecraft.different_server", "red")
                    } else {
                        ("rustmotes.server.has", "green")
                    };
                    tell(host, key, colour);
                }
            }
            Received::Play { player, anim, song, tick, forced } => {
                let playing = Playing::new(anim, self.ticks, tick);
                let id = playing.anim.id;
                if player == self.me && !self.remote.server_play(id, forced) { return; }
                self.players.insert(player, Active::new(playing, song, forced && player == self.me, self.ticks));
                if player == self.me {
                    self.turn_camera(host);
                }
            }
            Received::Stop { player, emote, forced } => {
                if player == self.me && self.remote.sent == Some(emote) { self.remote.clear(); }
                if self.players.get(&player).is_some_and(|a| a.playing.anim.id == emote) {
                    self.players.remove(&player);
                    if player == self.me {
                        self.restore_camera(host);
                        if !forced {
                            toast(host, "emotecraft.blockedEmote");
                        }
                    }
                }
            }
            Received::Offer { emote, icon } => self.library.add(host, emote, icon, From::Server),
            Received::Withdraw(ids) => self.library.withdraw(&ids),
        }
    }

    pub fn playing_self(&self) -> Option<u128> {
        self.players.get(&self.me).map(|a| a.playing.anim.id)
    }

    /// A server that keeps track of who plays what puts the sender in itself.
    fn named(&self) -> Option<u128> {
        match &self.server {
            Server::Has(peer) if peer.tracks_play() => None,
            _ => Some(self.me),
        }
    }

    pub fn play(&mut self, host: &mut dyn ClientHost, emote: &Emote) -> Result<(), Refused> {
        if self.players.get(&self.me).is_some_and(|a| a.forced) {
            toast(host, "emotecraft.cant.override.forced");
            return Err(Refused::Forced);
        }
        if !may_play(host) {
            return Err(Refused::Moving);
        }
        let mut sent = false;
        if let Server::Has(peer) = &self.server
            && peer.takes_emotes()
        {
            let songs = peer.takes_songs();
            match proto::play(peer, emote, 0.0, self.named()) {
                Some(bytes) => {
                    if songs && emote.song.is_some() && !proto::has_song(&bytes, self.named()) {
                        toast(host, "emotecraft.song_too_big_to_send");
                    }
                    match send(host, proto::CHANNEL, &bytes) {
                        Ok(()) => sent = true,
                        Err(e) => eprintln!("[rustmotes] the emote was not sent: {e:?}"),
                    }
                }
                None => toast(host, "rustmotes.too_big"),
            }
        }
        if sent { self.remote.sent(emote.id()); }
        else {
            // A local-only replacement must retire the previously relayed emote, not
            // leave every other client playing the old loop forever.
            self.remote.stop();
            self.flush_remote_stop(host);
        }
        let playing = Playing::new(emote.anim.clone(), self.ticks, 0.0);
        self.players.insert(self.me, Active::new(playing, emote.song.clone(), false, self.ticks));
        self.turn_camera(host);
        Ok(())
    }

    /// Stops the player's own emote. False when there is none, or the server forces it.
    pub fn stop(&mut self, host: &mut dyn ClientHost) -> bool {
        if self.players.get(&self.me).is_none_or(|a| a.forced) { return false; }
        self.players.remove(&self.me);
        self.remote.stop();
        self.flush_remote_stop(host);
        self.restore_camera(host);
        true
    }

    fn flush_remote_stop(&mut self, host: &mut dyn ClientHost) {
        let named = self.named();
        let Server::Has(peer) = &self.server else { return };
        self.remote.flush(|id| match send(host, proto::CHANNEL, &proto::stop(peer, id, named)) {
            Ok(()) => true,
            Err(e) => { eprintln!("[rustmotes] the stop was not sent: {e:?}"); false }
        });
    }

    fn turn_camera(&mut self, host: &dyn ClientHost) {
        let wanted = match host.setting_choice("camera") {
            Some(1) => CameraType::ThirdPersonBack,
            Some(2) => CameraType::FirstPerson,
            _ => CameraType::ThirdPersonFront,
        };
        let now = host.camera_type();
        if now.is_first_person() && !wanted.is_first_person() {
            self.camera = Some((now, wanted));
            host.set_camera_type(wanted);
        }
    }

    fn restore_camera(&mut self, host: &dyn ClientHost) {
        if let Some((before, given)) = self.camera.take() {
            if host.camera_type() == given {
                host.set_camera_type(before);
            }
        }
    }

    /// The songs of everyone who plays an emote with one.
    fn sing(&mut self, host: &dyn ClientHost) {
        if self.music.measures_nothing() {
            let next = self.library.entries.iter().filter_map(|e| e.emote.song.as_ref()).find(|s| !s.measured());
            if let Some(song) = next {
                self.music.measure(song.clone());
            }
        }
        let (now, me) = (self.ticks, self.me);
        let own = host.local_player().map(|p| p.entity());
        let singers = self.players.iter_mut().filter_map(|(id, a)| {
            let entity = if *id == me { own } else { a.entity };
            let tick = a.playing.moment(now)?.tick;
            Some(Singer { voice: a.voice.as_mut()?, tick, entity, own: *id == me })
        });
        self.music.tick(host, singers);
    }

    /// Remembers which entity a player is.
    pub fn seen(&mut self, player: u128, entity: EntityRef) {
        if let Some(a) = self.players.get_mut(&player) {
            a.entity = Some(entity);
            a.last_seen = self.ticks;
        }
    }

    /// A network ID can immediately be assigned to another player. Keep the emote by UUID so it
    /// can resume when the same player comes back into view, but don't render or play audio for
    /// an entity handle the client has retired.
    pub fn unseen(&mut self, player: u128, entity: EntityRef) {
        if let Some(active) = self.players.get_mut(&player)
            && active.entity == Some(entity)
        {
            active.entity = None;
            active.shown.entity = None;
            active.last_seen = self.ticks;
        }
    }

    /// Draws the models and the moved items of the emote of the player drawn as `entity`. Tells whether
    /// it moves what the main and the other hand hold: those items it drew itself.
    pub fn draw(
        &mut self,
        entity: &EntityRenderState,
        parts: &PosedParts,
        slim: bool,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> [bool; 2] {
        let now = self.ticks + f64::from(entity.partial);
        let Some(a) = self.players.values_mut().find(|a| a.shown.entity == Some(entity.id) && a.shown.any()) else {
            return [false; 2];
        };
        let Some(m) = a.playing.moment(now) else { return [false; 2] };
        let frame = play::Frame::new(&a.playing.anim, m);
        a.shown.draw(&frame, &self.looks, entity, parts, slim, draw)
    }

    /// Poses a player's body where their emote is, `partial` of a tick after the last one.
    pub fn pose(&mut self, host: &dyn ClientHost, player: u128, entity: u32, partial: f32, pose: &mut PlayerBodyPose) {
        let Some(active) = self.players.get_mut(&player) else { return };
        let Some(m) = active.playing.moment(self.ticks + f64::from(partial)) else { return };
        let frame = play::Frame::new(&active.playing.anim, m);
        // Every number is finite by now, and every part one that can be posed.
        if frame.moves(play::BODY) {
            let t = frame.bone(play::BODY, play::IDENTITY);
            let _ = pose.set_root(part_pose(t, [0.0; 3], 0.0));
        }
        for (part, bone, bends) in [
            (HumanoidPart::Head, play::HEAD, false),
            (HumanoidPart::Body, play::TORSO, true),
            (HumanoidPart::RightArm, play::RIGHT_ARM, true),
            (HumanoidPart::LeftArm, play::LEFT_ARM, true),
            (HumanoidPart::RightLeg, play::RIGHT_LEG, true),
            (HumanoidPart::LeftLeg, play::LEFT_LEG, true),
        ] {
            if !frame.moves(bone) {
                continue;
            }
            let (Some(rest), Some(v)) = (pose.at_rest(part), pose.vanilla(part)) else { continue };
            let from = [
                v.x_rot, v.y_rot - rest.y_rot, v.z_rot, v.x - rest.x, rest.y - v.y, v.z - rest.z, v.x_scale,
                v.y_scale, v.z_scale, 0.0,
            ];
            let t = frame.bone(bone, from);
            let _ = pose.set(part, part_pose(t, [rest.x, rest.y, rest.z], rest.y_rot));
            if bends && t[BEND] != 0.0 {
                let _ = pose.set_bend(part, 0.0, t[BEND]);
            }
        }
        active.shown.posed(entity, pose);
        if let Some(e) = active.entity.filter(|_| active.shown.moves_items()) {
            active.shown.hold(host, e);
        }
    }
}

pub fn part_pose(t: Transform, at: [f32; 3], y_rot: f32) -> PartPose {
    let mut p = PartPose::default();
    [p.x, p.y, p.z] = [t[POS] + at[0], at[1] - t[POS + 1], t[POS + 2] + at[2]];
    [p.x_rot, p.y_rot, p.z_rot] = [t[ROT], t[ROT + 1] + y_rot, t[ROT + 2]];
    [p.x_scale, p.y_scale, p.z_scale] = [t[SCALE], t[SCALE + 1], t[SCALE + 2]];
    p
}

fn tell(host: &mut dyn ClientHost, key: &str, colour: &str) {
    let single_player = host.client_session().client_server().is_some_and(|s| s.integrated_local);
    if single_player || host.setting_bool("join_message") == Some(false) {
        return;
    }
    let mut style = mod_api::text::TextStyle::default();
    style.color = Some(colour.into());
    let line = Text::literal("[Rustmotes] ").append(Text::translate(key, Vec::new()).with_style(style));
    if let Err(e) = host.chat_line_tagged("server", line) {
        eprintln!("[rustmotes] {e:?}");
    }
}

/// Whether the player stands still enough to play an emote.
fn may_play(host: &dyn ClientHost) -> bool {
    let Some(me) = host.local_player().map(|p| p.entity()) else { return false };
    let threshold = host.setting_f64("stop_speed").unwrap_or(0.04);
    let (Some(now), Some(before)) = (me.position(host), me.previous_position(host)) else {
        return true;
    };
    // Falling counts a quarter: Emotecraft's `yRatio` of 0.75.
    let moved = [now[0] - before[0], (now[1] - before[1]) * 0.25, now[2] - before[2]];
    let far = moved.iter().map(|d| d * d).sum::<f64>().sqrt();
    let standing = host.setting_bool("check_pose") == Some(false)
        || matches!(me.pose(host), None | Some("standing"));
    far <= threshold && standing
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::CameraHost;
    use mod_api::WorldEpoch;
    use std::cell::Cell;


    #[test]
    fn pending_stop_targets_only_the_last_successfully_sent_emote() {
        let mut remote = RemotePlay::default();
        remote.sent(10);
        remote.stop(); // A new emote is local-only, not sent.
        remote.flush(|id| { assert_eq!(id, 10); false });
        assert_eq!(remote.sent, Some(10));
        remote.flush(|id| { assert_eq!(id, 10); true });
        assert!(remote.sent.is_none());
        remote.sent(20);
        remote.stop();
        remote.sent(30); // A successful replacement invalidates a pending stop.
        remote.flush(|_| panic!("would stop replacement"));
        assert_eq!(remote.sent, Some(30));
        remote.stop();
        assert!(!remote.server_play(30, false)); // A delayed echo cannot undo the stop.
        assert!(remote.pending_stop);
        assert!(remote.server_play(40, false)); // A non-forced server play is stoppable.
        remote.stop();
        remote.flush(|id| { assert_eq!(id, 40); true });
        assert!(remote.sent.is_none());
        assert!(remote.server_play(50, true)); // Forced playback only the server can stop.
        assert!(remote.sent.is_none());
    }

    #[test]
    fn detached_looping_players_expire_without_retiring_active_or_local_players() {
        let mut game = Game::default();
        game.me = 1;
        let emote = crate::anim::load::from_json(include_str!("emotes/cat.json"), "cat").unwrap().remove(0);
        for id in [1, 2, 3] {
            let mut active = Active::new(Playing::new(emote.anim.clone(), 0.0, 0.0), None, false, 0.0);
            if id == 3 { active.entity = Some(EntityRef::new(WorldEpoch::new(1), 3)); }
            game.players.insert(id, active);
        }
        game.ticks = DETACHED_TICKS + 1.0;
        game.expire_players();
        assert!(game.players.contains_key(&1));
        assert!(!game.players.contains_key(&2));
        assert!(game.players.contains_key(&3));
    }
    #[test]
    fn disconnect_restores_only_the_camera_the_mod_changed() {
        let mut game = Game::default();
        let host = CameraHost(Cell::new(CameraType::FirstPerson));
        game.turn_camera(&host);
        assert_eq!(host.0.get(), CameraType::ThirdPersonFront);
        game.left(&host);
        assert_eq!(host.0.get(), CameraType::FirstPerson);
        game.turn_camera(&host);
        host.0.set(CameraType::ThirdPersonBack); // The player used F5.
        game.left(&host);
        assert_eq!(host.0.get(), CameraType::ThirdPersonBack);
        assert!(game.camera.is_none());
    }

    #[test]
    fn retiring_an_entity_clears_its_ephemeral_handles_but_not_another_player() {
        let mut game = Game::default();
        let emote = crate::anim::load::from_json(include_str!("emotes/cat.json"), "cat").unwrap().remove(0);
        let id = EntityRef::new(WorldEpoch::new(1), 42);
        let replacement = EntityRef::new(WorldEpoch::new(1), 50);
        for (player, current) in [(1, id), (2, replacement)] {
            let mut active = Active::new(Playing::new(emote.anim.clone(), 0.0, 0.0), None, false, 0.0);
            active.entity = Some(current);
            active.shown.entity = Some(current.id());
            game.players.insert(player, active);
        }
        game.unseen(1, id);
        assert!(game.players[&1].entity.is_none());
        assert!(game.players[&1].shown.entity.is_none());
        assert_eq!(game.players[&2].entity, Some(replacement));
        assert_eq!(game.players[&2].shown.entity, Some(50));
        game.seen(1, replacement);
        game.unseen(1, id); // A stale callback for a different handle.
        assert_eq!(game.players[&1].entity, Some(replacement));
    }
}
