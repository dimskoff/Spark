# Tooling audit

## Scope

Read-only static audit of the Spark 1.0.0 developer surface an AI agent must use to build a game end to end:

- `crates/spark-cli/src/{main,check,test,dist,visual,api_cmd,doctor,new,assets_cmd,import_cmd,packages,migrate,editor,update,util}.rs`
- `crates/spark-cli/src/{mcp,mcp_scene}.rs`
- `crates/spark-devtools/src/{protocol,link,command_json,lib}.rs` (wire and error contracts used by the MCP scene tools)
- `crates/spark/src/app.rs` (runner flags and seeded-run behavior reached by `screenshot`, `inspect`, `bench`)
- `tools/e2e/{e2e.sh,mcp_parallel.py,typecheck.py,packages.py}`

No `cargo`, `git`, build, or test command was run. The findings are file-and-line evidence only; runtime behavior claims are limited to code paths that are unambiguous from the source. Related public docs (`docs/SPARK_API.md`, `docs/AI_GUIDE.md`, `docs/dev/adr/0006-...`) were read to check for drift.

## Strengths

- **The headless check loop is genuinely useful.** `spark check` compiles every `.luau` file, checks unreached API names, assets, scenes, prefabs and packages, then runs frames; it reports stable `SPK-1xxx` codes, `file:line`, `hint`, `actual`, `expected`, `suggestions`, and distinguishes `static` / `startup` / `frames` (`crates/spark-cli/src/check.rs:43-51`, `:88-138`, `:325-374`). The `requested_frames` vs `frames` split and `profile` field already prevent one class of false green.
- **Seed handling is mostly explicit.** `check` defaults to seed 0 and echoes it; tests default to seed 0; the runner uses seed 0 for all headless runs (`crates/spark-cli/src/check.rs:72-73`, `:342`, `crates/spark-cli/src/test.rs:263`, `crates/spark/src/app.rs:93-97`). An agent can replay a headless run without guessing.
- **Scene editing is transactional and reversible.** `scene_apply` checks a SHA-256 `expected_revision`, applies all-or-nothing, returns an `inverse`, and reports `changed_on_disk` with both revisions plus `rejected_commands` (`crates/spark-cli/src/mcp_scene.rs:199-207`, `:256-309`). Rejected commands carry a stable code, a JSON path and did-you-mean suggestions (`crates/spark-devtools/src/command_json.rs:38-50`, `crates/spark-devtools/src/protocol.rs:122-134`). This is the right shape for an agent.
- **Devtools security is deliberate.** The editor listens on loopback only, the game proves a 128-bit token passed via `SPARK_DEVTOOLS_TOKEN` (not argv), token comparison is constant-time, non-loopback peers are rejected, and bad connections cannot lock the real game out (`crates/spark-devtools/src/link.rs:63-68`, `:269-289`, `:292-299`, `:316-343`, `:344-410`, `:537-552`). `attach` puts the token in the child environment (`crates/spark-cli/src/mcp_scene.rs:477-484`).
- **Builds are atomic and do not destroy user files.** The publish step moves old output aside, restores it on failure, and refuses targets that are not an earlier `spark build` output (`crates/spark-cli/src/dist.rs:135-163`, `:190-220`). This is stronger than most game toolchains.
- **MCP keeps long jobs off the protocol reader.** Tool calls that spawn children run on worker threads, so a render does not block a guide request (`crates/spark-cli/src/mcp.rs:447-461`, `:506-516`), and `tools/e2e/mcp_parallel.py:68-84` exercises exactly that.
- **Diagnostics are grouped where an agent needs them.** One `spark check` covers scripts, unreached names, assets, scenes, packages and startup, instead of making a model run five tools and correlate five output shapes (`crates/spark-cli/src/check.rs:303-374`).

## Findings

