//! The songs of emotes: mono Opus, read from `.opus` files and Emotecraft's packets, and played
//! where the player is (`OpusSound`, `SongPacket`, `EmoteSoundInstance`).

use crate::wire::{Reader, Res, Writer, bad};
use mod_api::{AudioStreamRef, AudioStreamState, ClientHost, EntityRef, SoundSource, StreamPlacement, StreamSpec};
use opuscule::{Channels, Decoder, SampleRate};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const RATE: usize = 48_000;
/// Samples in a tick.
const TICK: usize = RATE / 20;
const LONGEST: usize = 10 * 60 * RATE;
const MOST_BYTES: usize = 1_048_576;
const MOST_BITS: usize = 96_000;
/// The most samples a packet can hold: 120 ms.
const FRAME: usize = RATE * 120 / 1000;
/// Warm the Opus prediction state for a bounded 160 ms when joining mid-emote or looping.
/// The usual 80 ms left a transient on noise-like clips, especially on a seek near the end.
const PREROLL: usize = RATE * 160 / 1000;

pub struct Song {
    pre_skip: usize,
    end_trim: usize,
    /// The header's gain, in 256ths of a decibel.
    gain: i16,
    loop_start: Option<usize>,
    data: Vec<u8>,
    /// Where each packet starts, in bytes and in samples, and where the last one ends.
    packets: Vec<(usize, usize)>,
    level: Mutex<Level>,
}

/// How far a song is turned down to be no louder than the others.
enum Level {
    New,
    Measuring(Box<Measure>),
    Known(f32),
}

struct Measure {
    decoder: Decoder,
    packet: usize,
    loudness: Loudness,
}

impl std::fmt::Debug for Song {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Song({} packets, {} samples)", self.count(), self.playable())
    }
}

impl PartialEq for Song {
    fn eq(&self, o: &Self) -> bool {
        (self.pre_skip, self.end_trim, self.gain, self.loop_start) == (o.pre_skip, o.end_trim, o.gain, o.loop_start)
            && self.packets == o.packets
            && self.data == o.data
    }
}

/// How many samples a packet holds (`OpusPackets.sampleCount`), if it is well formed so far.
fn samples_in(packet: &[u8]) -> Option<usize> {
    let toc = *packet.first()?;
    let size = usize::from(toc >> 3 & 3);
    let frame = if toc & 0x80 != 0 {
        (RATE << size) / 400
    } else if toc & 0x60 == 0x60 {
        if toc & 8 != 0 { RATE / 50 } else { RATE / 100 }
    } else if size == 3 {
        RATE * 60 / 1000
    } else {
        (RATE << size) / 100
    };
    let frames = match toc & 3 {
        0 => 1,
        3 => usize::from(packet.get(1)? & 0x3F),
        _ => 2,
    };
    Some(frames * frame).filter(|n| (1..=FRAME).contains(n))
}

// WASM is 32-bit: even an ordinary several-kilobyte packet stream can overflow
// size * 8 * RATE in usize before the division. Use wide arithmetic for the limit.
fn bitrate(bytes: usize, samples: usize) -> u64 {
    bytes as u64 * 8 * RATE as u64 / samples as u64
}

fn varint_size(v: usize) -> usize {
    (usize::BITS - (v | 1).leading_zeros()).div_ceil(7) as usize
}

