# Known problems

Audit of 3 December 2026. Sources: reading of the code by one agent in two passes, checks by a second reader, and probes with the built
`spark`. Marks: **run** = reproduced with `spark`; **read** = the code path was read, nothing was run; **suspicion** = not followed to the end.
Counts: 9 high, 41 medium, 42 low. `path:line` is as of `3579482`; shifted lines are found by the text. A fixed problem is deleted here (the fix has a test and a CHANGELOG line).

Not read: 15 editor files (gizmo, hierarchy, inspector, assets, documents, explorer and others), `spark-reflect`, `tools/`, several small
core files, parts of `visual.rs`, `test.rs`, `command_json.rs`; `fbx.rs` only by search; unit tests.

## Worst first

1. CORE-01 zero scale makes a body NaN, for good
2. CORE-02 an IK chain on a tiny object panics
3. CORE-03 characters ignore collision layers
4. CORE-04 meshes, textures and shaders made at run time are never freed
5. RUN-01 editor gone while the game is paused: the game stays frozen
6. EDITOR-01 killed job is never reported: restart does not restart, later restarts by itself
7. SCRIPT-01 `spawn(mesh, { props })` is a black cube without an error
8. SCRIPT-02 one slow object script can take 5 s per object and frame
9. SCRIPT-03 saved tables with gaps or number keys come back with text keys
10. CLI-01 `spark update` on Linux and macOS reports success when the download failed
11. CI-01 a release is public before its files exist
12. CI-02 tests run only with `--release`: overflow and debug assertions are never checked

## Core and physics

| Id | | Mark | Where | What | Fix |
|---|---|---|---|---|---|
| CORE-01 | H | run | `spark-physics/lib.rs` sync / write_back, also `nav.rs`, `model.rs` move | `obj.scale = vec3(0,0,0)` on a body: position becomes NaN and stays so | skip or clamp a zero scale before `to_scale_rotation_translation` |
| CORE-02 | H | read | `anim_graph.rs:186` | `clamp` with min > max panics when a bone is shorter than 0.1 mm (model scaled down, IK on) or NaN | order the bounds, refuse non-finite input |
| CORE-03 | H | run | `spark-physics/lib.rs:564` | `obj:move` stands on a body whose layer does not collide with it | pass the layer groups to the query filter |
| CORE-04 | H | read | `assets.rs`, `animation.rs` attach, `particles.rs` growth | `Mesh.custom`, `Texture.solid`, `Material.checker`, growing or re-attached emitters and `attach` after every scene load add assets that live until a restart | reference counting or explicit free; reuse spare meshes |
| CORE-05 | H | read | `audio.rs:202` | `sound.play(p, { at = obj })` and the object dies in the same frame: the sound is at the origin | take the position when queuing |
| CORE-06 | M | run | `world.rs:182` | `restart()` keeps bus volumes, effects, master volume; also fallback fonts and the emitter counter (other random numbers) | reset them |
| CORE-07 | M | read | `input.rs:494` | while `time.scale = 0` presses pile up and reach `fixed_update` after the pause | drop the carried edges while no time passes |
| CORE-08 | M | read | `text.rs:15` | more glyphs than the 1024 atlas holds: rebuilt every frame, flicker, only a debug log | grow the atlas, warn once |
| CORE-09 | M | run | `particles.rs`, `pick.rs:78` | the helper object `(particles)` is found by `find`, picked, listed by `inspect` and in test snapshots | skip transient objects everywhere |
| CORE-10 | M | run | `nav.rs` | `nav.bake` in `start()` before the first physics step: 0 places, no error | sync bodies first or refuse |
| CORE-11 | M | read | `nav.rs` | unreachable target: the whole grid is searched, every second again while stuck; agents compare with all agents | limit the search, remember failures, use a grid for neighbours |
| CORE-12 | M | read | `animation.rs:327` | instances are updated in HashMap order: state machines of different objects are not in a fixed order | BTreeMap |
| CORE-13 | M | read | `spark-audio/lib.rs:33` | a huge `fade` panics in `Duration::from_secs_f32`; sounds are decoded whole on the frame thread, no streaming | clamp; decode on a thread, stream long files |
| CORE-14 | M | read | `events.rs` | listeners of destroyed objects stay until the next emit of that event | clean on destroy |
| CORE-15 | L | read | `animation.rs` | `set_animation_speed`, `stop`, `is_playing` do not attach a model loaded from a scene; only the first mesh decides about the model; finished one-shots are skinned every frame | attach everywhere; skip finished |
| CORE-16 | L | read | `spark-physics/lib.rs` layers | 33rd layer shares a bit; an unknown layer in a query finds nothing | error for unknown layers |
| CORE-17 | L | read | `nav.rs` | `turn` uses local rotation as world rotation (walkers with a parent) | convert |
| CORE-18 | L | read | `input.rs:516` | `release_all` (focus lost) does not release pads | release them |
| CORE-19 | L | read | `locale.rs`, `ui.rs` scroll, `modules.rs` | maps that only grow (missing keys, scroll offsets, failed requires) | bound them |

