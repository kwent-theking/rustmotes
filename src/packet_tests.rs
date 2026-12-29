//! Every emote that comes with Rustmotes fits in a packet, and what is sent still looks the same.
use crate::anim::{Loop, load, play};
use crate::proto;

#[test]
fn built_ins_can_be_sent() {
    for file in std::fs::read_dir("src/emotes").unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let emote = load::from_json(&std::fs::read_to_string(&path).unwrap(), "x").unwrap().remove(0);
        let sent = proto::play(&proto::Peer::default(), &emote, 0.0, Some(7)).unwrap_or_else(|| panic!("{path:?} is too big"));
        let Ok(Some(proto::Received::Play { anim, player: 7, .. })) = proto::read(&sent) else {
            panic!("{path:?} does not read back")
        };
        assert_eq!(anim.id, emote.anim.id);
        let mut worst = 0.0f32;
        for t in 0..(emote.anim.length * 2.5) as i32 {
            let (Some(a), Some(b)) = (play::moment(&emote.anim, t as f32), play::moment(&anim, t as f32)) else {
                continue;
            };
            let (a, b) = (play::Frame::new(&emote.anim, a), play::Frame::new(&anim, b));
            for i in 0..play::BONES.len() {
                let (a, b) = (a.bone(i, play::IDENTITY), b.bone(i, play::IDENTITY));
                worst = a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(worst, f32::max);
            }
        }
        println!("{:?} {} bytes, off by {worst}", path.file_stem().unwrap(), sent.len());
        assert!(worst < 0.5, "{path:?} is off by {worst}");
    }
}

/// What emotes cost: `cargo test --release -- --ignored --nocapture cost`.
#[test]
#[ignore]
fn cost() {
    use std::time::Instant;
    for name in ["cat", "waving", "lets_groove", "rock_paper_scissors"] {
        let text = std::fs::read_to_string(format!("src/emotes/{name}.json")).unwrap();
        let emote = load::from_json(&text, "x").unwrap().remove(0);
        let start = Instant::now();
        let mut sum = 0.0;
        for i in 0..100_000 {
            let Some(m) = play::moment(&emote.anim, i as f32 * 0.37 % emote.anim.length) else { continue };
            let frame = play::Frame::new(&emote.anim, m);
            sum += (0..play::BONES.len()).map(|b| frame.bone(b, play::IDENTITY)[0]).sum::<f32>();
        }
        let pose = start.elapsed().as_secs_f64() / 100_000.0;
        let start = Instant::now();
        let sent = proto::play(&proto::Peer::default(), &emote, 0.0, Some(7)).unwrap();
        let write = start.elapsed();
        let start = Instant::now();
        let _ = std::hint::black_box(proto::read(&sent));
        let read = start.elapsed();
        println!("{name}: {:.2} us a player a frame, {} bytes, sent in {write:?}, read in {read:?} ({sum})", pose * 1e6, sent.len());
    }
}

/// The cat eases in and never jumps, its loop's seam included.
#[test]
fn the_cat_is_smooth() {
    let emote = load::from_json(include_str!("emotes/cat.json"), "x").unwrap().remove(0);
    let pose = |t: f32| {
        let frame = play::Frame::new(&emote.anim, play::moment(&emote.anim, t).unwrap());
        (0..play::BONES.len()).map(|b| frame.bone(b, play::IDENTITY)).collect::<Vec<_>>()
    };
    let steps = (emote.anim.length * 2.2 * 4.0) as i32;
    let mut speeds: Vec<f32> = Vec::new();
    let mut before = pose(0.0);
    let mut last = vec![[0.0f32; 10]; before.len()];
    for i in 1..steps {
        let now = pose(i as f32 / 4.0);
        for (b, (n, p)) in now.iter().zip(&before).enumerate() {
            for c in 0..10 {
                let speed = (n[c] - p[c]) * 4.0;
                let jolt = (speed - last[b][c]).abs();
                assert!(speed.abs() < 0.12, "bone {b} channel {c} moves {speed} at {}", i as f32 / 4.0);
                assert!(jolt < 0.02, "bone {b} channel {c} jolts {jolt} at {}", i as f32 / 4.0);
                last[b][c] = speed;
                speeds.push(speed.abs());
            }
        }
        before = now;
    }
    println!("fastest {}", speeds.iter().copied().fold(0.0, f32::max));
}

/// Servers from Emotecraft 2.1 on, by the animation format they name.
fn old_servers() -> Vec<(proto::Peer, u8)> {
    let new = (1..=7).map(|v| (0x99, v, v));
    let old = (1..=4).map(|v| (0, v, v + 100));
    new.chain(old).map(|(id, v, tag)| (proto::Peer::new(&[(id, v), (1, 0), (8, 5), (10, 1)]), tag)).collect()
}