impl Song {
    fn new(
        pre_skip: usize,
        mut end_trim: usize,
        gain: i16,
        track_gain: Option<i16>,
        loop_start: Option<usize>,
        list: &[&[u8]],
    ) -> Res<Self> {
        let mut size = 5 + varint_size(end_trim) + varint_size(list.len()) + 4;
        let (mut data, mut packets, mut samples) = (Vec::new(), vec![(0, 0)], 0);
        for p in list {
            let Some(n) = samples_in(p) else { return bad("a packet of the song is broken") };
            if p[0] & 4 != 0 {
                return bad("the song must be mono");
            }
            samples += n;
            if samples > LONGEST {
                return bad("the song is longer than 10 minutes");
            }
            size += varint_size(p.len()) + p.len();
            if size > MOST_BYTES {
                return bad("the song is bigger than 1 MiB");
            }
            data.extend_from_slice(p);
            packets.push((data.len(), samples));
        }
        if samples <= pre_skip {
            return bad("the song has no sound");
        }
        let bits = bitrate(size, samples);
        if bits > MOST_BITS as u64 {
            return bad(format!("the song has {bits} bits a second, over the {MOST_BITS} allowed"));
        }
        if end_trim >= samples - pre_skip {
            end_trim = 0;
        }
        // Packets that are all padding need not be kept.
        while let [.., before, last] = packets[..] {
            if packets.len() < 3 || last.1 - before.1 > end_trim {
                break;
            }
            end_trim -= last.1 - before.1;
            packets.pop();
        }
        let (bytes, samples) = packets[packets.len() - 1];
        data.truncate(bytes);
        let playable = samples - pre_skip - end_trim;
        let level = track_gain.map_or(Level::New, |g| Level::Known(turned_down(-23.0 - f64::from(g) / 256.0)));
        Ok(Self {
            pre_skip,
            end_trim,
            gain,
            loop_start: loop_start.filter(|l| *l < playable),
            data,
            packets,
            level: Mutex::new(level),
        })
    }

    /// The body of a song packet, version 3. A stored emote may have an `.nbs` after it, which
    /// nothing plays any more.
    pub fn read(r: &mut Reader<'_>) -> Res<Self> {
        let head = r.varint()?;
        let end_trim = usize::try_from(r.varint()?).unwrap_or(0);
        let loop_start = usize::try_from(i64::from(r.varint()?) - 1).ok();
        let n = r.count()?;
        let packets: Vec<&[u8]> = (0..n)
            .map(|_| {
                let size = r.count()?;
                r.bytes(size)
            })
            .collect::<Res<_>>()?;
        Self::new((head & 0xFFFF) as usize, end_trim, (head >> 16) as i16, None, loop_start, &packets)
    }

    pub fn write(&self, w: &mut Writer) {
        w.varint(self.pre_skip as i32 | i32::from(self.gain) << 16);
        w.varint(self.end_trim as i32);
        w.varint(self.loop_start.map_or(0, |l| l as i32 + 1));
        w.varint(self.count() as i32);
        for i in 0..self.count() {
            let p = self.packet(i);
            w.varint(p.len() as i32);
            w.bytes(p);
        }
    }

    /// An `.opus` file (`OggOpusReader`).
    pub fn from_file(file: &[u8]) -> Res<Self> {
        if file.len() > MOST_BYTES {
            return bad("the song's file is bigger than 1 MiB");
        }
        let mut ogg = Ogg::default();
        ogg.read(file)?;
        let mut packets = ogg.packets.iter();
        let (Some(head), Some(tags)) = (packets.next(), packets.next()) else {
            return bad("the song's file has no Opus headers");
        };
        let head = &head.0;
        if !head.starts_with(b"OpusHead") || head.len() < 19 || head[8] >> 4 != 0 {
            return bad("not an Opus file");
        }
        if head[9] != 1 || head[18] != 0 {
            return bad("the song must be mono");
        }
        let pre_skip = usize::from(u16::from_le_bytes([head[10], head[11]]));
        let gain = i16::from_le_bytes([head[16], head[17]]);
        let (track_gain, loop_start) = tags_of(&tags.0)?;

        // The last page a packet ends on keeps only what its position gained over the one before.
        let (mut samples, mut before, mut now) = (0i64, (0i64, 0i64), 0i64);
        let mut page = None;
        let mut list: Vec<&[u8]> = Vec::new();
        for (packet, on) in packets {
            if page != Some(*on) {
                if page.is_some() && before.1 == 0 && samples > now {
                    return bad("the song's positions start too low");
                }
                page = Some(*on);
                if let Some(at) = ogg.positions[*on] {
                    if at < now { return bad("the song's positions move backwards"); }
                    before = (now, samples);
                    now = at;
                }
            }
            samples += samples_in(packet).unwrap_or(0) as i64;
            list.push(packet);
        }
        if before.1 == 0 && samples > 0 && now < pre_skip as i64 {
            return bad("the song's positions start too low");
        }
        let last = samples - before.1;
        let end_trim = (last - (now - before.0)).clamp(0, last) as usize;
        Self::new(pre_skip, end_trim, gain, track_gain, loop_start, &list)
    }

