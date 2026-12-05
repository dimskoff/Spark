# Known problems

Audit of 3 December 2026. Sources: reading of the code by one agent in two passes, checks by a second reader, and probes with the built
`spark`. Marks: **run** = reproduced with `spark`; **read** = the code path was read, nothing was run; **suspicion** = not followed to the end.
Historical audit counts at closure: 0 high, 0 medium, 0 low. `path:line` is as of `3579482`; shifted lines are found by the text. A fixed problem is deleted here (the fix has a test and a CHANGELOG line).

Not read: 15 editor files (gizmo, hierarchy, inspector, assets, documents, explorer and others), `spark-reflect`, `tools/`, several small
core files, parts of `visual.rs`, `test.rs`, `command_json.rs`; `fbx.rs` only by search; unit tests.

## Worst first

### Follow-up audit of 7c0b8b4 (4 December)

| ID | Severity | Evidence | Defect and acceptance test |
|---|---|---|---|
| NET-03 | Medium | implementation in progress | Independent chunks, per-group sequencing and incarnations are implemented. Windows tests cover owner corrections, session replacement, reconnect, and 100 moving objects on conditioned loopback and UDP. Each of the seven ADR 0010 acceptance items now has a test on Windows (loopback conditioner and UDP); NET-03 stays open until the Linux/macOS runs (the Windows soak with loss, reordering and a cut link passes). |
| PKG-01 | High | journal recovery and process-kill checks on Windows | Add, remove and install use an OS lock and recover legacy markers only when their owner has exited. Files are flushed before publication; Unix syncs directory metadata and Windows requests same-volume write-through renames. Journal cleanup is restartable. Abrupt power-loss durability was not tested and depends on the filesystem and storage device honoring flushes. |
| MCP-01 | Medium | verified | Earlier tasklist access denial was not reproduced in the focused Windows rerun at 3e0ec10; the MCP child process shutdown test passed. |

Earlier findings are historical. The newer Windows workspace run passed 792 tests with 7 ignored after earlier
MSVC linker failures. Linux and macOS verification remain open.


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
parser, the game rebuilt on the editor's UI thread, mips built on the CPU at load, the 2D scene layer smeared by TAA; the signature
check is documented as manual.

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
