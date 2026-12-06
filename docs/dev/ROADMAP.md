# Roadmap

What Spark is building, in order. One list; when something is finished it moves to [STATUS.md](STATUS.md) and
disappears from here.

**"Done" means the behavior works end to end for the person or agent who uses it, and a test proves it.** A test is
evidence, never the goal. A feature with a test but no working behavior is not done; a feature that works but has no
test is not done either. See [CONTRIBUTING.md](../../CONTRIBUTING.md) for the test budget.

Ids like A6, C3 refer to [AI_EXPERIENCE.md](AI_EXPERIENCE.md).

## Gates

Gates are the order of work. Each one is a level of trust, not a feature list. Later gates assume the earlier ones
hold.

### Gate 0: correctness and reproducibility

The engine does not lie. A handle that points at a destroyed object is rejected, a failed save does not lose the
document, an interrupted install does not leave a broken project, and a dropped packet does not desync the world.

Done when:

- Every open defect in [AUDIT.md](AUDIT.md) is fixed, each with a test that failed before.
- Stale handles are rejected across destroy, restart, scene replacement, prefab reload, undo and redo.
- The frame and lifecycle order is documented and tested: input, init, fixed simulation, callbacks, deferred
  mutations, replication, rendering, cleanup.
- Scene transactions survive external conflicts, failed writes and rollback.
- Packages survive interrupted installation, concurrent modification and locked content.
- Replication survives large fields, loss, reordering, starvation, reconnect and late join.
- `verify` is green and the platform matrix says exactly where it ran.

Open: Linux and macOS verification, fuzz targets, MSRV, power-loss durability of package installs.

### Gate 1: an agent can see and correct what it built

An agent never has to guess invisible state. Everything it needs is in a JSON answer or an error with a place and a
fix.

Done when:

- API metadata carries arguments, units, ranges, availability (runtime/editor/headless), lifecycle phase, errors and
  an executable example.
- Unknown names are found statically, even in branches that never run; errors carry code, actual value and
  suggestions.
- `inspect` reports objects, components, hierarchy, transforms, contacts, camera visibility, scripts, UI, resources
  and performance.
- Input injection is deterministic; widgets are addressed by meaning; screenshots can be asserted.
- Genre templates exist for FPS, 2D platformer, top-down, puzzle, multiplayer and desktop app.
- **The 20-task benchmark runs** and records completion, invented calls, runtime failures, retries, human
  interventions and time ([AGENT_BENCHMARK.md](AGENT_BENCHMARK.md)).

Open: the benchmark run, descriptions for ~400 API entries, profiling by Luau function, recording a play session into
a test.

### Gate 2: resources and application-grade UI

A game or app can ship real content and a real interface.

Done when assets have stable IDs, a dependency graph, content hashes and an import cache; loading is asynchronous
with progress, cancellation and memory accounting; retained widgets work beside immediate ones; text supports
shaping, selection, IME, clipboard and localization; and the desktop reference app handles resize, localization, long
lists, text editing and persistence.

Open: manual verification of IME with a real input method, assistive technology, touch devices and native dialogs.

### Gate 3: game systems and editor integration

A reference game is built from engine systems, not from workarounds written in Luau.

Done when:

- 2D has independent physics, queries, a controller, sprite ordering, atlases, parallax and complete Tiled support.
- 3D has compound shapes, hierarchy semantics, materials, vehicle and ragdoll building blocks and debug views.
- Navigation has a mesh, links, areas with costs and crowd avoidance; the 2D grid stays.
- Animation has layers, masks, events, blend spaces, retargeting, additive clips, GPU skinning and morph targets.
- Audio, particles, joints, animation machines, nav settings and render settings are reflective components: saved,
  undoable, editable in the inspector and carried by the live link.
- The editor has editors for UI, animation, tilemaps, materials, particles and assets, with shared undo and live link.
- **A reference platformer, shooter and strategy each ship with a scenario test, a golden image, a measurement and an
  agent trial.**

### Gate 4: rendering and scale

Done when 10k objects, 100 animated characters and 256 lights each run at 60 FPS on named hardware, with frame-time
percentiles, memory and visual regression coverage. Needs the vertex format (tangents, colors, second UV), GPU
skinning, a pass graph, storage-buffer instancing, culling, automatic LOD, HDR and probes, clustered lights, and then
GPU particles, decals, terrain, water and volumetric fog.

### Gate 5: production networking, platforms, ecosystem

Done when a multiplayer reference build works under measured loss and latency, and platform exports pass their tests.
Needs authenticated encryption and replay protection, prediction and reconciliation, lag compensation, authority
transfer, rate limits, version negotiation, NAT and relay, web transport, optional platform services behind an
interface, and a package registry with version ranges and migration.

No public-network security claim is made before independent verification.

## Finish what is only a first version

Parts that work but are smaller than a game needs. Each row is done when the behavior is complete and the docs no
longer say "not supported" about it.

