# Architecture

About 63,000 lines of Rust in 16 crates (December 2026).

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
```

| Crate | Lines | Holds |
|---|---|---|
| spark-core | 17.9k | `World`: scene, assets, input, time, physics front, audio queue, canvas, UI, animation, particles, navigation; commands, history, scene documents; glTF and FBX readers; virtual file system |
| spark-editor | 13.4k | scene editor, code editor, project manager (egui) |
| spark-script | 10.5k | Luau bindings, scheduler, modules, object scripts, scenario tests |
| spark-cli | 5.0k | every `spark` command, MCP server |
| spark-render | 4.3k | wgpu renderer |
| spark-scene | 2.6k | scene files |
| the rest | 9.5k | see [README.md](../../README.md#architecture) |

Rules: `spark-core` knows no GPU, window or sound device; those plug in through `PhysicsBackend` and `AudioBackend` or read the world (renderer).
Nothing below `spark` depends on Luau. Everything a game reads goes through `spark_core::vfs` (path jail, packed games).

## A frame

`run_frame` (`crates/spark-core/src/game.rs`) is the only frame loop; the window, headless runs, `check`, `test` and the editor use it.

1. `time.advance` (frame time is capped), canvas cleared
2. 0..N fixed steps: `fixed_update` -> walkers (`nav`) -> physics -> interpolation state
3. UI state, `update`, camera node sync
4. model animation (state machine, root motion, blending, IK, CPU skinning)
5. `late_update`, camera node sync, particles
6. `draw` (Luau `render()`), UI and input end of frame
7. audio commands to the backend; then the renderer draws the world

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
5. **Asset loading blocks the frame**, files are unloaded only by hand (`texture:free()`, `model:free()`), there is no import step, cache or GUID.
6. **Importers live in the core** (`fbx.rs`, `model.rs`).
7. **The renderer has no pass graph**: each effect is wired by hand into `scene.rs` / `post.rs`; 64 objects per uniform window, three vertex
   attributes (no tangents, colors, second UV), CPU skinning.
8. **Errors inside the engine are strings**; codes (`SPK-`) are found by matching the text.
9. **Large files:** `spark-editor/workspace/mod.rs` 2135, `scene/document.rs` 1489, `fbx.rs` 1368, `scene.rs` 1346, `inspector.rs` 1203.

Concrete findings with file and line: [AUDIT.md](AUDIT.md).
