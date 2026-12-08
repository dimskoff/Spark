//! End to end: `spark import` bakes block-compressed cache files and the report names the codec of every texture.
//! A normal map (a file name whose stem ends with `normal`, `nrm`, `norm` or `n` after a `_`, `-` or `.` separator)
//! imports as BC5 and colour as BC3 or, with `--bc7`, as BC7. The cache is read back with `engine::texture_import` (exactly what the game
//! loads) and the blocks are decoded with texpresso (BC5) and `engine::bc7` (BC7): the report and the data must agree.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use engine::ImageData;
use engine::texture_import::{self, Format};

const SPARK: &str = env!("CARGO_BIN_EXE_spark");

/// The BC7 bound this file asserts on the colour fixture below, out of 255 per channel. `spark_core::bc7` promises a
/// mean of at most 2.0 and a worst of 16 on its own photo-like image. The fixture here is a two-axis gradient (R with x,
/// G with y and B with x + y, so the texels of a 4x4 block lie on a 2-D sheet in RGBA space) plus a noise grain of
/// +-3, which asks more of a one-subset mode-6 block than the codec's own image: it measures about 2.4 mean / 9 worst
/// today, so the numbers below are that codec bound plus the margin this fixture costs. An import that decodes outside
/// them stored the wrong blocks or encoded with another codec; tighten them when the codec gains quality (the ceiling
/// is 2.0 / 16).
const BC7_MEAN: f64 = 3.0;
const BC7_MAX: u32 = 16;

/// A fresh game folder with an `assets/` directory, under the system temp folder.
fn temp_dir(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-import-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).expect("create the temp game folder");
    dir.canonicalize().expect("the temp folder exists")
}

fn spark(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(SPARK).args(args).current_dir(dir).output().expect("run spark");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// Deterministic noise (xorshift32): content no deflate pass can shrink, so the byte counts below are the codecs'.
fn noise(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed
}

/// One texel of per-texel grain in [-0.08, 0.08]: high-frequency detail a 4x4 block cannot flatten away.
fn grain(seed: &mut u32) -> f32 {
    (noise(seed) % 161) as f32 / 1000.0 - 0.08
}

/// A tangent-space normal map of a rippled surface plus a little per-texel grain, so it is a plausible map and not
/// one flat block; nz is positive and the direction is unit length by construction.
fn normal_map(size: u32) -> ImageData {
    let mut seed = 0x9E37_79B9u32;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (x as f32 / size as f32 * std::f32::consts::TAU, y as f32 / size as f32 * std::f32::consts::TAU);
            let nx = -0.35 * 3.0 * (3.0 * u).cos() * (2.0 * v).cos() + grain(&mut seed);
            let ny = 0.35 * 2.0 * (3.0 * u).sin() * (2.0 * v).sin() + grain(&mut seed);
            let length = (nx * nx + ny * ny + 1.0).sqrt();
            for value in [nx / length, ny / length, 1.0 / length] {
                pixels.push(((value * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
            }
            pixels.push(255);
        }
    }
    ImageData::new(size, size, pixels)
}

/// A photo-like colour texture: two gradients, seeded noise and a partly transparent block.
fn color_texture(width: u32, height: u32) -> ImageData {
    let mut seed = 0x1234_5678u32;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let grain = (noise(&mut seed) % 7) as i32 - 3;
            let gradient = [(x * 255 / width) as i32, (y * 255 / height) as i32, ((x + y) * 255 / (width + height)) as i32];
            for channel in gradient {
                pixels.push((channel + grain).clamp(0, 255) as u8);
            }
            // One 4x4 block of alpha 96, every other texel opaque: alpha stays constant inside a block, which is
            // what BC7 mode 6 keeps exactly, so the colour bound below is about the colour channels.
            pixels.push(if (x / 4, y / 4) == (width / 8, height / 8) { 96 } else { 255 });
        }
    }
    ImageData::new(width, height, pixels)
}

