//! Reads JPEG XL images: Emotecraft sends the icons of its emotes and the textures of their models so.

use crate::png::{Image, MOST_PIXELS};
use jxl_oxide::{AllocTracker, EnumColourEncoding, JxlImage, PixelFormat};

/// What decoding may take: the pixels as the decoder keeps them, and room to work in.
const MOST_MEMORY: usize = 256 << 20;

pub fn read(bytes: &[u8]) -> Result<Image, String> {
    let mut image = JxlImage::builder()
        .alloc_tracker(AllocTracker::with_limit(MOST_MEMORY))
        .read(bytes)
        .map_err(|e| e.to_string())?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err("it has too many pixels".into());
    }
    // Emotecraft sends one frame. More of them could make a small file a lot of work.
    if image.num_loaded_frames() != 1 || image.num_loaded_keyframes() != 1 || !image.is_loading_done() {
        return Err("not one whole picture".into());
    }
    image.request_color_encoding(EnumColourEncoding::srgb(jxl_oxide::RenderingIntent::Relative));
    let format = image.pixel_format();
    let render = image.render_frame(0).map_err(|e| e.to_string())?;
    let mut stream = render.stream();
    let parts = stream.channels() as usize;
    let mut raw = vec![0u8; width as usize * height as usize * parts];
    if stream.width() != width || stream.height() != height || stream.write_to_buffer(&mut raw) != raw.len() {
        return Err("too few pixels".into());
    }
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for p in raw.chunks_exact(parts) {
        rgba.extend(match format {
            PixelFormat::Gray => [p[0], p[0], p[0], 255],
            PixelFormat::Graya => [p[0], p[0], p[0], p[1]],
            PixelFormat::Rgb => [p[0], p[1], p[2], 255],
            PixelFormat::Rgba => [p[0], p[1], p[2], p[3]],
            _ => return Err("not in red, green and blue".into()),
        });
    }
    Ok(Image { width, height, rgba })
}

#[cfg(test)]
mod tests {
    /// A 6 by 5 picture with clear parts, and a 3 by 2 one without, written by the library Emotecraft uses.
    const CLEAR: &[u8] = include_bytes!("test_images/clear.jxl");
    const OPAQUE: &[u8] = include_bytes!("test_images/opaque.jxl");

    #[test]
    fn reads_what_emotecraft_writes() {
        let image = super::read(CLEAR).unwrap();
        assert_eq!((image.width, image.height), (6, 5));
        for (i, p) in image.rgba.chunks_exact(4).enumerate() {
            let (x, y) = (i as u8 % 6, i as u8 / 6);
            assert_eq!(p, [x * 40, y * 50, x * y * 7, 255 - x * 51], "at {x} {y}");
        }
        let image = super::read(OPAQUE).unwrap();
        assert_eq!((image.width, image.height), (3, 2));
        for (i, p) in image.rgba.chunks_exact(4).enumerate() {
            let (x, y) = (i as u8 % 3, i as u8 / 3);
            assert_eq!(p, [200 - x * 60, y * 90, 17 + x, 255], "at {x} {y}");
        }
    }

    #[test]
    fn damaged_files_are_refused_not_fatal() {
        let mut seed = 9u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for file in [CLEAR, OPAQUE] {
            for n in 0..file.len() {
                assert!(super::read(&file[..n]).is_err(), "{n} bytes are enough");
            }
            for _ in 0..3000 {
                let mut bytes = file.to_vec();
                for _ in 0..1 + next() % 4 {
                    let at = next() as usize % bytes.len();
                    bytes[at] = next() as u8;
                }
                let _ = super::read(&bytes);
            }
        }
        for _ in 0..3000 {
            let mut bytes = vec![0xFF, 0x0A];
            bytes.extend((0..next() % 200).map(|_| next() as u8));
            let _ = super::read(&bytes);
        }
    }

    /// Compares the pictures in the folder `RUSTMOTES_JXL` with their pixels beside them.
    #[test]
    fn pictures_match() {
        let Ok(folder) = std::env::var("RUSTMOTES_JXL") else { return };
        let mut wrong = Vec::new();
        for e in std::fs::read_dir(folder).unwrap() {
            let path = e.unwrap().path();
            if path.extension().is_none_or(|e| e != "jxl") {
                continue;
            }
            let start = std::time::Instant::now();
            let image = super::read(&std::fs::read(&path).unwrap());
            let took = start.elapsed();
            let raw = std::fs::read(path.with_extension("rgba")).unwrap();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            match image {
                Ok(i) => {
                    let mut all = i.width.to_be_bytes().to_vec();
                    all.extend(i.height.to_be_bytes());
                    all.extend(&i.rgba);
                    println!("{name} {took:?}");
                    if all != raw {
                        wrong.push(name);
                    }
                }
                Err(why) => wrong.push(format!("{name}: {why}")),
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
