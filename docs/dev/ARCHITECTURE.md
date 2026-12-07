# Architecture

Spark is a 17-crate Rust workspace. This document owns the durable design: crate boundaries, frame order, identity and data-flow contracts. See [STATUS.md](STATUS.md) for current capability and verification.

## Crates

```
spark-cli (spark)      spark-editor
   |                      |
   +---- spark (App, windowed / headless loop, devtools client) ----+
           |          |           |            |           |        |
     spark-render spark-window spark-audio spark-physics spark-script
      (wgpu)       (winit)      (kira)      (rapier3d)    (mlua / Luau)
           \          \           |            /           /
                         spark-core (the world, no GPU)
                              |
                        spark-reflect (+ derive)
spark-scene    .scene / .prefab text        on core
spark-devtools JSON protocol over TCP       on core
spark-project  game.toml, templates         on core
spark-api      Luau API registry            on core
spark-discord  rich presence                stands alone
spark-net      transport, UDP, loopback     used by spark-script
```

| Crate | Responsibility |
|---|---|
| `spark-core` | `World`, scene/runtime data, assets, input, time, backend interfaces, commands/history, documents, UI, animation and navigation |
| `spark` | application runner and the single windowed/headless frame path |
| `spark-script` | Luau VM, bindings, scheduler, modules, object scripts and scenario-test runtime |
| `spark-render`, `spark-window`, `spark-audio`, `spark-physics` | device and platform backends |
| `spark-editor` | egui scene/code/project editor and live link |
| `spark-cli` | user-facing `spark` commands and MCP server |
| `spark-scene`, `spark-project`, `spark-api`, `spark-devtools`, `spark-net` | file formats, projects/packages, API metadata, live protocol and networking |
| `spark-reflect`, `spark-reflect-derive` | reflective components and generated metadata |
| `spark-discord` | optional rich presence, with no dependency from the core |

Source line counts are deliberately not recorded here because they become stale without changing the design.

Rules: `spark-core` knows no GPU, window or sound device; those plug in through `PhysicsBackend` and `AudioBackend` or read the world (renderer).
The core and backend crates do not depend on Luau; spark-script is the scripting integration. Everything a game reads goes through `spark_core::vfs` (path jail, packed games).
1.0 targets desktop GPUs only: there is no web or WebGL2 target, and a device that cannot grant the 3D pass its storage buffers is refused at init instead of falling back ([ADR 0011](adr/0011-desktop-only-render-target.md)).

## A frame

`run_frame` (`crates/spark-core/src/game.rs`) is the only frame loop; the window, headless runs, `check`, `test` and the editor use it.

1. `time.advance` (frame time is capped), canvas cleared
2. 0..N fixed steps: `fixed_update` -> walkers (`nav`) -> physics -> interpolation state
3. UI state, `update`, camera node sync
4. model animation (state machine, root motion, blending, IK, CPU skinning)
5. `late_update`, camera node sync, particles
6. `draw` (Luau `render()`), UI and input end of frame
7. audio commands to the backend; then the renderer draws the world

### Cross-system contracts (current behavior and requirements)

The first script fixed_update or update in a frame calls ensure_frame_started: restart/file reload is handled,
runtime frame begins and network messages/replication are dispatched once. This means network dispatch precedes
that frame's gameplay changes; it is not a post-physics commit. Object scripts synchronize before each script stage.
Collision events are dispatched before global fixed_update/update; timers and deferred callbacks run after update.
This is the current contract, not an assertion that all combinations are already covered by integration tests.

ObjectId is a scene-local transient handle (index plus generation). Reset keeps slot generations; NodeId is persistent
document identity. Neither numeric ObjectId bits nor a handle from a different World is a portable reference.
A subsystem holding a handle across destruction must validate it. Persistent references should resolve NodeId anew.
Asset indices have different lifetime rules and need a separate stable identity/import design.