    fn count(&self) -> usize {
        self.packets.len() - 1
    }

    fn packet(&self, i: usize) -> &[u8] {
        &self.data[self.packets[i].0..self.packets[i + 1].0]
    }

    /// How many samples are left once both ends are trimmed.
    pub fn playable(&self) -> usize {
        self.packets[self.count()].1 - self.pre_skip - self.end_trim
    }

    fn level(&self) -> MutexGuard<'_, Level> {
        self.level.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn measured(&self) -> bool {
        matches!(*self.level(), Level::Known(_))
    }

    /// How far to turn the song down, by what has been measured so far.
    fn volume(&self) -> f32 {
        match &*self.level() {
            Level::New => 1.0,
            Level::Measuring(m) => turned_down(m.loudness.integrated()),
            Level::Known(v) => *v,
        }
    }

    /// Measures the next `samples` or so of the song. True once it is done.
    pub fn measure(&self, samples: usize) -> bool {
        let mut level = self.level();
        if matches!(*level, Level::New) {
            *level = Level::Measuring(Box::new(Measure { decoder: decoder(), packet: 0, loudness: Loudness::default() }));
        }
        let Level::Measuring(m) = &mut *level else { return true };
        let mut pcm = [0i16; FRAME];
        let until = self.packets[m.packet].1 + samples;
        while m.packet < self.count() && self.packets[m.packet].1 < until {
            let start = self.packets[m.packet].1;
            // A packet that cannot be decoded is silent when it is played, too.
            let n = decode(&mut m.decoder, self.packet(m.packet), &mut pcm);
            let from = self.pre_skip.saturating_sub(start).min(n);
            let to = (self.pre_skip + self.playable()).saturating_sub(start).clamp(from, n);
            amplify(&mut pcm[from..to], self.gain);
            m.loudness.feed(&pcm[from..to]);
            m.packet += 1;
        }
        let done = m.packet == self.count();
        if done {
            *level = Level::Known(turned_down(m.loudness.integrated()));
        }
        done
    }
}

fn decoder() -> Decoder {
    Decoder::new(SampleRate::Hz48000, Channels::Mono)
}

/// How many samples a packet turned out to hold: none when it is broken.
fn decode(decoder: &mut Decoder, packet: &[u8], pcm: &mut [i16; FRAME]) -> usize {
    let mut out = [0.0; FRAME];
    let n = decoder.decode(Some(packet), &mut out, false).map_or(0, |n| n.min(FRAME));
    pcm.iter_mut().zip(&out[..n]).for_each(|(p, s)| *p = opuscule::sample_to_i16(*s));
    n
}

fn amplify(pcm: &mut [i16], gain: i16) {
    if gain != 0 {
        let by = 10f32.powf(f32::from(gain) / 256.0 / 20.0);
        pcm.iter_mut().for_each(|s| *s = (f32::from(*s) * by).round() as i16);
    }
}

/// The volume that brings a song down to -14 LUFS. None is made louder.
fn turned_down(lufs: f64) -> f32 {
    if lufs.is_finite() { 10f64.powf((-14.0 - lufs) / 20.0).min(1.0) as f32 } else { 1.0 }
}

