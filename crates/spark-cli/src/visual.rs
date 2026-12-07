//! `spark screenshot`, `spark inspect`, `spark diff`, `spark golden`: see what the game looks like and how it is built,
//! as JSON, without a window. They run the game headless through this same executable.

use std::path::{Path, PathBuf};

use image::RgbaImage;
use serde_json::{Value, json};

use crate::util::*;

fn game_dir(arg: Option<&String>) -> PathBuf {
    let p = PathBuf::from(arg.map(String::as_str).unwrap_or("."));
    if p.is_file() {
        p.parent().map(Path::to_path_buf).filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from("."))
    } else {
        p
    }
}

/// `--help` / `-h` anywhere in `args`: prints the usage line and returns the exit code to stop with.
fn help(args: &[String], usage: &str) -> Option<i32> {
    args.iter().any(|a| a == "--help" || a == "-h").then(|| {
        println!("{usage}");
        EXIT_OK
    })
}

const SCREENSHOT_USAGE: &str =
    "usage: spark screenshot path/to/game [--frames N] [--size WxH] [--seed N] [--input FILE] [--out FILE] [--json]";
const INSPECT_USAGE: &str =
    "usage: spark inspect path/to/game [--frames N] [--seed N] [--input FILE] [--size WxH] [--screenshot FILE] [--json]";
const DIFF_USAGE: &str = "usage: spark diff a.png b.png [--tolerance 0.01] [--max-bad 0.02] [--out diff.png] [--json]";
const GOLDEN_USAGE: &str =
    "usage: spark golden path/to/game [--golden FILE] [--update] [--frames N] [--size WxH] [--tolerance T] [--max-bad F] [--json]";

/// `spark screenshot`: frames, size, output file, seed, scripted input.
type ScreenshotOptions = (u32, String, Option<String>, Option<u64>, Option<String>);
/// `spark inspect`: frames, size, seed, scripted input, screenshot file.
type InspectOptions = (u32, String, Option<u64>, Option<String>, Option<String>);

fn fail(command: &str, json: bool, code: i32, msg: &str) -> i32 {
    if json {
        print_json(&json!({ "command": command, "ok": false, "exit_code": code, "error": msg }));
    } else {
        eprintln!("spark {command}: {msg}");
    }
    code
}

/// `--name F` as a number from 0 to 1, or `default`; a value that is not one is a usage error, not the default.
fn fraction(args: &mut Vec<String>, name: &str, default: f64) -> Result<f64, String> {
    match take_value(args, name)? {
        None => Ok(default),
        Some(v) => {
            v.parse::<f64>().ok().filter(|f| (0.0..=1.0).contains(f)).ok_or(format!("{name}: expected a number from 0 to 1, got '{v}'"))
        }
    }
}

/// What is left after the options: at most `max` plain arguments, no unknown options.
fn leftover(args: &[String], max: usize) -> Result<(), String> {
    if let Some(a) = args.iter().find(|a| a.starts_with("--")) {
        return Err(format!("unexpected option '{a}'"));
    }
    if args.len() > max {
        return Err(format!("unexpected argument '{}'", args[max]));
    }
    Ok(())
}

/// `--seed N` for a reproducible run: the same seed, input and frame give the same state and picture.
fn seed_arg(args: &mut Vec<String>, name: &str) -> Result<Option<u64>, String> {
    match take_value(args, name)? {
        None => Ok(None),
        Some(v) => v.parse::<u64>().map(Some).map_err(|_| format!("{name}: expected a whole number, got '{v}'")),
    }
}

/// The scripted-input file of a headless run. A value that looks like a flag is a misspelled option, not a file.
fn input_arg(value: Option<String>) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(v) if v.starts_with('-') => Err(format!("--input: expected a file, got '{v}'")),
        Some(v) => Ok(Some(v)),
    }
}

