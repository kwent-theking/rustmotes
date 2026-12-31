//! The emotes a player can pick from: the ones that come with Rustmotes, the player's own files and
//! the ones a server offers, with the wheel and the keys they are on.

use crate::anim::{Emote, load};
use crate::json::Json;
use crate::proto;
use crate::song::Song;
use crate::wire::{parse_uuid, uuid_text};
use mod_api::{DynamicTextureAddress, DynamicTextureError, DynamicTextureFilter, DynamicTextureSampler};
use mod_api::{ClientHost, ConfigEntryKind, ConfigPath, Identifier};
use std::collections::{HashMap, HashSet, VecDeque};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum From {
    BuiltIn,
    File,
    Server,
}

#[derive(Clone)]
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
    /// Directory pages still to enumerate. Opening settings must not synchronously walk
    /// a large library on the render/input thread.
    dirs: VecDeque<(String, u32, Option<String>)>,
    icons: HashMap<(u128, From), Icon>,
    icons_dirty: bool,
    /// Server offers remain available while a same-UUID local file temporarily takes precedence.
    server_offers: HashMap<u128, Entry>,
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
            dirs: VecDeque::new(),
            icons: HashMap::new(),
            icons_dirty: false,
            server_offers: HashMap::new(),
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
        let id = emote.id();
        if from == From::Server {
            let entry = self.entry(host, emote, icon, from);
            self.server_offers.insert(id, entry.clone());
            if let Some(previous) = self.entries.iter_mut().find(|e| e.emote.id() == id) {
                if previous.from == From::Server { *previous = entry; }
            } else {
                self.entries.push(entry);
            }
            self.icons_dirty = true;
        } else if self.get(id).is_none() {
            let entry = self.entry(host, emote, icon, from);
            self.entries.push(entry);
        }
    }

    fn entry(&mut self, host: &mut dyn ClientHost, emote: Emote, icon: Option<Vec<u8>>, from: From) -> Entry {
        let id = emote.id();
        let icon = icon.and_then(|file| self.icon((id, from), &file, |replace| make_icon(host, (id, from), &file, replace)));
        Entry { emote: shown(host, emote), from, icon }
    }

    // A corrupt icon or rejected upload must not poison all future rescans for this UUID.
    // Keep the last successful texture identity; compare file contents to detect edits.
    fn icon(
        &mut self, id: (u128, From), file: &[u8], make: impl FnOnce(bool) -> Option<(String, f32)>,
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

    /// Refresh visible remote offers after a scan. Local files and built-ins win UUID conflicts,
    /// and a server's offer can be shown again if its local file goes away.
    fn sync_servers(&mut self) {
        self.entries.retain(|e| e.from != From::Server);
        let mut present: HashSet<_> = self.entries.iter().map(|e| e.emote.id()).collect();
        self.entries.extend(self.server_offers.values().filter(|e| present.insert(e.emote.id())).cloned());
    }

    pub fn withdraw(&mut self, ids: &[u128]) {
        for id in ids { self.server_offers.remove(id); }
        self.entries.retain(|e| e.from != From::Server || self.server_offers.contains_key(&e.emote.id()));
        self.icons_dirty = true;
    }

    pub fn left_server(&mut self) {
        self.server_offers.clear();
        self.entries.retain(|e| e.from != From::Server);
        self.icons_dirty = true;
    }

    /// A dropped/replaced emote should not keep filling the dynamic texture budget forever.
    /// Keep textures referenced by visible entries, in-progress local scans, or latent offers.
    fn prune_icons(&mut self, mut free: impl FnMut(&str) -> bool) {
        let live: HashSet<_> = self.entries.iter().chain(&self.fresh).chain(self.server_offers.values())
            .filter_map(|e| e.icon.as_ref().map(|(name, _)| name.as_str())).collect();
        self.icons_dirty = false;
        self.icons.retain(|_, icon| {
            if live.contains(icon.sprite.0.as_str()) { true }
            else if free(&icon.sprite.0) { false }
            else { self.icons_dirty = true; true }
        });
    }

    /// Looks for the player's own emote files again, incrementally.
    pub fn rescan(&mut self, _: &dyn ClientHost) {
        self.files.clear();
        self.dirs.clear();
        self.fresh.clear();
        self.icons_dirty = true;
        self.scanning = true;
        self.dirs.push_back((String::new(), 0, None));
    }

    fn scan_page(&mut self, host: &dyn ClientHost, folder: String, depth: u32, after: Option<String>) -> bool {
        let Some(path) = (if folder.is_empty() { Some(ConfigPath::root()) } else { ConfigPath::new(&folder).ok() })
        else { return false };
        let Ok(page) = host.data_files().list(&path, after.as_deref(), 100) else { return false };
        let Some(last) = page.last() else { return true };
        if after.as_deref() == Some(last.name.as_str()) { return false; }
        // SDK pagination ends only on an empty page, not necessarily on a short one.
        self.dirs.push_front((folder.clone(), depth, Some(last.name.clone())));
        for e in page {
            let full = if folder.is_empty() { e.name.clone() } else { format!("{folder}/{}", e.name) };
            if e.stat.kind == ConfigEntryKind::Folder {
                if depth < 4 && full != "saved" { self.dirs.push_back((full, depth + 1, None)); }
            } else if full.ends_with(".json") || full.ends_with(".emotecraft") {
                self.files.push_back(full);
            }
        }
        true
    }

    /// One step of loading. Called every tick.
    pub fn tick(&mut self, host: &mut dyn ClientHost) {
        if self.icons_dirty {
            self.prune_icons(|name| {
                let Ok(id) = Identifier::parse(name) else { return true };
                matches!(host.free_dynamic_texture(&id), Ok(()) | Err(DynamicTextureError::Unknown))
            });
        }
        if let Some(i) = self.built_in.pop_front() {
            let (name, text) = BUILT_IN[i];
            match load::from_json(text, name) {
                Ok(emotes) => {
                    for emote in emotes {
                        let icon = Some((format!("rustmotes:icon/{name}"), 256.0));
                        // Some servers send their offers immediately on join, before our built-ins
                        // have finished loading. Never show the same UUID twice.
                        self.entries.retain(|e| e.emote.id() != emote.id());
                        self.entries.push(Entry { emote: shown(host, emote), from: From::BuiltIn, icon });
                    }
                }
                Err(why) => eprintln!("[rustmotes] {name}: {why}"),
            }
        } else if !self.loaded {
            self.loaded = true;
            self.open(host);
            self.rescan(host);
        } else if let Some((folder, depth, after)) = self.dirs.pop_front() {
            if !self.scan_page(host, folder, depth, after) {
                // Do not replace a previously loaded library with a partially enumerated one.
                self.dirs.clear();
                self.files.clear();
                self.fresh.clear();
                self.scanning = false;
                self.icons_dirty = true;
            }
        } else if let Some(file) = self.files.pop_front() {
            for (emote, icon) in read_file(host, &file) {
                if !self.fresh.iter().any(|e| e.emote.id() == emote.id()) {
                    let entry = self.entry(host, emote, icon, From::File);
                    self.fresh.push(entry);
                }
            }
        } else if self.scanning {
            self.scanning = false;
            self.entries.retain(|e| e.from == From::BuiltIn);
            let fresh = std::mem::take(&mut self.fresh);
            for e in fresh {
                if self.get(e.emote.id()).is_none() {
                    self.entries.push(e);
                }
            }
            self.sync_servers();
            self.icons_dirty = true;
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
                for (i, e) in self.entries.iter().filter(|e| e.from == From::BuiltIn).enumerate().take(2 * SLOTS) {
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

fn make_icon(host: &mut dyn ClientHost, (id, from): (u128, From), file: &[u8], replace: bool) -> Option<(String, f32)> {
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
    let source = match from { From::BuiltIn => "built_in", From::File => "file", From::Server => "server" };
    let name = Identifier::parse(&format!("rustmotes:emote/{source}/{id:032x}")).ok()?;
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
    fn local_emotes_take_precedence_and_server_icons_are_freed_when_unused() {
        use crate::test_host::CameraHost;
        use std::cell::Cell;
        use mod_api::CameraType;
        let mut host = CameraHost(Cell::new(CameraType::FirstPerson));
        let mut library = Library::default();
        let emote = load::from_json(include_str!("emotes/cat.json"), "cat").unwrap().remove(0);
        let id = emote.id();
        library.add(&mut host, emote.clone(), None, From::Server);
        assert_eq!(library.get(id).unwrap().from, From::Server);
        library.tick(&mut host); // Cat built-in replaces the early remote offer.
        assert_eq!(library.entries.iter().filter(|e| e.emote.id()==id).count(), 1);
        assert_eq!(library.get(id).unwrap().from, From::BuiltIn);
        let sprite = ("server-icon".to_owned(), 64.0);
        library.icon((id, From::Server), b"file", |_| Some(sprite.clone()));
        library.server_offers.get_mut(&id).unwrap().icon = Some(sprite);
        library.prune_icons(|_| panic!("still referenced"));
        library.left_server();
        let mut freed = Vec::new();
        library.prune_icons(|name| { freed.push(name.to_owned()); true });
        assert_eq!(freed, ["server-icon"]);
        assert_eq!(library.get(id).unwrap().from, From::BuiltIn);
    }
    #[test]
    fn rescanning_icons_retries_failures_and_updates_changed_files() {
        let mut library = Library::default();
        assert_eq!(library.icon((1, From::File), b"broken", |replace| { assert!(!replace); None }), None);
        let good = ("icon".to_owned(), 64.0);
        assert_eq!(library.icon((1, From::File), b"fixed", |replace| { assert!(!replace); Some(good.clone()) }), Some(good.clone()));
        assert_eq!(library.icon((1, From::File), b"fixed", |_| panic!("unchanged icon re-uploaded")), Some(good.clone()));
        assert_eq!(library.icon((1, From::File), b"broken again", |replace| { assert!(replace); None }), None);
        let resized = ("icon".to_owned(), 128.0);
        assert_eq!(library.icon((1, From::File), b"fixed again", |replace| { assert!(replace); Some(resized.clone()) }), Some(resized));
    }
}
