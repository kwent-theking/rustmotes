//! The emotes a player can pick from: the ones that come with Rustmotes, the player's own files and
//! the ones a server offers, with the wheel and the keys they are on.

use crate::anim::{Emote, load};
use crate::json::Json;
use crate::proto;
use crate::song::Song;
use crate::wire::{parse_uuid, uuid_text};
use mod_api::{DynamicTextureAddress, DynamicTextureError, DynamicTextureFilter, DynamicTextureSampler};
use mod_api::{ClientHost, ConfigEntryKind, ConfigPath, Identifier};
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

pub const PAGES: usize = 15;
pub const SLOTS: usize = 8;

macro_rules! built_in {
    ($($name:literal)*) => { [$(($name, include_str!(concat!("emotes/", $name, ".json")))),*] };
}

const BUILT_IN: [(&str, &str); 16] = built_in!(
    "cat" "waving" "clap" "point" "here" "palm" "crying" "backflip" "twerk" "kazotsky_kick"
    "club_penguin_dance" "roblox_potion_dance" "caramell_dance" "take_the_l" "lets_groove"
    "rock_paper_scissors"
);

const SAVED: &str = "saved/wheel.json";
const README: &str = "saved/readme.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    BuiltIn,
    File,
    Server,
}

pub struct Entry {
    pub emote: Arc<Emote>,
    pub from: From,
    /// The sprite of its icon, with the image's side in pixels.
    pub icon: Option<(String, f32)>,
}

pub struct Library {
    pub entries: Vec<Entry>,
    pub wheel: [[Option<u128>; SLOTS]; PAGES],
    pub keys: Vec<(String, u128)>,
    /// Files still to read, one a tick, so that none of it stalls a frame.
    built_in: VecDeque<usize>,
    files: VecDeque<String>,
    icons: HashMap<u128, Icon>,
    fresh: Vec<Entry>,
    scanning: bool,
    loaded: bool,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            wheel: [[None; SLOTS]; PAGES],
            keys: Vec::new(),
            built_in: (0..BUILT_IN.len()).collect(),
            files: VecDeque::new(),
            icons: HashMap::new(),
            fresh: Vec::new(),
            scanning: false,
            loaded: false,
        }
    }
}

fn translated(host: &dyn ClientHost, text: &str) -> String {
    let key = text.starts_with("emotecraft.") || text.starts_with("rustmotes.");
    key.then(|| host.translate(text)).flatten().unwrap_or_else(|| text.to_owned())
}

/// The texts of an emote as shown, in the player's language where it names a translation.
fn shown(host: &dyn ClientHost, mut e: Emote) -> Arc<Emote> {
    for t in [&mut e.name, &mut e.description, &mut e.author] {
        *t = translated(host, t);
    }
    Arc::new(e)
}

impl Library {
    pub fn get(&self, id: u128) -> Option<&Entry> {
        self.entries.iter().find(|e| e.emote.id() == id)
    }

    /// Finds an emote by its id, or its name without regard to case or spaces.
    pub fn named(&self, text: &str) -> Option<&Entry> {
        let plain = |s: &str| -> String {
            s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
        };
        if let Some(e) = parse_uuid(text).and_then(|id| self.get(id)) {
            return Some(e);
        }
        let wanted = plain(text);
        self.entries.iter().find(|e| plain(&e.emote.name) == wanted)
    }

    pub fn add(&mut self, host: &mut dyn ClientHost, emote: Emote, icon: Option<Vec<u8>>, from: From) {
        if self.get(emote.id()).is_none() {
            let entry = self.entry(host, emote, icon, from);
            self.entries.push(entry);
        }
    }

    fn entry(&mut self, host: &mut dyn ClientHost, emote: Emote, icon: Option<Vec<u8>>, from: From) -> Entry {
        let id = emote.id();
        let icon = icon.and_then(|file| self.icon(id, &file, |replace| make_icon(host, id, &file, replace)));
        Entry { emote: shown(host, emote), from, icon }
    }

    // A corrupt icon or rejected upload must not poison all future rescans for this UUID.
    // Keep the last successful texture identity; compare file contents to detect edits.
    fn icon(
        &mut self, id: u128, file: &[u8], make: impl FnOnce(bool) -> Option<(String, f32)>,
    ) -> Option<(String, f32)> {
        let mut hash = DefaultHasher::new();
        file.hash(&mut hash);
        let fingerprint = hash.finish();
        if let Some(known) = self.icons.get(&id).filter(|known| known.fingerprint == fingerprint) {
            return Some(known.sprite.clone());
        }
        let sprite = make(self.icons.contains_key(&id))?;
        self.icons.insert(id, Icon { fingerprint, sprite: sprite.clone() });
        Some(sprite)
    }