## Luau API

| Id | | Mark | Where | What | Fix |
|---|---|---|---|---|---|
| SCRIPT-01 | H | run | `convert.rs` to_color | a table with unknown keys is a color; `spark.d.luau` allows props as second argument | see [AI_EXPERIENCE.md](AI_EXPERIENCE.md) A1 |
| SCRIPT-02 | H | read | `object_scripts.rs:567` | every callback of every instance gets a fresh 5 s budget | one budget per frame and stage |
| SCRIPT-03 | M | run | `save.rs` table_to_json | `{[1]="a",[3]="b"}` is read back with keys `"1"`, `"3"`; a NaN vector becomes 0 | keep number keys; refuse NaN |
| SCRIPT-04 | M | read | `save.rs:96` | fsync of the whole file on the frame thread in every frame with a change | write on a thread |
| SCRIPT-05 | M | run | `physics.rs` joint | `limits`, `length`, `stiffness` of the wrong joint type and unknown keys in `motor` are ignored; negative motor force | check per type |
| SCRIPT-06 | M | run | `physics.rs` raycast, pick, sweep | `max` is `Option<f32>`: NaN passes; unknown options of `pick` are ignored | `ONum`, one options parser |
| SCRIPT-07 | M | run | `particles.rs` pair of colors | `color = {1, 0.5, 0}` is read as two hex numbers, the third is ignored | accept lists of exactly two colors |
| SCRIPT-08 | M | read | `model.rs:78` | `spawn(model, props)` with `node` removes `node` from the caller's table: the second spawn makes the whole model | copy the table |
| SCRIPT-09 | M | read | `draw.rs:132`, `tilemap.rs:278` | `x, y` as `f32`: NaN draws garbage; a NaN tile map draws all tiles | `Num` |
| SCRIPT-10 | M | read | `tilemap.rs` | no limit on the steps of `move` with a tiny tile; second Tiled tile set, margins, group layers silently wrong; layers of `Tilemap.new` sorted by name | refuse what is not supported; keep order by a list |
| SCRIPT-11 | M | read | `object_scripts.rs` | `on_destroy` after `scene.load(replace)` runs with a dead object; unknown `self.x` is nil, `self.typo =` is accepted | pass the last state; strict self |
| SCRIPT-12 | M | read | `shader.rs`, `draw.rs:489` | `Shader.load`, texture arguments and `Font.load` count against the 5 s limit; `graphics.post` loses `size` when read back | `untimed`; return it |
| SCRIPT-13 | M | read | `model.rs`, `flow.rs` | `stop`, `is_playing`, `paint`, `find`, `children`, `after`, `emit` on a destroyed object are silent | the dead-object error |
| SCRIPT-14 | L | read | several | silent clamps: sphere segments, checker size, near / far of fog; zero sun direction ignored; `off("typo")` is true; `times` 0 becomes 1; `sprite` `fps` without `grid` ignored; `0xAARRGGBB` colors | error or document |
| SCRIPT-15 | L | read | `discord.rs:27` | unix time through `f32`: 128 s steps | `f64` |
| SCRIPT-16 | L | read | `scene_api.rs` restore | `scene.restore` does not tell the level (`note_scene_loaded`): the editor may apply edits to another scene | note it |
| SCRIPT-17 | L | read | `audio.rs` | a misspelled bus makes a new bus; negative volume, pitch, fade unchecked | did-you-mean for buses that exist |
| SCRIPT-18 | L | read | units | rotation, `slope`, `spread`, IK `limit` in radians, `light.angle` and `camera.fov` in degrees | one unit, or names that say it |

## Runner, devtools, Discord

