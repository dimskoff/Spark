# Status (4 December 2026)

Version 0.1.0, not released from this state. `main` holds everything up to `3579482` (pull request 2).

## Current development cycle

Follow-up work: package add and remove now roll back ordinary lock-write failures (23 project tests passed).
Install also rolls back cleanup of undeclared packages if its lock commit fails (23 project tests passed).
Follow-up validation rejects malformed lock entries and protects retained transaction backups; UDP validates fragment
sizes and counts. Windows verification: 24 project and 20 network tests passed.
Package transactions now journal planned replacements and restore the pre-transaction files after interruption.
The operation marker still requires manual removal after verifying that its process has exited. Windows: 25 project
tests passed, including a simulated interrupted commit. Process termination and power-loss recovery are not yet verified.
Protocol 4 replication ordering passed 35 script unit tests and 10 network integration tests before the
owner-state chunking follow-up. NET-03 and crash recovery remain open in AUDIT.

See [PHASE_0_1.md](PHASE_0_1.md) for the engineering gates and [AUDIT.md](AUDIT.md) for open defects.
Gate 0 is in progress. CORE-01 (stale object identity after restart) reproduced with a Rust probe and a failing
regression test, then fixed by retaining scene slot generations across reset. Windows:
cargo test --locked -p spark-core --lib -j 1: 164 passed, 0 failed.
Fresh workspace tests are not yet verified: earlier runs hit linker failures (LNK1201 / STATUS_STACK_BUFFER_OVERRUN).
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
