# Spark 1.0 — short board

What is open right now, in order. Priorities and acceptance criteria live in the [roadmap](ROADMAP.md), what works
in [status](STATUS.md), open defects in the [audit](AUDIT.md). Finished work is recorded in git, not here.

## Where the line is

- Branch `dev-2` (continues `dev-1`, which continues `dev` at `22d3a12`). Workspace version 1.0.0.
- The full desktop gate last passed on Windows 11 x64 at `dbee85f` (2026-12-08, 94 of 95 checks, one documented
  symlink skip). Hosted CI cannot start runners (account billing lock).
- Shipped on this line: instancing, storage-buffer and clustered lighting, PBR/IBL, the 11-effect post chain, the
  declarative pass graph, Hi-Z occlusion, BC5/BC7 import, GUID asset identity and `spark assets --validate`,
  authored animator and particles, `spark report / diagnose --why / map / logs / schema / profile / state-diff /
  replay`, declared frame phases, audio device-loss recovery, UI styles and flex layout, client prediction.

## Open, in order

| ID | Task | Done when |
|---|---|---|
| W3-WORLD | Move the remaining `World` public fields behind owned subsystems (3D physics is done) | No public field bag; ADR 0014 slices closed; scenarios unchanged |
| R5 | Frame snapshot ring and `spark state-diff --restore` (in the working tree) | Restore prints the same canonical state hash; snapshot budget test passes |
| W2-CODES | Every public CLI/MCP error carries a structured `code` field, not just text | `spark-cli/src/util.rs` JSON errors have `code`; a test rejects an uncoded error |
| SYS-06/07 | Environment survives staging and additive loads; `on_destroy` errors surface | One scenario per case |
| W4-DEBUG | Debug views: overdraw, normals, light complexity, culling | Selectable from CLI and editor, golden per view |
| W5-PHYS | Multi-body joint solver; ragdoll and character-controller acceptance scenarios | Scenarios pass in the gate |
| W6-PROFILER | Editor profiler panel fed by the same frame report as the CLI | Panel numbers equal `spark profile --json` |
| R6 | 32 m streaming cells with a background loader and a frame budget | Measured in `spark report` |
| R7 | Seeded level generator plus a completability validator | Validator proves a generated level |
| R8 | GPU cluster builder and GPU cull pass | Indirect draws; `spark bench` shows the win |
| GOLD-01 | Goldens for `physics-rigs`, `cutscene`, `desktop-task-board`, `strategy-navmesh` | In `tools/release-matrix.toml` |

## External blockers

Need hardware or accounts this workstation does not have; details in [AUDIT](AUDIT.md): CI-BILLING, FUZZ-01,
XPLAT-01, MSRV-01, PKG-01, AUDIO-01, AGENT-01, EDITOR-01.