/// The cache file `spark import` wrote for one file of the game, decoded exactly as the game loads it.
fn cache(root: &Path, source: &str) -> (ImageData, texture_import::TextureMips) {
    let path = texture_import::cache_path(root, &root.join(source)).expect("a cache path inside the game folder");
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("no cache at {}: {error}", path.display()));
    let contents = std::fs::read(root.join(source)).expect("read the source image");
    texture_import::decode(&bytes, &contents).expect("the cache decodes against its own source")
}

/// The object a `--json` report has for one file of the game.
fn asset<'a>(report: &'a serde_json::Value, path: &str) -> &'a serde_json::Value {
    report["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|asset| asset["path"] == path))
        .unwrap_or_else(|| panic!("no {path} in the report: {report}"))
}

/// A cached normal map is unit length when decoded (z rebuilt from x and y) and keeps the source's x and y: BC5 has
/// half the bytes of the RGBA8 chain, which is why a normal map defaults to it.
#[test]
fn a_normal_map_imports_as_bc5_with_half_the_bytes_and_the_same_directions() {
    let dir = temp_dir("bc5");
    let size = 64;
    let image = normal_map(size);
    image.save_png(&dir.join("assets/rock_normal.png")).expect("save the normal map");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc3"]);
    assert_eq!(code, 0, "import failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/rock_normal.png: imported (bc5)"), "{stdout}");

    let (cached, mips) = cache(&dir, "assets/rock_normal.png");
    assert_eq!((cached.width, cached.height), (size, size));
    assert_eq!(mips.format, Format::Bc5, "a normal map stores its two channels in BC5");

    // The whole BC5 block chain against the whole uncompressed RGBA8 chain of the same image.
    let rgba8 = size as u64 * size as u64 * 4 + Format::None.chain_bytes(size, size).0 as u64;
    let (tail, blocks) = Format::Bc5.chain_bytes(size, size);
    assert_eq!((mips.rgba_tail.len(), mips.blocks.len()), (tail, blocks), "the cache holds the full BC5 chain");
    assert_eq!(mips.bytes(), (tail + blocks) as u64, "TextureMips::bytes counts both chains");
    assert!(mips.blocks.len() as u64 * 2 <= rgba8, "BC5 is {} bytes, not half of {rgba8}", mips.blocks.len());

    // Decode the base level the way the GPU does, then rebuild z from x and y as the shader does.
    let blocks_wide = size.div_ceil(4) as usize;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    texpresso::Format::Bc5.decompress(&mips.blocks[..blocks_wide * blocks_wide * 16], size as usize, size as usize, &mut rgba);
    let decode = |byte: u8| byte as f32 / 255.0 * 2.0 - 1.0;
    let (mut worst_xy, mut worst_length) = (0f32, 0f32);
    for (texel, source) in rgba.as_chunks::<4>().0.iter().zip(image.pixels.as_chunks::<4>().0) {
        let (x, y) = (decode(texel[0]), decode(texel[1]));
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        worst_xy = worst_xy.max((x - decode(source[0])).abs()).max((y - decode(source[1])).abs());
        worst_length = worst_length.max((x * x + y * y + z * z).sqrt() - 1.0).abs();
    }
    eprintln!("bc5: {} block bytes for {rgba8} bytes of RGBA8, worst x/y {worst_xy:.4}, worst length {worst_length:.4}", mips.blocks.len());
    assert!(worst_length <= 0.03, "every decoded normal must be unit length, worst error {worst_length}");
    assert!(worst_xy <= 0.10, "x and y must stay close to the source, worst error {worst_xy}");
}

