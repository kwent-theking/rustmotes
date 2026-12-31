//! Emotecraft's packets on the `emotecraft:emote` channel, as version 3.6.0 writes and reads them.

use crate::anim::{Animation, Emote, codec, legacy, play};
use crate::wire::{Reader, Res, Writer, bad};
use crate::song::Song;
use std::sync::Arc;

pub const CHANNEL: &str = "emotecraft:emote";
/// The most bytes a client may put in one custom payload.
/// Its channel's name counts too.
pub const MAX_SENT: usize = 32_767 - 32;

const PROTOCOL: i32 = 8;

const STREAM: u8 = 1;
const REMOVE: u8 = 2;
const CONFIG: u8 = 8;
const STOP: u8 = 10;
const FILE: u8 = 0x10;

const ANIMATION: u8 = 0x99;
/// The format before 3.0, for a side that doesn't name the one above.
const OLD_ANIMATION: u8 = 0;
const PLAYER_DATA: u8 = 1;
const SONG: u8 = 3;
const REMOVE_IDS: u8 = 5;
const DISCOVERY: u8 = 8;
const STOP_ID: u8 = 10;
const HEADER: u8 = 0x11;
const ICON: u8 = 0x12;
/// A server that names this knows who plays what, and puts the sender's id on a packet itself.
const TRACKS_PLAY: u8 = 0x80;

/// What this client reads and writes: each part's id and version.
const VERSIONS: [(u8, u8); 9] = [
    (ANIMATION, codec::VERSION),
    (OLD_ANIMATION, legacy::VERSION),
    (PLAYER_DATA, 1),
    (DISCOVERY, PROTOCOL as u8),
    (STOP_ID, 1),
    (SONG, 3),
    (HEADER, 2),
    (ICON, 0x13),
    (REMOVE_IDS, 0),
];

/// What the server said it reads and writes.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer(Vec<(u8, u8)>);

impl Peer {
    fn version(&self, id: u8) -> Option<u8> {
        self.0.iter().find(|(i, _)| *i == id).map(|(_, v)| *v)
    }
    pub fn tracks_play(&self) -> bool {
        self.version(TRACKS_PLAY).is_some_and(|v| v != 0)
    }
    /// The id and version an animation goes in: the newest both sides know.
    fn animation(&self) -> Option<(u8, u8)> {
        let (id, ours, theirs) = match self.version(ANIMATION) {
            Some(v) => (ANIMATION, codec::VERSION, v),
            None => (OLD_ANIMATION, legacy::VERSION, self.version(OLD_ANIMATION)?),
        };
        // Java's bytes have a sign.
        (1..128).contains(&theirs).then(|| (id, ours.min(theirs)))
    }
    /// Whether Rustmotes knows a format it takes emotes in.
    pub fn takes_emotes(&self) -> bool {
        self.animation().is_some()
    }
    /// Whether it is an older Emotecraft, which may not show an emote whole
    /// (`ClientPacketManager.isInstanceOutdatedForStreaming`).
    pub fn outdated(&self) -> bool {
        [(ANIMATION, codec::VERSION), (SONG, 3)].iter().any(|(id, ours)| self.version(*id).is_none_or(|v| v < *ours))
    }
    /// Whether it takes songs in Opus.
    pub fn takes_songs(&self) -> bool {
        self.version(SONG).is_some_and(|v| (3..128).contains(&v))
    }
    /// The version of its packets.
    fn protocol(&self) -> i32 {
        self.version(DISCOVERY).map_or(PROTOCOL, i32::from)
    }
    #[cfg(test)]
    pub fn new(versions: &[(u8, u8)]) -> Self {
        Self(versions.to_vec())
    }
}

