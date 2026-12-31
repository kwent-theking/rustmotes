//! Reading and writing the bytes Emotecraft and PlayerAnimationLibrary put on the wire:
//! big-endian numbers, Minecraft varints and two kinds of strings.

/// The bytes did not hold what the format says they hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bad(pub String);

impl std::fmt::Display for Bad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Res<T> = Result<T, Bad>;

pub fn bad<T>(why: impl Into<String>) -> Res<T> {
    Err(Bad(why.into()))
}

pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    pub fn left(&self) -> usize {
        self.data.len() - self.at
    }
    pub fn pos(&self) -> usize {
        self.at
    }
    pub fn bytes(&mut self, n: usize) -> Res<&'a [u8]> {
        if n > self.left() {
            return bad(format!("wanted {n} bytes, {} left", self.left()));
        }
        let out = &self.data[self.at..self.at + n];
        self.at += n;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Res<[u8; N]> {
        Ok(self.bytes(N)?.try_into().expect("length checked"))
    }
    pub fn u8(&mut self) -> Res<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub fn bool(&mut self) -> Res<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn i32(&mut self) -> Res<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }
    pub fn f32(&mut self) -> Res<f32> {
        Ok(f32::from_be_bytes(self.array()?))
    }
    pub fn uuid(&mut self) -> Res<u128> {
        Ok(u128::from_be_bytes(self.array()?))
    }
    pub fn varint(&mut self) -> Res<i32> {
        let mut out = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 4 && b & 0xF0 != 0 {
                return bad("varint exceeds 32 bits");
            }
            out |= u32::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out as i32);
            }
        }
        bad("varint too long")
    }
    /// A count of entries that each take a byte at least, so no count can be over what is left.
    fn checked(&self, count: i32) -> Res<usize> {
        match usize::try_from(count) {
            Ok(n) if n <= self.left() => Ok(n),
            _ => bad(format!("count {count} is over the {} bytes left", self.left())),
        }
    }
    pub fn count(&mut self) -> Res<usize> {
        let n = self.varint()?;
        self.checked(n)
    }
    pub fn int_count(&mut self) -> Res<usize> {
        let n = self.i32()?;
        self.checked(n)
    }
    /// A varint length and UTF-8 (`ProtocolUtils.readString`).
    pub fn string(&mut self) -> Res<String> {
        let n = self.count()?;
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }
    /// A four byte length and UTF-8 (`LegacyAnimationBinary.getString`).
    pub fn int_string(&mut self) -> Res<String> {
        let n = self.int_count()?;
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }
}

#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.0.push(u8::from(v));
    }
    pub fn i32(&mut self, v: i32) {
        self.0.extend(v.to_be_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.0.extend(v.to_be_bytes());
    }
    pub fn uuid(&mut self, v: u128) {
        self.0.extend(v.to_be_bytes());
    }
    pub fn bytes(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }
    pub fn varint(&mut self, v: i32) {
        let mut v = v as u32;
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    pub fn string(&mut self, s: &str) {
        self.varint(s.len() as i32);
        self.bytes(s.as_bytes());
    }
    pub fn int_string(&mut self, s: &str) {
        self.i32(s.len() as i32);
        self.bytes(s.as_bytes());
    }
}

/// A UUID as Java prints it.
pub fn uuid_text(id: u128) -> String {
    let h = format!("{id:032x}");
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// A UUID as `UUID.fromString` reads it.
pub fn parse_uuid(s: &str) -> Option<u128> {
    let groups: Vec<&str> = s.trim().split('-').collect();
    if groups.len() != 5 {
        return u128::from_str_radix(s.trim(), 16).ok().filter(|_| s.trim().len() == 32);
    }
    let mut out = 0u128;
    for (g, bits) in groups.iter().zip([32u32, 16, 16, 16, 48]) {
        let v = u128::from_str_radix(g, 16).ok()?;
        out = (out << bits) | (v & ((1 << bits) - 1));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overflowing_varints_are_refused_but_signed_values_roundtrip() {
        assert!(Reader::new(&[0x80,0x80,0x80,0x80,0x10]).varint().is_err());
        for v in [i32::MIN, -1, 0, 127, 128, i32::MAX] {
            let mut w = Writer::default(); w.varint(v);
            assert_eq!(Reader::new(&w.0).varint().unwrap(), v);
        }
    }
}
