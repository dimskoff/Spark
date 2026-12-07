//! `spark mcp`: a Model Context Protocol server over stdio (newline-delimited JSON-RPC 2.0).
//!
//! Lets an AI agent drive the whole loop - create, check, test, look at the game, build - without a shell. Every tool
//! runs the matching `spark <command> --json` as a child process (same executable), so the MCP results are exactly what
//! the CLI prints and a crash in a game cannot take the server down.
//!
//! Scene and live-game tools (`scene_read`, `scene_apply`, `attach`, `game_control`, `detach`) run in this process:
//! see `mcp_scene.rs` and docs/dev/adr/0006-module-hot-reload-and-mcp-scene-tools.md.

use std::io::{BufRead, Write};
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
            json!({ "path": path_prop(), "template": { "type": "string", "enum": ["3d", "2d", "empty", "scene", "platformer", "topdown", "puzzle", "fps", "multiplayer", "app"] } }),
            &["path"],
        ),
        tool(
            "spark_check",
            "Compile every .luau file and run the game headless for N frames (0 = start() only). Returns {ok, profile, requested_frames, frames, types, errors:[{file,line,message}], notes}. Run after every edit.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 0, "maximum": 3600 }, "types": { "type": "boolean", "description": "also type-check with luau-lsp (fails if the analyzer is missing)" } }),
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
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 1 }, "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" } }),
            &["path"],
        ),
        tool(
            "spark_inspect",
            "Read the game state after N frames without a window (0 = startup snapshot): every object (position, bounds, in_view, tags, script, body), time, the named UI widgets, physics (recent collisions) and resource counts.",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 0 } }),
            &["path"],
        ),
        tool(
            "spark_bench",
            "Run the game headless, draw every frame and report frame times (p50 / p95 / max).",
            json!({ "path": path_prop(), "frames": { "type": "integer", "minimum": 1 }, "size": { "type": "string", "description": "WIDTHxHEIGHT, default 1280x720" } }),
            &["path"],
        ),
        tool(
            "spark_assets",
            "List the assets of a game with stable ids, SHA-256 and who uses each one; unused assets and broken references (with the file that was probably meant). update=true writes spark.assets.toml; rename_from + rename_to move an asset and rewrite every reference (dry_run=true only lists the edits).",
            json!({ "path": path_prop(), "update": { "type": "boolean" }, "rename_from": { "type": "string" }, "rename_to": { "type": "string" }, "dry_run": { "type": "boolean" } }),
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
            "Build a player executable (dist/<Name>) with everything packed inside.",
            json!({ "path": path_prop() }),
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
            "spark_migrate",
            "Check scene and prefab formats. Set apply to true to migrate the files.",
            json!({ "path": path_prop(), "apply": { "type": "boolean" } }),
            &["path"],
        ),
        tool(
            "spark_guide",
            "Read Spark documentation. Use contents to list guide sections, then guide with a section title to read one.",
            json!({ "topic": { "type": "string", "enum": ["agents", "guide", "contents", "reference", "shaders", "recipes"] }, "section": { "type": "string" } }),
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
/// Most frames `spark_check`, `spark_screenshot` and `spark_inspect` run.
const MAX_FRAMES: u64 = 3600;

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
        Ok(c) => {
            let body = if c.stdout.trim().is_empty() || c.timed_out {
                json!({ "ok": c.code == 0, "exit_code": c.code, "timed_out": c.timed_out, "stderr": tail(&c.stderr, 40) }).to_string()
            } else {
                c.stdout.trim().to_string()
            };
            Out { text: body, image: None, error: c.code != 0 }
        }
        Err(e) => Out { text: e, image: None, error: true },
    }
}