/// A cached colour texture decodes within the codec's own error bound (see BC7_MEAN / BC7_MAX) and the report says
/// the codec, so `--bc7` is a real high-quality colour import and not a renamed BC3.
#[test]
fn a_colour_texture_imports_as_bc7_within_the_codec_error_bound() {
    let dir = temp_dir("bc7");
    let (width, height) = (64, 64);
    let image = color_texture(width, height);
    image.save_png(&dir.join("assets/logo.png")).expect("save the colour texture");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc7"]);
    assert_eq!(code, 0, "import failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/logo.png: imported (bc7)"), "{stdout}");

    let (_, mips) = cache(&dir, "assets/logo.png");
    assert_eq!(mips.format, Format::Bc7);
    let blocks_wide = width.div_ceil(4) as usize;
    let decoded = engine::bc7::decode(&mips.blocks[..blocks_wide * blocks_wide * 16], width, height);
    assert_eq!(decoded.len(), image.pixels.len(), "one RGBA8 texel per source texel");
    let (mut sum, mut worst, mut texels) = ([0f64; 4], [0u32; 4], 0f64);
    for (texel, source) in decoded.as_chunks::<4>().0.iter().zip(image.pixels.as_chunks::<4>().0) {
        for channel in 0..4 {
            let error = u32::from(texel[channel].abs_diff(source[channel]));
            sum[channel] += f64::from(error);
            worst[channel] = worst[channel].max(error);
        }
        texels += 1.0;
    }
    let mean = sum.map(|sum| sum / texels.max(1.0));
    eprintln!("bc7: mean error per channel {mean:?}, worst {worst:?} (of 255)");
    for channel in 0..4 {
        assert!(mean[channel] <= BC7_MEAN, "channel {channel} mean error {} is over the codec's {BC7_MEAN}", mean[channel]);
        assert!(worst[channel] <= BC7_MAX, "channel {channel} worst error {} is over the codec's {BC7_MAX}", worst[channel]);
    }
    assert_eq!(worst[3], 0, "alpha is constant inside every block, so BC7 keeps it exactly");
}

/// The text report names the codec of every texture and a second run says `current` with the same codec; the cache
/// decodes to it, a cache in another codec is stale for `--check`, and `--json` carries the codec and the bytes.
#[test]
fn the_report_names_the_codec_of_every_texture_and_a_second_run_says_current() {
    let dir = temp_dir("report");
    color_texture(32, 32).save_png(&dir.join("assets/wall.png")).expect("save the colour texture");
    normal_map(32).save_png(&dir.join("assets/rock_normal.png")).expect("save the normal map");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc3"]);
    assert_eq!(code, 0, "import failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/rock_normal.png: imported (bc5)"), "{stdout}");
    assert!(stdout.contains("assets/wall.png: imported (bc3)"), "{stdout}");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc3"]);
    assert_eq!(code, 0, "the second run failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/rock_normal.png: current (bc5)"), "{stdout}");
    assert!(stdout.contains("assets/wall.png: current (bc3)"), "{stdout}");

    // What the game loads: the cache decodes to the codec the report named.
    assert_eq!(cache(&dir, "assets/wall.png").1.format, Format::Bc3);
    assert_eq!(cache(&dir, "assets/rock_normal.png").1.format, Format::Bc5);

    // A texture cached in another codec is stale: --check writes nothing and fails.
    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc7", "--check"]);
    assert_eq!(code, 1, "--check must report the other codec as stale:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/wall.png: error (cache is missing, stale or imported with different options)"), "{stdout}");
    assert_eq!(cache(&dir, "assets/wall.png").1.format, Format::Bc3, "--check writes nothing");

    // The JSON report: cache_format 2, the codec per asset and the bytes its block chain takes.
    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc7", "--force", "--json"]);
    assert_eq!(code, 0, "the JSON run failed:\n{stderr}");
    let report: serde_json::Value = serde_json::from_str(stdout.trim()).expect("--json prints one object");
    assert_eq!(report["cache_format"], 2);
    assert_eq!(report["color"], "bc7");
    assert_eq!(report["normals"], "bc5");
    let wall = asset(&report, "assets/wall.png");
    assert_eq!(wall["status"], "imported");
    assert_eq!(wall["format"], "bc7");
    assert!(wall["fallback"].is_null(), "BC7 covers a 32x32 image: {wall}");
    assert!(wall["import"]["block_bytes"].as_u64().is_some_and(|bytes| bytes > 0), "the block chain has bytes: {wall}");
    assert_eq!(cache(&dir, "assets/wall.png").1.format, Format::Bc7);
}