| Area | Now | Done when |
|---|---|---|
| **Editor** | MVP: hierarchy, gizmos, inspector, undo, prefabs, drafts, live link | the scenario in `crates/spark-editor/README.md` covers models, particles, audio, joints, animation machines, nav and render settings; asset and model pickers, animation and particle preview, project settings form, command palette, Luau completion from `api.json`; `workspace/mod.rs`, `document.rs` and `inspector.rs` are split |
| **Scene components** | particles, audio, joints, animation machines, nav and render settings live only in Luau | each is a component: saved, undoable, in the inspector and the live link |
| **Meshes in the registry** | read-only runtime handles | mesh recipes: a mesh in a scene is data, editable and saved |
| **Animation** | CPU skinning | GPU skinning and morph targets: 100 characters at 60 FPS |
| **Navigation** | grid, plus heightfield-derived slices | a Recast-style navigation mesh baked from the level, links, areas with costs, crowd avoidance; the grid stays for 2D |
| **2D** | sprites, pixel camera, orthogonal Tiled maps, independent 2D solver | sprite ordering, an atlas workflow and complete Tiled integration |
| **Assets** | import cache, async loading | compression to BC and ASTC, KTX2, GUID-addressed loading, unloading: 50 models start without a stall longer than a frame |
| **Models** | glTF, FBX 7 | glTF morph targets, cameras and lights imported; FBX 6 ASCII stays refused |
| **Audio** | streaming, playlists, bus effects, analytic binaural | measured HRTF option and end-to-end verification on a device |
| **API registry** | units, limits and examples are free text | structured fields (unit, range, example) checked against the bindings; `spark.d.luau` generated from them |
| **Errors** | matched on text in `names.rs` | errors as values with a code all the way through |

## No silent mistakes

| Step | Done when |
|---|---|
| Option keys and NaN are checked the same way in every binding | one helper, used everywhere; the drift test compares option keys against `spark.d.luau` |
| Did-you-mean for API tables (B1), vectors (B2), `.` instead of `:` (B3), better suggestions (B4) | the wrong call names the right one |
| All compile errors at once (B6), the cause on the first line (B5) | a game with three broken files reports three errors |

## Documentation an agent can rely on

| Step | Done when |
|---|---|
| A description for every API entry (C5) | a test fails on an empty one |
| Broader API search (C3) | pathfinding, jump, capsule, "rotate towards" and "health bar" each find the right entry |
| An example per system with a scenario test (C9) | character, navigation, animation, particles, joints, tile map, localization, saving, packages and multiplayer each run in `verify` |
| luau-lsp over `spark.d.luau` (C10) | no errors |

## Tools for agents

| Step | Done when |
|---|---|
| Input into an attached game, screenshot after a scenario, `bench` over MCP (C1, C2, C6) | each works from MCP |
| `test.screenshot`, `test.ui()`, `test.sounds()` | a scenario asserts a picture and a sound |
| **The 20-task benchmark** | a runner script and a results file; re-run on every change to the API or the guide |
| Profiling by Luau function and GPU pass (C11) | `spark profile --json` |

## Health of the repository

| Step | Done when |
|---|---|
| Linux and macOS | `verify` green on both |
| Tests for what has none | editor panels, audio, GPU loss and recovery, the `--timeout` watchdog and Discord refusal each have one; GPU tests report how many ran instead of skipping silently |
| Fuzz targets run | an hour each without a crash: scene, command, pack, fbx, gltf, network frames |
| Importers out of the core | `spark-core` contains no file format code |

## Network

Transport, UDP, tick clock, reconnect, replication, RPCs, owner-moved objects and in-process multiplayer tests are
done ([ADR 0009](adr/0009-network-architecture.md), [ADR 0010](adr/0010-replication-ordering.md)).

| Step | Done when |
|---|---|
| Encryption (ChaCha20-Poly1305, X25519) and connect tokens | a changed or replayed packet is dropped; **owner approves the two crates** |
| WebSocket transport | ships with the web build |
| `online` interface (lobbies, friends, invites, achievements) | the interface without a backend errors clearly; **Steam needs the owner's SDK and terms**, never in the core |

## Platforms

| Step | Done when |
|---|---|
| Web: wasm32 (WebGPU, WebGL2 fallback), Luau through Emscripten, `spark build --web` | the examples run in Chrome and Firefox and match the golden images |
| Android | an example runs on a device with touch input, `spark build --android` |
| iOS | the same on a device (**owner: Apple signing**) |
| Packages: transitive dependencies, version ranges, a registry | `spark add ui-kit@^1.2` resolves and installs |
| A documentation site from `SPARK_API.md` and the ADRs | published with every release |

## Audits

An audit reads one area end to end, probes it with the built `spark`, and records every finding with a place, a
reproduction and a fix in [AUDIT.md](AUDIT.md). It closes when nothing is open.

| Audit | When | Covers |
|---|---|---|
| Network and packages | after encryption | protocol fuzzing, floods, malformed frames, path escapes, lock tampering |
| Editor | after the editor row above | every panel by hand in a window, undo of every command, crash and draft recovery |
| Assets and rendering | after the assets row and Gate 4 | import cache, async loading, GPU memory across level changes, device loss |
| Replication | after prediction | desync, prediction error, bandwidth under loss, clients sending what only the host may |
| Platforms | after the web build | platform differences against the same golden images |
| Before 1.0 | before the 1.0 release | the whole engine again, plus the benchmark and the goals in [POSITIONING.md](POSITIONING.md) |

## Versions

| Version | Contains |
|---|---|
| 0.2 | Gate 0 on three platforms; Gate 1 including the benchmark at 80 % |
| 0.3 | agent tooling, repository health, errors as values, the API registry |
| 0.4 | the editor, scene components, mesh recipes |
| 0.5 | assets, animation, 2D; rendering steps 1 and 2 |