| Id | | Where | What | Fix |
|---|---|---|---|---|
| RUN-01 | H | spark/src/devtools.rs:87,125 | `begin_frame` never checks `link.is_alive()`; editor crashes / is killed while the game is paused -> `paused` stays true and game logic is stopped for good (only the window lives), against the module doc. (read) | when the link is dead set paused=false, steps=0 and drop `Devtools`. |
| RUN-02 | M | spark/src/app.rs:759 | `tick_minimized` never checks `--timeout` / `--frames`, does not count frames; a windowed CI run that is minimized never ends. (read) | share the end-of-frame checks with `frame()`. |
| RUN-03 | M | spark/src/app.rs:384 | panic hook calls `report_fatal` (modal MessageBox "Spark stopped with an error", crash log) for a panic on ANY thread, also worker threads the game survives; the box blocks that thread. (read) | message box only for the main thread; others log. |
| RUN-04 | M | spark/src/app.rs:840 / spark-devtools screenshot | while minimized `shots` are never drawn or answered; an editor/agent request waits until its own timeout and the list grows. (read) | answer with an error from `tick_minimized`. |
| RUN-05 | L | spark/src/app.rs:1058 | an occluded window (surface `Occluded`/`Timeout`) returns at once with ControlFlow::Poll and no limiter -> a core at 100 % and `--frames` counts undrawn frames; F12 request is consumed and lost. (suspicion) | sleep when nothing was presented; keep `screenshot_requested`. |
| RUN-06 | L | spark/src/app.rs:636 | `--timeout` is only compared between frames and starts after `game.start`; a long start or long frame is not limited. (read) | start the clock before start(), and a watchdog thread. |
| RUN-07 | L | spark-discord/src/lib.rs:337 | a wrong application id logs a warning and reconnects every 15 s for the whole session. (read) | warn once, stop on CLOSE. |
| RUN-08 | L | spark-devtools/src/link.rs:333 | a rejected/dropped Link only shuts down its write half; the reader thread stays blocked while the peer keeps the socket open -> thread + socket leak per bad connection. (read) | shutdown Both in Drop. |

## Renderer

| Id | | Where | What | Fix |
|---|---|---|---|---|
| RENDER-01 | M | spark-render/src/assets.rs:296 | full mip chain is built on the CPU in f32 inside the frame, for every texture; an 8192x8192 image allocates ~1 GB of f32 and freezes the game for seconds at load / hot reload. (read) | build mips at load on a worker, or on the GPU. |
| RENDER-02 | M | spark-render/src/init.rs:40-54 + editor view.rs:148, viewport.rs:361 | every `Renderer::from_device` on egui's shared device replaces the single uncaptured-error and device-lost callbacks (egui_wgpu's own and those of earlier renderers) -> after a driver reset only the last renderer knows, the others go on with a dead device; no editor view ever recovers. (read) | callbacks only for own devices, share one flag for shared ones. |
| RENDER-03 | L | spark-render/src/post.rs:24,186 + shaders.rs:45 | capture (F12) runs `draw_post` twice before one submit; second `prepare_taa` sees history.frame == frame and writes blend back to normal with `write_buffer`, which wins for BOTH passes -> on the first TAA frame the window pass mixes with an undefined/zero history. (read) | keep the params of the first call for the second one. |
| RENDER-04 | L | spark-render/src/post.rs:147 + scene.rs:144 | TAA history and `prev_view_proj` survive scene replace, restart and camera cuts (only frame numbers are compared) -> one frame of motion-blur streak and ghost image. (read) | reset both on assets generation / `World::resets` change and on a large camera jump. |
| RENDER-05 | L | spark-render/src/canvas.rs:95 | the 2D `scene` layer is not jittered but goes through TAA with the depth of the 3D behind it -> smeared sprites/text when the 3D camera moves. (suspicion) | TAA before the layer, or draw it after. |
| RENDER-06 | L | spark-render/src/assets.rs:67 | an in-place mesh edit with another vertex count, or of a mesh that was empty at upload, is silently never uploaded (`filter(len ==)` / slot None). (read) | recreate the buffers. |
| RENDER-07 | L | spark-render/src/lighting.rs:81 + scene.rs | `light_slots` are keyed by ObjectId only and survive restart / scene replace: the same id+position keeps `fresh` -> with light_shadow_updates > 0 the old level's shadow cube is shown for some frames. (read) | clear slots when the scene is replaced. |
| RENDER-08 | L | spark-render/src/renderer.rs:263 | `recover()` clears `device_lost` and takes the surface before anything can fail; after one failed attempt the renderer is headless and reports healthy. (read) | restore on error, retry a few times with delay (adapter is often not ready right after a TDR). |