/// `--size WxH`, both sides above 0. The child validates it too; this makes a bad value a usage error with the same
/// message on every command.
fn size_arg(args: &mut Vec<String>) -> Result<String, String> {
    let size = take_value(args, "--size")?.unwrap_or_else(|| "1280x720".into());
    let Some((w, h)) = size.split_once(['x', 'X']) else {
        return Err(format!("--size: expected WIDTHxHEIGHT, e.g. 1280x720, got '{size}'"));
    };
    let ok = [w, h].iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u32>().is_ok_and(|n| n > 0));
    if ok { Ok(size) } else { Err(format!("--size: expected WIDTHxHEIGHT above 0, e.g. 1280x720, got '{size}'")) }
}

/// Width and height of a [`size_arg`] value.
fn viewport(size: &str) -> (u32, u32) {
    size.split_once(['x', 'X']).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or((1280, 720))
}

/// Renders `frames` frames headless and saves the last one to `out`. Returns the child's stderr tail on failure.
fn render(dir: &Path, frames: u32, size: &str, out: &Path, seed: Option<u64>, input: Option<&str>) -> Result<(), String> {
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create '{}': {e}", parent.display()))?;
    }
    let mut args: Vec<String> = [
        &dir.display().to_string(),
        "--headless",
        "--mute",
        "--frames",
        &frames.to_string(),
        "--size",
        size,
        "--screenshot",
        &out.display().to_string(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(seed) = seed {
        args.extend(["--seed".into(), seed.to_string()]);
    }
    if let Some(input) = input {
        args.extend(["--input".into(), input.into()]);
    }
    let c = run_self(&args, None)?;
    if c.code != 0 || !out.is_file() {
        return Err(tail(&c.stderr, 20));
    }
    Ok(())
}

pub fn screenshot(mut args: Vec<String>) -> i32 {
    if let Some(code) = help(&args, SCREENSHOT_USAGE) {
        return code;
    }
    let json = take_flag(&mut args, "--json");
    let parse = |args: &mut Vec<String>| -> Result<ScreenshotOptions, String> {
        let frames = take_value(args, "--frames")?
            .map(|v| v.parse::<u32>().map_err(|_| "--frames: expected a whole number".to_string()))
            .transpose()?
            .unwrap_or(30);
        let size = take_value(args, "--size")?.unwrap_or_else(|| "1280x720".into());
        let seed = seed_arg(args, "--seed")?;
        let input = input_arg(take_value(args, "--input")?)?;
        let out = take_value(args, "--out")?;
        leftover(args, 1)?;
        Ok((frames.max(1), size, out, seed, input))
    };
    let (frames, size, out, seed, input) = match parse(&mut args) {
        Ok(v) => v,
        Err(e) => return fail("screenshot", json, EXIT_USAGE, &e),
    };
    let dir = game_dir(args.first());
    let out = PathBuf::from(out.unwrap_or_else(|| "screenshots/shot.png".into()));
    match render(&dir, frames, &size, &out, seed, input.as_deref()) {
        Ok(()) => {
            let (w, h) = image::image_dimensions(&out).unwrap_or((0, 0));
            let abs = out.canonicalize().unwrap_or(out.clone());
            if json {
                print_json(&json!({
                    "command": "screenshot", "ok": true, "path": plain_path(&abs),
                    "width": w, "height": h, "frames": frames,
                    "run": { "seed": seed, "frame": frames, "viewport": [w, h], "input": input }
                }));
            } else {
                println!("spark screenshot: {} ({w}x{h}, frame {frames})", plain_path(&abs));
            }
            EXIT_OK
        }
        Err(e) => fail("screenshot", json, EXIT_FAILED, &format!("the game did not render:\n{e}")),
    }
}

pub fn inspect(mut args: Vec<String>) -> i32 {
    if let Some(code) = help(&args, INSPECT_USAGE) {
        return code;
    }
    let json = take_flag(&mut args, "--json");
    let parse = |args: &mut Vec<String>| -> Result<InspectOptions, String> {
        let frames = match take_value(args, "--frames")? {
            Some(v) => v.parse::<u32>().map_err(|_| format!("--frames: expected a whole number, got '{v}'"))?,
            None => 60,
        };
        let size = size_arg(args)?;
        let seed = seed_arg(args, "--seed")?;
        let input = input_arg(take_value(args, "--input")?)?;
        let screenshot = take_value(args, "--screenshot")?;
        leftover(args, 1)?;
        if let Some(path) = &screenshot {
            if path.starts_with('-') {
                return Err(format!("--screenshot: expected a file, got '{path}'"));
            }
            if frames == 0 {
                return Err("--screenshot needs at least one frame: there is no picture before a frame ran".into());
            }
        }
        Ok((frames, size, seed, input, screenshot))
    };
    let (frames, size, seed, input, screenshot) = match parse(&mut args) {
        Ok(v) => v,
        Err(e) => return fail("inspect", json, EXIT_USAGE, &e),
    };
    let dir = game_dir(args.first());
    let shot = screenshot.as_ref().map(PathBuf::from);
    if let Some(path) = &shot
        && let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return fail("inspect", json, EXIT_USAGE, &format!("cannot create '{}': {e}", parent.display()));
    }
    let mut child_args: Vec<String> = vec![
        dir.display().to_string(),
        "--headless".into(),
        "--mute".into(),
        "--frames".into(),
        frames.to_string(),
        "--size".into(),
        size.clone(),
        "--dump-scene-json".into(),
        "-".into(),
    ];
    if let Some(seed) = seed {
        child_args.extend(["--seed".into(), seed.to_string()]);
    }
    if let Some(input) = &input {
        child_args.extend(["--input".into(), input.clone()]);
    }
    if let Some(path) = &shot {
        child_args.extend(["--screenshot".into(), path.display().to_string()]);
    }
    let c = match run_self(&child_args, None) {
        Ok(c) => c,
        Err(e) => return fail("inspect", json, EXIT_USAGE, &e),
    };
    let scene: Option<Value> = c.stdout.lines().rev().find(|l| l.trim_start().starts_with('{')).and_then(|l| serde_json::from_str(l).ok());
    if c.code == 0 && shot.as_ref().is_some_and(|p| !p.is_file()) {
        return fail("inspect", json, EXIT_FAILED, &format!("the game did not save the screenshot:\n{}", tail(&c.stderr, 20)));
    }
    match (c.code, scene) {
        (0, Some(scene)) => {
            let objects = scene.get("objects").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
            // What the game ran, not what was asked: `--frames 0` is a startup snapshot.
            let ran = scene.pointer("/time/frame").and_then(Value::as_u64).unwrap_or(frames as u64);
            let (w, h) = match &shot {
                Some(path) => image::image_dimensions(path).unwrap_or_else(|_| viewport(&size)),
                None => viewport(&size),
            };
            let run = json!({ "seed": seed, "frame": ran, "viewport": [w, h], "input": input });
            let picture = shot.as_ref().map(|path| {
                let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
                json!({ "path": plain_path(&abs), "width": w, "height": h })
            });
            if json {
                let mut report = json!({
                    "command": "inspect", "ok": true, "requested_frames": frames, "frames": ran,
                    "object_count": objects, "run": run, "scene": scene
                });
                if let Some(picture) = picture {
                    report["screenshot"] = picture;
                }
                print_json(&report);
            } else {
                println!("spark inspect: {objects} objects after {ran} of {frames} frames ({w}x{h})");
                println!("{}", serde_json::to_string_pretty(&scene).unwrap_or_default());
                if let Some(path) = &shot {
                    let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
                    println!("spark inspect: screenshot {}", plain_path(&abs));
                }
            }
            EXIT_OK
        }
        (code, _) => fail(
            "inspect",
            json,
            if code == 0 { EXIT_FAILED } else { code },
            &format!("the game did not produce a scene dump:\n{}", tail(&c.stderr, 20)),
        ),
    }
}

