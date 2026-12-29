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
            codec::write(&mut w, &anim, codec::VERSION);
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

/// The older formats, against bytes the real library wrote. `RUSTMOTES_OLD` is a folder with its
/// files (`j/<name>.<format><version>.bin`) and their poses (`j.txt`); writes ours into `r`.
#[test]
fn old_formats() {
    use crate::anim::{Animation, legacy};
    use crate::wire::{Reader, Res};
    let Ok(dir) = std::env::var("RUSTMOTES_OLD") else { return };
    let read = |file: &str| -> Res<Animation> {
        let bytes = std::fs::read(format!("{dir}/j/{file}.bin")).unwrap();
        let (kind, version) = file.split_at(file.len() - 1);
        let (mut r, version) = (Reader::new(&bytes), version.parse().unwrap());
        let a = if kind.ends_with('n') { codec::read(&mut r, version) } else { legacy::read(&mut r, version) }?;
        assert_eq!(r.left(), 0, "{file}");
        Ok(a)
    };
    let (mut poses, mut same, mut files) = (String::new(), 0, 0);
    let mut names: Vec<String> = std::fs::read_dir(format!("{dir}/j")).unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap().replace(".bin", "")).collect();
    names.sort();
    for name in names {
        files += 1;
        // Every version is written from the newest.
        let newest = read(&format!("{}.n7", &name[..name.len() - 3])).unwrap();
        let version = name[name.len() - 1..].parse().unwrap();
        let mut w = Writer::default();
        if name.as_bytes()[name.len() - 2] == b'n' {
            codec::write(&mut w, &newest, version);
        } else {
            legacy::write(&mut w, &newest, version);
        }
        same += usize::from(w.0 == std::fs::read(format!("{dir}/j/{name}.bin")).unwrap());
        std::fs::write(format!("{dir}/r/{name}.bin"), w.0).unwrap();
    }
    for line in std::fs::read_to_string(format!("{dir}/j.txt")).unwrap().lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let anim = match read(f[0]) {
            Ok(a) => a,
            Err(e) => {
                println!("{} {e}", f[0]);
                continue;
            }
        };
        let k: f32 = f[1].parse().unwrap();
        let mut m = play::moment(&anim, anim.length.min(400.0) * k * 2.3 / 20.0);
        if let Some(m) = &mut m {
            m.tick = f[3].split('|').next().unwrap().parse::<f32>().unwrap().min(anim.length);
        }
        poses += &format!("{} {} {} 0", f[0], f[1], m.is_some());
        for i in 0..play::BONES.len() {
            let mut v = [0.1 + i as f32 * 0.05, -0.2, 0.3, 0.5, -0.25, 0.75, 1.0, 1.0, 1.0, 0.0];
            if let Some(m) = m {
                v = Frame::new(&anim, m).bone(i, v);
            }
            v.iter().for_each(|x| poses += &format!("|{x:.4}"));
        }
        poses += "\n";
    }
    std::fs::write(format!("{dir}/rust.txt"), poses).unwrap();
    println!("{same} of {files} files are the same bytes as Java's");
}