/// The track gain and the start of the loop, from a file's comments.
fn tags_of(tags: &[u8]) -> Res<(Option<i16>, Option<usize>)> {
    let Some(mut rest) = tags.strip_prefix(b"OpusTags") else { return bad("the song's file has no tags") };
    let int = |rest: &mut &[u8]| -> Res<usize> {
        let Some((n, after)) = rest.split_first_chunk::<4>() else { return bad("the song's tags end early") };
        *rest = after;
        Ok(u32::from_le_bytes(*n) as usize)
    };
    let text = |rest: &mut &[u8]| -> Res<String> {
        let n = int(rest)?;
        let Some((t, after)) = rest.split_at_checked(n) else { return bad("the song's tags end early") };
        *rest = after;
        Ok(if n <= 128 { String::from_utf8_lossy(t).into_owned() } else { String::new() })
    };
    text(&mut rest)?;
    let Some((n, after)) = rest.split_first_chunk::<4>() else { return bad("the song's tags end early") };
    rest = after;
    let (mut track, mut start) = (None, None);
    for _ in 0..u32::from_le_bytes(*n) {
        if rest.is_empty() {
            break;
        }
        let comment = text(&mut rest)?;
        let Some((name, value)) = comment.split_once('=') else { continue };
        if track.is_none() && name.eq_ignore_ascii_case("R128_TRACK_GAIN") {
            track = value.trim().parse().ok();
        } else if start.is_none() && name.eq_ignore_ascii_case("LOOPSTART") {
            start = value.trim().parse::<i32>().ok().and_then(|v| usize::try_from(v).ok());
        }
    }
    Ok((track, start))
}

/// The packets of the first stream in an Ogg file, each with the page it ends on.
#[derive(Default)]
struct Ogg {
    packets: Vec<(Vec<u8>, usize)>,
    /// Each page's position, in samples, if it has one.
    positions: Vec<Option<i64>>,
}

impl Ogg {
    fn read(&mut self, mut file: &[u8]) -> Res<()> {
        let mut stream: Option<([u8; 4], u32)> = None;
        let mut part: Option<Vec<u8>> = None;
        loop {
            if file.is_empty() {
                return bad("the song's file ends early");
            }
            if !file.starts_with(b"OggS\0") || file.len() < 27 {
                return bad("not an Ogg file");
            }
            let word = |i: usize| -> [u8; 4] { file[i..i + 4].try_into().expect("four bytes") };
            let (flags, serial, order, sum) =
                (file[5], word(14), u32::from_le_bytes(word(18)), u32::from_le_bytes(word(22)));
            let position = i64::from_le_bytes(file[6..14].try_into().expect("eight bytes"));
            let body = 27 + usize::from(file[26]);
            let Some(table) = file.get(27..body) else { return bad("the song's file ends early") };
            let end = body + table.iter().map(|n| usize::from(*n)).sum::<usize>();
            let Some(page) = file.get(..end) else { return bad("the song's file ends early") };
            file = &file[end..];
            match &mut stream {
                None if flags & 2 == 0 => return bad("the song's file starts in the middle"),
                None => stream = Some((serial, order)),
                // Another stream in the same file.
                Some((s, _)) if *s != serial => continue,
                Some((_, last)) => {
                    *last = last.wrapping_add(1);
                    if *last != order {
                        return bad("the song's file has its pages out of order");
                    }
                }
            }
            if crc(page) != sum {
                return bad("the song's file is damaged");
            }
            if !table.is_empty() && part.is_some() != (flags & 1 != 0) {
                return bad("the song's file lost part of a packet");
            }
            self.positions.push((position >= 0).then_some(position));
            let mut at = body;
            for n in table {
                let n = usize::from(*n);
                part.get_or_insert_default().extend_from_slice(&page[at..at + n]);
                at += n;
                if n < 255 {
                    self.packets.extend(part.take().map(|p| (p, self.positions.len() - 1)));
                }
            }
            if flags & 4 != 0 {
                return if part.is_some() { bad("the song's file ends early") } else { Ok(()) };
            }
        }
    }
}