const BENCH_USAGE: &str = "usage: spark bench path/to/game [--frames N] [--size WxH] [--json]";

/// `spark bench`: runs the game headless, draws every frame and reports how long frames take.
pub fn bench(mut args: Vec<String>) -> i32 {
    if let Some(code) = help(&args, BENCH_USAGE) {
        return code;
    }
    let json = take_flag(&mut args, "--json");
    let parse = |args: &mut Vec<String>| -> Result<(u32, String), String> {
        let frames = match take_value(args, "--frames")? {
            Some(v) => v.parse::<u32>().ok().filter(|n| *n > 0).ok_or("--frames: expected a whole number above 0")?,
            None => 300,
        };
        let size = take_value(args, "--size")?.unwrap_or_else(|| "1280x720".into());
        leftover(args, 1)?;
        Ok((frames, size))
    };
    let (frames, size) = match parse(&mut args) {
        Ok(v) => v,
        Err(e) => return fail("bench", json, EXIT_USAGE, &e),
    };
    let dir = game_dir(args.first()).display().to_string();
    let child: Vec<String> =
        [&dir, "--headless", "--mute", "--bench", "--frames", &frames.to_string(), "--size", &size].iter().map(|s| s.to_string()).collect();
    let c = match run_self(&child, None) {
        Ok(c) => c,
        Err(e) => return fail("bench", json, EXIT_USAGE, &e),
    };
    let report: Option<Value> = c.stdout.lines().rev().find(|l| l.starts_with("{\"frames\"")).and_then(|l| serde_json::from_str(l).ok());
    let (0, Some(r)) = (c.code, report) else {
        return fail(
            "bench",
            json,
            if c.code == 0 { EXIT_FAILED } else { c.code },
            &format!("the game did not run:\n{}", tail(&c.stderr, 20)),
        );
    };
    if json {
        print_json(&json!({ "command": "bench", "ok": true, "bench": r }));
    } else {
        println!(
            "spark bench: {} frames at {size}, {} objects, {} draw calls, {} triangles",
            r["frames"], r["objects"], r["draw_calls"], r["triangles"]
        );
        println!("{}", r["gpu"].as_str().unwrap_or_default());
        for (label, key) in [("update", "update_ms"), ("record", "record_ms"), ("gpu", "gpu_ms"), ("frame", "frame_ms")] {
            println!(
                "  {label:<7} p50 {:>8.3} ms   p95 {:>8.3} ms   max {:>8.3} ms",
                r[key]["p50"].as_f64().unwrap_or(0.0),
                r[key]["p95"].as_f64().unwrap_or(0.0),
                r[key]["max"].as_f64().unwrap_or(0.0)
            );
        }
        println!("update = scripts, physics, animation; record = preparing the frame; gpu = until the GPU is done with it");
        println!(
            "  all {} frames: max {:.3} ms; {} exceeded the 60 Hz frame budget",
            r["total_frames"],
            r["all_frame_ms"]["max"].as_f64().unwrap_or_default(),
            r["frames_over_60hz_budget"]
        );
    }
    EXIT_OK
}

