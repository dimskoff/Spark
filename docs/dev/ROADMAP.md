# Roadmap

One list, in order. "Done" means a test or a measurement that was run. Ids like A1, B1, C1 are in [AI_EXPERIENCE.md](AI_EXPERIENCE.md).
What is finished moves to [STATUS.md](STATUS.md) and disappears here. Every stage ends with an audit (section "Audits").

The first audit (December 2026, [AUDIT.md](AUDIT.md)) is closed: every finding fixed with a test. Stage G so far: packages
([ADR 0007](adr/0007-packages.md)) and the message layer of the network ([ADR 0008](adr/0008-networking.md)).

Current execution order: [PHASE_0_1.md](PHASE_0_1.md).

Gate 0 follow-up: finish replication ordering acceptance, including owner-state chunking and reconnect,
and finish crash recovery for package transactions. Journaled transactions roll back after a stale marker is cleared;
automatic stale-marker detection, process-kill tests and power-loss durability remain open.

## H. Finish what is only a first version

Parts that work but are smaller than what a game needs. Each row is done when the "done when" is a passing test or a
measurement, and the docs no longer say "not supported" about it.

| Area | Now | Done when |
|---|---|---|
| **Editor** | an MVP: hierarchy, gizmos, inspector, undo, prefabs, drafts, live link | the scenario of `crates/spark-editor/README.md` covers models, particles, audio, joints, animation machines, nav, render settings; asset and model pickers, animation and particle preview, project settings form, command palette, Luau completion from `api.json`; split `workspace/mod.rs`, `document.rs`, `inspector.rs` |
| **Scene components** | particles, audio sources, joints, animation machines, nav settings, render settings and post effects exist only in Luau | each is a component: saved, undoable, in the inspector and the live link |
| **Prefabs** | nested prefabs and v1 migration implemented (format v2) | integration tests with live reload, undo, failed loads and nested overrides |
| **Meshes in the registry** | read-only (runtime handles) | mesh recipes (C-11): a mesh in a scene is data, editable and saved |
| **Animation** | CPU skinning | GPU skinning and morph targets: 100 characters at 60 FPS (with rendering step 1) |
| **Navigation** | a grid | a navigation mesh (Recast-style bake from the level), links, areas with costs, crowd avoidance; the grid stays for 2D |
| **UI** | immediate mode, `ui.split` | layout with anchors and containers (row, column, grid, scroll), themes, text input with selection and IME, retained widgets for menus; the immediate API stays |
| **2D** | sprites, tile maps (one tile set, no groups, not infinite, no flipped tiles) | 2D physics (bodies, shapes, joints, queries), tile maps with several tile sets, flips, groups, infinite maps, autotiles |
| **Assets** | loaded on the frame thread, no import step | import with a cache (mips, tangents, compression to BC / ASTC, KTX2), GUIDs, asynchronous loading with progress, unloading: 50 models start without a stall longer than a frame |
| **Models** | glTF, FBX 7 | FBX 6 ASCII refused stays; morph targets, cameras and lights of glTF imported |
| **Audio** | buses with low-pass / reverb, streaming of long files | music playlists with crossfade, more bus effects (compressor, delay, EQ), HRTF option, sound in the editor's preview |
| **API registry** | units, limits and examples are free text | structured fields (unit, range, example) in `spark.d.luau`, checked against the bindings; `spark.d.luau` generated from them |
| **Errors** | matched on text in `names.rs` | errors as values with a code all the way |

## 1. No silent mistakes

| Step | Done when |
|---|---|
| colors above 1 (A3), `on_collision` (A5), kinematic velocity (A7), layers (A9) | each is an error or works; a Luau contract test |
| API tables with did-you-mean (B1), vectors (B2), `.` instead of `:` (B3), better suggestions (B4) | tests with the message texts |
| Static name check in `spark check` (A2), all compile errors at once (B6), cause on the first line (B5) | a misspelled name behind `input.pressed` is found without luau-lsp |
| Query before the first step (A6), paused waits (A12) | tests |
| Option keys and NaN checked the same way in every binding | one helper, used everywhere; the drift test compares option keys with `spark.d.luau` |

## 2. Documentation an agent can rely on

| Step | Done when |
|---|---|
| Descriptions for every API entry (C5) | a test fails on an empty one |
| `spark_guide` by section, search with synonyms and several words (C3, C4) | the 16 searches of AI_EXPERIENCE.md give a useful hit |
| Examples for every system with a scenario test (C9): character, navigation, animation, particles, joints, tile map, localization, saving, packages, multiplayer | run by CI |
| Genre templates: fps, platformer-2d, top-down, puzzle, multiplayer arena | `spark new --template`, each with tests |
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
| Tests for what has none: the editor's panels, audio, GPU loss and recovery, the `--timeout` watchdog, Discord refusal | each has a test; GPU tests report how many ran |
| Fuzz targets run (scene reader, Luau bindings, network frames) | an hour each without a crash, in CI weekly |
| Importers out of the core (`spark-import`) | the core has no file format code |

