//! `spark mcp`: a Model Context Protocol server over stdio (newline-delimited JSON-RPC 2.0).
//!
//! Lets an AI agent drive the whole loop - create, check, test, look at the game, build - without a shell. Every tool
//! runs the matching `spark <command> --json` as a child process (same executable), so the MCP results are exactly what
//! the CLI prints and a crash in a game cannot take the server down.
//!
//! Scene and live-game tools (`scene_read`, `scene_apply`, `attach`, `game_control`, `detach`) run in this process:
//! see `mcp_scene.rs` and docs/dev/adr/0006-module-hot-reload-and-mcp-scene-tools.md.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::util::*;

/// The protocol versions this server speaks, newest first (tools over newline-delimited JSON-RPC are the same in all).
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const AGENTS: &str = include_str!("../../../docs/AI_GUIDE.md");
const RECIPES: &str = include_str!("../../../docs/GAME_RECIPES.md");
const GUIDE: &str = include_str!("../../../docs/SPARK_API.md");
const REFERENCE: &str = include_str!("../../../docs/API_REFERENCE.md");
const SHADERS: &str = include_str!("../../../docs/SPARK_SHADERS.md");

fn path_prop() -> Value {
    json!({ "type": "string", "description": "Game folder (the one with main.luau)" })
}

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({ "name": name, "description": description, "inputSchema": { "type": "object", "properties": props, "required": required } })
}

pub fn tools() -> Vec<Value> {
    let mut all = base_tools();
    all.extend(crate::mcp_scene::tools());
    all
}

fn base_tools() -> Vec<Value> {
    vec![
        tool(
            "spark_new",
            "Create a new game folder (main.luau, src/, assets/, game.toml, AGENTS.md, docs/).",
            json!({ "path": path_prop(), "template": { "type": "string", "enum": ["3d", "2d", "empty", "scene", "platformer", "topdown", "puzzle", "fps", "multiplayer", "app", "racing", "thirdperson"] } }),
            &["path"],
        ),
        tool(
            "spark_check",
            "Compile every .luau file and run the game headless for N frames (0 = start() only). Returns {ok, profile, requested_frames, frames, seed, types, errors:[{file,line,message}], notes}. Run after every edit.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 0, "maximum": 3600 }, "seed": { "type": "integer", "minimum": 0, "description": "math.random seed, default 0" }, "types": { "type": "boolean", "description": "also type-check with luau-lsp (fails if the analyzer is missing)" } }),
            &["path"],
        ),
        tool(
            "spark_lint",
            "Static warnings for the traps an agent falls into, without running the game: an action name passed to a key function, an object used after destroy(), game.toml without `spark =`, SSGI or volumetric light without TAA, a decal without depth, an orbit rig with damping, a joint or vehicle on an object without a body, an asset path with the wrong case. Returns {ok:true, warnings, files, findings:[{code,file,line,message,fix}]}; warnings never fail.",
            json!({ "path": path_prop() }),
            &["path"],
        ),
        tool(
            "spark_test",
            "Run scenario tests (tests/*.luau) headless. Returns per-test pass/fail with file:line and the failing step.",
            json!({ "path": path_prop(), "filter": { "type": "string", "description": "only tests whose path contains this" }, "update": { "type": "boolean", "description": "accept changed snapshots (only for intended changes)" } }),
            &["path"],
        ),
        tool(
            "spark_screenshot",
            "Render the game headless and return the picture (PNG) plus its path. Look at it to judge visuals.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 1 }, "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" }, "seed": { "type": "integer", "minimum": 0, "description": "math.random seed, default 0" }, "input": { "type": "string", "description": "scripted input file (one event per line)" } }),
            &["path"],
        ),
        tool(
            "spark_inspect",
            "Read the game state after N frames without a window (0 = startup snapshot): every object (position, bounds, in_view, tags, script, body), time, seed and viewport, the named UI widgets, physics (recent collisions), resource counts and the render counters in scene.render. draw_calls, instances and triangles are the 3D pass; canvas_draw_calls and canvas_quads count the 2D canvas (shapes, sprites, text) separately, so a 2D-only game still shows its work. screenshot=true captures the same frame and returns the PNG with the state.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 0 }, "seed": { "type": "integer", "minimum": 0, "description": "math.random seed, default 0" }, "input": { "type": "string", "description": "scripted input file (one event per line)" }, "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" }, "screenshot": { "type": "boolean", "description": "also return the picture of the same run" } }),
            &["path"],
        ),
        tool(
            "spark_diagnose",
            "Explain why the scene is not doing what you expect: runs the game headless and returns stable SPK- codes for invisible, collapsed, detached, outside-frustum, hidden-by-parent and idle objects, each with the cause and a fix. why=true answers for one object across physics, animation, render and script instead: each system is ok or one coded verdict that names the dump field it read, plus the cause and the next command to run. Same run as spark_inspect, so seed/input/frames select the state.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 0 }, "seed": { "type": "integer", "minimum": 0, "description": "math.random seed, default 0" }, "input": { "type": "string", "description": "scripted input file (one event per line)" }, "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" }, "object": { "type": "string", "description": "an object name: with why the exact name to explain (or a single partial match); otherwise only names containing it (case-insensitive substring)" }, "why": { "type": "boolean", "description": "answer per system for the named object: physics, animation, render and script, each ok or one verdict with its code, field, value, problem and next command" } }),
            &["path"],
        ),
        tool(
            "spark_bench",
            "Run the game headless, draw every frame and report frame times (p50 / p95 / p99 / max) and render counters. draw_calls, instances and triangles are the 3D pass; canvas_draw_calls and canvas_quads count the 2D canvas separately, so a game drawing only shapes, sprites and text still reports what it drew.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 1 }, "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" } }),
            &["path"],
        ),
        tool(
            "spark_profile",
            "Run the game headless with profiling on and return per-system CPU time: {frames, mean_ms, systems:[{name, calls, mean_ms, last_ms, share}]}, ordered by descending mean. Names every phase: input, scripts, fixed_update, update, physics, animation, audio, render_submit, scene, other.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 1, "maximum": 3600, "description": "frames to measure (default 60)" } }),
            &["path"],
        ),
        tool(
            "spark_report",
            "One headless run that replaces spark_profile + spark_bench + spark_inspect: per-system CPU time, frame times (p50/p95/p99/max), render counters (draw_calls, culled, occluded, instances, triangles, lights_dropped, cluster_overflow for the 3D pass; canvas_draw_calls and canvas_quads for the 2D canvas), physics counters, resource counts and bytes, the scene and the run identity (seed, viewport, frames, engine version) in one JSON. Prefer it over the three calls when you need the numbers of one run.",
            json!({
                "path": path_prop(),
                "frames": { "type": "integer", "minimum": 0, "maximum": 3600, "description": "frames to run (default 60)" },
                "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" },
                "seed": { "type": "integer", "minimum": 0, "description": "math.random seed, default 0" },
                "input": { "type": "string", "description": "scripted input file (one event per line, see spark_screenshot)" },
            }),
            &["path"],
        ),
        tool(
            "spark_map",
            "Map the scene for an agent: runs the game headless and groups every object by its role (camera, light, body3d, body2d, script, prefab_root, prefab_member, mesh, group) with node id, parent/children, world position, visibility, the components it really has, attached script props and the prefab it came from. Same bytes for the same game and frames.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 0, "maximum": 3600, "description": "frames to run before the map (default 60; 0 = after start only)" } }),
            &["path"],
        ),
        tool(
            "spark_assets",
            "List the assets of a game with stable ids, SHA-256 and who uses each one; unused assets and broken references (with the file that was probably meant). update=true writes spark.assets.toml; rename_from + rename_to move an asset and rewrite every reference (dry_run=true only lists the edits). validate=true checks the whole corpus (registry rows, spark.import_cache and the references in scenes and scripts) and reports every defect with a stable code (SPK-1601 cache row whose file is gone, SPK-1602 stale cache, SPK-1603 unknown guid, SPK-1604 duplicate guid, SPK-1605 wrong kind, SPK-1103 missing path), its cause and the repair command, bounded to 100 items with a count of the rest; the call fails while a defect remains.",
            json!({ "path": path_prop(), "update": { "type": "boolean" }, "validate": { "type": "boolean", "description": "check the corpus and report each defect with a code and a repair" }, "rename_from": { "type": "string" }, "rename_to": { "type": "string" }, "dry_run": { "type": "boolean" } }),
            &["path"],
        ),
        tool(
            "spark_golden",
            "Compare a headless render with tests/golden.png (tolerant). update=true writes the golden image.",
            json!({ "path": path_prop(), "update": { "type": "boolean" } }),
            &["path"],
        ),
        tool(
            "spark_doctor",
            "Check the environment (GPU, editor, luau-lsp) and, with path, the game's docs / version.",
            json!({ "path": path_prop() }),
            &[],
        ),
        tool(
            "spark_build",
            "Build a player executable (dist/<Name>) with everything packed inside. Validates the game with `spark check` first, so a syntax error fails the build instead of shipping, and validates the asset corpus with `spark assets --validate` too: an invalid asset (a stale or missing spark.import_cache row, an unknown guid, a path to a file that does not exist) refuses the build unless allow_broken is set. path is the game folder; out writes the artifacts to that folder instead of dist/; loose keeps the exe and the game files in a folder instead of one packed exe; no_zip skips the .zip / .tar.gz; app also builds a macOS <Name>.app bundle; skip_check packages without validating (assets included); allow_broken packages even when validation fails (reported as a warning); check_frames runs that many frames to validate (0 = start only). The envelope also carries asset_validation: {ok, findings, errors, shown, truncated, items} with the first 10 findings.",
            json!({
                "path": path_prop(),
                "out": { "type": "string", "description": "output folder (default dist/)" },
                "loose": { "type": "boolean", "description": "exe + game files in a folder instead of one packed exe" },
                "no_zip": { "type": "boolean", "description": "skip the .zip / .tar.gz archive" },
                "app": { "type": "boolean", "description": "macOS: also wrap the build in a <Name>.app bundle" },
                "skip_check": { "type": "boolean", "description": "package without validating" },
                "allow_broken": { "type": "boolean", "description": "package even if validation fails (reported as a warning)" },
                "check_frames": { "type": "integer", "minimum": 0, "maximum": 3600, "description": "validate by running N frames (default 0: start only)" },
            }),
            &["path"],
        ),
        tool(
            "spark_docs_refresh",
            "Refresh docs/ and llms.txt to this engine version. Create AGENTS.md if missing.",
            json!({ "path": path_prop() }),
            &["path"],
        ),
        tool(
            "spark_api_search",
            "Search Luau API names, documentation and gameplay terms such as pathfinding or health bar.",
            json!({ "query": { "type": "string" }, "limit": { "type": "integer", "minimum": 1, "maximum": 50 } }),
            &["query"],
        ),
        tool(
            "spark_api_show",
            "Exact signature and docs of one API name, e.g. spawn, Mesh.cube, Object.rotate_x.",
            json!({ "name": { "type": "string" } }),
            &["name"],
        ),
        tool(
            "spark_diff",
            "Compare two PNG screenshots and report the fraction of different pixels.",
            json!({ "before": path_prop(), "after": path_prop() }),
            &["before", "after"],
        ),
        tool(
            "spark_state_diff",
            "Compare two `spark inspect --json` reports: objects added and removed and the fields whose value changed, with the object name and the field path. Use it to check that a fix changed what you meant to change. Identical states answer with empty lists.",
            json!({
                "before": { "type": "string", "description": "a saved `spark inspect --json` report" },
                "after": { "type": "string", "description": "the report of the run after the change" },
            }),
            &["before", "after"],
        ),
        tool(
            "spark_logs",
            "Read what the last run wrote: error.log next to main.luau and any *.log the game wrote (plus crash logs of a packed game), newest file first, each line with its file and line number. Read this when a run failed without a JSON report (windowed crash, packed build).",
            json!({ "path": path_prop(), "tail": { "type": "integer", "minimum": 1, "maximum": 20000, "description": "the last N lines (default 100)" } }),
            &["path"],
        ),
        tool(
            "spark_schema",
            "The machine-readable contract: every component with its fields (Luau type, unit, default), every event name, and every Luau global with its signature. Plan against this instead of guessing names.",
            json!({}),
            &[],
        ),
        tool(
            "spark_migrate",
            "Check scene and prefab formats. Set apply to true to migrate the files.",
            json!({ "path": path_prop(), "apply": { "type": "boolean" } }),
            &["path"],
        ),
        tool(
            "spark_guide",
            "Read Spark documentation. BEFORE writing a game, read topic recipes: complete working examples to copy (a third-person character with jump, enemies walking to the player, menu/pause/saved settings, pick-ups with effects and a score HUD, a 2D platformer, a scenario test). Use pages to list the API pages, then page with a page id to read one; contents lists the guide sections, then guide with a section title reads one. agents is the short AI guide, reference the index of every name, shaders custom WGSL. For a single name use spark_api_show; to find names by what they do use spark_api_search with a short phrase.",
            json!({
                "topic": { "type": "string", "enum": ["agents", "guide", "contents", "pages", "page", "reference", "shaders", "recipes"] },
                "section": { "type": "string", "description": "guide section title (topic guide only)" },
                "page": { "type": "string", "description": "page id from topic pages (topic page only, case-insensitive)" },
            }),
            &["topic"],
        ),
    ]
}