## Core (second pass)

| Id | | Where | What | Fix |
|---|---|---|---|---|
| CORE-20 | M | spark-core/src/model.rs:188 + spark/src/app.rs:384 | `load_gltf` catches reader panics on purpose, but the App panic hook runs first: a malformed .glb makes a running game show the modal "Spark stopped with an error" box and write spark-crash.log, then go on normally. (read) | thread-local "expected panic" flag checked in the hook. |
| CORE-21 | M | spark-core/src/command.rs:518 + spark-scene/src/world.rs:92 | replacing a scene deletes the old roots through `Delete`, which refuses hierarchies deeper than 256 (scripts can parent deeper) -> the level cannot be left: every load_scene(replace) fails with "nested too deep". (read) | destroy without capturing when replacing. |
| CORE-22 | L | spark-core/src/model.rs:192-457 | a model that fails half-way (bad later mesh / buffer) leaves the textures and meshes it already added in `Assets` (and then on the GPU); hot reload of a broken file repeats it. (read) | collect first, add at the end. |
| CORE-23 | L | spark-core/src/model.rs:160 | `node_matrix` silently stops after 128 parents -> wrong matrices for deeper rigs; same walk hides cycles. (read) | compute in order from roots, reject cycles on load. |
| CORE-24 | L | spark-core/src/model.rs:118,389 | zero quaternions from a file are normalized with `normalize()` -> NaN transforms that spread to bounds and culling. (read) | `normalize_or(IDENTITY)`. |
| CORE-25 | L | spark-core/src/doc.rs:745 | `node_doc` loads textures, shaders and meshes into `world.assets` before validation ends; a scene with an error in its last node leaves everything loaded. (read) | validate all components first. |
| CORE-26 | L | spark-core/src/doc.rs:647 | `transient` is checked for root objects only; a transient child of a saved object is written to the scene file. (suspicion) | skip transient while walking children. |
| CORE-27 | L | spark-core/src/command.rs:782 | `resolve_mesh` searches all meshes linearly per spawned node (asset handles do not match after load) -> quadratic scene load with many distinct meshes. (read) | index by source. |
| CORE-28 | L | spark-core/src/vfs.rs:76,92 | pack names are case-folded: `A.png` and `a.png` (Linux) overwrite each other silently at run time; a file above 1 GiB is packed by `spark build` but every read says "damaged". (read) | check both in PackWriter/dist and fail the build. |

## Scenes

| Id | | Where | What | Fix |
|---|---|---|---|---|
| SCENE-01 | M | spark-scene/src/world.rs:92 (instantiate_replacing) | replacing runs as one Batch with full capture of the old scene; when a later Spawn fails the rollback rebuilds the old objects as NEW ObjectIds -> Lua handles die and runtime state (velocity, animation) is lost although "nothing changed"; on success the big inverse is built and thrown away each level change. (read) | validate/build first, then destroy. |

## Command line, projects

