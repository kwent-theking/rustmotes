//! Prints an emote's poses, to compare them with the real PlayerAnimationLibrary's.
//! `RUSTMOTES_REF` names the emote files and `RUSTMOTES_TICKS` that library's output.
use crate::anim::{codec, load, play, play::Frame, read_animation};
use crate::wire::Writer;

#[test]
fn print_poses() {
    let Ok(files) = std::env::var("RUSTMOTES_REF") else { return };
    let out = std::env::var("RUSTMOTES_OUT").unwrap();
    // The ticks the Java library was at: an emote whose length is not whole starts over between two.
    let ticks = std::fs::read_to_string(std::env::var("RUSTMOTES_TICKS").unwrap()).unwrap();
    let ticks: std::collections::HashMap<String, f32> = ticks
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            (format!("{} {}", f[0], f[1]), f[3].parse().unwrap())
        })
        .collect();
    let mut text = String::new();
    for path in files.split_whitespace() {
        let name = path.rsplit('/').next().unwrap().split('.').next().unwrap();
        let anim = if path.ends_with(".bin") {
            let bytes = std::fs::read(path).unwrap();
            let anim = read_animation(&bytes, codec::VERSION).unwrap();
            let mut w = Writer::default();
            codec::write(&mut w, &anim);
            assert_eq!(w.0, bytes, "{name} does not write back as it was read");
            std::sync::Arc::new(anim)
        } else {
            load::from_json(&std::fs::read_to_string(path).unwrap(), name).unwrap().remove(0).anim
        };
        for k in 0..60 {
            let t = anim.length * k as f32 * 2.3 / 60.0;
            let mut m = play::moment(&anim, t);
            if let Some(m) = &mut m {
                m.tick = ticks[&format!("{name} {k}")].min(anim.length);
            }
            text += &format!("{name} {k} {}", m.is_some());
            for i in 0..play::BONES.len() {
                let mut v = [0.1 + i as f32 * 0.05, -0.2, 0.3, 0.5, -0.25, 0.75, 1.0, 1.0, 1.0, 0.0];
                if let Some(m) = m {
                    v = Frame::new(&anim, m).bone(i, v);
                }
                text += " ";
                text += &v.map(|x| format!("{x:.4}")).join(",");
            }
            text += "\n";
        }
    }
    std::fs::write(out, text).unwrap();
}