fn guide_sections() -> impl Iterator<Item = (&'static str, &'static str)> {
    GUIDE
        .split_inclusive('\n')
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len();
            Some((start, line))
        })
        .filter_map(|(start, line)| {
            let heading = line.strip_prefix("## ")?.trim_end();
            let end = GUIDE[start + line.len()..].find("\n## ").map_or(GUIDE.len(), |next| start + line.len() + next + 1);
            Some((heading, &GUIDE[start..end]))
        })
}

fn str_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str)
}

fn safe_path(a: &Value, required: bool) -> Result<Option<String>, String> {
    match str_arg(a, "path") {
        Some(p) if p.starts_with('-') => Err("path must not start with '-'".into()),
        Some("") => Err("path is empty".into()),
        Some(p) => Ok(Some(p.to_string())),
        None if required => Err("missing argument: path".into()),
        None => Ok(None),
    }
}

/// The registered codes every MCP tool error carries (SPK-17xx; see `spark_api::codes`).
pub(crate) const MCP_BAD_ARGS: &str = "SPK-1700";
pub(crate) const MCP_NOT_FOUND: &str = "SPK-1701";
pub(crate) const MCP_RUNTIME: &str = "SPK-1702";

/// A tool error message that starts with its registered code, so a text-only client still sees it.
pub(crate) fn coded(code: &str, message: impl std::fmt::Display) -> String {
    format!("{code}: {message}")
}

/// The code of a tool error: any leading registered `SPK-*` code of the message, or [`MCP_BAD_ARGS`] when it has none.
pub(crate) fn tool_error_code(message: &str) -> &'static str {
    crate::util::extract_registered_code(message).unwrap_or(MCP_BAD_ARGS)
}