| Id | | Where | What | Fix |
|---|---|---|---|---|
| CLI-01 | M | spark-cli/src/update.rs:73 | `curl -fsSL URL \| sh` without pipefail; a 404 / no network feeds sh an empty script that exits 0 -> `spark update v9.9.9` on Linux/macOS reports success and installs nothing. (read) | download to a temp file, then run it. |
| CLI-02 | M | spark-cli/src/mcp_scene.rs:284 + mcp.rs:317 | the game started by `attach` is not stopped when the MCP server ends (stdin EOF, agent closed); `Child` has no kill on drop -> orphan game window (frozen for good if it was paused, see first item). (read) | call `detach()` at the end of `run`, Drop for Session. |
| CLI-03 | M | spark-cli/src/util.rs:60 | `run_self` waits without a timeout and MCP `spark_screenshot` / `spark_inspect` frames have no maximum (check has 3600) -> one hung or huge run blocks the whole single-threaded MCP server for ever. (read) | kill after a limit, clamp frames, pass `--timeout`. |
| CLI-04 | M | spark-cli/src/check.rs:244,435, test.rs:133, migrate.rs:155 | folder walks use `path.is_dir()`, which follows links / junctions, without depth or visited set (dist.rs `collect` does it right) -> a junction to a parent makes `spark check` / `test` / `migrate` recurse until the path limit, multiplying work, and migrate rewrites files outside the folder. (read) | one shared walker using `DirEntry::file_type`. |
| CLI-05 | M | spark-cli/src/test.rs:289 | a missing snapshot is written and the test passes, in CI too -> a forgotten or renamed snapshot never fails. (read) | fail when missing under CI / `--ci`; write only with --update or locally. |
| CLI-06 | L | spark-cli/src/migrate.rs:147 | files are rewritten with plain `fs::write` (not temp + rename as scene_apply does) -> a crash / full disk truncates a scene. (read) | share the atomic writer. |
| CLI-07 | L | spark-cli/src/test.rs:59-97, check.rs:87 | usage errors with `--json` print only to stderr and no JSON object, against the contract in util.rs:3; `spark update` usage errors exit 1 instead of 2. (read) | `json_error`. |
| CLI-08 | L | spark-cli/src/test.rs:80 | a mistyped game path silently becomes a test filter for the game in the current folder. (read) | error when the first argument looks like a path. |
| CLI-09 | L | spark-cli/src/visual.rs:112,244,297 | `--frames abc` (inspect), `--tolerance x`, `--max-bad x` silently use the default; extra/unknown arguments of screenshot / inspect / bench are ignored. (read) | usage errors. |
| CLI-10 | L | spark-cli/src/mcp_scene.rs:502-516 | `step` with many frames answers after the first stats message, while the steps are still running; a following scene_read sees an intermediate state. (read) | wait until `frame` grew by `frames`. |
| CLI-11 | L | spark-cli/src/dist.rs:152 | the running old exe can be renamed into the stage on Windows but not deleted -> `.spark-build-PID-N` folders with old exes stay in dist; nothing ever cleans them. (read) | remove stale stages at the start of a build. |
| CLI-12 | L | spark-project/src/manifest.rs:86-130 | hand-written parser: [sections] are ignored silently, a multi-line list is an error, a comma inside a quoted list item splits it, and width/height have no upper limit (1e300 -> 4294967295 -> no window). (read) | use the toml crate (already a dependency of the workspace) and clamp. |

## Editor

| Id | | Where | What | Fix |
|---|---|---|---|---|
| EDITOR-01 | H | spark-editor/src/workspace/game.rs:174-176,349-373 + process.rs:151 | `Job::kill` sets state Killed, and `poll` only reports a finish for state Running: after a kill no GameExited event comes and `restart` is never taken. Restart while the game is Starting, or of a hung game (2 s grace) -> game is killed and NOT restarted; `restart` stays set (`run` and `reset_live_state` do not clear it), so after the next Run, closing the game window starts the game again by itself. (read) | report Killed as finished once; clear `restart` in `run`. |
| EDITOR-02 | M | spark-editor/src/process.rs:122-143 + game.rs:376-380 | output is drained before `try_wait`, so when the child exits in between (or the pipe thread is late) the JSON line of `spark check` is still unread when CheckDone parses stdout -> random "check broken / no report". (read) | on exit, wait for both pipe threads to end and drain again. |
| EDITOR-03 | M | spark-editor/src/workspace/viewport.rs:29 | GAME_FILES misses `scene`, `prefab` and `fbx` (and lists formats separately from the engine) -> the in-editor game view is not rebuilt when a scene / prefab / FBX is saved. (read) | add them; one shared list in the engine. |
| EDITOR-04 | M | spark-editor/src/workspace/mod.rs:592 | the open SceneDocument reacts only to its own file and `.prefab`; a changed texture, model or shader keeps the old asset in the scene view (world.assets caches by path) until the scene is reopened. (read) | reload assets in doc.world on watcher events. |
| EDITOR-05 | M | spark-editor/src/scene/view.rs:386-390,416 | `d.last` is set even when `apply_continuous` fails; Escape then calls `doc.undo()` and reverts an unrelated earlier edit. (read) | set `last` only on Ok. |
| EDITOR-06 | M | spark-editor/src/workspace/mod.rs:1245-1292 | the "restore draft?" dialog closes on Escape / click outside without a choice; the next dirty edit overwrites the only copy of the draft within 10 s. (read) | keep the old draft under another name until it was answered. |
| EDITOR-07 | M | spark-editor/src/workspace/viewport.rs:279,454 | in Edit mode every relevant file change rebuilds the whole game on the UI thread (assets, main.luau start(), one frame; script limit 3 s, asset loading has none) -> the editor freezes on each save of a heavy game, and game start() side effects (saves, files) run while only editing; if start() itself writes a listed file type into the project it rebuilds for ever. (read) | worker thread or explicit rebuild, sandboxed saves. |
| EDITOR-08 | L | spark-editor/src/workspace/mod.rs:595-606 | any changed `.prefab` in the project reloads a clean scene document completely: undo history lost, with no check that the scene uses that prefab. (read) | reload only if it is in `instances`. |
| EDITOR-09 | L | spark-editor/src/workspace/mod.rs:1442,1448 | "Discard" on switching scenes and "Reload from disk" do not remove the draft (DiscardAndCloseProject does) -> thrown-away changes are offered again at the next open. (read) | drafts.remove there. |
| EDITOR-10 | L | spark-editor/src/workspace/mod.rs:371 | every 10 s each dirty document is written with fsync on the UI thread even when unchanged; the scene draft also re-reads prefabs from disk. (read) | revision check, worker thread. |
| EDITOR-11 | L | spark-editor/src/workspace/watcher.rs:25 | watcher errors (`Err`, buffer overflow / rescan) are dropped silently -> missed changes stay missed. (read) | on error report everything as changed. |
| EDITOR-12 | L | spark-editor/src/scene/document.rs:994-997 | `instantiate_prefab` ignores MAX_DEPTH and, if `set_parent` fails, leaves the new nodes in the world without an undo step. (read) | run as Spawn command with parent. |
| EDITOR-13 | L | spark-editor/src/scene/document.rs:602 | `prefab_role` scans every member of every prefab instance for one node; per-row use is quadratic in big scenes. (suspicion) | reverse map. |
| EDITOR-14 | L | spark-editor/src/workspace/mod.rs:1092 | a case-only rename on Windows is refused ("exists"). (read) | allow when both are the same file. |