| ID | Severity | Evidence | Problem | Concrete fix |
|---|---|---|---|---|
| TOOL-01 | High | `crates/spark-cli/src/mcp.rs:207-214`; `crates/spark-cli/src/mcp.rs:433-444`; `crates/spark-cli/src/mcp_scene.rs:102-105` | MCP sets `isError:true` whenever the child exits non-zero, so a game with a compile error, a failing scenario test, a differing image, a golden mismatch, a pending migration or a GPU warning is reported as a **tool failure**, not a result. Agent harnesses commonly stop or retry on `isError`, so the structured errors are never read. | Reserve `isError` for invalid arguments, timeouts and server faults. Return `isError:false` with `status:"failed"` and the full structured result for domain failures. Add explicit `error_kind:"usage" / "timeout" / "domain"`. |
| TOOL-02 | High | `crates/spark-cli/src/mcp.rs:32-34`; `crates/spark-cli/src/mcp.rs:433-440`; `crates/spark-cli/src/mcp.rs:52` | Every MCP result is an untyped text blob containing stringified JSON. There is no `outputSchema`, no `structuredContent`, no `schema_version`, and the tool descriptions are already stale: `spark_check` promises `errors:[{file,line,message}]` while the real object also has `code`, `hint`, `node`, `actual`, `expected`, `suggestions`. A model must guess the shape and may parse the wrong field. | Give each tool an `outputSchema` and return `structuredContent` with the same JSON; add `schema_version:1`; describe the exact fields in the tool description. Generate the descriptions from one Rust type so they cannot drift. |
| TOOL-03 | High | `crates/spark-cli/src/mcp.rs:56-60`; `crates/spark-cli/src/mcp.rs:247-256`; `crates/spark-cli/src/test.rs:420-428`; `crates/spark-cli/src/test.rs:509-540` | `spark_test` through MCP cannot set `--ci`, `--max-time` or `--seed`. On a fresh game the default behavior is to **write new snapshots and pass**, and the JSON omits `written`, `real_seconds` and the command envelope. An agent sees a green tool result and cannot tell that it just accepted a baseline. | Add `ci`, `max_time`, `seed` and `exact` arguments to the MCP tool; include `snapshots:{written,missing,diffs}` and `real_seconds` in the CLI JSON; make `--ci` the MCP default or require an explicit `update` acknowledgement when snapshots are written. |
| TOOL-04 | High | `crates/spark-cli/src/dist.rs:223-419`; `crates/spark-cli/src/mcp.rs:99-102` | `spark build` never runs `check` or `test`. A game with syntax errors, a missing scene script or a broken prefab still produces a player executable and exits 0. The MCP description only says "Build a player executable", so an agent reasonably treats success as shippable. | Run a fast validation stage in `build` by default (`check --frames 0`, then optionally `--frames 60`); add `--skip-check` for packaging-only. Emit `"validation":{"ok":true,"errors":[]}` in `--json`; refuse the build unless `--allow-broken` is given. |
| TOOL-05 | High | `crates/spark-cli/src/assets_cmd.rs:64-72`; `crates/spark-cli/src/assets_cmd.rs:205`; `crates/spark-cli/src/assets_cmd.rs:169-177` | `spark assets --check --json` reports `"ok": broken.is_empty()` even when the registry is stale; the process exits 1, but the JSON says success and has no `exit_code`. A script or model reading `ok` gets a false green. Separately, `--update` has no JSON at all when the registry save fails. | Set `ok = broken.is_empty() && !(check && stale)` and always emit `exit_code`, `stale`, `registry_written`. Route the save failure through the same JSON error path as the rest of the command. |
| TOOL-06 | High | `crates/spark-cli/src/check.rs:350-355`; `crates/spark-cli/src/check.rs:369-374` | The run loop stops on `quit_requested()` or the first game error, but `ok()` is only `errors.is_empty()`. A game that calls `quit()` at frame 3 of a 60-frame check reports `ok:true, frames:3/60` with no note explaining that gameplay was never exercised. `check` is the primary "is my game healthy" signal. | Add `ended:"limit" / "quit" / "error" / "timeout"` and a note when `ended != limit` or `frames < requested_frames` without a static failure. Use the same `status` and `first_failure` vocabulary as the proposed `spark diagnose`. |
| TOOL-07 | High | `crates/spark-cli/src/visual.rs:160-168`; `crates/spark/src/app.rs:93-97`; `crates/spark-cli/src/visual.rs:239-265` | `spark screenshot --json` reports the **requested** `frames` as the rendered frame and `run.seed:null` even though a headless run actually used seed 0. A game that quits early, or any agent trying to replay the picture, gets metadata that describes the request, not the run. `inspect` does read the actual frame from the scene dump, so the two commands disagree. | Have the runner emit one machine-readable run record (`seed`, `requested_frames`, `frames`, `ended`, `viewport`, `input`) on stdout or to `--run-info FILE`; make both `screenshot` and `inspect` consume it. Never emit `seed:null` for a headless run. |
| TOOL-08 | High | `crates/spark-cli/src/mcp.rs:447-461`; `crates/spark-cli/src/visual.rs:459`; `crates/spark-cli/src/dist.rs:223-419`; `crates/spark-cli/src/test.rs:385-431` | All non-scene tools run concurrently with no lock on the game path. Two `spark_test` calls race on `tests/snapshots/`, two builds race on `dist/` and `.spark-build-*`, `golden` always writes `screenshots/golden-current.png`, and `new`/`docs` can race with any reader. MCP advertises parallelism, so a model will naturally issue check+test+screenshot together. | Serialize mutating tools per canonical game path with a keyed mutex; allow read-only tools in parallel. On conflict return `{ok:false,error:{code:"busy",holder:"build"}}` rather than corrupting output. At minimum make `golden` and screenshot outputs unique per call. |
| TOOL-09 | Medium | `crates/spark-cli/src/main.rs:100-119`; `crates/spark-cli/src/check.rs:207-210`; `crates/spark-cli/src/test.rs:99-102`; `crates/spark-cli/src/visual.rs:20-26` | `--help` wins over `--json` and prints human text to stdout. `spark check --help --json` returns plain usage, `spark build --help --json` is worse: the `--json` branch is chosen first and `build` rejects `--help` as an argument, exiting non-zero. Any wrapper that always appends `--json` breaks on help. | Parse `--json` before help. Return `{"schema_version":1,"command":"check","ok":true,"help":"..."}` with exit 0 when both are present. Centralize `--help` dispatch in `main` so every command gets the same behavior. |
| TOOL-10 | Medium | `crates/spark-cli/src/util.rs:3-5`; `crates/spark-cli/src/dist.rs:63-69`; `crates/spark-cli/src/new.rs:42-54`; `crates/spark-cli/src/import_cmd.rs:90-93`; `crates/spark-cli/src/doctor.rs:102-117` | The documented contract is 0 = ok, 1 = the game/test failed, 2 = bad usage or broken environment. Actual behavior is mixed: `build --bogus` returns 1, `new` with no path returns 1, `import --bogus` returns 2 but prints no JSON, `doctor` returns 2 for a missing GPU, which is a warning the tool itself describes. An agent cannot branch reliably on exit code. | One `usage_error()` helper returning 2 everywhere, one `domain_failure()` returning 1, and `doctor` exits 0 for warnings (add `--strict` for CI). Document the mapping next to the JSON schema and test it for every command. |
| TOOL-11 | Medium | `crates/spark-cli/src/main.rs:114-119` | The `--json` envelope guesses the game path as "the first argument that does not start with `--`". For `spark new --json --template 2d mygame` the reported `path` is `"2d"`; for `spark docs --json` it is `null`. This is a quiet data corruption in the only machine-readable output of `new` and `docs`. | Have `new` and `docs` print their own JSON (`path`, `created`, `files`, `updated`) after parsing flags, instead of wrapping a second child process. If the envelope stays, take `path` from the child's own output. |
| TOOL-12 | Medium | `crates/spark-cli/src/check.rs:125-137`; `crates/spark-cli/src/test.rs:509-540`; `crates/spark-cli/src/assets_cmd.rs:64-72`; `crates/spark-cli/src/dist.rs:88-98`; `crates/spark-cli/src/migrate.rs:104-117` | Success JSON is fragmented. `check` and `test` have no `command` or `exit_code`; `assets` has no `exit_code`; `build`/`migrate`/`packages` do; usage errors use yet another shape from `util::json_error`. A generic consumer cannot write one parser. | Emit one envelope from one typed serializer: `{"schema_version":1,"command":"check","ok":false,"exit_code":1,"result":{...},"error":null}`. Keep command-specific fields under `result`; make usage errors `{"schema_version":1,"command":"check","ok":false,"exit_code":2,"error":{"code":"bad_usage","message":"..."}}`. |
| TOOL-13 | Medium | `crates/spark-cli/src/mcp.rs:236-241`; `crates/spark-cli/src/mcp.rs:249`; `crates/spark-cli/src/mcp.rs:263-265`; `crates/spark-cli/src/mcp.rs:328-336`; `crates/spark-cli/src/mcp_scene.rs:536` | MCP silently repairs bad input instead of rejecting it: `frames` above 3600 is clamped, a non-integer `frames` is ignored, a `size` with spaces is ignored (default 1280x720), a `filter` starting with `-` is dropped, `rename_to` without `rename_from` is ignored, `update` plus rename is ignored, and `game_control frames` is clamped to 100000. The caller's report then describes a different request. | Validate against the JSON Schema before calling; return `{ok:false,error:{code:"bad_argument",path:"frames",message:"1..3600"}}` with `isError:false` (or true only for argument errors). Never clamp silently; echo every applied value in the result. |
| TOOL-14 | Medium | `crates/spark-cli/src/visual.rs:146`; `crates/spark-cli/src/visual.rs:157-158`; `crates/spark-cli/src/visual.rs:174` | `spark screenshot games/foo` writes `screenshots/shot.png` relative to the **current directory**, not the game, and overwrites the previous shot without warning. `--size` is not validated here (unlike `inspect`, which calls `size_arg`), so a typo becomes a downstream render error instead of a usage error. | Default to `<game>/screenshots/<game>-<frame>.png`, or a unique timestamped name. Validate `--size` with the same `size_arg` used by `inspect`/`golden`. Refuse to overwrite without `--force`, and report the canonical path and actual dimensions. |
| TOOL-15 | Medium | `crates/spark-cli/src/visual.rs:411-418` | `spark diff --out diff.png` ignores the result of `map.save(o)` and still prints `"diff_image":"diff.png"` with `ok` determined only by the image comparison. A read-only directory or a bad extension yields a success object that names a file which does not exist. | Propagate the save error as `exit_code:2` with `error:{code:"cannot_write",path:...}`; add `diff_written:true` and the canonical path; only include `diff_image` after a successful write. |
| TOOL-16 | Medium | `crates/spark-cli/src/visual.rs:430-519` | `spark golden` has no `--seed` or `--input`; its default `--size` is 640x360 while `screenshot` defaults to 1280x720; its JSON does not echo seed, frame, input or size. A game with `math.random` or a fixed 30-frame warm-up produces a golden that cannot be reproduced, and `--update` accepts whatever frame happened. | Add `--seed`, `--input`, and echo `run:{seed,frame,viewport,input}` in JSON. Store a sidecar `tests/golden.json` with the parameters; fail with `golden_parameters_changed` if a later run does not match. Use the same default size as screenshot. |
| TOOL-17 | Medium | `crates/spark-cli/src/doctor.rs:19-21`; `crates/spark-cli/src/doctor.rs:77-81`; `crates/spark-cli/src/doctor.rs:102-117`; `crates/spark-cli/src/main.rs:104` | `spark doctor --help` is not a help request: `--help` is treated as a game path, the tool reports `game: fail`, and exits 2. `doctor` is also the one command whose "warnings" (missing editor, missing luau-lsp, software GPU) still exits 0, while a GPU failure exits 2, which MCP turns into a tool error. | Handle `--help` in every command (see TOOL-09). Return `status:"ok" / "warn" / "fail"` per check and exit 0 unless `--strict`; add top-level `warnings` and `remediation` strings. Keep environment failures distinct from game failures. |
| TOOL-18 | Medium | `crates/spark-cli/src/mcp_scene.rs:477-486`; `crates/spark-cli/src/mcp_scene.rs:515-523` | `attach` launches the game with `stdout` and `stderr` set to `Stdio::null()`. If the game panics, cannot create a window or fails in `start()`, the only diagnostic is "the game exited before it connected (exit status)" plus "run spark check first". The agent cannot see the actual crash, and the log directory path is not returned. | Capture the child's stderr to a temp file or the game's log directory and return `{log:{path,tail}}`; on `attach_failed`, include the last 40 lines and the known `spark-crash.log` path. Distinguish "no GPU" from "script error" in the code. |
| TOOL-19 | Medium | `crates/spark-cli/src/mcp.rs:22-26`; `crates/spark-cli/src/mcp.rs:137`; `crates/spark-cli/src/mcp.rs:379-395`; `docs/AI_GUIDE.md:6`; `docs/AI_GUIDE.md:45-49` | `spark_guide` can return `agents`, `guide`, `contents`, `reference`, `shaders`, `recipes`, but not `SCENE_FORMAT.md` or `CONTRACTS.md`, even though the guide tells an agent to read the scene format. `topic:"guide"` without a section returns the entire API guide in one text block, which can consume the context window. | Add `scene_format`, `contracts` and `status` topics. Return `{text, bytes, truncated, next_offset}` for large documents or require a section; add `max_bytes` (default 64 KiB) and a `contents` list that includes byte sizes. |
| TOOL-20 | Medium | `crates/spark-cli/src/mcp.rs:42-141`; `docs/SPARK_API.md:96-98` | There is no MCP tool and no CLI command to read `error.log`, `spark-crash.log`, or the game's log directory. The docs tell the user these files exist; an MCP-only agent cannot see them after a windowed crash, a failed `attach` or a packed run. | Add `spark_logs` on both surfaces: `spark logs <game> [--tail N] [--kind error|crash|run] [--json]` and MCP `spark_logs`; parse known `file:line: code` errors into structured fields and return paths plus tails. |
| TOOL-21 | Medium | `crates/spark-cli/src/visual.rs:383-428`; `crates/spark-cli/src/mcp.rs:122-127` | The only diff tool compares PNG pixels. There is no way to compare two `inspect --json` state dumps, no way to replay the exact run described by a check/inspect report, and no single command that runs static check, startup, frames, tests and a render and returns the first failure with a next action. An agent must orchestrate 4-6 calls and correlate shapes. | Add the `spark diagnose`, `spark state-diff` and `spark replay` commands (schemas below), and matching MCP tools. Make `check`, `inspect` and `screenshot` accept `--report FILE` so any run can be replayed. |
| TOOL-22 | Medium | `crates/spark-cli/src/check.rs:114-137`; `crates/spark-cli/src/visual.rs:257-261`; `crates/spark-cli/src/mcp_scene.rs:232-234`; `crates/spark-cli/src/assets_cmd.rs:41-72` | Output is unbounded. A game with thousands of missing translations emits all notes; `inspect` returns the entire scene (up to the engine's object count) in one JSON; `scene_read` returns the entire `.scene` text; `assets` lists every asset with every reference. MCP returns all of it as one text block. A model can be drowned or truncated by the client without knowing what was cut. | Add `--limit`, `--no-notes`, `--fields` and paging (`cursor`, `next_cursor`) where useful. In MCP always cap and add `truncated:true, total:N, omitted:N`; keep a stable `summary` first. For `scene_read`, default to a node summary and require `full:true` for text. |
| TOOL-23 | Medium | `crates/spark-cli/src/test.rs:115-118`; `crates/spark-cli/src/test.rs:122-125` | There is no test discovery command. If `tests/` is empty, `spark test` exits 2 with usage text, which MCP reports as a tool error rather than "this game has no tests". Filters are case-sensitive substrings, so a filter can silently select several tests; the JSON does not report which filters matched or that a filter was ignored. | Add `spark test --list [--json]` and an exact `--test NAME` selector. On no tests, return `ok:true, tests:[], note:"none"` (or a dedicated `no_tests` code), not a usage error. Echo `selected:[...]` and `filters:[...]` in the result. |
| TOOL-24 | Medium | `crates/spark-cli/src/api_cmd.rs:21-35`; `crates/spark-cli/src/api_cmd.rs:39-57` | `spark api search` with no hits exits 0 and prints `{"command":"api search","ok":true,"hits":[]}`. An agent that only checks `ok` concludes the name exists. `api show` filters with `name.eq_ignore_ascii_case(name) || name.ends_with(".name")`, which can return several owners (`Mesh.cube`, a `Cube` class method, ...) with no ranking or disambiguation hint. | Add `"matched":false` and exit 1 (or `ok:false`) on an empty search, with the closest names in `suggestions`. In `show`, group by owner, rank exact matches first, return `ambiguous:true` with `candidates:[...]` and a `--owner` option. |
| TOOL-25 | Medium | `crates/spark-cli/src/check.rs:600-624` | `parse_lsp_output` drops the column and range, only recognizes lines containing `.luau`, and extracts the message as text after a marker. Diagnostics that do not contain `.luau` (config errors, whole-project failures) are silently lost unless the process exits non-zero; then the error is the raw tail. Type errors therefore have a different shape from runtime errors. | Emit `{source:"luau-lsp", file, line, column, end_line, end_column, severity, code, message}` and parse `--formatter=gnu` deterministically. Send unparsed stderr lines into `notes` with `"unparsed":true`; never discard them. |
| TOOL-26 | Medium | `crates/spark-cli/src/visual.rs:288-323` | `spark bench` has no `--seed` or `--input`, and it finds its result by scanning stdout in reverse for a line starting with `{"frames"`. Any game `print` with that prefix can spoof the report; any extra line can hide it. Bench numbers are not reproducible when the game uses randomness. | Add `--seed` and `--input`; make the runner write the bench object to `--bench-json FILE` or a dedicated marker line with a schema; validate required fields and fail with `bad_bench_output` if missing. Echo the run parameters in the bench object. |
| TOOL-27 | Low | `crates/spark-cli/src/assets_cmd.rs:170-173` | If `--update` cannot save `spark.assets.toml`, the command prints a human line and returns 1 with no JSON on stdout. The `--json` contract ("exactly one object") is broken in the one failure where a caller most needs a code. | Route through `fail("assets", ...)` and return `{"command":"assets","ok":false,"exit_code":1,"error":{"code":"cannot_write","path":...}}`. |
| TOOL-28 | Low | `crates/spark-cli/src/import_cmd.rs:90-93`; `crates/spark-cli/src/import_cmd.rs:98-108`; `crates/spark-cli/src/import_cmd.rs:134-136` | `spark import --json` prints plain text for bad flags and for a bad root, and errors from the per-file loop are not represented as a JSON error object. There is also no MCP `spark_import`, so an MCP-only agent cannot prepare BC3/LOD assets at all. | Use the shared JSON error helper, add `results:[{path,status,error}]`, and add an MCP `spark_import` tool with `bc3`, `lod`, `force`, `check`. |
| TOOL-29 | Low | `crates/spark-cli/src/main.rs:114-120`; `crates/spark-cli/src/util.rs:145-170` | `spark new --json` and `spark docs --json` are implemented by spawning the command again and wrapping its human stdout/stderr. Their shape (`command, ok, exit_code, stdout, stderr, path`) differs from every native JSON command, and the inner child has no timeout. | Implement `--json` inside `new` and `docs`; return `{schema_version, command, ok, exit_code, path, created|updated, files, warnings}`. Delete the generic envelope for commands that can own their output. |
| TOOL-30 | Low | `docs/dev/adr/0006-module-hot-reload-and-mcp-scene-tools.md:43`; `crates/spark-devtools/src/protocol.rs:39-49`; `crates/spark-cli/src/mcp_scene.rs:73-77`; `docs/AI_GUIDE.md:47` | Tool documentation drifts from the implementation. ADR 0006 says "no screenshot message exists ... the attached game cannot be screenshotted", but protocol 5 has `Screenshot` and MCP exposes `game_screenshot`. `AI_GUIDE.md` lists only four MCP tools, omits `scene_read`, `scene_apply`, `attach`, `game_control`, `game_screenshot`, `detach`, and explains no result/error shapes. | Generate an MCP reference table from `mcp::tools()` and `mcp_scene::tools()` in the docs gate; update ADR 0006's status to note protocol 5; link the generated table from `AI_GUIDE.md`. |
| TOOL-31 | Low | `crates/spark-cli/src/mcp.rs:162-169`; `crates/spark-cli/src/mcp_scene.rs:116-121`; `crates/spark-cli/src/mcp_scene.rs:246-308` | MCP path validation only rejects an empty string and a leading `-`. Absolute paths, `..`, and a scene path outside the game folder are accepted; `scene_apply` will write any parsable `.scene` the agent names. `screenshot --out` and build `--out` are also unconstrained. In a prompt-injected or multi-project session this permits writes outside the intended game. | Add `--root DIR` / `SPARK_MCP_ROOT`; canonicalize and reject paths outside it with `code:"outside_root"`. Provide a read-only mode (`SPARK_MCP_READ_ONLY=1`) that rejects every mutating tool. Document that scene paths are relative to the game root. |
| TOOL-32 | Low | `tools/e2e/e2e.sh:54-55`; `tools/e2e/e2e.sh:63-67`; `tools/e2e/e2e.sh:69-84`; `tools/e2e/mcp_parallel.py:68-100` | The end-to-end gate greps JSON for a few substrings. It checks `build.json` only for `"ok":true`, MCP only for `initialize` and `scene_apply` presence, and never validates the schemas of `check`, `test`, `inspect`, `screenshot`, `assets`, `doctor`, or the MCP tool list. A schema regression can pass the gate. | Add a Python e2e that parses every `--json` result against checked-in JSON Schemas, asserts exit codes, and calls every MCP tool at least once (including failure cases: bad path, missing test, stale assets, `--help --json`, timeout). Run it in the installed-user workflow. |
| TOOL-33 | Low | `crates/spark-cli/src/dist.rs:88-98`; `crates/spark-cli/src/dist.rs:376-383` | `build --json` lists artifacts but not what went into them: no `name`, `main`, `files`, `game_bytes`, `engine_bytes` or `archive` field. The only count is inside the human `stdout` string. An agent cannot verify that assets were packed or that an exclusion worked without parsing prose. | Add `{"name","main","files":[...],"file_count":N,"game_bytes":N,"engine_bytes":N,"packed_bytes":N,"validation":{...},"artifacts":[{"kind","path","bytes","sha256"}]}`. |
| TOOL-34 | Low | `crates/spark-cli/src/mcp.rs:42-141` | The MCP surface has no `spark_packages`, `spark_add`, `spark_install`, `spark_import` or `spark_serve`. Packages (ADR 0007) are part of the game format, and `spark check`/`build` refuse broken packages; an MCP-only agent can hit an unrecoverable `SPK-1300` with no tool to inspect or recover it. | Add `spark_packages` (read-only list + health), `spark_install` and `spark_add` (mutating, behind the same root/permission model), and `spark_import`. If some are deliberately CLI-only, state that in the server instructions and return a tool error that names the exact CLI command. |
| TOOL-35 | Low | `crates/spark-cli/src/mcp.rs:184-185`; `crates/spark-cli/src/mcp.rs:447-461`; `crates/spark-cli/src/mcp.rs:506-516` | There is no cancellation and no progress reporting. A 3600-frame check or a 30-minute build occupies a worker for up to 300 s / 1800 s; a client that sends `notifications/cancelled` gets no effect, and a client cannot tell whether a long tool is alive. | Honor `notifications/cancelled` by tracking request ids and killing the child; send `notifications/progress` for build/check phases; include `timed_out:true` and `limit_ms` in timeout results. |

## Hard limits

These are not fixable by a small patch; an agent needs to know them before planning work.

- **A window, the editor and a real GPU cannot be exercised by `check` or `test`.** Headless checks use no renderer; screenshots need a GPU or software Vulkan (which differs from real hardware). `spark doctor` explicitly warns that software rendering "may differ from a real GPU" (`crates/spark-cli/src/doctor.rs:39-57`). An agent in a GPU-less CI can prove logic, not appearance.
- **MCP cannot run arbitrary `spark` subcommands.** It can only call the tools it exposes. Missing tools (packages, import, serve, logs) are a hard wall for an MCP-only client; there is no generic `spark_cli` escape hatch by design.
- **No input recording from a human play session.** `--input FILE` accepts an authored event script (`docs/SPARK_API.md:30-43`); there is no `--record-input` and no way to turn a windowed session into a replayable scenario. Reproducing a bug a human saw requires rewriting the input by hand.
- **Live scene tools are one game, one session, one file.** `attach` holds a single thread-local session; `scene_apply` is one batch against one `.scene` or one live game, saved all-or-nothing. There is no multi-file transaction, no two-game comparison, and no live script evaluation.
- **No state-level regression gate.** Snapshots cover named objects, camera, body and a user `state` table in `spark test`, but `spark golden` only compares pixels; there is no committed state-diff baseline spanning a run, and no diagnose command that correlates script state with pictures.
- **No cross-compilation.** `spark build` copies the running `spark` binary and patches its subsystem (`crates/spark-cli/src/dist.rs:288-310`); a Windows host cannot produce a Linux or macOS player in one command.
- **Tested pixels are not visible.** Scenario tests have no GPU and cannot see shaders, post effects or actual rasterization (`docs/SPARK_API.md:1346-1347`); `test.sees` only sees text that was drawn.
- **No long-term artifact retention in MCP.** `screenshot`, `inspect --screenshot` and `scene_apply` temp files are deleted after the call (`crates/spark-cli/src/mcp.rs:257-280`, `:304-310`); the agent gets bytes or a path that disappears. There is no artifact store.

## Recommended sequence

### P0: make the loop trustworthy (before adding features)

1. **One result envelope + schema.** Implement the shape from TOOL-12 in `util`/serde, add `schema_version`, and emit it from every command. Fix `isError` semantics and add `structuredContent`/`outputSchema` (TOOL-01, TOOL-02). Add a checked-in `docs/dev/json-schema/` generated from the same Rust types.
2. **Fix false green paths.** `build` validates by default (TOOL-04); `assets --check` reports stale (TOOL-05); `check` reports `ended` (TOOL-06); `screenshot` reports the actual run (TOOL-07); `test` exposes `ci`, `seed`, `max_time` and `written` through MCP (TOOL-03).
3. **Make concurrency safe.** Keyed mutex for mutating tools, unique `golden`/screenshot outputs, `busy` errors (TOOL-08).
4. **Unify CLI edge behavior.** `--help --json`, exit codes, `new --json` path (TOOL-09 to TOOL-11, TOOL-17).

### P1: add the missing diagnostics

5. `spark diagnose` (CLI + MCP): one report, stages, first failure, next actions.
6. `spark logs` (CLI + MCP): read and parse `error.log` / `spark-crash.log`.
7. `spark state-diff` (CLI + MCP): compare two `inspect --json` reports.
8. `spark test --list` and exact `--test NAME` (TOOL-23).
9. `spark replay REPORT` and `check/inspect/screenshot --report FILE` (TOOL-21).
10. `spark schema [NAME] --json` so agents can discover the contracts at runtime.

### P2: ergonomics, coverage and boundaries

11. Fill the MCP gaps: guide topics (`scene_format`, `contracts`), `spark_import`, `spark_packages`/`spark_install`, build/golden arguments (TOOL-19, TOOL-34).
12. Add output caps and paging (TOOL-22); fix `api` no-match and ambiguity (TOOL-24); fix `diff`/`bench`/`golden` metadata (TOOL-15, TOOL-16, TOOL-26).
13. Add root confinement and read-only mode (TOOL-31); add cancellation/progress (TOOL-35).
14. Replace grep-based e2e with schema-driven tests of every command and every MCP tool (TOOL-32); generate the MCP reference table from code (TOOL-30).

### Proposed commands and exact schemas

#### `spark diagnose <game> [--frames N] [--seed N] [--input FILE] [--tests] [--screenshot FILE] [--json]`

Runs static checks, startup, N frames, optional tests and optional render in one process; stops at the first stage that fails, but still reports later stages as `"skipped":true`.

```json
{
  "schema_version": 1,
  "command": "diagnose",
  "ok": false,
  "exit_code": 1,
  "game": {"path": "C:/games/foo", "main": "main.luau", "engine": "1.0.0", "manifest": "ok"},
  "run": {"seed": 0, "requested_frames": 120, "frames": 37, "ended": "error", "input": "inputs/jump.txt", "viewport": [1280, 720]},
  "stages": [
    {"name": "static", "ok": true, "seconds": 0.12, "errors": [], "notes": []},
    {"name": "startup", "ok": true, "seconds": 0.04, "errors": []},
    {"name": "frames", "ok": false, "seconds": 0.71, "errors": [{"file": "src/player.luau", "line": 14, "column": 5, "code": "SPK-1004", "message": "position: expected a vector like vec3(1, 2, 3), got string", "hint": "use vec3(x, y, z)", "node": "a1b2c3d4"}]},
    {"name": "tests", "ok": true, "skipped": true},
    {"name": "render", "ok": true, "skipped": true}
  ],
  "first_failure": {"stage": "frames", "file": "src/player.luau", "line": 14, "column": 5, "code": "SPK-1004", "message": "position: expected a vector like vec3(1, 2, 3), got string", "hint": "use vec3(x, y, z)", "suggestions": []},
  "next_actions": [
    {"command": "spark api show position", "why": "confirm the field type"},
    {"command": "spark inspect . --frames 0 --json", "why": "check what start() actually spawns"}
  ],
  "warnings": [],
  "artifacts": {"screenshot": null, "inspect_report": null}
}
```

#### `spark logs <game> [--tail N] [--kind error|crash|run] [--json]`

```json
{
  "schema_version": 1,
  "command": "logs",
  "ok": true,
  "logs": [
    {"kind": "error", "path": "C:/games/foo/error.log", "bytes": 812, "mtime": "2026-12-07T10:11:12Z", "lines": 12, "tail": "src/player.luau:14: position: expected a vector ..."},
    {"kind": "crash", "path": "C:/Users/.../SparkGames/foo/logs/spark-crash.log", "bytes": 0, "mtime": null, "lines": 0, "tail": ""}
  ],
  "errors": [
    {"file": "src/player.luau", "line": 14, "code": "SPK-1004", "message": "position: expected a vector like vec3(1, 2, 3), got string"}
  ]
}
```

#### `spark state-diff <before.json> <after.json> [--json]`

Inputs are `inspect --json` reports (or raw `scene` dumps with `--scene`). The command compares node ids when present, otherwise names plus parent path.

```json
{
  "schema_version": 1,
  "command": "state-diff",
  "ok": true,
  "identical": false,
  "before": {"file": "before.json", "seed": 7, "frame": 5, "objects": 10},
  "after": {"file": "after.json", "seed": 7, "frame": 12, "objects": 11},
  "summary": {"added": 1, "removed": 0, "changed": 2, "camera_changed": false, "time_before": 0.083, "time_after": 0.200},
  "added": [{"node_id": "aaaa1111", "name": "Crate", "kind": "mesh"}],
  "removed": [],
  "changed": [
    {"node_id": "bbbb2222", "name": "Door", "field": "transform.position", "before": [0, 1, 0], "after": [0, 3, 0]},
    {"node_id": "bbbb2222", "name": "Door", "field": "body.velocity", "before": [0, 0, 0], "after": [0, -9.8, 0]}
  ],
  "camera": {"before": {"position": [0, 2, 5], "forward": [0, 0, -1]}, "after": {"position": [0, 2, 5], "forward": [0, 0, -1]}}
}
```

#### `spark test --list [--json]`

```json
{
  "schema_version": 1,
  "command": "test-list",
  "ok": true,
  "game": "C:/games/foo",
  "tests": [
    {"name": "tests/door.luau", "stem": "door", "players": 1, "bytes": 412, "snapshots": ["tests/snapshots/door.open.snap"]},
    {"name": "tests/duel.luau", "stem": "duel", "players": 2, "bytes": 688, "snapshots": ["tests/snapshots/duel.p1.end.snap", "tests/snapshots/duel.p2.end.snap"]}
  ]
}
```

#### `spark replay <report.json> [--screenshot FILE] [--json]`

Replays the `run` block of a `check`, `inspect` or `screenshot` report (seed, frames, input, viewport) and verifies the observed frame and first failure match.

```json
{
  "schema_version": 1,
  "command": "replay",
  "ok": true,
  "report": "inspect.json",
  "run": {"seed": 7, "frames": 5, "input": "inputs/jump.txt", "viewport": [320, 180]},
  "reproduced": {"seed": 7, "frames": 5, "screenshot": "replay/shot.png"},
  "matches_report": true,
  "differences": []
}
```

#### `spark schema [NAME] [--json]`

```json
{
  "schema_version": 1,
  "command": "schema",
  "ok": true,
  "name": "check",
  "input_schema": {"type": "object", "properties": {"path": {"type": "string"}, "frames": {"type": "integer", "minimum": 0}, "seed": {"type": "integer", "minimum": 0}, "types": {"type": "boolean"}}},
  "output_schema": {"$ref": "docs/dev/json-schema/check.schema.json"},
  "example": {"ok": true, "errors": [], "profile": "frames", "requested_frames": 60, "frames": 60, "objects": 17, "files": 5, "types": null, "notes": [], "seed": 0}
}
```

#### New and extended MCP tools

- `spark_diagnose {path, frames?: 0..3600, seed?, input?, tests?: boolean, screenshot?: boolean}` -> text JSON identical to `spark diagnose`; optional image part.
- `spark_logs {path, tail?: 1..2000, kind?: "error"|"crash"|"run"}` -> text JSON identical to `spark logs`.
- `spark_state_diff {before, after}` -> text JSON identical to `spark state-diff`.
- `spark_test_list {path}` -> text JSON identical to `spark test --list`.
- `spark_replay {report, screenshot?: boolean}` -> text JSON identical to `spark replay`.
- Extend `spark_test` with `{ci?: boolean, max_time?: number, seed?: integer, exact?: boolean}`.
- Extend `spark_build` with `{out?: string, loose?: boolean, no_zip?: boolean, validate?: boolean}`.
- Extend `spark_golden` with `{golden?: string, frames?: integer, size?: string, seed?: integer, input?: string, tolerance?: number, max_bad?: number, update?: boolean}`.
- Extend `spark_assets` with `{check?: boolean}` and require both `rename_from` and `rename_to` together.
- Extend `spark_guide` with `scene_format`, `contracts`, `status` topics and `max_bytes`.

Every new/changed tool result should follow the P0 envelope:

```json
{"schema_version": 1, "command": "spark_check", "ok": false, "exit_code": 1, "error": {"code": "domain_failure", "message": "1 error"}, "result": {"profile": "frames", "errors": [{"file": "src/player.luau", "line": 14, "code": "SPK-1004", "message": "...", "hint": "..."}], "frames": 37, "seed": 0}}
```

`isError` is reserved for `{"code":"bad_argument"|"timeout"|"internal"}`; a game that fails to run returns `isError:false` with `ok:false` and a populated `result`.