/// Differences between two images.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Diff {
    /// Mean absolute channel difference, 0..1.
    pub mean_error: f64,
    /// Fraction of pixels where any channel differs by more than `PIXEL_THRESHOLD`.
    pub bad_fraction: f64,
}

const PIXEL_THRESHOLD: i32 = 24;

pub fn compare(a: &RgbaImage, b: &RgbaImage) -> Result<(Diff, RgbaImage), String> {
    if a.dimensions() != b.dimensions() {
        return Err(format!("sizes differ: {}x{} vs {}x{}", a.width(), a.height(), b.width(), b.height()));
    }
    let mut map = RgbaImage::new(a.width(), a.height());
    let (mut sum, mut bad) = (0u64, 0u64);
    for ((pa, pb), pm) in a.pixels().zip(b.pixels()).zip(map.pixels_mut()) {
        let mut worst = 0i32;
        for c in 0..4 {
            let d = (pa[c] as i32 - pb[c] as i32).abs();
            sum += d as u64;
            worst = worst.max(d);
        }
        if worst > PIXEL_THRESHOLD {
            bad += 1;
        }
        let v = (worst * 4).min(255) as u8;
        *pm = image::Rgba([v, 0, 0, 255]);
    }
    let n = (a.width() as u64 * a.height() as u64).max(1);
    Ok((Diff { mean_error: sum as f64 / (n * 4 * 255) as f64, bad_fraction: bad as f64 / n as f64 }, map))
}