## CI and release

| Id | | Where | What | Fix |
|---|---|---|---|---|
| CI-01 | M | .github/workflows/release.yml:11 | builds start on `release: published`; until they finish (or for ever if a leg fails) `latest` has no archives, and `publish-metadata needs: build` uploads install.sh / install.ps1 only if ALL legs pass -> `spark update` and the one-line installers are broken for everybody meanwhile. (read) | build on tag into a draft, publish last. |
| CI-02 | M | .github/workflows/ci.yml | tests run only with `--release`: debug_assert and integer overflow checks are never exercised; release.yml runs no tests and no e2e on Linux. (read) | add a debug test leg (or overflow-checks in a test profile), gate the release on CI. |
| CI-03 | L | .github/workflows/release.yml + install.* | SHA256SUMS is signed with minisign, but neither installer nor `spark update` verifies the signature. (read) | verify, or document it as manual only. |

## Hard-coded limits

| Limit | Value | When it is reached |
|---|---|---|
| Lights drawn | 64, of them 8 with shadows | the nearest are kept, silent |
| Objects per draw | 64 | more draws, silent (by design) |
| Collision layers | 32 | one warning |
| Particles per emitter | 20,000 (`max` 1000 by default) | births are skipped, silent |
| Navigation cells | 1,000,000 | error |
| Glyph atlas | 1024 x 1024 | rebuilt each frame, debug log (CORE-08) |
| Image side | 16,384 | error |
| Luau memory / callback time | 1 GiB / 5 s | error |
| Values in one `save.set` | 100,000 | error |
| Decoded sounds | 256 | the whole cache is dropped, silent |
| Hierarchy depth in files and commands | 256 | error; scripts can build deeper (SCENE / CORE rows above) |
| Character controller | step 0.35 m, slope 50 degrees, snap 0.25 m | fixed, not settable |
| Occlusion by walls | 30 % | fixed |
| Stick dead zone, action threshold | 0.15, 0.5 | fixed |
| Live scene snapshot | 20,000 objects, 8 MiB per line | cut |

## Tests and CI

- GPU tests pass silently without a GPU (they print "skipping"); nothing says how many ran.
- Interactive editor code (panels, gizmo, dialogs) has hardly any tests; nothing opens a window.
- Audio is never heard by a test; `spark-audio` has none of its own.
- The drift tests compare names, not option keys and argument types.
- A missing snapshot passes (see the CLI rows); examples have no scenario tests.
- Fuzz targets exist and were never run.
- CI on GitHub does not start at present (billing).
