# Handoff: where the work stands (written for the next agent, 6 December 2026)

Branch `overhaul/phase-0-1`. Plan: [PHASE_0_1.md](PHASE_0_1.md) (gates 0-5). Defects: [AUDIT.md](AUDIT.md). Agent trials and the
list of silent mistakes: [AI_EXPERIENCE.md](AI_EXPERIENCE.md). Benchmark specification: [AGENT_BENCHMARK.md](AGENT_BENCHMARK.md).
Everything below says what is true now, including what is not finished or not verified.

## Verification state (read this first)

- After the scenario timing fix, the Windows workspace suite passed **828 tests with 7 ignored**. Formatting, Clippy,
  all 11 example checks, all 11 golden comparisons and the end-to-end script passed. See [STATUS.md](STATUS.md).
- The scoped correctness follow-up passed its [Windows acceptance checks](STATUS.md#correctness-follow-up-completed-on-windows):
  the `scene` template and `08-scenes`, asset IDs, prefab and editor recovery, legacy package markers, and A6–A13.
  The full Gate 0 exit criteria remain separate.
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
- Nested prefab reload replaces only affected subtrees. `nested_prefab_reload_rebases_both_stacks_without_reopening_the_scene`
  covers old handles, persistent IDs and both history stacks. A rejected update leaves the working document and its prefab
  baseline intact; the runtime's save, snapshot, load, restore and spawn also use accepted versions.
- Editor recovery: a failed open or reload keeps the current document and the draft. Keeping local changes after a save
  conflict acknowledges the current disk bytes, even if they are not UTF-8. Later external writes still cause a conflict.
- Legacy package markers recover when the owning process is confirmed gone. Installation still refuses markers
  whose owner is alive or cannot be verified. The 33 Windows project tests include recovery after process termination.

Open: Linux/macOS, CI billing and package power-loss durability; NET-03 stays open in AUDIT.md until Linux/macOS.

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
The rest of A6–A13 covers kinematic velocity, repeated dynamic teleports, unknown layers, waits outside Spark tasks,
restart loops and missing translation notes. See [AI_EXPERIENCE.md](AI_EXPERIENCE.md) for the individual contracts.

The MCP guide can list and read sections. `spark_diff` compares PNGs; `spark_migrate` checks formats and can
apply migrations. API search covers the five gameplay queries named in C3.

Open: profile by Luau function, recording a session into a test, descriptions for ~400 API entries and silent mistakes outside A6–A13.

### Gate 2 (resources and application-grade UI)

Gate 2 met its exit criteria on Windows. Measurements and reference application runs are in [STATUS.md](STATUS.md).

1. `spark assets --update` assigns stable IDs and records SHA-256 hashes. The dependency report follows script IDs,
   script and scene references, and external glTF/GLB buffers and images. CLI and editor renames share the same operation,
   preserve IDs and update references. The editor displays existing IDs and can copy them.
2. `spark import --bc3 --lod` prepares mip chains and optional BC3 for PNG/JPEG. It prepares glTF/GLB tangents, static
   mesh LODs, animation and skin data. The cache matches source and dependency hashes. Runtime loads stale or missing
   artifacts from source. `spark build` includes the import cache and writes reproducible ZIP and tar.gz exports.
3. Texture and model jobs expose progress, cancellation and errors, with a bounded queue and cooperative model checkpoints.
   `asset_memory_limit_kib` caps decoded CPU bytes per asset. `spark bench` reports CPU and GPU payload bytes and
   the 50-model workload verifies reclamation after release.
4. Saved view trees work alongside immediate widgets. They support anchors, row and column flex, grid, scrollable content,
   themes and named styles. Tabs, dropdowns, modals, trees, virtual lists and tables share focus handling.
5. Text uses Unicode shaping, bidi runs and grapheme-aware editing. It supports selection, clipboard, IME, localized
   strings, rich spans and multiline input. Keyboard and gamepad navigation, primary touch and an AccessKit tree
   expose widget roles, names, values and actions.
6. Application APIs provide bounded background Luau computation, HTTPS GET for declared public hosts, per-game text
   storage, native text open/save dialogs and window management.

FBX loads through the runtime importer. BC3 uploads require GPU support, with RGBA fallback. Native dialog interaction,
IME with an OS input method, assistive technology and touch devices still need manual verification. The Gate 2
acceptance runs cover Windows.

### Gate 3 (game systems): in progress

The working tree also contains an independent 2D physics solver, a Tiled platformer, a heightfield-derived navmesh,
animation markers and audio playlist/effects work. These changes are not a completed Gate 3. On Windows, the 2D
physics and Tiled integration tests, the template scenarios, navmesh unit tests and the `examples/strategy-navmesh`
scenario passed. The strategy example was also rendered at 960×540. Linux and macOS machines are unavailable for
verification. See the roadmap for the remaining animation, audio and reference-game work.

The working tree also adds named animation layers with descendant masks, bind-pose additive blending and animation
markers, plus the `timeline` API for property tracks and timed callbacks. The model contract exercises a masked arm
layer over a running state machine, including marker dispatch and removal. The `examples/cutscene` scenario exercises
camera movement, a door and a timed event; it was checked and rendered on Windows. The timeline is script-driven;
timeline editing and GPU skinning remain open. Animation clips can be retargeted between loaded models relative to
their bind poses, and glTF morph targets and animated weights work per instance, including before CPU skinning.
Positioned sounds can opt into analytic binaural spatialization; it uses a generic head model, not measured HRIR data.
Animation machines also accept `blend2d` for two directional parameters. `examples/physics-rigs` demonstrates
motorized wheel hinges and a ragdoll assembled from dynamic bodies and ball joints; its scene was run on Windows.
The model asset preview can scrub a selected animation clip; seeking applies the pose immediately without firing events.
`draw.sprites` draws 2D sprites in stable depth order. On Windows, the workspace tests, all-target Clippy and formatting
passed after these changes. The test suite includes ignored tests, so its result does not verify every feature.

The [verified Windows slices](STATUS.md#gate-3-in-progress-compound-colliders-tiled-and-the-fps-starter) are
compound 3D physics and the character controller, collider editing and preview, Tiled and pixel camera, and FPS starter
movement and raycasts. The collider overlay belongs to the physics slice, not to full editor acceptance.

Next: complete GPU skinning, validate spatial audio on an actual device, extend sound preview, and add cut-scene timeline editing. The platformer,
shooter and strategy still need reference acceptance with scenarios, visuals, measurements and an agent trial.
Run targeted crate groups as each slice lands; run the workspace suite at Gate 3 handoff.

### Gates 4 and 5: not started in this stretch (see PHASE_0_1.md)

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