/// A block codec covers whole 4x4 tiles, so a 30x18 texture imports uncompressed: the report says why, the cache
/// holds the plain chain and the game still loads the picture. `--json` carries the same reason.
#[test]
fn an_odd_size_texture_reports_none_with_the_reason_and_loads_uncompressed() {
    let dir = temp_dir("odd");
    let (width, height) = (30, 18);
    let image = color_texture(width, height);
    image.save_png(&dir.join("assets/logo.png")).expect("save the odd-size texture");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc3"]);
    assert_eq!(code, 0, "import failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/logo.png: imported (none: size not a multiple of 4)"), "{stdout}");

    let (cached, mips) = cache(&dir, "assets/logo.png");
    assert_eq!(mips.format, Format::None, "no codec covers 30x18");
    assert!(mips.blocks.is_empty(), "an uncompressed cache has no block chain");
    assert_eq!(mips.rgba_tail.len(), Format::None.chain_bytes(width, height).0, "the whole mip chain is there");
    assert_eq!(cached.pixels, image.pixels, "the base image is stored byte for byte");

    // --json: the codec is "none" and the reason is the image size; asking for BC7 does not change that.
    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc7", "--force", "--json"]);
    assert_eq!(code, 0, "the JSON run failed:\n{stderr}");
    let report: serde_json::Value = serde_json::from_str(stdout.trim()).expect("--json prints one object");
    let logo = asset(&report, "assets/logo.png");
    assert_eq!(logo["status"], "imported");
    assert_eq!(logo["format"], "none");
    assert_eq!(logo["fallback"], "size not a multiple of 4");
    assert_eq!(logo["import"]["block_bytes"], 0);
}

/// The documented defaults: `--bc5` compresses normal maps only, `--no-bc5` leaves them alone while colour stays
/// compressed, and two colour codecs (or two normal-map policies) at once are a usage error rather than a guess.
#[test]
fn the_flags_pick_the_codec_per_role_and_a_contradiction_is_a_usage_error() {
    let dir = temp_dir("flags");
    color_texture(16, 16).save_png(&dir.join("assets/wall.png")).expect("save the colour texture");
    normal_map(16).save_png(&dir.join("assets/rock_normal.png")).expect("save the normal map");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc5"]);
    assert_eq!(code, 0, "import failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/rock_normal.png: imported (bc5)"), "{stdout}");
    assert!(stdout.contains("assets/wall.png: imported (none)"), "{stdout}");
    assert_eq!(cache(&dir, "assets/wall.png").1.format, Format::None, "--bc5 compresses normal maps only");

    let (code, stdout, stderr) = spark(&dir, &["import", ".", "--bc3", "--no-bc5", "--force"]);
    assert_eq!(code, 0, "import failed:\n{stdout}{stderr}");
    assert!(stdout.contains("assets/wall.png: imported (bc3)"), "{stdout}");
    assert!(stdout.contains("assets/rock_normal.png: imported (none)"), "{stdout}");
    assert_eq!(cache(&dir, "assets/rock_normal.png").1.format, Format::None, "--no-bc5 leaves normal maps alone");

    for pair in [["--bc3", "--bc7"], ["--bc5", "--no-bc5"]] {
        let (code, _, stderr) = spark(&dir, &["import", ".", pair[0], pair[1]]);
        assert_eq!(code, 2, "{} {} must be a usage error:\n{stderr}", pair[0], pair[1]);
        assert!(stderr.contains("cannot be combined"), "{stderr}");
    }
}