/// The arguments of a call checked against the tool's own `inputSchema`, so a value the schema rules out (a string
/// for an integer, a number below its minimum, an unknown key, a `size` that is not WIDTHxHEIGHT) is a [`MCP_BAD_ARGS`]
/// error instead of being dropped for the default: a model that sent it would otherwise trust a result it did not ask for.
fn check_args(name: &str, args: &Value) -> Result<(), String> {
    let Some(tool) = tools().into_iter().find(|t| t["name"] == name) else {
        return Ok(()); // unknown tools are reported by `call`
    };
    let Some(args) = args.as_object() else {
        return Err(coded(MCP_BAD_ARGS, "arguments must be an object"));
    };
    let props = tool["inputSchema"]["properties"].as_object().cloned().unwrap_or_default();
    for (key, value) in args {
        let Some(schema) = props.get(key) else {
            let mut known: Vec<&str> = props.keys().map(String::as_str).collect();
            known.sort_unstable();
            return Err(coded(MCP_BAD_ARGS, format!("unknown argument '{key}' for {name} (allowed: {})", known.join(", "))));
        };
        if let Some(problem) = schema_problem(schema, value) {
            return Err(coded(MCP_BAD_ARGS, format!("argument '{key}' of {name}: {problem}")));
        }
        if key == "size" && !value.as_str().is_some_and(is_size) {
            return Err(coded(MCP_BAD_ARGS, format!("argument 'size' of {name}: expected WIDTHxHEIGHT like 1280x720, got {value}")));
        }
    }
    Ok(())
}

/// `WIDTHxHEIGHT` with two positive whole numbers.
fn is_size(text: &str) -> bool {
    let Some((w, h)) = text.split_once(['x', 'X']) else { return false };
    [w, h].iter().all(|n| n.parse::<u32>().is_ok_and(|n| n > 0))
}

/// Why `value` does not fit one property schema (`type`, `minimum`, `maximum`, `enum`), or `None`.
fn schema_problem(schema: &Value, value: &Value) -> Option<String> {
    let fits = match schema["type"].as_str() {
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("array") => value.is_array(),
        Some("object") => value.is_object(),
        _ => true,
    };
    if !fits {
        return Some(format!("expected {}, got {value}", schema["type"].as_str().unwrap_or("a value")));
    }
    if let (Some(n), Some(min)) = (value.as_f64(), schema["minimum"].as_f64())
        && n < min
    {
        return Some(format!("{value} is below the minimum {min}"));
    }
    if let (Some(n), Some(max)) = (value.as_f64(), schema["maximum"].as_f64())
        && n > max
    {
        return Some(format!("{value} is above the maximum {max}"));
    }
    if let Some(options) = schema["enum"].as_array()
        && !options.contains(value)
    {
        return Some(format!("{value} is not one of {}", Value::Array(options.clone())));
    }
    None
}

/// `{"ok":false,"code":..,"error":..}`: the text of every tool error, and its `structuredContent`.
fn tool_error(message: &str) -> Value {
    json!({ "ok": false, "code": tool_error_code(message), "error": message })
}

/// True for a folder with `main.luau`, or a `.luau` file (the two forms `spark check` accepts).
pub(crate) fn is_game_path(path: &Path) -> bool {
    if path.is_dir() {
        path.join("main.luau").is_file()
    } else {
        path.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("luau"))
    }
}

/// A required `path` that must already be a game: [`MCP_NOT_FOUND`] before a child starts, so an agent gets the code
/// instead of a report about a missing game.
fn game_arg(a: &Value) -> Result<String, String> {
    let path = safe_path(a, true)?.unwrap_or_default();
    if !is_game_path(Path::new(&path)) {
        return Err(coded(
            MCP_NOT_FOUND,
            format!("no game at '{path}': no main.luau there (pass the folder that contains main.luau; `spark new NAME` creates a game)"),
        ));
    }
    Ok(path)
}

/// A required path that must already exist but is not a game: a scene/prefab file or a folder of them. Missing paths
/// get [`MCP_NOT_FOUND`] before a child starts, like [`game_arg`].
fn existing_arg(a: &Value) -> Result<String, String> {
    let path = safe_path(a, true)?.unwrap_or_default();
    if !Path::new(&path).exists() {
        return Err(coded(MCP_NOT_FOUND, format!("no file or folder at '{path}'")));
    }
    Ok(path)
}

/// The child argv for `spark build`: every key the tool's schema advertises becomes the matching CLI flag, so a key
/// the tool accepts can never be one it silently drops. `path` is required and `--json` is always on.
fn build_args(a: &Value) -> Result<Vec<String>, String> {
    let mut args = vec!["build".to_string(), safe_path(a, true)?.unwrap_or_default(), "--json".to_string()];
    if let Some(out) = str_arg(a, "out") {
        if out.is_empty() || out.starts_with('-') {
            return Err("out must be a nonempty folder path without a leading '-'".into());
        }
        args.extend(["--out".to_string(), out.to_string()]);
    }
    for (key, flag) in
        [("loose", "--loose"), ("no_zip", "--no-zip"), ("app", "--app"), ("skip_check", "--skip-check"), ("allow_broken", "--allow-broken")]
    {
        if a.get(key).and_then(Value::as_bool) == Some(true) {
            args.push(flag.to_string());
        }
    }
    if let Some(n) = a.get("check_frames").and_then(Value::as_u64) {
        args.extend(["--check-frames".to_string(), n.min(MAX_FRAMES).to_string()]);
    }
    Ok(args)
}

/// One generated `docs/api/<id>.md` page, by id: the bytes `spark docs` writes, so `spark_guide` and the shipped
/// pages cannot say different things. An id that is not a page is an error, never a silent fallback.
fn page_markdown(id: &str) -> Result<String, String> {
    let wanted = id.trim();
    let page = spark_api::pages()
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(wanted))
        .ok_or_else(|| format!("unknown page '{wanted}'; call spark_guide with topic 'pages' for the ids"))?;
    let file = format!("docs/api/{}.md", page.id);
    spark_api::generated_pages(&spark_api::api(), engine::VERSION)
        .into_iter()
        .find(|(path, _)| *path == file)
        .map(|(_, markdown)| markdown)
        .ok_or_else(|| format!("page '{}' has no generated file", page.id))
}

/// Result of one tool call: text, plus optional PNG bytes.
struct Out {
    text: String,
    image: Option<Vec<u8>>,
    error: bool,
}

fn text(s: String) -> Out {
    Out { text: s, image: None, error: false }
}

/// Longest a tool may run before its child is killed (the server answers one request at a time). A build gets longer.
const TOOL_LIMIT: Duration = Duration::from_secs(300);
const BUILD_LIMIT: Duration = Duration::from_secs(1800);
/// Most frames `spark_check`, `spark_map`, `spark_screenshot`, `spark_inspect` and a build's `--check-frames` run.
const MAX_FRAMES: u64 = 3600;

/// A unique temporary PNG for one tool call. Calls run at the same time, so the process id alone is not enough.
fn temp_shot(kind: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("spark-mcp-{kind}-{}-{n}.png", std::process::id()))
}

/// Runs a lightweight read-only/meta tool in-process (catching panics so a bug cannot crash the MCP server).
fn from_in_process(f: impl FnOnce() -> (String, i32) + std::panic::UnwindSafe) -> Out {
    match std::panic::catch_unwind(f) {
        Ok((body, code)) => Out { text: body, image: None, error: code >= EXIT_USAGE },
        Err(_) => Out {
            text: tool_error(&coded(MCP_RUNTIME, "internal panic while executing tool in-process")).to_string(),
            image: None,
            error: true,
        },
    }
}