pub fn diff(mut args: Vec<String>) -> i32 {
    if let Some(code) = help(&args, DIFF_USAGE) {
        return code;
    }
    let json = take_flag(&mut args, "--json");
    let opts = (|| -> Result<(f64, f64, Option<String>), String> {
        let t = fraction(&mut args, "--tolerance", 0.01)?;
        let b = fraction(&mut args, "--max-bad", 0.02)?;
        let o = take_value(&mut args, "--out")?;
        leftover(&args, 2)?;
        Ok((t, b, o))
    })();
    let (tol, max_bad, out) = match opts {
        Ok(v) => v,
        Err(e) => return fail("diff", json, EXIT_USAGE, &e),
    };
    let [a, b] = args.as_slice() else {
        return fail("diff", json, EXIT_USAGE, DIFF_USAGE);
    };
    let load = |p: &String| image::open(p).map(|i| i.to_rgba8()).map_err(|e| format!("cannot read '{p}': {e}"));
    let (ia, ib) = match (load(a), load(b)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(e), _) | (_, Err(e)) => return fail("diff", json, EXIT_USAGE, &e),
    };
    let (d, map) = match compare(&ia, &ib) {
        Ok(r) => r,
        Err(e) => return fail("diff", json, EXIT_FAILED, &e),
    };
    let same = d.mean_error <= tol && d.bad_fraction <= max_bad;
    if let Some(o) = &out {
        let _ = map.save(o);
    }
    if json {
        print_json(
            &json!({ "command": "diff", "ok": same, "exit_code": if same { 0 } else { 1 }, "mean_error": d.mean_error, "bad_fraction": d.bad_fraction, "tolerance": tol, "max_bad": max_bad, "diff_image": out }),
        );
    } else {
        println!(
            "spark diff: mean error {:.4}, {:.2}% of pixels differ by more than {PIXEL_THRESHOLD}/255 -> {}",
            d.mean_error,
            d.bad_fraction * 100.0,
            if same { "same" } else { "DIFFERENT" }
        );
    }
    if same { EXIT_OK } else { EXIT_FAILED }
}

