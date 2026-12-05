//! Versioned, content-checked offline texture cache. A source image stays usable without its cache.

use std::path::{Path, PathBuf};

use crate::assets::ImageData;
use crate::sha256::Sha256;

pub const DIRECTORY: &str = "spark-import";
const MAGIC: &[u8; 8] = b"SPKTEX01";
const HEADER: usize = 52;

#[derive(Debug)]
pub struct TextureMips {
    /// RGBA8 sRGB levels after the base image, largest first.
    pub rgba_tail: Vec<u8>,
    /// BC3 sRGB levels including the base image, largest first.
    pub bc3: Vec<u8>,
}

impl TextureMips {
    pub fn bytes(&self) -> u64 {
        (self.rgba_tail.len() + self.bc3.len()) as u64
    }

    pub(crate) fn matches(&self, image: &ImageData) -> bool {
        let (w, h) = (image.width, image.height);
        let rgba = levels(w, h).skip(1).map(|(w, h)| w as usize * h as usize * 4).sum::<usize>();
        let blocks = levels(w, h).map(|(w, h)| w.div_ceil(4) as usize * h.div_ceil(4) as usize * 16).sum::<usize>();
        self.rgba_tail.len() == rgba && (self.bc3.is_empty() || (w.is_multiple_of(4) && h.is_multiple_of(4) && self.bc3.len() == blocks))
    }
}

pub fn cache_path(root: &Path, source: &Path) -> Option<PathBuf> {
    let relative = source.strip_prefix(root).ok()?;
    let mut name = relative.file_name()?.to_os_string();
    name.push(".sptex");
    Some(root.join(DIRECTORY).join(relative.with_file_name(name)))
}

pub fn levels(width: u32, height: u32) -> impl Iterator<Item = (u32, u32)> {
    (0..width.max(height).max(1).ilog2() + 1).map(move |level| ((width >> level).max(1), (height >> level).max(1)))
}

fn fingerprint(source: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(source);
    hash.finalize()
}

fn header(cache: &[u8], source: &[u8]) -> Option<(u32, u32, bool)> {
    if cache.len() < HEADER || &cache[..8] != MAGIC || cache[8..40] != fingerprint(source) {
        return None;
    }
    let width = u32::from_le_bytes(cache[40..44].try_into().ok()?);
    let height = u32::from_le_bytes(cache[44..48].try_into().ok()?);
    let bc3 = match u32::from_le_bytes(cache[48..52].try_into().ok()?) {
        0 => false,
        1 if width.is_multiple_of(4) && height.is_multiple_of(4) => true,
        _ => return None,
    };
    (width > 0 && height > 0).then_some((width, height, bc3))
}

pub fn is_current(cache: &[u8], source: &[u8], bc3: bool) -> bool {
    decode(cache, source).is_some_and(|(image, mips)| {
        let expected = bc3 && image.width.is_multiple_of(4) && image.height.is_multiple_of(4);
        mips.bc3.is_empty() != expected
    })
}

/// Returns None for stale or corrupt cache data. Allocation is bounded by the validated dimensions.
pub fn decode(cache: &[u8], source: &[u8]) -> Option<(ImageData, TextureMips)> {
    let (width, height, compressed) = header(cache, source)?;
    let base = ImageData::byte_len(width, height)?;
    let rgba_len: usize = levels(width, height).map(|(w, h)| w as usize * h as usize * 4).sum();
    let bc3_len =
        if compressed { levels(width, height).map(|(w, h)| w.div_ceil(4) as usize * h.div_ceil(4) as usize * 16).sum() } else { 0 };
    let split = cache.len().checked_sub(bc3_len)?;
    let packed = cache.get(HEADER..split)?;
    let mut pixels = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, rgba_len).ok()?;
    if pixels.len() != rgba_len {
        return None;
    }
    let rgba_tail = pixels.split_off(base);
    let bc3 = cache[split..].to_vec();
    Some((ImageData::try_new(width, height, pixels).ok()?, TextureMips { rgba_tail, bc3 }))
}

/// Loads prebuilt color mips when their source still matches. Original bytes remain the fallback.
pub fn load(root: &Path, path: &Path, source: &[u8]) -> Result<(ImageData, Option<TextureMips>), String> {
    if let Some(cache) = cache_path(root, path)
        && let Ok(bytes) = crate::vfs::read(&cache)
        && let Some((image, mips)) = decode(&bytes, source)
    {
        return Ok((image, Some(mips)));
    }
    ImageData::decode(source).map(|image| (image, None)).map_err(|error| format!("cannot load image '{}': {error}", path.display()))
}

/// Bake a mip chain in linear light and optionally encode each level as BC3.
pub type BlockEncoder = fn(&[u8], u32, u32, &mut Vec<u8>);

pub fn compile(source: &[u8], image: ImageData, encode_bc3: Option<BlockEncoder>) -> Vec<u8> {
    let (width, height) = (image.width, image.height);
    let mut level = image.pixels;
    let mut all = level.clone();
    let mut blocks = Vec::new();
    let encode_bc3 = encode_bc3.filter(|_| width.is_multiple_of(4) && height.is_multiple_of(4));
    if let Some(encode) = encode_bc3 {
        encode(&level, width, height, &mut blocks);
    }
    let linear: [f32; 256] = std::array::from_fn(|i| {
        let channel = i as f32 / 255.0;
        if channel <= 0.04045 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
    });
    let (mut w, mut h) = (width, height);
    for (nw, nh) in levels(width, height).skip(1) {
        level = downsample(&level, (w, h), (nw, nh), &linear);
        if let Some(encode) = encode_bc3 {
            encode(&level, nw, nh, &mut blocks);
        }
        all.extend_from_slice(&level);
        (w, h) = (nw, nh);
    }
    let mut out = MAGIC.to_vec();
    out.extend(fingerprint(source));
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    out.extend(u32::from(encode_bc3.is_some()).to_le_bytes());
    out.extend(miniz_oxide::deflate::compress_to_vec_zlib(&all, 6));
    out.extend(blocks);
    out
}

fn downsample(src: &[u8], (w, h): (u32, u32), (nw, nh): (u32, u32), linear: &[f32; 256]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        for x in 0..nw {
            let (left, top) = (x * w / nw, y * h / nh);
            let (right, bottom) = ((x + 1) * w / nw, (y + 1) * h / nh);
            let count = ((right - left) * (bottom - top)) as f32;
            let mut rgb = [0.0; 3];
            let mut alpha = 0.0;
            for sy in top..bottom {
                for sx in left..right {
                    let pixel = &src[(sy as usize * w as usize + sx as usize) * 4..][..4];
                    let a = pixel[3] as f32 / 255.0;
                    alpha += a;
                    for channel in 0..3 {
                        rgb[channel] += linear[pixel[channel] as usize] * a;
                    }
                }
            }
            for value in rgb {
                let value = if alpha > 0.0 { value / alpha } else { 0.0 };
                let code = if value <= 0.0031308 { 12.92 * value } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 };
                out.push((code * 255.0).round() as u8);
            }
            out.push((alpha / count * 255.0).round() as u8);
        }
    }
    out
}