fn from_child(command: &[String]) -> Out {
    from_child_within(command, TOOL_LIMIT)
}

fn from_child_within(command: &[String], limit: Duration) -> Out {
    let run = std::env::current_exe().map_err(|e| format!("cannot find the spark executable: {e}")).and_then(|exe| {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(command);
        run_limited(cmd, Some(limit))
    });
    match run {
        Ok(c) => child_out(&c),
        Err(e) => Out { text: tool_error(&coded(MCP_RUNTIME, e)).to_string(), image: None, error: true },
    }
}

/// Map a finished child onto a tool result.
///
/// `isError` reserves itself for calls the model cannot fix by reading the result: bad arguments,
/// a broken environment (exit 2) or a timeout. A check/test/screenshot that legitimately finds a
/// problem (exit 1) is a *result* — its JSON carries the structured errors and an agent must read
/// them, not retry the call.
fn child_out(c: &Child) -> Out {
    let failed = c.timed_out || c.code >= EXIT_USAGE;
    let text = c.stdout.trim();
    let body = if text.is_empty() || c.timed_out {
        json!({
            "ok": false,
            "code": MCP_RUNTIME,
            "status": if c.timed_out { "timeout" } else { "failed" },
            "exit_code": c.code,
            "timed_out": c.timed_out,
            "stderr": tail(&c.stderr, 40),
        })
        .to_string()
    } else if failed && structured_content(text).is_none_or(|v| v.get("code").is_none()) {
        // An error envelope that lost its code (old text, a crash on stdout): wrap it, so every tool error has one.
        tool_error(&coded(MCP_RUNTIME, text)).to_string()
    } else {
        text.to_string()
    };
    Out { text: body, image: None, error: failed }
}