/// Ogg's checksum of a page, its own field counted as zero.
fn crc(page: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = (i as u32) << 24;
            let mut bit = 0;
            while bit < 8 {
                c = if c >> 31 != 0 { c << 1 ^ 0x04C1_1DB7 } else { c << 1 };
                bit += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    page.iter().enumerate().fold(0, |c, (i, b)| {
        let b = if (22..26).contains(&i) { 0 } else { *b };
        c << 8 ^ TABLE[usize::from((c >> 24) as u8 ^ b)]
    })
}

/// Integrated loudness by ITU-R BS.1770 with EBU R128 gating (`Loudness`).
#[derive(Default)]
struct Loudness {
    /// The two filters' last inputs and outputs.
    shelf: [f64; 4],
    pass: [f64; 4],
    /// The energy of every 100 ms; a block is four of them.
    steps: Vec<f64>,
    sum: f64,
    filled: usize,
}

impl Loudness {
    fn feed(&mut self, pcm: &[i16]) {
        let run = |s: &mut [f64; 4], [b0, b1, b2, a1, a2]: [f64; 5], x: f64| {
            let y = b0 * x + b1 * s[0] + b2 * s[1] - a1 * s[2] - a2 * s[3];
            *s = [x, s[0], y, s[2]];
            y
        };
        const SHELF: [f64; 5] =
            [1.53512485958697, -2.69169618940638, 1.19839281085285, -1.69065929318241, 0.73248077421585];
        const PASS: [f64; 5] = [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621];
        for s in pcm {
            let y = run(&mut self.shelf, SHELF, f64::from(*s) / 32768.0);
            let y = run(&mut self.pass, PASS, y);
            self.sum += y * y;
            self.filled += 1;
            if self.filled == RATE / 10 {
                self.steps.push(std::mem::take(&mut self.sum));
                self.filled = 0;
            }
        }
    }

    fn integrated(&self) -> f64 {
        let loud = |energy: f64| -0.691 + 10.0 * energy.log10();
        let blocks = || self.steps.windows(4).map(|w| w.iter().sum::<f64>() / (RATE * 4 / 10) as f64);
        let mean = |gate: f64| {
            let (sum, n) = blocks().filter(|e| loud(*e) > gate).fold((0.0, 0u32), |(s, n), e| (s + e, n + 1));
            (n > 0).then(|| loud(sum / f64::from(n)))
        };
        mean(-70.0).and_then(|l| mean(l - 10.0)).unwrap_or(f64::NEG_INFINITY)
    }
}

/// Decodes a song from any place in it.
struct Tape {
    song: Arc<Song>,
    decoder: Decoder,
    packet: usize,
    /// Samples to leave out, from the start of the next packet.
    skip: usize,
    /// How many samples are left before the song ends or starts over.
    left: usize,
    /// Samples decoded, the ones left out too.
    decoded: usize,
}

impl Tape {
    fn new(song: Arc<Song>, at: usize) -> Self {
        let mut tape = Self { song, decoder: decoder(), packet: 0, skip: 0, left: 0, decoded: 0 };
        let playable = tape.song.playable();
        tape.seek(match tape.song.loop_start {
            Some(start) if at >= playable => start + (at - start) % (playable - start),
            _ => at.min(playable),
        });
        tape
    }

    fn seek(&mut self, at: usize) {
        let from = at + self.song.pre_skip;
        self.packet = self.song.packets.partition_point(|p| p.1 <= from.saturating_sub(PREROLL)) - 1;
        self.skip = from - self.song.packets[self.packet].1;
        self.left = self.song.playable() - at;
        self.decoder = decoder();
    }

    /// The song's next sound, or `None` when it is over. `pcm` is room for one packet.
    fn next<'p>(&mut self, pcm: &'p mut [i16; FRAME]) -> Option<&'p [i16]> {
        loop {
            if self.left == 0 {
                self.seek(self.song.loop_start?);
            }
            let size = self.song.packets[self.packet + 1].1 - self.song.packets[self.packet].1;
            let n = decode(&mut self.decoder, self.song.packet(self.packet), pcm);
            // Whatever the decoder made of it, a packet takes the time it says.
            if n < size {
                pcm[n..size].fill(0);
            }
            self.packet += 1;
            self.decoded += size;
            let from = self.skip.min(size);
            self.skip -= from;
            let to = size.min(from + self.left);
            self.left -= to - from;
            if to > from {
                amplify(&mut pcm[from..to], self.song.gain);
                return Some(&pcm[from..to]);
            }
        }
    }
}

