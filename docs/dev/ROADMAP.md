# Roadmap

One list, in order. "Done" means a test or a measurement that was run. Ids like A1, B1, C1 are in [AI_EXPERIENCE.md](AI_EXPERIENCE.md), others in
[AUDIT.md](AUDIT.md). What is finished moves to [STATUS.md](STATUS.md) and disappears here.

## 1. No silent mistakes (first: cheapest, most useful)

| Step | Done when |
|---|---|
| The high findings of AUDIT.md (NaN from zero scale, panics, character ignoring layers, leaks) | a test per finding that failed before |
| `spawn` with props in the second place (A1), colors above 1 (A3), `on_collision` (A5), kinematic velocity (A7), layers (A9) | each is an error or works; a Luau contract test |
| API tables with did-you-mean (B1), vectors (B2), `.` instead of `:` (B3), better suggestions (B4) | tests with the message texts |
| Static name check in `spark check` (A2), all compile errors at once (B6), cause on the first line (B5) | a misspelled name behind `input.pressed` is found without luau-lsp |
| Query before the first step (A6), paused waits (A12) | tests |
| Option keys and NaN checked the same way in every binding | one helper, used everywhere; the drift test compares option keys with `spark.d.luau` |

## 2. Documentation an agent can rely on

| Step | Done when |
|---|---|
| Descriptions for every API entry (C5) | a test fails on an empty one |
| `spark_guide` by section, search with synonyms and several words (C3, C4) | the 16 searches of AI_EXPERIENCE.md give a useful hit |
| Examples for every system with a scenario test (C9): character, navigation, animation, particles, joints, tile map, localization, saving | run by CI |
| Genre templates: fps, platformer-2d, top-down, puzzle | `spark new --template`, each with tests |
| luau-lsp run once over `spark.d.luau` (C10) | no errors |

## 3. Tools for agents

| Step | Done when |
|---|---|
| Input into an attached game, screenshot after a scenario, `bench` over MCP (C1, C2, C6) | MCP tests |
| `test.screenshot`, `test.ui()` (widgets), `test.sounds()` | scenario tests |
| **The benchmark of 20 tasks** | a script and a results file; run on every change of the API or the guide |
| Profile by Luau function and GPU pass (C11) | `spark profile --json` |
| `--help` the same for every command (C7) | a test over all commands |

## 4. Health of the repository

| Step | Done when |
|---|---|
| CI runs again (owner), then Linux and macOS | green on three systems |
| Tests for what has none (list in AUDIT.md) | |
| `spark.d.luau` from the bindings; hand-written lists gone | one place per API entry |
| Split `workspace/mod.rs`, `document.rs`, `inspector.rs`; importers out of the core (`spark-import`) | |
| Errors as values with a code | no matching on text in `names.rs` |

## 5. Everything in scenes

Particles, audio sources, joints, animation machines, nav settings, render settings and post effects as components: saved, undoable,
in the inspector, in the live link. Editor: model and asset pickers, animation and particle preview, project settings form, command
palette, Luau completion from `api.json`. Done when the scenario in `crates/spark-editor/README.md` covers them.

## 6. Assets

Import step with cache (mips, tangents, compression), GUIDs, asynchronous loading, unloading, KTX2. Done when a game with 50 models starts without
a stall longer than a frame and memory falls when a level is left.

## 7. Rendering

1. Vertex format (tangents, colors, second UV); GPU skinning, morph targets: 100 characters at 60 FPS
2. Pass graph, storage-buffer instancing, GPU timings per pass: 10k objects at 60 FPS
3. HDR environment maps with prefiltering, probes; tone mapping and quality presets
4. Clustered lights: 256 lights at 60 FPS
5. GPU particles, decals, terrain, water, volumetric fog

## 8. Systems

Navigation mesh, 2D physics, UI layout with anchors, editor for animation machines, timeline, streaming music, recording of play sessions.

## 9. Platforms

Web (WebGPU), Android and iOS, client-server networking over the registry, plugins and packages, documentation site. Each starts with an ADR.

## Versions

| Version | Contains |
|---|---|
| 0.2 | 1, 2 and the CI part of 4 |
| 0.3 | 3, the rest of 4; benchmark at 80 % |
| 0.4 | 5 |
| 0.5 | 6, first half of 7 |
| 0.6 to 0.8 | 7, 8 |
| 0.9 | 9: Web |
| 1.0 | stable API and scene format; the goals of [POSITIONING.md](POSITIONING.md) |