    pub fn withdraw(&mut self, ids: &[u128]) {
        self.entries.retain(|e| e.from != From::Server || !ids.contains(&e.emote.id()));
    }

    pub fn left_server(&mut self) {
        self.entries.retain(|e| e.from != From::Server);
    }

    /// Looks for the player's own emote files again.
    pub fn rescan(&mut self, host: &dyn ClientHost) {
        self.files.clear();
        self.fresh.clear();
        self.scanning = true;
        self.scan(host, "", 0);
    }

    fn scan(&mut self, host: &dyn ClientHost, folder: &str, depth: u32) {
        let Some(path) = (if folder.is_empty() { Some(ConfigPath::root()) } else { ConfigPath::new(folder).ok() })
        else {
            return;
        };
        let mut after: Option<String> = None;
        while let Ok(page) = host.data_files().list(&path, after.as_deref(), 100) {
            let Some(last) = page.last() else { return };
            after = Some(last.name.clone());
            for e in page {
                let full = if folder.is_empty() { e.name.clone() } else { format!("{folder}/{}", e.name) };
                if e.stat.kind == ConfigEntryKind::Folder {
                    if depth < 4 && full != "saved" {
                        self.scan(host, &full, depth + 1);
                    }
                } else if full.ends_with(".json") || full.ends_with(".emotecraft") {
                    self.files.push_back(full);
                }
            }
        }
    }

    /// One step of loading. Called every tick.
    pub fn tick(&mut self, host: &mut dyn ClientHost) {
        if let Some(i) = self.built_in.pop_front() {
            let (name, text) = BUILT_IN[i];
            match load::from_json(text, name) {
                Ok(emotes) => {
                    for emote in emotes {
                        let icon = Some((format!("rustmotes:icon/{name}"), 256.0));
                        self.entries.push(Entry { emote: shown(host, emote), from: From::BuiltIn, icon });
                    }
                }
                Err(why) => eprintln!("[rustmotes] {name}: {why}"),
            }
        } else if !self.loaded {
            self.loaded = true;
            self.open(host);
            self.rescan(host);
        } else if let Some(file) = self.files.pop_front() {
            for (emote, icon) in read_file(host, &file) {
                if !self.fresh.iter().any(|e| e.emote.id() == emote.id()) {
                    let entry = self.entry(host, emote, icon, From::File);
                    self.fresh.push(entry);
                }
            }
        } else if self.scanning {
            self.scanning = false;
            self.entries.retain(|e| e.from != From::File);
            let fresh = std::mem::take(&mut self.fresh);
            for e in fresh {
                if self.get(e.emote.id()).is_none() {
                    self.entries.push(e);
                }
            }
        }
    }

    fn open(&mut self, host: &dyn ClientHost) {
        let files = host.data_files();
        let path = |p| ConfigPath::new(p).expect("a fixed path");
        if files.stat(&path(README)).ok().flatten().is_none() {
            let text = include_str!("emotes/readme.txt");
            if let Err(e) = files.write(&path(README), text.as_bytes()) {
                eprintln!("[rustmotes] the emotes folder could not be made: {e:?}");
            }
        }
        let saved = files.read(&path(SAVED)).ok().and_then(|b| String::from_utf8(b).ok());
        match saved.and_then(|t| Json::parse(&t).ok()) {
            Some(json) => {
                let id = |j: &Json| j.str().and_then(parse_uuid);
                for (page, slots) in self.wheel.iter_mut().zip(json.get("wheel").map_or(&[][..], Json::items)) {
                    for (slot, j) in page.iter_mut().zip(slots.items()) {
                        *slot = id(j);
                    }
                }
                self.keys = json
                    .get("keys")
                    .map_or(&[][..], Json::entries)
                    .iter()
                    .filter_map(|(k, j)| Some((k.clone(), id(j)?)))
                    .collect();
            }
            // The first start: the emotes that come with Rustmotes, so the wheel is not empty.
            None => {
                for (i, e) in self.entries.iter().enumerate().take(2 * SLOTS) {
                    self.wheel[i / SLOTS][i % SLOTS] = Some(e.emote.id());
                }
            }
        }
    }

