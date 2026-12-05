# Handoff: state of the work, written for the next agent

Branch `overhaul/phase-0-1`. Plan: [PHASE_0_1.md](PHASE_0_1.md) (gates), defects: [AUDIT.md](AUDIT.md), agent trials:
[AI_EXPERIENCE.md](AI_EXPERIENCE.md), benchmark specification: [AGENT_BENCHMARK.md](AGENT_BENCHMARK.md), results of
verification: [STATUS.md](STATUS.md). The owner asked not to re-run the full test suite or the benchmark over and over:
run only the tests of the crate you change, and the whole workspace once before you hand over.

## Verification state (be honest about it)

- Last full run of `cargo test --workspace` on Windows (5 December 2026, revision of the commit that adds this file):
  816 passed, 0 failed, 7 ignored; `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt` clean.
  Examples, golden images and the end-to-end game script were not re-run in this session.
- Linux, macOS, GitHub CI (billing), fuzzers and power-loss durability of package installs were never verified.
- The 20-task agent benchmark has never been run.

## Gate 0 (correctness): what was done, what is open

Done (all with regression tests, see CHANGELOG "Unreleased"):
- ADR 0010 acceptance items 1-7 each have a test (replication reorder, lost delta, incarnations, malformed chunks,
  100 objects over conditioned loopback and UDP, clocks). A soak test combines loss, duplication, jitter and a cut link
  (`replication_survives_loss_reordering_and_a_cut_link_together`).
- Replication now paces sends by **game time** (`clock()` in `crates/spark-script/src/replicate.rs`), not the wall
  clock. Before, `spark test` (frames faster than real time) starved replication.
- Stale handles: tests for destroy, `World::reset`, `scene.restore`, replacing `scene.load`
  (`crates/spark-script/tests/stale_handles.rs`), editor undo/redo/reload of node ids (`node_ids_follow_undo...` in
  `crates/spark-editor/src/scene/document.rs`). **`obj.id` in Luau is only the slot number and can repeat;** compare
  objects with `==` (it includes the generation). Not changed because it is public API; consider an ADR.

Open (owner or other platforms needed): Linux/macOS runs, GitHub CI billing, power-loss durability of
`spark add/remove/install`, legacy stale package markers, prefab-reload stale-handle test (document-level reload of a
prefab file is covered only by `only_a_prefab_the_scene_uses_reloads_it`), NET-03 is open until Linux/macOS.

## Gate 1 (agent observability): CLOSED as far as the engine goes

Delivered:
- `spark check` static name check, no luau-lsp needed (`crates/spark-cli/src/names_check.rs`): unknown
  `Namespace.member` and mistyped `:method()` (`SPK-1102`), `Color.rgb` channels above 1, global `on_collision` /
  `on_destroy` / `on_reload`, degrees-for-radians note. Conservative by design: locals/params shadow namespaces,
  methods the game defines itself are never reported. Not covered: property typos (`o.visibel`) need types
  (`--types` with luau-lsp).
- `spark check --json` errors carry `actual`, `expected` and `suggestions` parsed from the message
  (`message_parts` in `check.rs`), next to `code`, `line`, `hint`, `node`.
- `spark inspect --json` (also MCP `spark_inspect`): objects with `in_view` (16:9 frustum test), `tags`, `script`, plus
  `time`, `ui` (named widgets of the last frame), `physics` (`recent_collisions`, last 64), `resources`
  (`World::inspect_json` in `crates/spark-core/src/world.rs`). MCP also has `spark_bench`, `spark_assets`.
- Tests find UI by id: `test.widgets()`, `test.widget(id)`, `test.click_widget(id)`.
- Genre templates: `spark new --template platformer|topdown|puzzle|fps|multiplayer|app` (+ `3d 2d empty scene`), source
  in `crates/spark-project/src/genres.rs`; the test `every_template_passes_spark_check` runs `check` and `test` on all.
- `spark <new|docs|api|migrate|update> --help`.
- The benchmark is **specified** but not run: `docs/dev/AGENT_BENCHMARK.md`.

Not done / ideas: profile by Luau function, recording a play session into a test, `spark_diff` / `spark_migrate` in
MCP, search synonyms for `spark api search` (C3), reading the guide by section (C4), descriptions for ~400 API entries (C5).
The silent-mistake list A6-A13, B2-B7 in AI_EXPERIENCE.md is still open.

## Gate 2 (resources and application-grade UI): first slice done

Done:
- **Asset registry** (`crates/spark-project/src/assets.rs`, CLI `crates/spark-cli/src/assets_cmd.rs`):
  `spark assets [path] [--update] [--check] [--json]`. Stable ids (`a0001`...) in `spark.assets.toml`; content SHA-256;
  an edited file keeps its id; a vanished file whose hash reappears under another path is a rename and keeps its id;
  removed ids are never reused. Reads string literals of `.luau`, `.scene`, `.prefab`, `game.toml`, `.gltf` and resolves
  the ones that look like asset paths (`./x`, `../x`, game-relative, next to the file). Broken references get a
  suggestion (renamed per registry, moved by file name, case, or closest name). Strings on a line with `.save(`,
  `write(` or `snapshot(` are outputs, not references. Dependency graph = `used_by` per asset in the JSON.
- `spark check` reports a missing asset as `SPK-1103` (scenes and prefabs are skipped there: `check_scenes` has them).

Open in Gate 2 (in the order I would do them):
1. Wire the registry into the engine further. DONE: Luau `asset("a0001")` returns the path (loaders still take paths: `Texture.load(asset(...))`). OPEN: loaders that accept an id directly, the editor shows ids and
   renames files through `assets::rename` (the CLI `spark assets --rename OLD NEW` already moves a file and rewrites
   references; the editor does not use it yet).
2. Async loading with progress and cancellation (`Model.load`, `Texture.load` are synchronous today); memory accounting
   per asset (`World::inspect_json` only counts).
3. Import processing: texture compression and mips (mips are built on the GPU at load now), mesh tangents/LODs,
   reproducible exports.
4. Retained widgets next to the immediate UI: anchors, flex/grid, themes; tabs, dropdown, modal, tree, table, virtual
   list; semantic focus navigation (the immediate `ui.*` has `navigation`/`focus`, no tabs/dropdowns).
5. Unicode shaping, selection, IME, clipboard, accessibility.
6. Application services: bounded async jobs, safe networking/storage, dialogs, window management.
7. Exit criteria: a desktop reference application (resize, localisation, long lists, text editing, persistence) and a
   50-model loading benchmark with frame stalls and memory. Neither exists.

## Working notes for the next agent (things that cost time)

- Windows PowerShell 5.1: **do not name a helper `R`** (alias of `Invoke-History`), avoid backticks/`$nl` string surgery
  for multi-line edits, use the Edit tool. `Set-Content -Encoding utf8` adds a BOM: write files with
  `[IO.File]::WriteAllText`. Repo files mix CRLF/LF; keep each file's style.
- Rust raw strings with Luau levels containing `"#########"` need more `#` than the longest run (`genres.rs` uses 10).
- `docs/spark.d.luau`, `docs/API_REFERENCE.md`, `docs/api.json`, `llms.txt` are generated: after editing the d.luau run
  `SPARK_BLESS=1 cargo test -p spark-api` and commit the result.
- A UI reaction in a scenario test is visible one frame after the click (`test.frames(1)`).
- Tests read game state through globals (`player`, `score`), tests run in the game's VM.
- Do not claim a gate is closed without its exit criteria; "Untested features remain in progress" (PHASE_0_1).
