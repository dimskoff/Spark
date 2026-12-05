# Handoff: where the work stands (written for the next agent, 5 December 2026)

Branch `overhaul/phase-0-1`. Plan: [PHASE_0_1.md](PHASE_0_1.md) (gates 0-5). Defects: [AUDIT.md](AUDIT.md). Agent trials and the
list of silent mistakes: [AI_EXPERIENCE.md](AI_EXPERIENCE.md). Benchmark specification: [AGENT_BENCHMARK.md](AGENT_BENCHMARK.md).
Everything below says what is true now, including what is not finished or not verified.

## Verification state (read this first)

- After the scenario timing fix, the Windows workspace suite passed **828 tests with 7 ignored**. Formatting, Clippy,
  all 11 example checks, all 11 golden comparisons and the end-to-end script passed. See [STATUS.md](STATUS.md).
- Still open: Linux, macOS, GitHub CI (billing), fuzzers, minimum Rust version and power-loss durability of package installs.
- The 20-task agent benchmark was never run. "Good for agents" is not measured.

## What was built in this stretch, by gate

### Gate 0 (correctness): partly done

Done, each with a regression test:
- ADR 0010 acceptance items 1-7 have tests; a soak test combines loss, duplication, jitter and a cut link with 100 moving
  objects (`replication_survives_loss_reordering_and_a_cut_link_together`, `crates/spark-script/tests/net.rs`). Lost-delta
  convergence and malformed-chunk atomicity: tests in `crates/spark-script/src/replicate.rs`.
- **Replication is paced by game time** (`clock()` in `replicate.rs`), not the wall clock. Before, `spark test` (frames faster
  than real time) starved replication. Found by the multiplayer template.
- Stale handles: `crates/spark-script/tests/stale_handles.rs` (restore, replacing load); editor node ids across undo/redo/reload
  (`node_ids_follow_undo_and_a_reload_drops_dead_ones` in `crates/spark-editor/src/scene/document.rs`).
  **`obj.id` in Luau is only the slot number and can repeat**; compare objects with `==` (includes the generation). Not changed
  (public API). Consider an ADR for a unique id.

Open: Linux/macOS, CI billing, package power-loss durability, legacy stale package markers, prefab reload stale-handle test at
document level; NET-03 stays open in AUDIT.md until Linux/macOS.

### Gate 1 (agent observability): engine work done; benchmark not run

- `spark check` static checks without luau-lsp (`crates/spark-cli/src/names_check.rs`): unknown `Namespace.member` and mistyped
  `:method()` (`SPK-1102`, also in unreachable code), `Color.rgb` channels above 1, global `on_collision`/`on_destroy`/`on_reload`;
  note for angles that look like degrees. Conservative: locals shadow namespaces, methods the game defines are never reported.
  Not covered: property typos (`o.visibel`) - needs types (`--types` with luau-lsp).
- `spark check --json` errors carry `code`, `line`, `hint`, `actual`, `expected`, `suggestions` (`message_parts`, `check.rs`).
- `spark inspect --json` / MCP `spark_inspect`: objects with `in_view` (16:9 frustum test), `tags`, `script`; `time`; `ui` (named
  widgets of the last frame); `physics` (gravity, bodies, last 64 collisions); `resources` (counts, `texture_bytes`, bytes per
  loaded asset). Code: `World::inspect_json` in `crates/spark-core/src/world.rs`.
- Tests find UI by id: `test.widgets()`, `test.widget(id)`, `test.click_widget(id)`. A UI reaction shows one frame after the click.
- Genre templates `spark new --template platformer|topdown|puzzle|fps|multiplayer|app` (+ `3d 2d empty scene`), source
  `crates/spark-project/src/genres.rs`; `every_template_passes_spark_check` runs `check` and `test` on all of them.
- `--help` for `new docs api migrate update`; MCP tools `spark_bench`, `spark_assets` added; `spark_new` lists all templates.
- Benchmark spec only: `docs/dev/AGENT_BENCHMARK.md` (protocol, 20 tasks, scoring). Someone has to run it with a fresh agent.

Scenario timing (A12): test waits, timeouts and key holds use unscaled simulation time. The runner reports paused
game timers if a scenario reaches `--max-time` at `time.scale = 0`.
Physics queries (A6) synchronize colliders before reading. The Luau physics contract covers spawning before the
first step, moving a static body and destroying it in the same frame.

The MCP guide can list and read sections. `spark_diff` compares PNGs; `spark_migrate` checks formats and can
apply migrations. API search covers the five gameplay queries named in C3.

Open: profile by Luau function, recording a session into a test, descriptions for ~400 API entries and the remaining silent mistakes.

### Gate 2 (resources and application-grade UI): a lot started, NOT closed

Done (all with tests):
1. **Asset registry** (`crates/spark-project/src/assets.rs`, CLI `crates/spark-cli/src/assets_cmd.rs`): `spark assets [path]
   [--update] [--check] [--json]`; stable ids `a0001` in `spark.assets.toml`; SHA-256; an edit keeps the id; a vanished path whose
   hash appears elsewhere is a rename and keeps the id; removed ids are never reused; references read from `.luau .scene .prefab
   game.toml .gltf` strings; unused assets; broken references with suggestions; `spark assets --rename OLD NEW [--dry-run]` moves a
   file and rewrites references (keeps `./`, `../`, game-relative style); `spark check` reports missing assets as `SPK-1103` (not for
   scenes and prefabs, `check_scenes` has them; lines with `.save(`, `write(`, `snapshot(` are outputs, not references).
2. **Ids in Luau**: `asset("a0001")` returns the path; `Texture.load`, `Model.load` and the async loaders accept an id where they
   take a path (`resolve_id` in `crates/spark-script/src/lib.rs`, `asset_path` in `api.rs`).
