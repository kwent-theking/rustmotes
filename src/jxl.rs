//! STUB: the reader of JPEG XL images is written apart from this and takes this file's place.
use crate::png::Image;

pub fn read(_: &[u8]) -> Result<Image, String> {
    Err("JPEG XL is not read yet".into())
}