## G. Network (ADR 0009)

The architecture of Godot and Unreal: a swappable transport under one API, platform services outside the core.
G1 (transport trait, loopback, link conditioner), G2 (UDP with three channels; TCP removed) and G3 (tick clock, reconnect
with the same player number, `spark serve`) and G5 (replication: spawn / destroy, synced fields, binary delta states within a
bandwidth budget, interpolation; 100 moving objects take 38 KiB/s per client) and G6 (RPCs on `rpc_` methods, owner-moved objects with host validation and
correction, relevance) and G7 (`spark test` with `-- players: N` on an in-process network, `test.sync`; network section in the
F1 overlay) are done; the editor's network panel comes with the editor work. G4 (encryption) waits for the owner. Steps in the order of [ADR 0009](adr/0009-network-architecture.md); each with tests on the loopback transport and the link
conditioner (latency, loss, reordering), no second machine needed.

| Step | Done when |
|---|---|
| G4 Encryption (ChaCha20-Poly1305, X25519) and connect tokens | a changed or replayed packet is dropped; **owner decides on the two crates** |
| G8 WebSocket transport | with the web build (P1) |
| G9 `online` interface (lobbies, friends, invites, achievements); `spark-steam`, EOS as optional crates | the interface without a backend errors clearly; **Steam: owner's SDK and terms**, never in the core |

## 5. Rendering

1. Vertex format (tangents, colors, second UV); GPU skinning, morph targets: 100 characters at 60 FPS
2. Pass graph, storage-buffer instancing, GPU timings per pass: 10k objects at 60 FPS
3. HDR environment maps with prefiltering, probes; tone mapping and quality presets
4. Clustered lights: 256 lights at 60 FPS
5. GPU particles, decals, terrain, water, volumetric fog

## 6. Systems

Editor for animation machines, timeline (cutscenes), recording and replay of play sessions (also for bug reports and tests).

## P. Platforms (each starts with an ADR)

| Step | Done when |
|---|---|
| P1 Web: wasm32 build (WebGPU, WebGL2 fallback), Luau through Emscripten, audio and files in the browser, `spark build --web` | the examples run in Chrome and Firefox; golden images match |
| P2 Android | an example runs on a device, touch input, `spark build --android` |
| P3 iOS | the same on a device (owner: Apple signing) |
| P4 Packages: dependencies of dependencies, version ranges, a registry | ADR; `spark add ui-kit@^1.2` |
| P5 Documentation site from `SPARK_API.md` and the ADRs | published with every release |

## Audits

An audit reads the code of an area end to end, probes it with the built `spark`, and writes every finding with a place,
a reproduction and a fix into a new `AUDIT.md` (the first one is in git history at `e34c98c` and after). Findings are fixed
with a test that failed before; the audit is closed when nothing is open.

| Audit | When | Covers |
|---|---|---|
| A2 network and packages | after G3 | `spark-net`, `net.rs`, `packages.rs`, `modules.rs`: protocol fuzzing, floods, malformed frames, path escapes in packages, lock tampering |
| A3 editor | after the editor row of H | every panel by hand in a window (first time), undo of every command, crash and draft recovery |
| A4 assets and rendering | after the assets row of H and rendering 1-2 | import cache, async loading, GPU memory after level changes, device loss |
| A5 replication | after G6 | desync, prediction errors, bandwidth under loss, cheating (clients sending what only the host may) |
| A6 platforms | after P1 | web and mobile differences, the same golden images |
| A7 before 1.0 | before the 1.0 release | the whole engine again, plus the agent benchmark and the goals of POSITIONING.md |

## Versions

| Version | Contains |
|---|---|
| 0.2 | 1, 2 and the CI part of 4; G1 to G3 |
| 0.3 | 3, the rest of 4; H: errors, API registry, prefabs v2; G4, G5; benchmark at 80 % |
| 0.4 | H: editor, scene components, mesh recipes; G6, G7 |
| 0.5 | H: assets, animation, 2D; rendering 1-2 |
| 0.6 to 0.8 | H: navigation mesh, UI layout, audio; rendering 3-5; 6; G9 |
| 0.9 | P1 (web) with G8 |
| 1.0 | stable API and scene format; the goals of [POSITIONING.md](POSITIONING.md); audit A7 closed |
