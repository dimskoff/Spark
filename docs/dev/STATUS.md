# Status (3 December 2026)

Version 0.1.0, not released from this state. `main` holds everything up to `3579482` (pull request 2).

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