    pub fn save(&self, host: &dyn ClientHost) {
        let text = |id: &u128| Json::Str(uuid_text(*id));
        let used = self.wheel.iter().rposition(|p| p.iter().any(Option::is_some)).map_or(1, |i| i + 1);
        let wheel = self.wheel[..used]
            .iter()
            .map(|p| Json::Arr(p.iter().map(|s| s.as_ref().map_or(Json::Null, text)).collect()));
        let keys = self.keys.iter().map(|(k, id)| (k.clone(), text(id))).collect();
        let json = Json::Obj(vec![("wheel".into(), Json::Arr(wheel.collect())), ("keys".into(), Json::Obj(keys))]);
        let mut out = String::new();
        json.write(&mut out);
        let path = ConfigPath::new(SAVED).expect("a fixed path");
        if let Err(e) = host.data_files().write(&path, out.as_bytes()) {
            eprintln!("[rustmotes] the wheel could not be saved: {e:?}");
        }
    }
}

fn read_file(host: &dyn ClientHost, file: &str) -> Vec<(Emote, Option<Vec<u8>>)> {
    let read = |path: &str| ConfigPath::new(path).ok().and_then(|p| host.data_files().read(&p).ok());
    let Some(bytes) = read(file) else { return Vec::new() };
    let (stem, kind) = file.rsplit_once('.').unwrap_or((file, ""));
    let name = stem.rsplit('/').next().unwrap_or(stem);
    if kind == "emotecraft" {
        return match proto::read(&bytes) {
            Ok(Some(proto::Received::Offer { emote, icon })) => vec![(emote, icon)],
            other => {
                eprintln!("[rustmotes] {file} is not an emote this version reads: {:?}", other.err());
                Vec::new()
            }
        };
    }
    match load::from_json(&String::from_utf8_lossy(&bytes), name) {
        Ok(emotes) => {
            let icon = read(&format!("{stem}.png"));
            let song = read(&format!("{stem}.opus")).and_then(|b| match Song::from_file(&b) {
                Ok(s) => Some(Arc::new(s)),
                Err(why) => {
                    eprintln!("[rustmotes] {stem}.opus: {why}");
                    None
                }
            });
            emotes.into_iter().map(|e| (Emote { song: song.clone(), ..e }, icon.clone())).collect()
        }
        Err(why) => {
            eprintln!("[rustmotes] {file}: {why}");
            Vec::new()
        }
    }
}

/// Bigger ones are not icons: Emotecraft's are 256 pixels.
const MOST_ICON: u32 = 1024;

struct Icon {
    fingerprint: u64,
    sprite: (String, f32),
}

fn make_icon(host: &mut dyn ClientHost, id: u128, file: &[u8], replace: bool) -> Option<(String, f32)> {
    let read = if file.starts_with(b"\x89PNG") {
        crate::png::read(file).map_err(String::from)
    } else {
        crate::jxl::read(file)
    };
    let image = match read {
        Ok(i) if i.width != i.height || i.width > MOST_ICON => {
            eprintln!("[rustmotes] an emote's icon was left out: not a square of up to {MOST_ICON} pixels");
            return None;
        }
        Ok(i) => i,
        Err(why) => {
            eprintln!("[rustmotes] an emote's icon was left out: {why}");
            return None;
        }
    };
    let name = Identifier::parse(&format!("rustmotes:emote/{id:032x}")).ok()?;
    let sampler = DynamicTextureSampler::new(DynamicTextureFilter::Linear, DynamicTextureAddress::default());
    let result = if replace {
        match host.update_dynamic_texture(&name, image.width, image.height, &image.rgba) {
            Err(DynamicTextureError::Unknown) => host.create_dynamic_texture_with(&name, image.width, image.height, &image.rgba, sampler),
            result => result,
        }
    } else {
        host.create_dynamic_texture_with(&name, image.width, image.height, &image.rgba, sampler)
    };
    match result {
        Ok(()) => Some((name.to_string(), image.width as f32)),
        Err(e) => {
            eprintln!("[rustmotes] an emote's icon was left out: {e:?}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescanning_icons_retries_failures_and_updates_changed_files() {
        let mut library = Library::default();
        assert_eq!(library.icon(1, b"broken", |replace| { assert!(!replace); None }), None);
        let good = ("icon".to_owned(), 64.0);
        assert_eq!(library.icon(1, b"fixed", |replace| { assert!(!replace); Some(good.clone()) }), Some(good.clone()));
        assert_eq!(library.icon(1, b"fixed", |_| panic!("unchanged icon re-uploaded")), Some(good.clone()));
        assert_eq!(library.icon(1, b"broken again", |replace| { assert!(replace); None }), None);
        let resized = ("icon".to_owned(), 128.0);
        assert_eq!(library.icon(1, b"fixed again", |replace| { assert!(replace); Some(resized.clone()) }), Some(resized));
    }
}
