//! Reads PNG images: the icons that players and servers give their emotes, and the textures of models.

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The most pixels an image may have (`NetworkUtils.MAX_TEXTURE_PIXELS`).
pub const MOST_PIXELS: u64 = 2048 * 2048;

pub fn read(bytes: &[u8]) -> Result<Image, &'static str> {
    let mut rest = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n").ok_or("not a PNG")?;
    let (mut head, mut palette, mut clear, mut packed) = (None, &[][..], &[][..], Vec::new());
    while rest.len() >= 12 {
        let n = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        let kind = &rest[4..8];
        let end = n.checked_add(12).filter(|e| *e <= rest.len()).ok_or("cut short")?;
        let data = &rest[8..8 + n];
        match kind {
            b"IHDR" if n == 13 => head = Some(data),
            b"PLTE" => palette = data,
            b"tRNS" => clear = data,
            b"IDAT" => packed.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        rest = &rest[end..];
    }
    let h = head.ok_or("no header")?;
    let side = |i: usize| u32::from_be_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]) as usize;
    let (width, height, depth, colour) = (side(0), side(4), usize::from(h[8]), h[9]);
    if width == 0 || height == 0 || width as u64 * height as u64 > MOST_PIXELS {
        return Err("too many pixels, or none");
    }
    if h[12] != 0 {
        return Err("interlaced");
    }
    let parts = match colour {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return Err("an unknown colour type"),
    };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16) || (depth < 8 && parts > 1) || (depth == 16 && colour == 3) {
        return Err("an unknown depth");
    }
    let (row, pixel) = ((width * parts * depth).div_ceil(8), (parts * depth).div_ceil(8));
    let mut raw = inflate(packed.get(2..).ok_or("no pixels")?, (row + 1) * height)?;
    if raw.len() < (row + 1) * height {
        return Err("too few pixels");
    }
    let mut above = vec![0; row];
    let mut rgba = Vec::with_capacity(width * height * 4);
    for line in raw.chunks_exact_mut(row + 1).take(height) {
        let (filter, line) = line.split_first_mut().ok_or("too few pixels")?;
        for i in 0..row {
            let a = if i >= pixel { line[i - pixel] } else { 0 };
            let b = above[i];
            let c = if i >= pixel { above[i - pixel] } else { 0 };
            let add = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let p = i32::from(a) + i32::from(b) - i32::from(c);
                    let far = |v: u8| (p - i32::from(v)).abs();
                    if far(a) <= far(b) && far(a) <= far(c) {
                        a
                    } else if far(b) <= far(c) {
                        b
                    } else {
                        c
                    }
                }
                _ => return Err("an unknown filter"),
            };
            line[i] = line[i].wrapping_add(add);
        }
        for x in 0..width {
            let part = |k: usize| match depth {
                8 => line[x * parts + k],
                16 => line[(x * parts + k) * 2],
                _ => {
                    let bit = x * depth;
                    let v = (line[bit / 8] >> (8 - depth - bit % 8)) & ((1 << depth) - 1);
                    if colour == 3 { v } else { (u16::from(v) * 255 / ((1 << depth) - 1)) as u8 }
                }
            };
            rgba.extend(match colour {
                0 => [part(0), part(0), part(0), 255],
                2 => [part(0), part(1), part(2), 255],
                3 => {
                    let i = usize::from(part(0));
                    let c = palette.get(i * 3..i * 3 + 3).ok_or("a colour out of the palette")?;
                    [c[0], c[1], c[2], clear.get(i).copied().unwrap_or(255)]
                }
                4 => [part(0), part(0), part(0), part(1)],
                _ => [part(0), part(1), part(2), part(3)],
            });
        }
        above.copy_from_slice(line);
    }
    Ok(Image { width: width as u32, height: height as u32, rgba })
}

/// The same PNG with only its picture. Emotecraft refuses one with anything more, such as a date or
/// the name of a program, in a packet. `None` for a file that is no whole PNG.
pub fn bare(bytes: &[u8]) -> Option<Vec<u8>> {
    let sign = b"\x89PNG\r\n\x1a\n";
    let mut rest = bytes.strip_prefix(sign)?;
    let mut out = sign.to_vec();
    loop {
        let n = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let chunk = rest.get(..n.checked_add(12)?)?;
        let kind = &chunk[4..8];
        if matches!(kind, b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND") {
            out.extend_from_slice(chunk);
        }
        if kind == b"IEND" {
            return Some(out);
        }
        rest = &rest[chunk.len()..];
    }
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

const SHORT: &str = "its pixels are cut short";
const WRONG: &str = "its pixels are damaged";

impl Bits<'_> {
    fn bit(&mut self) -> Result<usize, &'static str> {
        let byte = *self.data.get(self.at / 8).ok_or(SHORT)?;
        let bit = byte >> (self.at % 8) & 1;
        self.at += 1;
        Ok(bit.into())
    }
    fn take(&mut self, n: usize) -> Result<usize, &'static str> {
        (0..n).try_fold(0, |v, i| Ok(v | self.bit()? << i))
    }
}

/// A Huffman code: how many codes there are of each length, and their symbols in order.
struct Code {
    count: [usize; 16],
    symbols: Vec<usize>,
}

