# Status

What works, what does not, and what waits for the owner. One state of the world; no run logs, no test counts.
History lives in git. Plans live in [ROADMAP.md](ROADMAP.md), defects in [AUDIT.md](AUDIT.md).

Version 0.1.0, pre-alpha, not released. Branch `overhaul/phase-0-1`.

## Gates

The gates are defined in [ROADMAP.md](ROADMAP.md#gates). A gate is closed when its behavior works end to end and
`verify` passes on every platform the gate claims.

| Gate | What it means | State |
|---|---|---|
| 0 | Correctness and reproducibility | In verification. Windows workspace tests are green; full local release gate, platform evidence, fuzzing and durability remain open |
| 1 | An agent can see and correct what it built | Engine work done. The 20-task benchmark has never been run |
| 2 | Assets and application-grade UI | Windows: done. Manual IME, assistive tech, touch and native dialogs: open |
| 3 | Game systems and editor integration | In progress. Systems exist; reference games do not |
| 4 | Rendering and scale | Not started |
| 5 | Production networking, platforms, ecosystem | Not started |

## What works

**Runtime.** One frame loop (`run_frame`) for windowed, headless, `check`, `test` and the editor. Fixed-step physics,
object scripts, deferred callbacks, timers, replication and rendering run in a documented order
([ARCHITECTURE.md](ARCHITECTURE.md#a-frame)).

**Scripting.** Luau through a sandboxed VM with strict globals, a memory cap and a per-callback time limit. An error in
an object script stops that object, not the game. Numbers from Luau reject NaN and infinity.

**Identity.** `ObjectId` is a runtime handle with a generation; a stale one is rejected instead of hitting another
object. `NodeId` is document identity and survives undo, redo, reload and prefab replacement. Scene replacement,
restart and nested prefab reload keep live nodes and invalidate dead ones.

**Scenes.** Text `.scene` / `.prefab` with a canonical writer. Every editor, MCP and live-link change is a `Command`
with an exact inverse. A failed load or a save conflict keeps the working document and its recovery draft, including
when the bytes on disk are not valid UTF-8.

**Assets.** Stable IDs with SHA-256 hashes, a dependency report, renames that update references, an import cache
(mips, optional BC3, glTF tangents, static LODs, animation and skin data), async loading with progress, cancellation
and a per-asset memory cap. `spark build` writes reproducible ZIP and tar.gz exports.

**Physics.** Rapier 3D with compound colliders, a character controller and hierarchy transforms; an independent 2D
solver with its own bodies, shapes, joints, queries and controller. Queries synchronize colliders before reading, so a
query in the frame of the spawn finds the collider.

**Animation.** State machines, `blend2d`, named layers with descendant masks, additive blending against the bind pose,
markers, root motion, IK, CPU skinning, clip retargeting between models and glTF morph targets. The `timeline` API
drives property tracks and timed callbacks from script.

**UI.** Immediate widgets plus saved view trees: anchors, row and column flex, grid, scrollable content, themes and
named styles; tabs, dropdowns, modals, trees, virtual lists and tables share focus handling. Text has Unicode shaping,
bidi runs, grapheme-aware editing, selection, clipboard, IME and localized strings. An AccessKit tree exposes roles,
names, values and actions.

**Audio.** Streaming, playlists with crossfade, bus compressor, delay, EQ and reverb, editor preview, and an optional
analytic binaural mode for positioned sounds.

**Networking.** UDP and loopback transports with a link conditioner, a tick clock, reconnect with the same player
number, replication of spawn, destroy and synced fields as bounded binary deltas, `rpc_` methods, owner-moved objects
with host validation and correction, and `spark test -- players: N` on an in-process network. Replication is paced by
game time, so a scenario running faster than real time does not starve it.

**Packages.** Add, remove and install take an OS lock, write through a restartable journal, and recover a legacy
marker only when its owner process is confirmed gone.

**Tooling for agents.** `spark check` finds unknown `Namespace.member`, mistyped `:method()` (`SPK-1102`, including in
unreachable code), channels above 1 in `Color.rgb`, global object-script callbacks, and notes angles that look like
degrees. `--json` errors carry `code`, `line`, `hint`, `actual`, `expected` and `suggestions`. `spark inspect --json`
reports objects with `in_view`, tags and scripts, plus time, named UI widgets, physics (gravity, bodies, recent
collisions) and resources (counts and bytes). Scenario tests target widgets by id. Genre templates cover platformer,
topdown, puzzle, fps, multiplayer and app. MCP exposes the same surface.

## What does not work yet

- **Reference games.** The platformer, shooter and strategy exist as slices and examples, not as complete games with
  scenario tests, golden images, measurements and an agent trial. This is what Gate 3 is waiting for.
- **GPU skinning at scale.** A compute skinning path exists for eligible meshes and falls back to CPU, but 100 animated characters at 60 FPS is not reached or measured.
- **Rendering scale.** No pass graph, no storage-buffer instancing, no GPU timings per pass, 64 objects per uniform
  window, three vertex attributes (no tangents, vertex colors or second UV).
- **Scene components.** Particles, joints, animation machines, nav settings, render settings and post effects exist
  only through Luau calls: they are not saved, undoable or editable in the inspector.
- **Timeline editing.** The timeline is script-driven; there is no cut-scene editor.
- **API descriptions.** About 400 of 471 API entries have no description.
- **Property typos.** `o.visibel` is caught at runtime, not by `spark check`, unless `--types` runs with luau-lsp,
  which Spark does not ship.
- **Encryption.** The network is unencrypted. No security claim is made for a public network.
- **Web, Android, iOS.** Desktop only.

## What is verified, and where

On **Windows**, format, Clippy with `-D warnings`, `cargo check --workspace --all-targets` and the complete workspace test suite pass locally. The full `tools/verify.ps1` gate (examples, golden images and end-to-end included) must pass before Gate 0 is closed.

Linux and macOS are not verified: no machine is available to the current maintainer, and GitHub Actions is not running (the owner's billing). The workflow remains as an optional mirror of the local gate; it is not required for day-to-day development.

Not yet run anywhere:

- The 20-task agent benchmark ([AGENT_BENCHMARK.md](AGENT_BENCHMARK.md)). "Good for agents" is a claim, not a result.
- The fuzz targets (scene, command, pack, fbx, gltf).
- Minimum supported Rust version (1.89 for `spark-cli`, 1.95 for `spark-editor`) outside the workflow's intent.
- Abrupt power-loss durability of package installs, which depends on the filesystem and the device honoring flushes.
- Manual verification of IME with an OS input method, assistive technology, touch devices and native file dialogs.
- Audio heard by a human on a real device; tests only check which files stream.

## Waiting for the owner

| Item | Why it is blocked |
|---|---|
| GitHub Actions | billing; `verify` replaces it locally in the meantime |
| Release signing | a minisign key must be generated and stored as a secret ([RELEASING.md](RELEASING.md)) |
| Encryption crates | the two dependencies for ChaCha20-Poly1305 and X25519 need approval |
| Steam / EOS | SDK access and terms; never in the core |
| Linux and macOS verification | a machine, or Actions |