fn call(name: &str, a: &Value) -> Result<Out, String> {
    if let Some(r) = crate::mcp_scene::call(name, a) {
        return r.map(|(text, error)| Out { text, image: crate::mcp_scene::take_image(), error });
    }
    let s = |v: &str| v.to_string();
    let path = |req| safe_path(a, req);
    Ok(match name {
        "spark_new" => {
            let p = path(true)?.unwrap_or_default();
            let mut args = vec![s("new"), p, s("--json")];
            if let Some(t) = str_arg(a, "template") {
                args.extend([s("--template"), t.to_string()]);
            }
            from_child(&args)
        }
        "spark_check" => {
            let mut args = vec![s("check"), path(true)?.unwrap_or_default(), s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.min(MAX_FRAMES).to_string()]);
            }
            if a.get("types").and_then(Value::as_bool) == Some(true) {
                args.push(s("--types"));
            }
            from_child(&args)
        }
        "spark_test" => {
            let mut args = vec![s("test"), path(true)?.unwrap_or_default(), s("--json")];
            if let Some(f) = str_arg(a, "filter").filter(|f| !f.starts_with('-')) {
                args.push(f.to_string());
            }
            if a.get("update").and_then(Value::as_bool) == Some(true) {
                args.push(s("--update"));
            }
            from_child(&args)
        }
        "spark_screenshot" => {
            let out = std::env::temp_dir().join(format!("spark-mcp-shot-{}.png", std::process::id()));
            let mut args = vec![s("screenshot"), path(true)?.unwrap_or_default(), s("--json"), s("--out"), out.display().to_string()];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.clamp(1, MAX_FRAMES).to_string()]);
            }
            if let Some(sz) = str_arg(a, "size").filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X')) {
                args.extend([s("--size"), sz.to_string()]);
            }
            let mut o = from_child(&args);
            if !o.error {
                o.image = std::fs::read(&out).ok();
                let _ = std::fs::remove_file(&out);
            }
            o
        }
        "spark_inspect" => {
            let mut args = vec![s("inspect"), path(true)?.unwrap_or_default(), s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.min(MAX_FRAMES).to_string()]);
            }
            from_child(&args)
        }
        "spark_bench" => {
            let mut args = vec![s("bench"), path(true)?.unwrap_or_default(), s("--json")];
            if let Some(n) = a.get("frames").and_then(Value::as_u64) {
                args.extend([s("--frames"), n.clamp(1, MAX_FRAMES).to_string()]);
            }
            if let Some(sz) = str_arg(a, "size").filter(|z| z.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == 'X')) {
                args.extend([s("--size"), sz.to_string()]);
            }
            from_child(&args)
        }
        "spark_assets" => {
            let mut args = vec![s("assets"), path(true)?.unwrap_or_default(), s("--json")];
            if a.get("update").and_then(Value::as_bool) == Some(true) {
                args.push(s("--update"));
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
            let mut args = vec![s("golden"), path(true)?.unwrap_or_default(), s("--json")];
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
        "spark_build" => from_child_within(&[s("build"), path(true)?.unwrap_or_default(), s("--json")], BUILD_LIMIT),
        "spark_docs_refresh" => from_child(&[s("docs"), path(true)?.unwrap_or_default(), s("--json")]),
        "spark_api_search" => {
            let q = str_arg(a, "query").ok_or("missing argument: query")?;
            let mut args = vec![s("api"), s("search")];
            args.extend(q.split_whitespace().filter(|w| !w.starts_with('-')).map(str::to_string));
            args.extend([s("--json"), s("--limit"), a.get("limit").and_then(Value::as_u64).unwrap_or(8).to_string()]);
            from_child(&args)
        }
        "spark_api_show" => {
            let n = str_arg(a, "name").filter(|n| !n.starts_with('-')).ok_or("missing argument: name")?;
            from_child(&[s("api"), s("show"), n.to_string(), s("--json")])
        }
        "spark_diff" => {
            let png = |key| {
                str_arg(a, key)
                    .filter(|p| !p.is_empty() && !p.starts_with('-'))
                    .ok_or_else(|| format!("{key} must be a nonempty PNG path without a leading '-'"))
            };
            from_child(&[s("diff"), s(png("before")?), s(png("after")?), s("--json")])
        }
        "spark_migrate" => {
            let mut args = vec![s("migrate"), path(true)?.unwrap_or_default(), s("--json")];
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
            Some("recipes") => text(RECIPES.to_string()),
            Some("reference") => text(REFERENCE.to_string()),
            Some("shaders") => text(SHADERS.to_string()),
            _ => return Err("topic must be agents, guide, contents, reference, shaders or recipes".into()),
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
            match call(name, &args) {
                Ok(o) => {
                    let mut content = vec![json!({ "type": "text", "text": o.text })];
                    if let Some(png) = o.image {
                        content.push(json!({ "type": "image", "data": spark_devtools::base64_encode(&png), "mimeType": "image/png" }));
                    }
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "content": content, "isError": o.error } })
                }
                // Bad arguments are reported to the model as a tool error, so it can correct itself.
                Err(e) => json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": e }], "isError": true } }),
            }
        }
        _ => rpc_error(id, -32601, &format!("method not found: {method}")),
    })
}

pub fn run(args: Vec<String>) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: spark mcp\n\nModel Context Protocol server on stdin/stdout (JSON-RPC, one message per line).\nAdd it to an agent, e.g. Claude Code: claude mcp add spark -- spark mcp"
        );
        return EXIT_OK;
    }
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let rs: Vec<Value> = batch.iter().filter_map(handle).collect();
                (!rs.is_empty()).then_some(Value::Array(rs))
            }
            Ok(req) => handle(&req),
            Err(e) => Some(rpc_error(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = resp
            && writeln!(out, "{r}").and_then(|_| out.flush()).is_err()
        {
            break;
        }
    }
    crate::mcp_scene::end();
    EXIT_OK
}

#[cfg(test)]
mod tests {
    use super::*;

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
                && names.contains(&"spark_screenshot")
                && names.contains(&"scene_apply")
                && names.contains(&"spark_diff")
                && names.contains(&"spark_migrate")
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
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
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
        let r = handle(&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle(
            &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"spark_guide","arguments":{"topic":"reference"}}}),
        )
        .unwrap();
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("Spark Luau API reference"));
    }
}