impl Code {
    fn new(lengths: &[usize]) -> Self {
        let mut count = [0; 16];
        lengths.iter().for_each(|l| count[*l] += 1);
        let symbols = (1..16)
            .flat_map(|n| lengths.iter().enumerate().filter(move |(_, l)| **l == n).map(|(i, _)| i))
            .collect();
        count[0] = 0;
        Self { count, symbols }
    }
    fn read(&self, bits: &mut Bits<'_>) -> Result<usize, &'static str> {
        let (mut code, mut first, mut index) = (0, 0, 0);
        for n in &self.count[1..] {
            code |= bits.bit()?;
            if code < first + n {
                return self.symbols.get(index + code - first).copied().ok_or(WRONG);
            }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        Err(WRONG)
    }
}

/// Unpacks a deflate stream of at most `most` bytes.
fn inflate(data: &[u8], most: usize) -> Result<Vec<u8>, &'static str> {
    let mut bits = Bits { data, at: 0 };
    let mut out = Vec::with_capacity(most);
    loop {
        let last = bits.bit()? == 1;
        let (lengths, far) = match bits.take(2)? {
            0 => {
                let at = bits.at.div_ceil(8);
                let n = data.get(at..at + 2).ok_or(SHORT)?;
                let n = usize::from(u16::from_le_bytes([n[0], n[1]]));
                out.extend_from_slice(data.get(at + 4..at + 4 + n).ok_or(SHORT)?);
                bits.at = (at + 4 + n) * 8;
                if out.len() > most {
                    return Err(WRONG);
                }
                if last {
                    return Ok(out);
                }
                continue;
            }
            1 => {
                let lengths: Vec<usize> = (0..288)
                    .map(|i| match i {
                        0..144 => 8,
                        144..256 => 9,
                        256..280 => 7,
                        _ => 8,
                    })
                    .collect();
                (Code::new(&lengths), Code::new(&[5; 30]))
            }
            2 => {
                let (n, m, k) = (bits.take(5)? + 257, bits.take(5)? + 1, bits.take(4)? + 4);
                let mut lengths = [0; 19];
                for i in &[16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][..k] {
                    lengths[*i] = bits.take(3)?;
                }
                let code = Code::new(&lengths);
                let mut lengths: Vec<usize> = Vec::with_capacity(n + m);
                while lengths.len() < n + m {
                    let (v, times) = match code.read(&mut bits)? {
                        16 => (*lengths.last().ok_or(WRONG)?, 3 + bits.take(2)?),
                        17 => (0, 3 + bits.take(3)?),
                        18 => (0, 11 + bits.take(7)?),
                        v => (v, 1),
                    };
                    lengths.extend(std::iter::repeat_n(v, times));
                }
                (Code::new(&lengths[..n]), Code::new(&lengths[n..n + m]))
            }
            _ => return Err(WRONG),
        };
        loop {
            match lengths.read(&mut bits)? {
                v @ 0..256 => out.push(v as u8),
                256 => break,
                v @ 257..286 => {
                    let i = v - 257;
                    let n = match i {
                        0..8 => i + 3,
                        28 => 258,
                        _ => ((4 + i % 4) << (i / 4 - 1)) + 3 + bits.take(i / 4 - 1)?,
                    };
                    let d = far.read(&mut bits)?;
                    let back = if d < 4 { d + 1 } else { ((2 + d % 2) << (d / 2 - 1)) + 1 + bits.take(d / 2 - 1)? };
                    let from = out.len().checked_sub(back).ok_or(WRONG)?;
                    (from..from + n).for_each(|i| out.push(out[i]));
                }
                _ => return Err(WRONG),
            }
            if out.len() > most {
                return Err(WRONG);
            }
        }
        if last {
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bare_keeps_the_picture() {
        let plain = std::fs::read("assets/rustmotes/textures/gui/sprites/icon/clap.png").unwrap();
        let mut more = plain.clone();
        more.splice(33..33, *b"\0\0\0\x04tEXta\0bc\0\0\0\0");
        more.push(0);
        let bare = super::bare(&more).unwrap();
        assert_eq!(Some(&bare), super::bare(&plain).as_ref());
        assert_eq!(super::read(&bare).unwrap().rgba, super::read(&plain).unwrap().rgba);
        assert!((0..plain.len()).step_by(97).all(|n| super::bare(&plain[..n]).is_none()));
        if let Ok(folder) = std::env::var("RUSTMOTES_OUT_BARE") {
            for e in std::fs::read_dir("assets/rustmotes/textures/gui/sprites/icon").unwrap() {
                let e = e.unwrap();
                let bare = super::bare(&std::fs::read(e.path()).unwrap()).unwrap();
                std::fs::write(std::path::Path::new(&folder).join(e.file_name()), bare).unwrap();
            }
        }
    }

    #[test]
    fn reads_the_icons() {
        for name in ["clap", "waving", "rock_paper_scissors"] {
            let bytes = std::fs::read(format!("assets/rustmotes/textures/gui/sprites/icon/{name}.png")).unwrap();
            let image = super::read(&bytes).unwrap();
            assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
            assert!(super::read(&bytes[..bytes.len() / 2]).is_err());
            if let Ok(folder) = std::env::var("RUSTMOTES_OUT_ICONS") {
                std::fs::write(format!("{folder}/{name}.rgba"), image.rgba).unwrap();
            }
        }
    }
}