#[cfg(test)]
impl Default for Peer {
    /// Another one as new as this.
    fn default() -> Self {
        Self(VERSIONS.to_vec())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Received {
    /// The server has Emotecraft, and this is what it reads.
    Config(Peer),
    Play { player: u128, anim: Arc<Animation>, song: Option<Arc<Song>>, tick: f32, forced: bool },
    Stop { player: u128, emote: u128, forced: bool },
    /// An emote of the server's own.
    Offer { emote: Emote, icon: Option<Vec<u8>> },
    Withdraw(Vec<u128>),
}

struct Packet {
    out: Writer,
    parts: u8,
}

impl Packet {
    fn new(purpose: u8, protocol: i32) -> Self {
        let mut out = Writer::default();
        out.i32(protocol);
        out.u8(purpose);
        out.u8(0);
        Self { out, parts: 0 }
    }
    fn part(mut self, id: u8, version: u8, body: impl FnOnce(&mut Writer)) -> Self {
        let mut w = Writer::default();
        body(&mut w);
        self.out.bytes(&[id, version]);
        self.out.i32(w.0.len() as i32);
        self.out.bytes(&w.0);
        self.parts += 1;
        self
    }
    fn player(self, player: Option<u128>, peer: &Peer) -> Self {
        let version = peer.version(PLAYER_DATA).unwrap_or(0).min(1);
        match player {
            Some(id) => self.part(PLAYER_DATA, version, |w| {
                w.uuid(id);
                if version >= 1 {
                    w.bool(false);
                }
            }),
            None => self,
        }
    }
    fn done(mut self) -> Vec<u8> {
        self.out.0[5] = self.parts;
        self.out.0
    }
}

pub fn config() -> Vec<u8> {
    Packet::new(CONFIG, PROTOCOL)
        .part(DISCOVERY, PROTOCOL as u8, |w| {
            w.i32(VERSIONS.len() as i32);
            VERSIONS.iter().for_each(|(id, version)| w.bytes(&[*id, *version]));
        })
        .done()
}

/// Plays an emote. Its song is left out where it would make the packet too big, as Emotecraft does:
/// [`has_song`] tells. An animation too big by itself goes with fewer keyframes. `None` when even that is
/// too big, or `peer` takes no format there is.
pub fn play(peer: &Peer, emote: &Emote, tick: f32, player: Option<u128>) -> Option<Vec<u8>> {
    let (id, version) = peer.animation()?;
    let packet = |anim: &Animation, song: Option<&Arc<Song>>| {
        let p = Packet::new(STREAM, peer.protocol())
            .part(id, version, |w| {
                if id == ANIMATION {
                    w.f32(tick);
                    codec::write(w, anim, version);
                } else {
                    w.i32(tick as i32);
                    legacy::write(w, anim, version);
                }
            })
            .player(player, peer);
        match song.filter(|_| peer.takes_songs()) {
            Some(s) => p.part(SONG, 3, |w| s.write(w)),
            None => p,
        }
        .done()
    };
    let fits = |p: &Vec<u8>| p.len() <= MAX_SENT;
    Some(packet(&emote.anim, emote.song.as_ref()))
        .filter(fits)
        .or_else(|| Some(packet(&emote.anim, None)).filter(fits))
        .or_else(|| {
            [0.002, 0.01, 0.03, 0.08]
                .into_iter()
                .map(|by| packet(&play::simplified(&emote.anim, by), None))
                .find(fits)
        })
}

/// Whether a packet of [`play`] carries a song: it is the last part, after the ones that always go.
pub fn has_song(packet: &[u8], player: Option<u128>) -> bool {
    packet.get(5).is_some_and(|n| *n > 1 + u8::from(player.is_some()))
}

pub fn stop(peer: &Peer, emote: u128, player: Option<u128>) -> Vec<u8> {
    Packet::new(STOP, peer.protocol()).player(player, peer).part(STOP_ID, 1, |w| w.uuid(emote)).done()
}

/// Reads a packet from the server. `Ok(None)` is one there is nothing to do for.
pub fn read(bytes: &[u8]) -> Res<Option<Received>> {
    let mut r = Reader::new(bytes);
    if r.i32()? > PROTOCOL {
        return bad("the server speaks a newer Emotecraft");
    }
    let purpose = r.u8()?;
    let count = r.u8()?;
    let mut versions = None;
    let mut anim = None;
    let (mut player, mut forced, mut stopped) = (None, false, None);
    let mut texts: [String; 3] = Default::default();
    let (mut song, mut icon, mut removed) = (None, None, Vec::new());
    for _ in 0..count {
        let (id, version) = (r.u8()?, r.u8()?);
        let size = r.int_count()?;
        let body = r.bytes(size)?;
        let mut b = Reader::new(body);
        match id {
            DISCOVERY => {
                let n = b.int_count()?;
                let list: Res<Vec<_>> = (0..n).map(|_| Ok((b.u8()?, b.u8()?))).collect();
                versions = Some(Peer(list?));
            }
            ANIMATION => {
                let tick = b.f32()?;
                anim = Some((tick, Arc::new(codec::read(&mut b, version)?)));
            }
            OLD_ANIMATION => {
                let tick = b.i32()? as f32;
                anim = Some((tick, Arc::new(legacy::read(&mut b, version)?)));
            }
            PLAYER_DATA => {
                player = Some(b.uuid()?);
                forced = version >= 1 && b.bool()?;
            }
            STOP_ID => stopped = Some(b.uuid()?),
            HEADER => {
                for t in &mut texts {
                    *t = crate::anim::load::plain_text(Some(&crate::json::Json::Str(b.int_string()?)));
                }
            }
            SONG if version == 3 => match Song::read(&mut b) {
                Ok(s) => song = Some(Arc::new(s)),
                Err(why) => eprintln!("[rustmotes] a song was left out: {why}"),
            },
            ICON => {
                // An icon is optional. A broken icon must not discard the entire emote.
                if let Ok(n) = b.i32()
                    && (n > 0 || (n < 0 && version >= 0x13))
                {
                    icon = b.bytes(n.unsigned_abs() as usize).ok().map(<[u8]>::to_vec);
                }
            }
            REMOVE_IDS => {
                let n = b.count()?;
                removed = (0..n).map(|_| b.uuid()).collect::<Res<_>>()?;
            }
            _ => {}
        }
    }
    Ok(match purpose {
        CONFIG => versions.map(Received::Config),
        STREAM => {
            let (Some((tick, anim)), Some(player)) = (anim, player) else {
                return bad("an emote without its animation or its player");
            };
            let tick = if tick.is_finite() { tick.max(0.0) } else { 0.0 };
            Some(Received::Play { player, anim, song, tick, forced })
        }
        STOP => match (stopped, player) {
            (Some(emote), Some(player)) => Some(Received::Stop { player, emote, forced }),
            _ => return bad("a stop without its emote or its player"),
        },
        FILE => anim.map(|(_, anim)| {
            let [name, description, author] = texts;
            Received::Offer { emote: Emote { name, description, author, anim, song }, icon }
        }),
        REMOVE => Some(Received::Withdraw(removed)),
        _ => None,
    })
}

#[cfg(test)]
mod bugfix_tests {
    use super::*;
    #[test]
    fn a_truncated_optional_icon_does_not_discard_the_emote() {
        let e = crate::anim::load::from_json(include_str!("emotes/cat.json"), "cat").unwrap().remove(0);
        let bytes = Packet::new(FILE, PROTOCOL)
            .part(ANIMATION, codec::VERSION, |w| { w.f32(0.0); codec::write(w, &e.anim, codec::VERSION); })
            .part(ICON, 0x13, |w| w.u8(42)).done();
        assert!(matches!(read(&bytes).unwrap(), Some(Received::Offer { emote, icon: None }) if emote.id()==e.id()));
        assert!(!has_song(&[], None));
        let p = play(&Peer::default(), &e, -100.0, Some(1)).unwrap();
        assert!(matches!(read(&p).unwrap(), Some(Received::Play { tick, .. }) if tick == 0.0));
    }
}