/// An older server gets each emote in its own format, and that reads back to the same poses.
#[test]
fn older_servers_understand() {
    for file in std::fs::read_dir("src/emotes").unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let emote = load::from_json(&std::fs::read_to_string(&path).unwrap(), "x").unwrap().remove(0);
        for (peer, tag) in old_servers() {
            assert!(peer.takes_emotes() && peer.outdated() && !peer.tracks_play());
            let sent = proto::play(&peer, &emote, 3.0, Some(7)).unwrap_or_else(|| panic!("{path:?} is too big for {tag}"));
            assert_eq!(sent[..4], [0, 0, 0, 5], "the server's own packet version");
            let Ok(Some(proto::Received::Play { anim, player: 7, tick, forced: false, .. })) = proto::read(&sent) else {
                panic!("{path:?} does not read back from {tag}")
            };
            assert_eq!((anim.id, tick), (emote.anim.id, 3.0));
            // The oldest format has whole ticks only, and its first version neither torso nor items.
            let length = if tag > 100 { emote.anim.length.floor() } else { emote.anim.length };
            // It holds an emote's end by repeating its last tick.
            let loops = match emote.anim.loops {
                Loop::Hold if tag > 100 => Loop::Return(length - 1.0),
                loops => loops,
            };
            assert_eq!((anim.length, anim.loops), (length, loops), "{path:?} {tag}");
            let (whole, bones) = if tag > 100 { (true, 6) } else { (false, play::BONES.len()) };
            let exact = emote.anim.bones.iter().flat_map(|(_, b)| b).flat_map(|c| &c.frames).all(|f| f.easing < 36);
            if whole && !exact || tag < 3 {
                continue;
            }
            for t in 0..emote.anim.length as i32 {
                let (Some(a), Some(b)) = (play::moment(&emote.anim, t as f32), play::moment(&anim, t as f32)) else {
                    continue;
                };
                let (a, b) = (play::Frame::new(&emote.anim, a), play::Frame::new(&anim, b));
                for i in 0..bones {
                    let (a, b) = (a.bone(i, play::IDENTITY), b.bone(i, play::IDENTITY));
                    let off = a[..6].iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                    // Fewer keyframes, where the emote would not fit otherwise.
                    assert!(off < 0.5, "{path:?} in {tag}, bone {i}, is off by {off} at {t}");
                }
            }
        }
    }
}

#[test]
fn a_server_without_a_known_format_gets_nothing() {
    let emote = load::from_json(include_str!("emotes/waving.json"), "x").unwrap().remove(0);
    for versions in [&[][..], &[(0x99, 0)], &[(0x99, 0xFF), (0, 4)], &[(8, 8), (3, 3)]] {
        let peer = proto::Peer::new(versions);
        assert!(!peer.takes_emotes() && peer.outdated());
        assert!(proto::play(&peer, &emote, 0.0, None).is_none());
    }
    let new = proto::Peer::default();
    assert!(new.takes_emotes() && !new.outdated());
}

/// Bytes that are cut off or changed are refused, or read as something that can be posed.
#[test]
fn broken_packets_are_harmless() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as usize % n
    };
    let try_it = |bytes: &[u8]| {
        if let Ok(Some(proto::Received::Play { anim, .. })) = proto::read(bytes) {
            for t in [0.0, 1.5, anim.length, anim.length * 3.3] {
                if let Some(m) = play::moment(&anim, t) {
                    let frame = play::Frame::new(&anim, m);
                    (0..play::BONES.len()).for_each(|b| {
                        std::hint::black_box(frame.bone(b, play::IDENTITY));
                    });
                }
            }
        }
    };
    let emote = load::from_json(include_str!("emotes/clap.json"), "x").unwrap().remove(0);
    for (peer, _) in old_servers() {
        let sent = proto::play(&peer, &emote, 0.0, Some(7)).unwrap();
        for _ in 0..400 {
            try_it(&sent[..random(sent.len())]);
            let mut bad = sent.clone();
            for _ in 0..=random(4) {
                let near = if random(2) == 0 { 120 } else { usize::MAX };
                let at = random(bad.len().min(near));
                bad[at] = random(256) as u8;
            }
            try_it(&bad);
        }
        // Whole, but for a body of noise.
        for _ in 0..200 {
            let mut bad = sent.clone();
            bad.iter_mut().skip(12).for_each(|b| *b = random(256) as u8);
            try_it(&bad);
        }
    }
}