3. **Async loading** (`crates/spark-script/src/loading.rs`): `Texture.load_async`, `Model.load_async`, `jobs.read_text` return a
   `Loading` handle (`ready progress failed error cancelled path kind`, `cancel()`, `get()`). Textures: worker threads (max 4)
   read+decode, the frame thread uploads (`Assets::insert_loaded_texture`). Models: a worker reads the file, the frame thread
   builds the model, **at most one per frame**; building one huge model still stalls its frame. Text: UTF-8 only, 16 MiB.
   Test: `crates/spark-script/tests/async_loading.rs`.
4. **Memory accounting**: `Assets::memory_by_path`, `texture_bytes`; shown by `spark inspect` (per loaded texture/model).
5. **Widgets in Luau** (`crates/spark-script/src/ui_widgets.luau`, loaded by `ui_api.rs`): `ui.tabs`, `ui.dropdown`, `ui.modal`,
   `ui.confirm`, `ui.list` (virtual, draws only visible rows), `ui.table`, `ui.tree`. Test:
   `tabs_dropdown_tree_modal_list_and_table_work` in `crates/spark-cli/src/test.rs`. Limits: a modal or an open dropdown does not
   capture input (skip widgets below while open); no themes, no flex/grid beyond `ui.split`; the table has no sorting/resizing.
6. **Text field**: Shift+arrows/Home/End and mouse-drag selection, Ctrl+A, Ctrl+C/X/V with an in-engine clipboard
   (`clipboard.get()/set()`; `Ui::clipboard`), typing replaces the selection. Test: `text_field_selects_and_uses_the_clipboard`.
   **The OS clipboard is not connected** (needs a dependency decision, e.g. `arboard`); **IME preedit text is not shown** (only
   committed text arrives, `Ime::Commit` in `crates/spark-window/src/lib.rs`); no word-wise movement, no multi-line.

Open in Gate 2 (be honest in reports; none of these is done):
- Texture compression and offline mips, mesh tangents and LOD generation, model/animation import processing, reproducible
  exports; there is no import cache or reimport: the engine loads assets by path/id at run time.
- Cancelling an already running decode is cooperative only (the result is dropped, the work is not interrupted).
- Memory lifetime accounting (proof of reclamation), per-asset budgets.
- Unicode shaping / bidi, accessibility tree, gamepad/touch-specific widgets, localisation of widgets, rich text.
- Application services: safe networking (HTTP) and storage beyond `save.*`, native file dialogs, window management beyond the
  `window.*` fields, bounded jobs for arbitrary Luau (only file/text/texture/model jobs exist).
- Exit criteria not met: a **desktop reference application** (resize, localisation, long lists, text editing, persistence) and the
  **50-model loading benchmark** with frame-stall and memory records do not exist. The `app` template is a small starter, not the
  reference. A loading benchmark can be built from `Model.load_async` + `spark bench` (nothing written yet).
- The editor does not show asset ids and does not use `assets::rename`.

### Gates 3, 4, 5: not started in this stretch (see PHASE_0_1.md)

## Where things are (quick map)

| Topic | Files |
|---|---|
| Static name check, notes | `crates/spark-cli/src/names_check.rs`, called from `check.rs` |
| Check report JSON, error parts | `crates/spark-cli/src/check.rs` (`Report::to_json`, `message_parts`, `check_references`) |
| Inspect dump | `crates/spark-core/src/scene.rs` (`dump_json`), `world.rs` (`inspect_json`), `physics.rs` (`recent`) |
| Test widgets | `crates/spark-script/src/testing.rs`, `ui_api.rs` (`note_widget`), `crates/spark-core/src/ui.rs` (`WidgetInfo`) |
| Templates | `crates/spark-project/src/template.rs`, `genres.rs`, tests in `crates/spark-cli/src/new.rs` |
| Asset registry | `crates/spark-project/src/assets.rs`, `crates/spark-cli/src/assets_cmd.rs` |
| Async loading, jobs | `crates/spark-script/src/loading.rs`, hook `loading::pump` in `lib.rs` (`update`) |
| UI widgets | `crates/spark-script/src/ui_widgets.luau`, text editing in `crates/spark-core/src/ui.rs` |
| Replication clock | `crates/spark-script/src/replicate.rs` (`clock`) |

## Working notes (things that cost time)

- Windows PowerShell 5.1: do not name a helper `R` (alias of `Invoke-History`); `$n`/`$nl` inside double-quoted multi-line strings
  silently become empty or wrong, and a backtick before `a`/`n` becomes a control character: **use the Edit tool for multi-line
  changes**, not string surgery. `Set-Content -Encoding utf8` writes a BOM; use `[IO.File]::WriteAllText`. `Remove-Item
  Env:NAME` can be blocked; set `$env:NAME = $null`.
- Repo files mix CRLF/LF; keep each file's style.
- Rust raw strings that contain `"#########"` need more `#` than the longest run (`genres.rs` uses 10).
- Generated files: after editing `docs/spark.d.luau` run `SPARK_BLESS=1 cargo test -p spark-api` and commit the result;
  `guide_mentions_every_global` requires every new global (`jobs`, `clipboard`, `asset`) to be named in `docs/SPARK_API.md`.
- Tests read game state through globals (`player`, `score`); `a, b = 1, nil` does not create a global for `b`, and `""` is truthy
  in Luau.
- Do not claim a gate closed without its exit criteria (PHASE_0_1: "Untested features remain in progress").
- The owner asked to stop re-running the whole suite and the benchmark repeatedly: run the tests of the crate you change, and the
  workspace once before handing over.
