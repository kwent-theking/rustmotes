//! `RUSTMOTES_SONGS` names a folder with `.opus` files, each with the samples ffmpeg makes of it
//! beside it (`x.opus.pcm`, 16 bit, mono, 48 kHz). The tests that need them pass without.
use super::*;

fn songs() -> Vec<(String, Song, Vec<i16>)> {
    let Ok(folder) = std::env::var("RUSTMOTES_SONGS") else { return Vec::new() };
    let mut out = Vec::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path().display().to_string();
        if path.ends_with(".opus") {
            let song = Song::from_file(&std::fs::read(&path).unwrap()).unwrap();
            let pcm = std::fs::read(format!("{path}.pcm")).unwrap();
            let pcm = pcm.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            out.push((path, song, pcm));
        }
    }
    out
}

fn play(song: &Arc<Song>, at: usize, most: usize) -> Vec<i16> {
    let mut tape = Tape::new(song.clone(), at);
    let (mut out, mut pcm) = (Vec::new(), [0; FRAME]);
    while out.len() < most {
        let Some(sound) = tape.next(&mut pcm) else { break };
        out.extend_from_slice(sound);
    }
    out
}

/// The loudest difference and the noise it makes, in decibels under the sound.
fn off(a: &[i16], b: &[i16]) -> (i32, f64) {
    let square = |v: f64| v * v;
    let worst = a.iter().zip(b).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap_or(0);
    let noise: f64 = a.iter().zip(b).map(|(a, b)| square(f64::from(*a) - f64::from(*b))).sum();
    let sound: f64 = a.iter().map(|a| square(f64::from(*a))).sum();
    (worst, 10.0 * (sound / noise.max(1e-9)).log10())
}

#[test]
fn songs_sound_as_ffmpeg_decodes_them() {
    for (name, song, theirs) in songs() {
        let song = Arc::new(song);
        let start = std::time::Instant::now();
        let ours = play(&song, 0, theirs.len());
        let took = start.elapsed().as_secs_f64();
        let (worst, noise) = off(&ours, &theirs);
        let start = std::time::Instant::now();
        while !song.measure(MEASURED) {}
        println!(
            "{name}: {} samples, ffmpeg {}, off by {worst}, noise {noise:.0} dB down, {:.0}x as fast as it plays, \
             measured in {:?}, volume {}",
            song.playable(), theirs.len(), theirs.len() as f64 / RATE as f64 / took, start.elapsed(), song.volume(),
        );
        assert_eq!(song.playable(), theirs.len());
        assert_eq!(ours.len(), theirs.len());
        assert!(noise > 60.0);
    }
}

#[test]
fn a_song_joined_halfway_sounds_the_same() {
    for (name, song, _) in songs() {
        let song = Arc::new(song);
        let whole = play(&song, 0, song.playable());
        for part in [0.1, 0.35, 0.5, 0.9] {
            let at = (whole.len() as f64 * part) as usize;
            let joined = play(&song, at, usize::MAX.min(whole.len() - at));
            assert_eq!(joined.len(), whole.len() - at);
            let (worst, noise) = off(&joined, &whole[at..]);
            println!("{name} from {part}: off by {worst}, noise {noise:.0} dB down");
            assert!(noise > 30.0);
        }
    }
}

/// Always exercised, even when the optional external Opus corpus is absent. The 240 ms
/// mono fixture is deterministic white test noise, not a song (FFmpeg anoisesrc seed 404,
/// 48 kHz, amplitude .05, libopus 64 kb/s CBR, 20 ms packets).
#[test]
fn joining_noise_midway_converges_without_unbounded_decoder_work() {
    let song = Arc::new(Song::from_file(include_bytes!("test_audio/seek-noise.opus")).unwrap());
    let whole = play(&song, 0, song.playable());
    for percent in [10, 35, 50, 90, 95] {
        let at = whole.len() * percent / 100;
        let joined = play(&song, at, whole.len() - at);
        assert_eq!(joined.len(), whole.len() - at);
        let (peak, snr) = off(&joined, &whole[at..]);
        assert!(snr > 30.0, "seek {percent}%: peak delta {peak}, SNR {snr:.2} dB");

        let mut tape = Tape::new(song.clone(), at);
        let mut pcm = [0; FRAME];
        assert!(tape.next(&mut pcm).is_some());
        assert!(tape.decoded <= PREROLL + 2 * FRAME);
    }
}