A replay file (`spark replay`) records a headless run and reproduces it byte for byte: seed, viewport, frame count, the
fixed step (always passed to the child explicitly), the game folder and every input event in frame order, plus the state
and image hash the run produced. Its `state_hash` is the SHA-256 of a canonical projection of the `spark inspect
--json` scene: floats quantized to 4 decimals with `-0` folded to `0`, objects and UI widgets sorted by their canonical
line, and the runtime handles (`id`, `parent`, `mesh`), `time.fps` and the collision event tail left out. Nothing else
feeds it, so two machines that agree on the dump agree on the hash; the recorded input script is the only input, so
neither ambient devices nor the wall clock can change the run.

Before introducing a parallel scheduler or more components, define ownership, mutation phase, serialization and
cleanup for each component. The editor, MCP, scene loader and runtime must agree about component values and units.
Regression tests should include reentrant object callbacks, undo/redo, restart, prefab reload, scene replacement,
network authority changes and physics hierarchy transforms. Avoid a wholesale ECS rewrite until measured
requirements justify it.

## Scripts

`ScriptGame` owns the Luau VM. Around every call the real `World` is swapped (`std::mem::swap`) with the one in an `Rc<RefCell<World>>` that
bindings borrow (`convert::with`). A binding must not call Luau while it holds the borrow. The VM is sandboxed, globals are strict (reading an
unassigned name is an error), memory is limited to 1 GiB, a callback to 5 s; file loading (`untimed`) does not count.
An error in `main.luau` stops the game with the error screen; an error in an object script stops only that object.

## Data

- An object is a node with a closed set of components (`transform mesh material body light camera script`), registered with `derive(Reflect)`
  ([ADR 0004](adr/0004-type-registry-reflection.md), [0005](adr/0005-component-model-and-commands.md)).
- Handles carry a generation (`ObjectId`), so a stale one is noticed. Assets are plain indices.
- Every change by the editor, MCP or the live link is a `Command` with an exact inverse (`History`).
- Scenes are text with a canonical writer ([ADR 0003](adr/0003-scene-and-prefab-format.md), [SCENE_FORMAT.md](../SCENE_FORMAT.md)).

## Where the API is described

| Piece | Source |
|---|---|
| Bindings | hand-written Rust in `crates/spark-script/src/*.rs`; component fields through `reflect_bind.rs` accessors |
| Types, signatures | hand-written `docs/spark.d.luau`, except three generated regions (components) |
| `API_REFERENCE.md`, `api.json`, `llms.txt` | generated from `spark.d.luau` by `spark-api` |
| `SPARK_API.md`, `AI_GUIDE.md` | hand-written; a test checks that names are mentioned, another runs the recipes |

Drift tests (`spark-api/tests/generated.rs`, `spark-script/tests/api_drift.rs`) compare names, not argument types or option keys. A new field
needs: the registry attribute, an accessor, the hand-written lists, two snapshots, `spark.d.luau` text, `SPARK_API.md`, bless.

## Weak places of the structure

1. **Two worlds of features.** Transform, material, body, light, camera, script and tags are components: saved, undoable, shown in the
   inspector. Particles, joints, state machines, the nav grid, tile maps, post effects and render settings exist only through Luau calls.
2. **Hand-written `spark.d.luau`** instead of types derived from the bindings.
3. **API tables are plain Luau tables**: a wrong function name is `attempt to call a nil value`, unlike objects and globals.
4. **`World` is a bag of public fields.** Systems (animation, particles, nav, audio) keep side tables by `ObjectId` and clean up by scanning.
5. **Asset representation is split between stable registry IDs and runtime handles.** Import caching and asynchronous preparation exist, but unloading, compressed target formats and GUID-addressed runtime loading are not complete.
6. **Importers live in the core** (`fbx.rs`, `model.rs`).
7. **The renderer has no pass graph**: each effect is wired by hand into `scene.rs` / `post.rs`; the vertex format is incomplete, and there is no clustered lighting or occlusion culling. GPU skinning has an implementation path, and the large-world roadmap calls for profiling it under load.
8. **Errors inside the engine are strings**; codes (`SPK-`) are found by matching the text.
9. **Several editor and core modules own too many responsibilities.** Split them only along measured ownership seams; do not perform a wholesale rewrite.

Open, evidenced risks are in [AUDIT.md](AUDIT.md). Planned structural work is in [ROADMAP.md](ROADMAP.md).