/// `spark golden path/to/game [--golden FILE] [--update] [--frames N] [--size WxH] [--tolerance T]`: compares a headless render
/// with `tests/golden.png` (or FILE); on a mismatch writes `screenshots/golden-current.png` and `screenshots/golden-diff.png`.
pub fn golden(mut args: Vec<String>) -> i32 {
    if let Some(code) = help(&args, GOLDEN_USAGE) {
        return code;
    }
    let json = take_flag(&mut args, "--json");
    let update = take_flag(&mut args, "--update");
    let golden_file = match take_value(&mut args, "--golden") {
        Ok(v) => v,
        Err(e) => return fail("golden", json, EXIT_USAGE, &e),
    };
    let opts = (|| -> Result<(u32, String, f64, f64), String> {
        let frames = take_value(&mut args, "--frames")?
            .map(|v| v.parse::<u32>().map_err(|_| "--frames: expected a whole number".to_string()))
            .transpose()?
            .unwrap_or(30);
        let size = take_value(&mut args, "--size")?.unwrap_or_else(|| "640x360".into());
        let tol = fraction(&mut args, "--tolerance", 0.02)?;
        let bad = fraction(&mut args, "--max-bad", 0.05)?;
        leftover(&args, 1)?;
        Ok((frames.max(1), size, tol, bad))
    })();
    let (frames, size, tol, max_bad) = match opts {
        Ok(o) => o,
        Err(e) => return fail("golden", json, EXIT_USAGE, &e),
    };
    let dir = game_dir(args.first());
    let golden = golden_file.map(PathBuf::from).unwrap_or_else(|| dir.join("tests/golden.png"));
    let current = dir.join("screenshots/golden-current.png");
    if let Err(e) = render(&dir, frames, &size, &current, None, None) {
        return fail("golden", json, EXIT_FAILED, &format!("the game did not render:\n{e}"));
    }
    if update || !golden.is_file() {
        if !update {
            return fail(
                "golden",
                json,
                EXIT_FAILED,
                &format!("no golden image at {}: run `spark golden {} --update` and review the picture", golden.display(), dir.display()),
            );
        }
        if let Some(p) = golden.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if let Err(e) = std::fs::copy(&current, &golden) {
            return fail("golden", json, EXIT_USAGE, &format!("cannot write {}: {e}", golden.display()));
        }
        if json {
            print_json(&json!({ "command": "golden", "ok": true, "updated": true, "golden": plain_path(&golden) }));
        } else {
            println!("spark golden: wrote {}", golden.display());
        }
        return EXIT_OK;
    }
    let load = |p: &Path| image::open(p).map(|i| i.to_rgba8()).map_err(|e| format!("cannot read '{}': {e}", p.display()));
    let (a, b) = match (load(&golden), load(&current)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return fail("golden", json, EXIT_USAGE, &e),
    };
    match compare(&a, &b) {
        Ok((d, map)) => {
            let same = d.mean_error <= tol && d.bad_fraction <= max_bad;
            let diff_path = dir.join("screenshots/golden-diff.png");
            if !same {
                let _ = map.save(&diff_path);
            }
            if json {
                print_json(
                    &json!({ "command": "golden", "ok": same, "exit_code": if same { 0 } else { 1 }, "mean_error": d.mean_error, "bad_fraction": d.bad_fraction, "tolerance": tol, "max_bad": max_bad,
                    "current": plain_path(&current), "diff_image": if same { Value::Null } else { json!(plain_path(&diff_path)) } }),
                );
            } else if same {
                println!("spark golden: same (mean error {:.4}, {:.2}% pixels differ)", d.mean_error, d.bad_fraction * 100.0);
            } else {
                eprintln!(
                    "spark golden: DIFFERENT (mean error {:.4} > {tol}, or {:.2}% pixels differ > {:.0}%). See {} and {}",
                    d.mean_error,
                    d.bad_fraction * 100.0,
                    max_bad * 100.0,
                    current.display(),
                    diff_path.display()
                );
            }
            if same { EXIT_OK } else { EXIT_FAILED }
        }
        Err(e) => fail("golden", json, EXIT_FAILED, &format!("{e}; render at the golden's size (--size) or run --update")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_flags_print_usage_instead_of_running() {
        for flag in ["--help", "-h"] {
            let a = vec![flag.to_string()];
            assert_eq!(screenshot(a.clone()), EXIT_OK);
            assert_eq!(inspect(a.clone()), EXIT_OK);
            assert_eq!(diff(a.clone()), EXIT_OK);
            assert_eq!(golden(a), EXIT_OK);
        }
    }

    #[test]
    fn compare_images() {
        let a = RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        let mut b = a.clone();
        let (d, _) = compare(&a, &b).unwrap();
        assert_eq!((d.mean_error, d.bad_fraction), (0.0, 0.0));
        b.put_pixel(0, 0, image::Rgba([200, 20, 30, 255]));
        let (d, map) = compare(&a, &b).unwrap();
        assert!((d.bad_fraction - 1.0 / 16.0).abs() < 1e-9);
        assert!(d.mean_error > 0.0 && d.mean_error < 0.02);
        assert_eq!(map.get_pixel(0, 0)[0], 255);
        assert!(compare(&a, &RgbaImage::new(2, 2)).is_err());
    }
}
