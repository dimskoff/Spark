# Known problems

Audit of 3 December 2026. Sources: reading of the code by one agent in two passes, checks by a second reader, and probes with the built
`spark`. Marks: **run** = reproduced with `spark`; **read** = the code path was read, nothing was run; **suspicion** = not followed to the end.
Counts: 0 high, 1 medium, 2 low. `path:line` is as of `3579482`; shifted lines are found by the text. A fixed problem is deleted here (the fix has a test and a CHANGELOG line).

Not read: 15 editor files (gizmo, hierarchy, inspector, assets, documents, explorer and others), `spark-reflect`, `tools/`, several small
core files, parts of `visual.rs`, `test.rs`, `command_json.rs`; `fbx.rs` only by search; unit tests.

## Worst first

1. EDITOR-07 every saved file rebuilds the whole game on the editor's UI thread in Edit mode
2. RENDER-01 mips are built at load on the frame thread
3. RENDER-05 the 2D scene layer goes through TAA

Fixed since the audit, with tests that failed before (the two CI rows cannot be tested here: the workflows have not run): zero scale, IK
panic, layers of characters, sound of a destroyed object, mesh growth, `spawn` with a table, time limit of object scripts, paused game
without editor, killed jobs in the editor, number keys in `save`, `nav.bake` in the frame of the spawn, presses of a pause, mixer after
`restart()`, freeing of textures and models, `spark update` without network, releases without files, tests with debug checks, the "Spark
stopped" box for caught panics, leaving deep levels and failed level loads, missing snapshots in CI, hung MCP runs and the orphan game of
`attach`, minimized runs, huge fades, the draft question, ignored options of joints, queries and particles, screenshots of a minimized game,
Escape after a failed drag, the lost report of `spark check` in the editor, `node` taken from the caller's table, `on_destroy` after a level
change, typos on `self`, folder walks through links, mips as floats, NaN positions of sprites and tile maps, silent methods of destroyed
objects, the game view not rebuilt for scenes, prefabs and FBX, old assets in the open scene, the particle helper found by `find`, listeners
of destroyed objects, animations in hash order, file loads in the script limit, the lost `size` of `graphics.post`, a full glyph atlas
rebuilt every frame, the save file written on the frame thread, prefabs reloaded when unused, watcher errors dropped, drafts written on the
UI thread, case-only renames, deep prefab instancing, level assets never freed, failed loads leaving assets, a transient child saved, long
sounds decoded whole, a walker searching the whole grid for an unreachable target, deep rigs and cycles, zero quaternions, gamepads held
after focus loss, unbounded scroll state, case clashes in packs, Tiled maps loaded wrong, unchecked arguments and angles, renderers on a
shared device, a failed recovery, unpresented frames, hung timeouts, Discord retries, devtools readers, TAA history and shadow cubes across
levels, mesh edits of another size, non-atomic migrate, CLI usage errors, step of MCP, stale build folders, the hand-written game.toml
parser; the signature check is documented as manual.

## Renderer

| Id | | Where | What | Fix |
|---|---|---|---|---|
| RENDER-01 | L | spark-render/src/assets.rs (build_mips) | mips are still built at load on the frame thread (now from 8-bit levels on all cores, no float copy, about 5x faster); a very large texture still stalls the load. (run) | build mips at import, or on the GPU. |
| RENDER-05 | L | spark-render/src/canvas.rs:95 | the 2D `scene` layer is not jittered but goes through TAA with the depth of the 3D behind it -> smeared sprites/text when the 3D camera moves. (suspicion) | TAA before the layer, or draw it after. |

## Editor

| Id | | Where | What | Fix |
|---|---|---|---|---|
| EDITOR-07 | M | spark-editor/src/workspace/viewport.rs:279,454 | in Edit mode every relevant file change rebuilds the whole game on the UI thread (assets, main.luau start(), one frame; script limit 3 s, asset loading has none) -> the editor freezes on each save of a heavy game, and game start() side effects (saves, files) run while only editing; if start() itself writes a listed file type into the project it rebuilds for ever. (read) | worker thread or explicit rebuild, sandboxed saves. |

## Hard-coded limits

| Limit | Value | When it is reached |
|---|---|---|
| Lights drawn | 64, of them 8 with shadows | the nearest are kept, silent |
| Objects per draw | 64 | more draws, silent (by design) |
| Collision layers | 32 | error |
| Particles per emitter | 20,000 (`max` 1000 by default) | births are skipped, silent |
| Navigation cells | 1,000,000 | error |
| Glyph atlas | grows to the GPU limit | then rebuilt, debug log |
| Image side | 16,384 | error |
| Luau memory / callback time | 1 GiB / 5 s | error |
| Values in one `save.set` | 100,000 | error |
| Decoded sounds | 256; files over 512 KiB are streamed | the whole cache is dropped, silent |
| Hierarchy depth in files and commands | 256 | error; scripts can build deeper (SCENE / CORE rows above) |
| Character controller | step 0.35 m, slope 50 degrees, snap 0.25 m | fixed, not settable |
| Occlusion by walls | 30 % | fixed |
| Stick dead zone, action threshold | 0.15, 0.5 | fixed |
| Live scene snapshot | 20,000 objects, 8 MiB per line | cut |

## Tests and CI

- GPU tests pass silently without a GPU (they print "skipping"); nothing says how many ran.
- Interactive editor code (panels, gizmo, dialogs) has hardly any tests; nothing opens a window.
- Audio is never heard by a test; `spark-audio` tests only which files are streamed.
- The drift tests compare names, not option keys and argument types.
- Examples have no scenario tests.
- Fuzz targets exist and were never run.
- CI on GitHub does not start at present (billing).