fn call(name: &str, a: &Value) -> Result<Out, String> {
    if let Some(r) = crate::mcp_scene::call(name, a) {
        return r.map(|(text, error)| Out { text, image: crate::mcp_scene::take_image(), error });
    }
    let s = |v: &str| v.to_string();
    let path = |req| safe_path(a, req);
    Ok(match name {
        "spark_new" => {
            let p = safe_path(a, true)?.unwrap_or_default();
            let mut args = vec![s("new"), p, s("--json")];
            if let Some(t) = str_arg(a, "template") {
                args.extend([s("--template"), t.to_string()]);
            }
            from_child(&args)
        }
        "spark_check" => {
            let game = PathBuf::from(game_arg(a)?);
            let frames = a.get("frames").and_then(Value::as_u64).unwrap_or(60).min(MAX_FRAMES) as u32;
            let seed = a.get("seed").and_then(Value::as_u64).unwrap_or(0);
            let types = a.get("types").and_then(Value::as_bool) == Some(true);
            from_in_process(move || crate::check::run_json_in_process(&game, frames, seed, types))
        }
        "spark_lint" => {
            let game = PathBuf::from(game_arg(a)?);
            from_in_process(move || crate::lint::run_json_in_process(&game))
        }
        "spark_test" => {
            let mut args = vec![s("test"), game_arg(a)?, s("--json")];
            if let Some(f) = str_arg(a, "filter").filter(|f| !f.starts_with('-')) {
                args.push(f.to_string());
            }
            if a.get("update").and_then(Value::as_bool) == Some(true) {
                args.push(s("--update"));
            }
            from_child(&args)
        }
        "spark_screenshot" => {
            let out = temp_shot("shot");
            let mut args = vec![s("screenshot"), game_arg(a)?, s("--json"), s("--out"), out.display().to_string()];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.clamp(1, MAX_FRAMES).to_string()]);
            }
            if let Some(sz) = str_arg(a, "size").filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X')) {
                args.extend([s("--size"), sz.to_string()]);
            }
            if let Some(n) = a.get("seed").and_then(Value::as_u64) {
                args.extend([s("--seed"), n.to_string()]);
            }
            if let Some(f) = str_arg(a, "input") {
                if f.starts_with('-') {
                    return Err("input must not start with '-'".into());
                }
                args.extend([s("--input"), f.to_string()]);
            }
            let mut o = from_child(&args);
            if !o.error {
                o.image = std::fs::read(&out).ok();
            }
            let _ = std::fs::remove_file(&out);
            o
        }
        "spark_inspect" => {
            // One headless run: the state and, if asked, the picture of the same frame.
            let shot = (a.get("screenshot").and_then(Value::as_bool) == Some(true)).then(|| temp_shot("inspect"));
            let mut args = vec![s("inspect"), game_arg(a)?, s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.min(MAX_FRAMES).to_string()]);
            }
            if let Some(n) = a.get("seed").and_then(Value::as_u64) {
                args.extend([s("--seed"), n.to_string()]);
            }
            if let Some(f) = str_arg(a, "input") {
                if f.starts_with('-') {
                    return Err("input must not start with '-'".into());
                }
                args.extend([s("--input"), f.to_string()]);
            }
            if let Some(sz) = str_arg(a, "size").filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X')) {
                args.extend([s("--size"), sz.to_string()]);
            }
            if let Some(path) = &shot {
                args.extend([s("--screenshot"), path.display().to_string()]);
            }
            let mut o = from_child(&args);
            if let Some(path) = &shot {
                if !o.error {
                    o.image = std::fs::read(path).ok();
                }
                let _ = std::fs::remove_file(path);
            }
            o
        }
        "spark_diagnose" => {
            let game = PathBuf::from(game_arg(a)?);
            let frames = a.get("frames").and_then(Value::as_u64).unwrap_or(60).min(MAX_FRAMES) as u32;
            let seed = a.get("seed").and_then(Value::as_u64);
            let input = match str_arg(a, "input") {
                Some(f) if f.starts_with('-') => return Err("input must not start with '-'".into()),
                Some(f) => Some(f.to_string()),
                None => None,
            };
            let size = str_arg(a, "size")
                .filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X'))
                .unwrap_or("1280x720")
                .to_string();
            let why = a.get("why").and_then(Value::as_bool) == Some(true);
            let object = str_arg(a, "object").filter(|n| !n.is_empty() && !n.starts_with('-')).map(str::to_string);
            from_in_process(move || {
                crate::visual::diagnose_json_in_process(&game, frames, &size, seed, input.as_deref(), why, object.as_deref())
            })
        }
        "spark_bench" => {
            let mut args = vec![s("bench"), game_arg(a)?, s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.clamp(1, MAX_FRAMES).to_string()]);
            }
            if let Some(sz) = str_arg(a, "size").filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X')) {
                args.extend([s("--size"), sz.to_string()]);
            }
            from_child(&args)
        }
        "spark_profile" => {
            let mut args = vec![s("profile"), game_arg(a)?, s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.clamp(1, MAX_FRAMES).to_string()]);
            }
            from_child(&args)
        }
        "spark_report" => {
            // One run, one document: the counters of the same frames as the CPU profile and the scene.
            let mut args = vec![s("report"), game_arg(a)?, s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.min(MAX_FRAMES).to_string()]);
            }
            if let Some(sz) = str_arg(a, "size").filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X')) {
                args.extend([s("--size"), sz.to_string()]);
            }
            if let Some(n) = a.get("seed").and_then(Value::as_u64) {
                args.extend([s("--seed"), n.to_string()]);
            }
            if let Some(f) = str_arg(a, "input") {
                if f.starts_with('-') {
                    return Err("input must not start with '-'".into());
                }
                args.extend([s("--input"), f.to_string()]);
            }
            from_child(&args)
        }
        "spark_map" => {
            let game = PathBuf::from(game_arg(a)?);
            let frames = a.get("frames").and_then(Value::as_u64).unwrap_or(60).min(MAX_FRAMES) as u32;
            from_in_process(move || crate::map_cmd::run_json_in_process(&game, frames))
        }
        "spark_assets" => {
            let mut args = vec![s("assets"), game_arg(a)?, s("--json")];
            if a.get("update").and_then(Value::as_bool) == Some(true) {
                args.push(s("--update"));
            }
            if a.get("validate").and_then(Value::as_bool) == Some(true) {
                args.push(s("--validate"));
            }
            if let (Some(from), Some(to)) = (str_arg(a, "rename_from"), str_arg(a, "rename_to")) {
                if from.starts_with('-') || to.starts_with('-') {
                    return Err("paths must not start with '-'".into());
                }
                args.extend([s("--rename"), from.to_string(), to.to_string()]);
                if a.get("dry_run").and_then(Value::as_bool) == Some(true) {
                    args.push(s("--dry-run"));
                }
            }
            from_child(&args)
        }
        "spark_golden" => {
            let mut args = vec![s("golden"), game_arg(a)?, s("--json")];
            if a.get("update").and_then(Value::as_bool) == Some(true) {
                args.push(s("--update"));
            }
            from_child(&args)
        }
        "spark_doctor" => {
            let mut args = vec![s("doctor"), s("--json")];
            args.extend(path(false)?);
            from_child(&args)
        }
        "spark_build" => {
            let args = build_args(a)?;
            game_arg(a)?;
            from_child_within(&args, BUILD_LIMIT)
        }
        "spark_docs_refresh" => from_child(&[s("docs"), game_arg(a)?, s("--json")]),
        "spark_api_search" => {
            let q = str_arg(a, "query").ok_or("missing argument: query")?.to_string();
            let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(8) as usize;
            from_in_process(move || {
                let (v, code) = crate::api_cmd::search_json(&q, limit);
                (v.to_string(), code)
            })
        }
        "spark_api_show" => {
            let n = str_arg(a, "name").filter(|n| !n.starts_with('-')).ok_or("missing argument: name")?.to_string();
            from_in_process(move || {
                let (v, code) = crate::api_cmd::show_json(&n);
                (v.to_string(), code)
            })
        }
        "spark_diff" => {
            let png = |key| {
                str_arg(a, key)
                    .filter(|p| !p.is_empty() && !p.starts_with('-'))
                    .ok_or_else(|| format!("{key} must be a nonempty PNG path without a leading '-'"))
            };
            from_child(&[s("diff"), s(png("before")?), s(png("after")?), s("--json")])
        }
        "spark_state_diff" => {
            let file = |key| {
                str_arg(a, key)
                    .filter(|p| !p.is_empty() && !p.starts_with('-'))
                    .ok_or_else(|| format!("{key} must be a nonempty inspect report path without a leading '-'"))
            };
            // Exit 1 means "the states differ" - a result an agent reads, not a tool error.
            from_child(&[s("state-diff"), s(file("before")?), s(file("after")?), s("--json")])
        }
        "spark_logs" => {
            let mut args = vec![s("logs"), game_arg(a)?, s("--json")];
            if let Some(n) = a.get("tail").and_then(Value::as_u64) {
                args.extend([s("--tail"), n.clamp(1, 20_000).to_string()]);
            }
            from_child(&args)
        }
        "spark_schema" => from_in_process(|| (crate::schema_cmd::schema().to_string(), EXIT_OK)),
        "spark_migrate" => {
            let mut args = vec![s("migrate"), existing_arg(a)?, s("--json")];
            if a.get("apply").and_then(Value::as_bool) != Some(true) {
                args.push(s("--check"));
            }
            from_child(&args)
        }
        "spark_guide" => match str_arg(a, "topic") {
            Some("agents") => text(AGENTS.to_string()),
            Some("guide") => match str_arg(a, "section") {
                None => text(GUIDE.to_string()),
                Some(title) => {
                    let (_, body) = guide_sections()
                        .find(|(heading, _)| heading.eq_ignore_ascii_case(title.trim()))
                        .ok_or_else(|| format!("unknown guide section '{title}'; call spark_guide with topic 'contents'"))?;
                    text(body.trim_end().to_string())
                }
            },
            Some("contents") => text(guide_sections().map(|(heading, _)| heading).collect::<Vec<_>>().join("\n")),
            Some("pages") => text(
                spark_api::pages()
                    .iter()
                    .map(|page| format!("{} - {} - {}", page.id, page.title, page.summary))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Some("page") => {
                let id = str_arg(a, "page").ok_or("missing argument: page (topic 'pages' lists the ids)")?;
                text(page_markdown(id)?)
            }
            Some("recipes") => text(RECIPES.to_string()),
            Some("reference") => text(REFERENCE.to_string()),
            Some("shaders") => text(SHADERS.to_string()),
            _ => {
                return Err("topic must be agents, guide, contents, pages, page, reference, shaders or recipes".into());
            }
        },
        other => return Err(format!("unknown tool '{other}'")),
    })
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// One request -> at most one response (notifications have none).
pub fn handle(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = id?; // no id = a notification (e.g. notifications/initialized): no reply
    Some(match method {
        "initialize" => {
            // A version we know is answered with itself, anything else with ours: the client decides whether it can go on.
            let asked = req.pointer("/params/protocolVersion").and_then(Value::as_str);
            let version = asked.and_then(|a| PROTOCOLS.iter().find(|p| **p == a)).unwrap_or(&PROTOCOLS[0]);
            json!({ "jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "spark", "version": engine::VERSION },
                "instructions": "Spark game engine. Loop: spark_new -> edit main.luau / src/*.luau -> spark_check -> spark_test -> spark_screenshot (look at it) -> fix. Read spark_guide agents first. Use spark_api_search / spark_guide instead of guessing names. Numbers must be finite; asset paths stay inside the game folder."
            } })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools() } }),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
            let args = req.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
            tool_response(&id, name, &args)
        }
        _ => rpc_error(id, -32601, &format!("method not found: {method}")),
    })
}

/// The JSON object a tool's text answer contains, for `structuredContent`. Non-JSON text (a guide
/// section, a log) has none.
fn structured_content(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text).ok().filter(Value::is_object)
}

/// The `result` of one `tools/call`: text plus, if the tool made a picture, the PNG.
///
/// When the tool's answer is a JSON object it is also returned as `structuredContent`, so a client
/// can read fields without parsing the text blob and a model can rely on the shape.
fn tool_response(id: &Value, name: &str, args: &Value) -> Value {
    // Two tools that write inside one game (`test` + `screenshot`, `build` + `golden`) must not overlap: the
    // server answers calls on worker threads, so a model will issue them together. Read-only tools skip this.
    let _held = crate::mcp_lock::hold(name, args);
    match check_args(name, args).and_then(|()| call(name, args)) {
        Ok(o) => {
            let mut content = vec![json!({ "type": "text", "text": o.text })];
            if let Some(png) = o.image {
                content.push(json!({ "type": "image", "data": spark_devtools::base64_encode(&png), "mimeType": "image/png" }));
            }
            let mut result = json!({ "content": content, "isError": o.error });
            if let Some(structured) = structured_content(&o.text) {
                result["structuredContent"] = structured;
            }
            json!({ "jsonrpc": "2.0", "id": id, "result": result })
        }
        // Bad arguments are reported to the model as a tool error, so it can correct itself. The JSON (and its
        // `structuredContent` twin) carries the registered code, like every CLI `--json` error.
        Err(e) => {
            let body = tool_error(&e);
            json!({ "jsonrpc": "2.0", "id": id, "result": {
                "content": [{ "type": "text", "text": body.to_string() }],
                "isError": true,
                "structuredContent": body,
            } })
        }
    }
}