/// How far ahead of the ears a song is decoded, in milliseconds. A frame may take as long.
const AHEAD: u32 = 450;
/// How much sound a stream wants before it starts, in milliseconds. It has room for twice that and
/// 100 ms, which must hold [`AHEAD`] and the longest packet.
const PREBUFFER: u32 = 250;
const _: () = assert!(AHEAD as usize + FRAME * 1000 / RATE <= PREBUFFER as usize * 2 + 100);
/// The most songs at once, as many as Java's sound engine streams.
const MOST: usize = 8;
/// How far a song is heard, in blocks.
const RANGE: f32 = 16.0;
/// Samples measured a tick, about a millisecond's work.
const MEASURED: usize = RATE / 2;
/// The most samples decoded for a voice a tick: a loop of nearly nothing would never fill the stream.
const DECODED: usize = RATE;
// One seek plus a normal ahead buffer fits a voice's one-tick decode budget, even
// when the seek and final buffer positions each fall inside a maximum-size packet.
const _: () = assert!(PREROLL + 2 * FRAME + AHEAD as usize * RATE / 1000 <= DECODED);

struct Sounding {
    stream: AudioStreamRef,
    entity: EntityRef,
    tape: Tape,
    over: bool,
    volume: f32,
    ducking: f32,
}

/// The song of one player's emote.
pub struct Voice {
    song: Arc<Song>,
    sounding: Option<Sounding>,
    /// It played to its end, and waits for the emote to start over.
    finished: bool,
    /// The tick the emote was at.
    clock: f32,
    /// Ticks before a refused stream is asked for again.
    wait: u32,
}

/// A player with a song, as the game sees them now.
pub struct Singer<'a> {
    pub voice: &'a mut Voice,
    /// Where the player's emote is.
    pub tick: f32,
    pub entity: Option<EntityRef>,
    pub own: bool,
}

impl Voice {
    pub fn new(song: Arc<Song>) -> Self {
        Self { song, sounding: None, finished: false, clock: 0.0, wait: 0 }
    }

    /// The emote's clock runs backwards when it starts over, and a song that ended does so with it.
    fn keep_time(&mut self, tick: f32) {
        if tick < self.clock && self.sounding.is_none() {
            self.finished = false;
            self.wait = 0;
        }
        self.clock = tick;
    }

    fn start(&mut self, host: &dyn ClientHost, entity: EntityRef, volume: f32, ducking: f32) {
        let at = (f64::from(self.clock) * TICK as f64) as usize;
        if self.finished || (self.song.loop_start.is_none() && at >= self.song.playable()) {
            return;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        self.wait = 10;
        let spec = StreamSpec::new(RATE as u32, 1, SoundSource::Players)
            .with_placement(StreamPlacement::Entity { entity, range: RANGE })
            .with_volume(volume * ducking)
            .with_prebuffer_ms(PREBUFFER);
        // No output, or too many streams: asked again while the emote goes on.
        let Ok(stream) = host.open_audio_stream(&spec) else { return };
        let tape = Tape::new(self.song.clone(), at);
        self.sounding = Some(Sounding { stream, entity, tape, over: false, volume: volume * ducking, ducking });
    }

    // A respawn or tracking update can replace an entity between audio ticks. The
    // stream is anchored to the old handle, not to the UUID: reopen at the current clock.
    fn reposition(&mut self, entity: EntityRef) {
        if self.sounding.as_ref().is_some_and(|s| s.entity != entity) {
            self.sounding = None;
            self.wait = 0;
        }
    }

    fn feed(&mut self, volume: f32, floor: f32) {
        let Some(s) = &mut self.sounding else { return };
        if s.stream.state() == AudioStreamState::Stopped {
            self.sounding = None;
            return;
        }
        // A second from one end to the other, so nothing jumps.
        s.ducking += (floor - s.ducking).clamp(-0.05, 0.05);
        let volume = volume * s.ducking;
        if (volume - s.volume).abs() > 0.002 {
            s.volume = volume;
            s.stream.set_volume(volume);
        }
        let mut buffered = s.stream.buffered_ms();
        if s.over {
            if buffered == 0 {
                self.sounding = None;
                self.finished = true;
            }
            return;
        }
        let mut pcm = [0; FRAME];
        s.tape.decoded = 0;
        while buffered < AHEAD && s.tape.decoded < DECODED {
            match s.tape.next(&mut pcm) {
                Some(sound) => {
                    s.stream.push(sound);
                    buffered += (sound.len() * 1000).div_ceil(RATE) as u32;
                }
                None => {
                    // Silence behind the end, for a stream that waits for more than is left.
                    s.stream.push(&[0; RATE * PREBUFFER as usize / 1000]);
                    s.over = true;
                    return;
                }
            }
        }
    }
}

/// Every song that is heard, and the ones still to measure.
#[derive(Default)]
pub struct Music {
    measuring: VecDeque<Arc<Song>>,
}

impl Music {
    pub fn measures_nothing(&self) -> bool {
        self.measuring.is_empty()
    }