#[test]
fn songs_go_through_packets() {
    for (name, song, _) in songs() {
        let mut w = Writer::default();
        song.write(&mut w);
        let size = w.0.len();
        // An .nbs behind it is left alone.
        w.bytes(&[1, 2, 3]);
        let back = Song::read(&mut Reader::new(&w.0)).unwrap();
        assert_eq!(back, song, "{name}");
        println!("{name}: {size} bytes");
        for cut in 0..size {
            assert!(Song::read(&mut Reader::new(&w.0[..cut])).is_err());
        }
    }
}

/// 20 ms of silence, CELT only, mono.
const SILENCE: [u8; 3] = [0xF8, 0xFF, 0xFE];

fn silent(packets: usize, pre_skip: usize, trim: usize, loops: Option<usize>) -> Res<Song> {
    Song::new(pre_skip, trim, -256, None, loops, &vec![&SILENCE[..]; packets])
}

#[test]
fn a_song_keeps_its_length() {
    let song = Arc::new(silent(10, 312, 100, None).unwrap());
    assert_eq!(song.playable(), 9600 - 412);
    assert_eq!(play(&song, 0, usize::MAX).len(), 9600 - 412);
    assert_eq!(play(&song, 9000, usize::MAX).len(), 188);
    // A trim longer than a packet takes the packet with it, and one that takes everything is none.
    assert_eq!(silent(10, 0, 1000, None).unwrap().count(), 9);
    assert_eq!(silent(10, 0, 9600, None).unwrap().playable(), 9600);
}

#[test]
fn a_looped_song_never_ends() {
    let song = Arc::new(silent(10, 312, 100, Some(5000)).unwrap());
    let mut tape = Tape::new(song.clone(), 0);
    let mut pcm = [0; FRAME];
    let mut heard = 0;
    while heard < song.playable() {
        heard += tape.next(&mut pcm).unwrap().len();
    }
    assert_eq!(heard, song.playable());
    let mut again = 0;
    while again < 3 * (song.playable() - 5000) {
        again += tape.next(&mut pcm).unwrap().len();
    }
    assert_eq!(again, 3 * (song.playable() - 5000));
    // One that starts past the end is somewhere in the loop.
    assert_eq!(Tape::new(song.clone(), song.playable() + 10).left, song.playable() - 5010);
}

#[test]
fn broken_songs_are_refused() {
    let one = |p: &[u8]| Song::new(0, 0, 0, None, None, &[p]).is_err();
    assert!(one(&[]) && one(&[0xFB]) && one(&[0xFB, 0]) && one(&[0xFC, 0xFF, 0xFE]) && one(&[0xFB, 63]));
    assert!(silent(1, 960, 0, None).is_err());
    assert!(silent(0, 0, 0, None).is_err());
    assert!(silent(30_001, 0, 0, None).is_err());
    assert!(Song::new(0, 0, 0, None, None, &[&[0xF8; 300]]).is_err(), "120 kbps");
    for file in [&b""[..], b"OggS", &[0; 100]] {
        assert!(Song::from_file(file).is_err());
    }
}

/// EBU Tech 3341: a sine of 1 kHz, 0 dBFS in one channel, is -3.01 LUFS.
#[test]
fn loudness_is_measured() {
    for db in [0.0, -20.0] {
        let tone: Vec<i16> = (0..RATE * 3)
            .map(|i| (32767.0 * 10f64.powf(db / 20.0) * (i as f64 * 997.0 / RATE as f64 * std::f64::consts::TAU).sin()) as i16)
            .collect();
        let mut l = Loudness::default();
        l.feed(&tone);
        assert!((l.integrated() - (db - 3.01)).abs() < 0.05, "{}", l.integrated());
    }
    assert!(Loudness::default().integrated().is_infinite());
    assert_eq!(turned_down(-20.0), 1.0);
    assert!((turned_down(-8.0) - 0.501).abs() < 0.001);
}

/// A server can send anything: no packet may take the mod down. `RUSTMOTES_FUZZ` is how many.
#[test]
fn garbage_does_no_harm() {
    let rounds = std::env::var("RUSTMOTES_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(2_000u32);
    let real = songs();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as usize
    };
    let mut pcm = [0; FRAME];
    let mut tested = decoder();
    for round in 0..rounds {
        if round % 50 == 0 {
            tested = decoder();
        }
        let mut packet: Vec<u8> = match real.get(random() % 4) {
            Some((_, song, _)) => song.packet(random() % song.count()).to_vec(),
            None => (0..random() % 200 + 1).map(|_| random() as u8).collect(),
        };
        for _ in 0..random() % 6 {
            let (i, b) = (random() % packet.len(), random() as u8);
            packet[i] = b;
        }
        packet[0] &= !4;
        if samples_in(&packet).is_some() {
            decode(&mut tested, &packet, &mut pcm);
        }
    }
}