/// Whether a request can run on a worker thread: a tool call that spawns a child process. The scene and live-game
/// tools keep the main thread, because they hold their session in thread-local state; everything else (check, test,
/// screenshot, inspect, build) is independent, so a slow one does not hold back the answer to the next request.
fn parallel_tool(req: &Value) -> Option<(&str, &Value, &Value)> {
    if req.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let id = req.get("id")?;
    let name = req.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
    if crate::mcp_scene::owns(name) {
        return None;
    }
    let args = req.pointer("/params/arguments")?;
    Some((name, args, id))
}

fn write_response(out: &Mutex<std::io::Stdout>, response: &Value) -> bool {
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(out, "{response}").and_then(|_| out.flush()).is_ok()
}

pub fn run(args: Vec<String>) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: spark mcp\n\nModel Context Protocol server on stdin/stdout (JSON-RPC, one message per line).\nAdd it to an agent, e.g. Claude Code: claude mcp add spark -- spark mcp"
        );
        return EXIT_OK;
    }
    let stdin = std::io::stdin();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let closed = Arc::new(AtomicBool::new(false));
    let mut workers: Vec<std::thread::JoinHandle<()>> = Vec::new();
    for line in stdin.lock().lines() {
        // Collect answers that are ready; a long check never delays a short guide request.
        let mut i = 0;
        while i < workers.len() {
            if workers[i].is_finished() {
                let _ = workers.swap_remove(i).join();
            } else {
                i += 1;
            }
        }
        if closed.load(Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req = match serde_json::from_str::<Value>(&line) {
            Ok(req) => req,
            Err(e) => {
                let r = rpc_error(Value::Null, -32700, &format!("parse error: {e}"));
                if !write_response(&out, &r) {
                    break;
                }
                continue;
            }
        };
        if let Some((name, a, id)) = parallel_tool(&req) {
            let (name, a, id) = (name.to_string(), a.clone(), id.clone());
            let out = Arc::clone(&out);
            let closed = Arc::clone(&closed);
            workers.push(std::thread::spawn(move || {
                let response = tool_response(&id, &name, &a);
                if !write_response(&out, &response) {
                    closed.store(true, Ordering::Relaxed);
                }
            }));
            continue;
        }
        let resp = match req {
            Value::Array(batch) => {
                let rs: Vec<Value> = batch.iter().filter_map(handle).collect();
                (!rs.is_empty()).then_some(Value::Array(rs))
            }
            req => handle(&req),
        };
        if let Some(r) = resp
            && !write_response(&out, &r)
        {
            break;
        }
    }
    // Answer what is still running before the process ends (a client that closed stdin still reads its last call).
    for w in workers {
        let _ = w.join();
    }
    crate::mcp_scene::end();
    EXIT_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_content_uses_the_tool_json_and_skips_prose() {
        let v = structured_content(r#"{"ok":true,"objects":3}"#).unwrap();
        assert_eq!(v["objects"], 3);
        assert!(structured_content("## Physics\nbody text").is_none(), "prose has no structured form");
        assert!(structured_content("[1,2,3]").is_none(), "only an object becomes structuredContent");
    }

    #[test]
    fn a_domain_failure_is_a_result_not_a_tool_error() {
        // Exit 1 = the game has a bug; the tool call itself succeeded and the JSON says what happened.
        let domain = child_out(&Child {
            code: 1,
            stdout: "{\"ok\":false,\"errors\":[{\"message\":\"boom\"}]}".into(),
            stderr: String::new(),
            timed_out: false,
        });
        assert!(!domain.error, "a failing check must not set isError; the model has to read the errors");
        assert!(domain.text.contains("\"ok\":false"));
        // Exit 2 = bad usage or a broken environment: the model should see a tool error.
        let usage = child_out(&Child { code: 2, stdout: String::new(), stderr: "bad flag".into(), timed_out: false });
        assert!(usage.error, "a usage error must be a tool error");
        assert!(usage.text.contains("\"status\":\"failed\""));
        // A timeout is always a tool error, even with partial stdout.
        let slow = child_out(&Child { code: 0, stdout: "partial".into(), stderr: String::new(), timed_out: true });
        assert!(slow.error);
    }

    #[test]
    fn base64_matches_the_spec() {
        assert_eq!(spark_devtools::base64_encode(b""), "");
        assert_eq!(spark_devtools::base64_encode(b"f"), "Zg==");
        assert_eq!(spark_devtools::base64_encode(b"fo"), "Zm8=");
        assert_eq!(spark_devtools::base64_encode(b"foo"), "Zm9v");
        assert_eq!(spark_devtools::base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn handshake_and_tools() {
        let r = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "spark");
        let r = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1900-01-01"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], PROTOCOLS[0], "an unknown version is not claimed");
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let r = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let names: Vec<&str> = r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(
            names.contains(&"spark_check")
                && names.contains(&"spark_lint")
                && names.contains(&"spark_screenshot")
                && names.contains(&"scene_apply")
                && names.contains(&"spark_diff")
                && names.contains(&"spark_migrate")
                && names.contains(&"spark_logs")
                && names.contains(&"spark_state_diff")
                && names.contains(&"spark_schema")
                && names.contains(&"spark_report")
                && names.contains(&"attach")
        );
        let frames_min = |name: &str| {
            r["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == name)
                .and_then(|t| t["inputSchema"]["properties"]["frames"]["minimum"].as_u64())
        };
        assert_eq!(frames_min("spark_check"), Some(0), "a startup-only check is a valid request");
        assert_eq!(frames_min("spark_inspect"), Some(0), "a startup snapshot is a valid request");
        assert_eq!(frames_min("spark_screenshot"), Some(1), "a screenshot needs a frame");
        assert_eq!(frames_min("spark_report"), Some(0), "a report of the startup state is a valid request");
        let has_property = |name: &str, property: &str| {
            r["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == name)
                .and_then(|t| t["inputSchema"]["properties"].get(property))
                .is_some()
        };
        assert!(has_property("spark_inspect", "screenshot"), "inspect can return the picture of the same run");
        assert!(has_property("spark_inspect", "seed"), "inspect reports a repeatable run");
        assert!(has_property("spark_check", "seed"), "check reports its seed");
        assert!(has_property("spark_screenshot", "input"), "a screenshot can be driven by input");
        assert!(has_property("spark_logs", "tail"), "spark_logs takes the same --tail as the CLI");
        assert!(has_property("spark_diagnose", "why"), "diagnose can answer per system for one object");
        assert!(has_property("spark_diagnose", "object"), "diagnose can name the object to explain");
        for property in ["frames", "seed", "size", "input"] {
            assert!(has_property("spark_report", property), "spark_report takes the same --{property} as the CLI");
        }
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }

    #[test]
    fn scene_tools_keep_the_main_thread_and_child_tools_do_not() {
        let request = |name: &str| json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":{}}});
        assert!(parallel_tool(&request("spark_check")).is_some(), "a check spawns a child and may run on a worker");
        assert!(parallel_tool(&request("spark_guide")).is_some(), "a guide answer may run on a worker");
        assert!(parallel_tool(&request("spark_report")).is_some(), "a report runs in a child process");
        assert!(parallel_tool(&request("scene_read")).is_none(), "scene tools use thread-local session state");
        assert!(parallel_tool(&request("game_control")).is_none(), "live-game tools use thread-local session state");
        assert!(parallel_tool(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).is_none(), "handshake stays inline");
    }

    #[test]
    fn guide_has_a_contents_list_and_individual_sections() {
        let request = |arguments| {
            handle(&json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"spark_guide","arguments":arguments}}))
                .unwrap()["result"]
                .clone()
        };
        let agents = request(json!({"topic":"agents"}));
        assert!(agents["content"][0]["text"].as_str().unwrap().contains("spark check . --json"));
        let recipes = request(json!({"topic":"recipes"}));
        assert!(recipes["content"][0]["text"].as_str().unwrap().contains("-- recipe: character"));
        let contents = request(json!({"topic":"contents"}));
        let titles = contents["content"][0]["text"].as_str().unwrap();
        assert!(titles.lines().any(|title| title == "Physics"));
        assert!(titles.lines().any(|title| title == "Example"));
        let section = request(json!({"topic":"guide","section":" physics "}));
        let body = section["content"][0]["text"].as_str().unwrap();
        assert_eq!(body.lines().next(), Some("## Physics"));
        assert!(body.contains("physics.sweep"));
        assert!(!body.contains("## Navigation (nav)"));
        assert_eq!(request(json!({"topic":"guide","section":"missing"}))["isError"], true);
    }

    #[test]
    fn tool_arguments_are_validated() {
        let r =
            handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"spark_check","arguments":{"path":"--evil"}}}))
                .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("must not start"));
        let r =
            handle(&json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"spark_report","arguments":{"path":"--evil"}}}))
                .unwrap();
        assert_eq!(r["result"]["isError"], true, "spark_report guards its path like every other child tool");
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("must not start"));
        for (tool, arguments, needle) in [
            ("spark_screenshot", json!({"path":"g","frames":"abc"}), "expected integer"),
            ("spark_screenshot", json!({"path":"g","frames":-3}), "below the minimum"),
            ("spark_screenshot", json!({"path":"g","size":"giant"}), "WIDTHxHEIGHT"),
            ("spark_check", json!({"path":"g","extra":"-bad"}), "unknown argument 'extra'"),
        ] {
            let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":tool,"arguments":arguments}})).unwrap();
            assert_eq!(r["result"]["isError"], true, "{tool} {arguments}");
            assert_eq!(r["result"]["structuredContent"]["code"], "SPK-1700");
            let text = r["result"]["structuredContent"]["error"].as_str().unwrap();
            assert!(text.contains(needle), "{text}");
        }
        let r = handle(&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["structuredContent"]["code"], MCP_BAD_ARGS, "an unknown tool is a bad-argument error");
        let r = handle(
            &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"spark_guide","arguments":{"topic":"reference"}}}),
        )
        .unwrap();
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("Spark Luau API reference"));
    }

    #[test]
    fn a_bad_argument_is_a_coded_tool_error() {
        let r =
            handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"spark_check","arguments":{"path":"--evil"}}}))
                .unwrap();
        assert_eq!(r["result"]["isError"], true);
        let structured = &r["result"]["structuredContent"];
        assert_eq!(structured["code"], MCP_BAD_ARGS, "{r}");
        assert_eq!(structured["ok"], false);
        assert!(structured["error"].as_str().unwrap().contains("must not start"), "{r}");
        // A text-only client sees the same code first in the message.
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains(MCP_BAD_ARGS), "{r}");
    }

    #[test]
    fn a_missing_game_is_a_coded_tool_error() {
        let dir = std::env::temp_dir().join(format!("spark-mcp-no-game-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let r = handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"spark_check","arguments":{"path": dir.display().to_string()}}}))
        .unwrap();
        assert_eq!(r["result"]["isError"], true, "a path without main.luau is a tool error: {r}");
        let structured = &r["result"]["structuredContent"];
        assert_eq!(structured["code"], MCP_NOT_FOUND, "{r}");
        assert!(structured["error"].as_str().unwrap().contains("no game at"), "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_scene_path_does_not_have_to_be_a_game() {
        // `spark_migrate` takes a `.scene`/`.prefab` file or a folder of them: a folder without `main.luau` is valid.
        let dir = std::env::temp_dir().join(format!("spark-mcp-scenes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let args = json!({ "path": dir.display().to_string() });
        assert_eq!(existing_arg(&args).unwrap(), dir.display().to_string());
        let missing = json!({ "path": dir.join("nope").display().to_string() });
        assert_eq!(tool_error_code(&existing_arg(&missing).unwrap_err()), MCP_NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_runtime_failure_is_a_coded_tool_error() {
        // A child that printed nothing, and one that timed out: both are the same runtime class.
        for (status, timed_out) in [("failed", false), ("timeout", true)] {
            let out = child_out(&Child { code: EXIT_USAGE, stdout: String::new(), stderr: "boom".into(), timed_out });
            assert!(out.error, "a run that could not finish is a tool error");
            let body: Value = serde_json::from_str(&out.text).unwrap();
            assert_eq!(body["code"], MCP_RUNTIME, "{body}");
            assert_eq!(body["status"], status, "{body}");
        }
        // A child that cannot start at all is the same class.
        let body = tool_error(&coded(MCP_RUNTIME, "cannot find the spark executable"));
        assert_eq!(body["code"], MCP_RUNTIME);
        assert_eq!(tool_error_code(&format!("{MCP_RUNTIME}: boom")), MCP_RUNTIME);
        assert_eq!(tool_error_code("plain text"), MCP_BAD_ARGS, "an unclassified message is still a tool error with a code");
        assert_eq!(tool_error_code("SPK-1403: not a game folder"), "SPK-1403");
        assert_eq!(tool_error_code("SPK-VIS-HIDDEN: invisible"), "SPK-VIS-HIDDEN");
        // An exit-2 child that printed human text instead of a coded JSON envelope is wrapped, never left without a code.
        let usage = child_out(&Child { code: EXIT_USAGE, stdout: "spark: bad flag".into(), stderr: String::new(), timed_out: false });
        let body: Value = serde_json::from_str(&usage.text).unwrap();
        assert_eq!(body["code"], MCP_RUNTIME, "{body}");
        assert!(body["error"].as_str().unwrap().contains("bad flag"), "{body}");
    }

    #[test]
    fn spark_build_advertises_only_keys_it_accepts() {
        let all = tools();
        let build = all.iter().find(|t| t["name"] == "spark_build").expect("spark_build is a tool");
        let description = build["description"].as_str().expect("a description");
        let props = build["inputSchema"]["properties"].as_object().expect("an inputSchema");
        assert_eq!(build["inputSchema"]["required"], json!(["path"]), "path is the only required argument");
        let plain = build_args(&json!({ "path": "." })).expect("the argv of a plain build");
        assert_eq!(plain, ["build", ".", "--json"]);
        // Every advertised key must reach the child argv, or the tool promises an option it drops.
        for (name, prop) in props {
            let mut a = json!({ "path": "." });
            a[name.clone()] = if name == "path" {
                json!("some-game")
            } else if prop["type"] == "boolean" {
                json!(true)
            } else if prop["type"] == "integer" {
                json!(2)
            } else {
                json!("build-out")
            };
            let argv = build_args(&a).unwrap_or_else(|e| panic!("spark_build advertises `{name}` and rejects it: {e}"));
            assert_ne!(argv, plain, "spark_build advertises `{name}` but never forwards it to the child argv");
            assert!(description.contains(name.as_str()), "the spark_build description must name `{name}`");
        }
        // The flags the CLI parses (crates/spark-cli/src/main.rs USAGE, "spark build") are exactly these keys.
        let advertised: Vec<&str> = props.keys().map(String::as_str).collect();
        for key in ["path", "out", "loose", "no_zip", "app", "skip_check", "allow_broken", "check_frames"] {
            assert!(advertised.contains(&key), "the CLI takes --{key} but spark_build does not advertise `{key}`");
        }
        assert_eq!(advertised.len(), 8, "the schema advertises exactly the keys of the build arguments: {advertised:?}");
        let argv = build_args(&json!({ "path": ".", "skip_check": true, "allow_broken": true })).expect("the argv");
        assert!(argv.iter().any(|a| a == "--skip-check"), "{argv:?}");
        assert!(argv.iter().any(|a| a == "--allow-broken"), "{argv:?}");
        // `out` is a folder path, not a flag: guard it the way path is guarded.
        assert!(build_args(&json!({ "path": ".", "out": "--evil" })).is_err(), "out must not start with '-'");
        assert!(build_args(&json!({ "path": ".", "out": "" })).is_err(), "out must not be empty");
        // The wiring, not just the helper: a call through handle() must reject the same value, so this is red if
        // call() stops forwarding build_args. No child is spawned for a rejected argument.
        let call = |arguments: Value| {
            handle(&json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"spark_build","arguments":arguments}}))
                .unwrap()["result"]
                .clone()
        };
        let bad_out = call(json!({ "path": ".", "out": "--evil" }));
        assert_eq!(bad_out["isError"], true, "a leading '-' in out must be a tool error through handle()");
        assert!(
            bad_out["content"][0]["text"].as_str().unwrap().contains("out must be a nonempty folder path"),
            "the error must be the one build_args returns, so the dispatch really uses it"
        );
        assert_eq!(call(json!({ "path": ".", "out": "" }))["isError"], true, "an empty out must be a tool error through handle()");
        assert_eq!(call(json!({ "path": "" }))["isError"], true, "an empty path stays a tool error through handle()");
    }

    #[test]
    fn every_routed_page_is_reachable_through_spark_guide() {
        let request = |arguments: Value| {
            handle(&json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"spark_guide","arguments":arguments}}))
                .unwrap()["result"]
                .clone()
        };
        let listed = request(json!({"topic":"pages"}));
        assert_eq!(listed["isError"], false, "topic pages must answer");
        let list = listed["content"][0]["text"].as_str().expect("the page list is text").to_string();
        for page in spark_api::pages() {
            let row = format!("{} - {} - {}", page.id, page.title, page.summary);
            assert!(list.lines().any(|line| line == row), "topic pages must list '{}' as '<id> - <title> - <summary>'", page.id);
            let got = request(json!({"topic":"page","page": page.id}));
            assert_eq!(got["isError"], false, "page '{}' must be readable", page.id);
            let body = got["content"][0]["text"].as_str().expect("a page is text");
            let first = body.lines().next().unwrap_or_default();
            assert!(first.starts_with("# "), "page '{}' must start with its title heading", page.id);
            assert!(first.contains(page.title), "page '{}' must name its title on the first line", page.id);
        }
        // The id is trimmed and case-insensitive, like a guide section title.
        assert_eq!(request(json!({"topic":"page","page":" Physics-3D "}))["isError"], false);
        let unknown = request(json!({"topic":"page","page":"nope"}));
        assert_eq!(unknown["isError"], true, "an unknown page id is an error, not a silent fallback");
        let error = unknown["content"][0]["text"].as_str().unwrap();
        assert!(error.contains("nope"), "the error must name the id the caller passed");
        assert!(error.contains("pages"), "the error must point at topic pages");
        // Every advertised topic is reachable, and the unknown-topic error lists the same set.
        let enum_values = all_topics();
        let topics: Vec<&str> = enum_values.as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
        assert_eq!(topics, ["agents", "guide", "contents", "pages", "page", "reference", "shaders", "recipes"]);
        let bad = request(json!({"topic":"nope"}));
        assert_eq!(bad["isError"], true);
        let message = bad["content"][0]["text"].as_str().unwrap();
        for topic in topics {
            assert!(message.contains(topic), "the unknown-topic error must list '{topic}': {message}");
        }
    }

    /// The `## name` sections of a markdown document: heading text and body, in file order.
    fn doc_sections(doc: &str) -> Vec<(String, String)> {
        let mut done: Vec<(String, String)> = Vec::new();
        let mut current: Option<(String, String)> = None;
        for line in doc.lines() {
            match line.strip_prefix("## ") {
                Some(heading) => {
                    done.extend(current.take());
                    current = Some((heading.trim().to_string(), String::new()));
                }
                None => {
                    if let Some((_, body)) = current.as_mut() {
                        body.push_str(line);
                        body.push('\n');
                    }
                }
            }
        }
        done.extend(current);
        done
    }

    #[test]
    fn the_mcp_catalogue_documents_every_advertised_tool() {
        // Read, not include_str!: the catalogue is written by another desk and must not break the build.
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/MCP.md");
        let doc = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("cannot read the MCP catalogue at {file}: {e}"));
        let sections = doc_sections(&doc);
        let mut gaps: Vec<String> = Vec::new();
        for t in tools() {
            let name = t["name"].as_str().unwrap_or_default();
            let Some((_, body)) = sections.iter().find(|(heading, _)| heading == name) else {
                gaps.push(format!("{name}: no '## {name}' heading in docs/MCP.md"));
                continue;
            };
            let props: Vec<&str> = match t["inputSchema"]["properties"].as_object() {
                Some(p) => p.keys().map(String::as_str).collect(),
                None => Vec::new(),
            };
            let required: Vec<&str> =
                t["inputSchema"]["required"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let mut missing: Vec<String> = Vec::new();
            for prop in &props {
                if !body.contains(*prop) {
                    missing.push(format!("property `{prop}` is not mentioned"));
                }
            }
            for prop in &required {
                if !body.lines().any(|line| line.contains(&format!("| `{prop}` |"))) {
                    missing.push(format!("no table row '| `{prop}` |' for the required property"));
                }
            }
            let lines: Vec<&str> = body.lines().collect();
            match lines.iter().position(|line| line.trim() == "Example call:") {
                None => missing.push("no 'Example call:' line".into()),
                Some(at) => {
                    let fenced: Vec<&str> = lines[at + 1..]
                        .iter()
                        .skip_while(|line| !line.trim_start().starts_with("```"))
                        .skip(1)
                        .take_while(|line| !line.trim_start().starts_with("```"))
                        .copied()
                        .collect();
                    match serde_json::from_str::<Value>(&fenced.join("\n")) {
                        Err(e) => missing.push(format!("the fenced block after 'Example call:' is not JSON: {e}")),
                        Ok(example) => {
                            if example["name"].as_str() != Some(name) {
                                missing.push(format!("the example call names {:?}, not '{}'", example["name"], name));
                            }
                            let arguments = example["arguments"].as_object().cloned().unwrap_or_default();
                            for key in arguments.keys() {
                                if !props.contains(&key.as_str()) {
                                    missing.push(format!("the example call passes `{key}`, which the schema does not advertise"));
                                }
                            }
                            for prop in &required {
                                if !arguments.contains_key(*prop) {
                                    missing.push(format!("the example call omits the required property `{prop}`"));
                                }
                            }
                        }
                    }
                }
            }
            if !missing.is_empty() {
                gaps.push(format!("{name}: {}", missing.join("; ")));
            }
        }
        assert!(gaps.is_empty(), "docs/MCP.md does not document the MCP catalogue ({} gaps):\n{}", gaps.len(), gaps.join("\n"));
    }

    /// The `topic` enum of `spark_guide`, as the tool advertises it.
    fn all_topics() -> Value {
        tools()
            .iter()
            .find(|t| t["name"] == "spark_guide")
            .map(|t| t["inputSchema"]["properties"]["topic"]["enum"].clone())
            .expect("spark_guide advertises its topics")
    }
}
