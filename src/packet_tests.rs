//! Every emote that comes with Rustmotes fits in a packet, and what is sent still looks the same.
use crate::anim::{load, play};
use crate::proto;

#[test]
fn built_ins_can_be_sent() {
    for file in std::fs::read_dir("src/emotes").unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let emote = load::from_json(&std::fs::read_to_string(&path).unwrap(), "x").unwrap().remove(0);
        let sent = proto::play(&emote, 0.0, Some(7)).unwrap_or_else(|| panic!("{path:?} is too big"));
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
        let sent = proto::play(&emote, 0.0, Some(7)).unwrap();
        let write = start.elapsed();
        let start = Instant::now();
        let _ = std::hint::black_box(proto::read(&sent));
        let read = start.elapsed();
        println!("{name}: {:.2} us a player a frame, {} bytes, sent in {write:?}, read in {read:?} ({sum})", pose * 1e6, sent.len());
    }
}
