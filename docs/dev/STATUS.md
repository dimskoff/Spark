# Status (6 December 2026)

Version 0.1.0, not released from this state. `main` holds everything up to `3579482` (pull request 2).

## Current development cycle

### Correctness follow-up: completed on Windows

- `spark check` distinguishes status text from asset paths, including paths that contain spaces. The template suite
  covers `scene`; a direct check of `examples/08-scenes` ran 60 frames with eight objects. A second rename preserves
  the original registered asset ID.
- Nested prefab reload is all-or-nothing. Surviving nodes retain their `NodeId`, replaced objects reject old
  `ObjectId` handles, and untouched objects keep theirs. Undo and redo, including deleted instances that can be
  restored, use the accepted prefab versions. An incompatible reload keeps the prior world and both history stacks.
- Texture, cubemap, shader and compatible model changes are applied in place. A failed scene load or switch keeps
  the working document and its recovery draft; save conflicts use raw bytes, including invalid UTF-8.
- The [A6–A13 contracts](AI_EXPERIENCE.md#silent-mistakes-worst-the-agent-believes-ok-true) cover immediate physics
  queries, kinematic velocity, repeated teleports, invalid layers, unmanaged coroutine waits, restart loops, paused
  scenario timing and missing translation notes.
- Package recovery can remove legacy markers from confirmed dead processes and resume interrupted cleanup. This
  was tested after process termination, without cutting power.

Acceptance: 33 project, 80 scene (including one doctest), 161 Luau, 85 CLI, 243 core, 101 editor and 12 physics
tests passed. Four benchmarks were ignored. This was a grouped Windows run of the affected crates, not a new
workspace-wide run. The scoped follow-up is complete; Linux, macOS and CI verification for Gate 0 and package
durability after power loss remain open.

### Gate 3 in progress: compound colliders, Tiled and the FPS starter

- `bbf8fdb`: 3D compound colliders follow the full hierarchy, share body-level contact settings, and keep their
  Rapier handles when edited. The character controller has configurable steps, slopes and ground snap.
- `c0469ff`: Tiled orthogonal JSON groups, tile flips, finite and infinite layers, external tilesets, atlas batching,
  parallax and collision cells work from the project or a packed build. The asset registry tracks external references
  across renames; the Canvas pixel camera snaps to physical pixels on both axes.
- `94e1805`, `2696b2e`: the inspector edits parts with one undo action per gesture. Scene View draws the selected
  bodies using the simulator's geometry and refreshes after undo/redo and in-place mesh reload. The grouped physics,
  editor and API run passed 137 tests (two ignored). The earlier core/project/physics/script/scene run for compound
  colliders and Tiled passed 294 tests (one ignored).
- `4971212`: the FPS starter uses `obj:move` for movement and a compound arch for the posts and lintel. Its scenario
  lands on the floor, stops at a post, hits it with a ray, walks through the opening and hits a target. The template
  suite and a direct `spark test` passed. A 960×540 screenshot at frame 60 shows the arch, crosshair and HUD.
  The Windows debug CLI `spark bench` run at 960×540 used a GTX 1660 SUPER (Vulkan, NVIDIA 617.42): over 300 idle
  frames, p50 was 1.233 ms, p95 was 2.527 ms, and max was 14.218 ms including startup. This is a starter baseline,
  not a gameplay or load benchmark.

Reproduce the FPS checks with `spark new "Spark FPS" --template fps`, `spark test "Spark FPS" --json`,
`spark screenshot "Spark FPS" --frames 60 --size 960x540 --out fps.png`, and
`spark bench "Spark FPS" --frames 300 --size 960x540 --json`. The Windows workspace-wide run is deferred until Gate 3
handoff. Navigation, expanded animation and audio, cut-scenes and the reference acceptance runs remain open.

### Gate 2 reference runs on Windows

The [task board](../../examples/desktop-task-board) uses a virtual list of 5,000 rows, a two-pane or stacked layout,
and two locales. Checked the rendered layout at 1100×720 and 440×760 and confirmed a live resize from wide to
portrait. The board scenario edits a task name and a multiline note, records completion and switches to Russian.
A separate windowed run restored the task name, completion status and language from the save file.

The [loading benchmark](../../tools/bench/model_loading.py) generated and loaded 50 distinct textured glTF models,
each with 2,304 vertices and 4,418 triangles. The Windows debug CLI ran 300 frames at 960×540 on a Ryzen 5 5500
and GTX 1660 SUPER (Vulkan). Including the first frame, p50 was 0.913 ms, p95 was 1.730 ms, and max was 8.177 ms.
No frame exceeded 16.67 ms. Mesh payloads were 8,180,400 bytes each on CPU and GPU. Texture payloads were 51,200
bytes on CPU and 68,200 bytes on GPU. After releasing all models, no registered assets remained, mesh bytes fell
to zero on both, and textures fell to 200 bytes on each for the empty texture slots.

Run with `python tools/bench/model_loading.py target/debug/spark.exe --asset-budget-kib 256`.

A Windows CLI run renamed an external GLB texture and preserved its ID, rebuilt the two invalidated import
artifacts, rendered from the resulting project and built two byte-identical ZIP archives. A native windowed smoke
run verified background Luau computation, local storage write/read/remove and rejection of a loopback HTTPS URL.
See [HANDOFF.md](HANDOFF.md) for format coverage and remaining platform verification.

Agent tooling now supports gameplay terms in API search, MCP guide contents and individual sections, PNG comparison,
and scene/prefab format checks and migration. The end-to-end script checks both new MCP commands, including that
checking a legacy file leaves it intact until migration is explicitly applied.

Physics queries (A6) now see colliders spawned or destroyed before the next physics step. The Luau physics
contract checks raycasts, overlap and sweep before the first step, plus immediate static-body movement and removal.

Scenario timing (A12) now uses unscaled simulation time for test waits, timeouts and key holds. Four regression
scenarios cover paused waits and events, game timer ordering, and the message at the scenario time limit.
On Windows with Rust 1.99.1, the workspace suite passed 828 tests with 7 ignored. Formatting and Clippy passed.
The debug CLI passed all 11 example checks, all 11 golden comparisons and the end-to-end script.

Follow-up work: package add and remove now roll back ordinary lock-write failures (23 project tests passed).
Install also rolls back cleanup of undeclared packages if its lock commit fails (23 project tests passed).
Follow-up validation rejects malformed lock entries and protects retained transaction backups; UDP validates fragment
sizes and counts. Windows verification: 24 project and 20 network tests passed.
Package transactions journal planned replacements and restore the pre-transaction files after interruption.
An OS file lock permits recovery of journaled transactions and marked preparation directories after termination.
In `80953de`, legacy markers became recoverable when their owner can be confirmed dead; an unknown owner still
blocks the operation. Windows: 33 project tests passed, including recovery after killing a child process. That test
does not establish durability after a power loss.
Windows follow-up: 20 network, 26 project and 35 script unit tests passed, plus 13 network integration tests and 93
editor tests. Editor coverage includes an unreadable external scene; network coverage includes closing and rejoining,
remote ownership and transfer to the host.
Subsequent network verification passed 35 script unit tests and 14 network integration tests. These cover timed-out
link reconnection and 100 moving objects with latency, loss and reordering over conditioned UDP.
Before the subsequent network stress-test expansion, Windows `cargo test --locked --workspace -j 1` passed
792 tests with 7 ignored.
`cargo clippy --locked --workspace --all-targets -- -D warnings` passed.
The debug CLI checked 11 example games, passed all 11 golden comparisons, and passed the end-to-end template,
build and MCP scenarios. An ignored `examples/showcase/screenshots` directory was excluded because it is not a game.
GitHub CI run 18 on main failed before any Linux job steps were reported; the job log was unavailable. WSL is not
installed on this Windows machine, so the Linux and macOS verification gates remain open.
Protocol 4 replication ordering passed 35 script unit tests and 10 network integration tests before the
owner-state chunking follow-up. NET-03 and unverified power-loss durability remain in AUDIT.

See [PHASE_0_1.md](PHASE_0_1.md) for the engineering gates and [AUDIT.md](AUDIT.md) for open defects.
Gate 0 is in progress. CORE-01 (stale object identity after restart) reproduced with a Rust probe and a failing
regression test, then fixed by retaining scene slot generations across reset. Windows:
cargo test --locked -p spark-core --lib -j 1: 164 passed, 0 failed.
Earlier workspace runs hit linker failures (LNK1201 / STATUS_STACK_BUFFER_OVERRUN); the newer run is recorded above.
- spark-project: 21 passed with git_packages_are_pinned_by_the_lock skipped (the earlier run failed because bundled Git
  could not create a signal pipe, Win32 error 5). Includes staged installation/rollback preparation, locked content,
  compatibility, malformed lock, source mismatch and concurrent operation marker regressions.
- spark-script: 32 library tests passed, including five replication tests (budget, round-robin, field limits, encoding and interpolation).
- CLI: 65 passed with the MCP process liveness assertion excluded (tasklist denied access). All three snapshot collision regressions passed.
- Network integration: 9 passed (including constrained-budget large field, 100 moving objects, owner moves and RPCs).
- Editor save conflict test deferred: editor build was interrupted to prioritize smaller crates.

### Windows verification at 3e0ec10

- The editor ran all 92 tests, including recovery after external scene deletion.
- The project crate ran all 22 tests, including Git package pinning.
- The CLI's focused MCP child process shutdown test passed with the Windows process probe enabled.
- Workspace formatting and Clippy (all targets, warnings denied) passed.
- The initial workspace test build and a serial retry failed with MSVC LNK1285 (corrupt PDBs for spark-script integration tests). Full workspace verification remains open.

## What exists

| Area | State |
|---|---|
| Strictness, error codes, sandbox, path jail, licenses (stages A, B) | done |
| Type registry, scenes, prefabs, commands, object scripts, MCP, hot reload of modules (stage C) | done |
| Scene editor (stage D) | done as an MVP: hierarchy, gizmos, inspector, undo, prefabs, drafts, live link |
| Rendering (stage E) | linear data maps, full glTF material, cascaded shadows, TAA, `bench`. Missing: see [ROADMAP.md](ROADMAP.md) |
| Physics | layers, joints, overlap / sweep / raycast_all, character controller |
| Animation | clips, blending, state machines, root motion, IK; CPU skinning |
| UI | immediate mode: buttons, sliders, text fields, scroll, focus by keyboard and gamepad |
| Other systems | rebindable actions, localization, scene snapshots, particles, navigation grid, tile maps, bus effects, fallback fonts |
| Packages (stage G) | done: `spark add/remove/install/packages`, `require("@pkg/..")`, `spark.lock` ([ADR 0007](adr/0007-packages.md)) |
| Networking (stage G) | messages over UDP with reliable / unreliable / sequenced channels, swappable transport, loopback with simulated loss ([ADR 0008](adr/0008-networking.md), [0009](adr/0009-network-architecture.md) steps 1-3, 5-7: reconnect, host tick, `spark serve`, replication of objects, owner-moved objects with host validation, RPCs, relevance, multiplayer `spark test` on an in-process network, network section of the F1 overlay); no encryption or input replay yet |
| Web, mobile (stage G) | not started: see [ROADMAP.md](ROADMAP.md) section 9 |

## Audit progress

Every finding of the audit of `3579482` ([AUDIT.md](AUDIT.md)) is fixed, in `a51846c`, `09d025b`, `1273bfc`, `074198d`,
`dc53d64`, `e34c98c` and the commit after it (EDITOR-07: the editor builds its game on a worker thread; RENDER-01: mip
chains drawn on the GPU; RENDER-05: the 2D scene layer drawn after TAA). Every fix has a test that failed before it, except
GPU loss and recovery, the `--timeout` watchdog, Discord refusal and audio streaming beyond the size rule (not tested).

## What was run, and where

Windows 11, GTX 1660 SUPER: formatting, clippy, the whole test suite, `check` and golden images of all examples, `tools/e2e/e2e.sh`.
The numbers of the last run are in the last commit message that touched this file or the code.

Measured: 10,000 resting bodies 3.5 ms per frame, all settling at once 14.3 ms (release; goal 8 ms). A small scene at 1280x720: about 0.5 ms.

**Never run:** Linux and macOS (after the recent work), the editor by hand in a window, sound by ear, luau-lsp, Rust 1.89 (MSRV), fuzz targets,
the agent benchmark.

## Waits for the owner

| What | Why |
|---|---|
| GitHub billing | CI jobs do not start ("account is locked due to a billing issue"); every check of Linux, macOS, MSRV, licenses and advisories hangs on it |
| minisign key | release signatures ([RELEASING.md](RELEASING.md)) |
| Apple signing identity | signed macOS builds |
| `cargo update` of quick-xml | advisory in a Linux-only dependency of the editor; needs network |
| Rewriting git history | foreign assets and an archive that were committed once |
| Old branches on `origin` | about a dozen merged or abandoned ones |