    /// Measures a song before the ones that wait already.
    pub fn measure(&mut self, song: Arc<Song>) {
        if !song.measured() {
            self.measuring.retain(|s| !Arc::ptr_eq(s, &song));
            self.measuring.push_front(song);
        }
    }

    /// Plays on. Called every tick the game runs.
    pub fn tick<'a>(&mut self, host: &dyn ClientHost, singers: impl Iterator<Item = Singer<'a>>) {
        if let Some(song) = self.measuring.front() {
            if song.measure(MEASURED) {
                self.measuring.pop_front();
            }
        }
        let ear = host.local_player().and_then(|p| p.entity().position(host));
        let heard = |s: &Singer<'_>| -> Option<EntityRef> {
            let entity = s.entity?;
            let (at, ear) = (entity.position(host)?, ear?);
            let far = at.iter().zip(ear).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
            let invisible = entity.is_invisible(host) == Some(true) && !s.own;
            // Some way past the range, so walking along its edge does not start it again and again.
            let range = if s.voice.sounding.is_some() { RANGE + 4.0 } else { RANGE };
            (!invisible && far < f64::from(range).powi(2)).then_some(entity)
        };
        // Whoever sounds already goes first, and the player's own emote before all.
        let mut singers: Vec<_> = singers.map(|s| (heard(&s), s)).collect();
        singers.sort_by_key(|(_, s)| (!s.own, s.voice.sounding.is_none()));
        let own = singers.iter().any(|(e, s)| s.own && e.is_some() && s.voice.sounding.is_some());
        let floor = if own { host.setting_f64("other_volume").unwrap_or(1.0) as f32 } else { 1.0 };
        let even = host.setting_bool("normalize") != Some(false);
        let mut sounding = 0;
        for (entity, s) in singers {
            s.voice.keep_time(s.tick);
            let Some(entity) = entity.filter(|_| sounding < MOST) else {
                s.voice.sounding = None;
                continue;
            };
            s.voice.reposition(entity);
            let floor = if s.own { 1.0 } else { floor };
            let volume = if even { s.voice.song.volume() } else { 1.0 };
            if s.voice.sounding.is_none() {
                self.measure(s.voice.song.clone());
                s.voice.start(host, entity, volume, floor);
            }
            s.voice.feed(volume, floor);
            sounding += usize::from(s.voice.sounding.is_some());
        }
    }
}

#[cfg(test)]
#[path = "song_tests.rs"]
mod tests;

#[cfg(test)]
mod bugfix_tests {
    use super::*;
    #[test]
    fn large_opus_bitrate_calculation_is_wasm32_safe() {
        assert_eq!(bitrate(1_048_576, 48_000 * 60), 139_810);
        assert!(bitrate(1_048_576, 48_000 * 60) > MOST_BITS as u64);
        assert_eq!(bitrate(600_000, 48_000 * 60), 80_000);
    }
}
