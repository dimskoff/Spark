# Spark 1.0 modernization board

Live task state for the 1.0 line. [Roadmap](ROADMAP.md) owns priorities and acceptance criteria; this file
owns who is doing what now. Update this board when a task changes state, not when a session ends.

## Definition of done

A task is `done` only when all four hold:

1. The user-visible behavior exists (Luau API, CLI/MCP output, editor action or file format).
2. A test proves it and fails without the change.
3. The docs that describe it are updated in the same change (`SPARK_API.md`, `spark.d.luau`, `AI_GUIDE.md`
   or the relevant dev doc).
4. The relevant gate passed: `-Quick` while iterating, the full desktop gate at a release candidate.

`blocked-external` means the remaining work needs hardware, a host or a person that this workstation does
not have. Record the exact missing resource in [AUDIT](AUDIT.md), not here.

## Agent hierarchy

| Level | Agent | Owns | Output |
|---|---|---|---|
| L0 | Director | Branch, scope, release truth, merge decisions | Commits, this board |
| L1 | `arch-lead` | Crate graph, core ownership, ADRs, roadmap | Architecture decisions, review |
| L1 | `ai-dx-lead` | Luau API, CLI/MCP, agent docs, benchmark | Agent-facing contracts |
| L2 | `render-lead` | Renderer, shaders, performance budgets | W4 results |
| L2 | `systems-lead` | Physics, animation, audio, nav, UI, net | W5 results |
| L2 | `editor-lead` | Editor, pipeline, importers | W6 results |
| L3 | `eng-render` | Render and shader implementation | Code + tests |
| L3 | `eng-systems` | Gameplay implementation and bindings | Code + tests |
| L3 | `eng-ai-mcp` | Diagnosis, replay, diff, semantic map | Code + tests |
| L3 | `eng-docs-clean` | Docs, templates, repo hygiene | Docs + cleanup |
| L3 | `qa-agent` | Serial cargo builds, tests, CI, agent playtests | Evidence |

Only `qa-agent` runs cargo. Everyone else reads, writes and reviews; builds are requested through the queue
below and run serially with `CARGO_INCREMENTAL=0` and `-j 4`.

## Current phase

**Phase 2 — Wave 2: the AI-native toolchain.** The Wave 1 foundation is committed; see the evidence column.

| Department | Wave 1 IDs | Evidence | State |
|---|---|---|---|
| Security & Infra | PLAT-01, PLAT-02, PLAT-03 | `25c4ec3` | done |
| AI-DX | DOC-01..DOC-04 | `60ea5a8` | done |
| Render | RD-02, RD-07 | `cc8d823`, `151d272` | done |
| Editor | ED-01..ED-04 | `f457e7f` | done |
| Systems | SYS-01, SYS-02, SYS-03, SYS-05 | `0d3399a`, `17cce6a`, `e5d7d0c`, `7b30b20` | done |
| AI-DX tooling | TOOL-04, TOOL-06, TOOL-08 | `59e4b1f`, `842384d` | done |
| Architecture | `runtime.md`, `systems.md` | `c3954f7` | done |

The Wave 2 toolchain ships. Evidence: RD-01/03/04/05 `206cf4e` (5000 identical objects = 1 draw call, 256 lights in a
storage buffer with `lights_dropped`); SYS-04/10 `ff609d7`; `spark logs`/`schema`/`state-diff`/`profile` and
per-system frame timing `6b5824c`; `spark map` and MCP `spark_map` `eb2ffd8`; API page split `4bbfeb8`; starter test
rename `01660b3`. That evidence does not close the board below: the `ready` and `running` rows are the remaining W2,
W3, W4, W5 and W6 work, and each one moves only against the definition of done above.

**Phase 3 — Wave 3: the technology jump.** Six departments run in parallel on disjoint files: one clock and one
shutdown path (RT-01/02/11/18, RT-09/10/20), PBR + IBL (RD-10), the post chain GTAO/Bloom/Velocity-TAA/ACES
(RD-20..23), joints/ragdoll/character/CCD (W5-PHYS), the editor profiler panel (W6-PROFILER), and the playtest doc
fixes. The AI playtest scored **2/4 tasks on the first authored attempt (50%), 4/4 after its own fixes**; every
retry was a doc-level gap, and the findings are the doc department's input. Baseline frame numbers are recorded by
`spark run --bench --json`.

Measured after the instancing change (`spark bench` on a generated 5000-cube scene, 1280x720, GTX 1660 SUPER
Vulkan, 120 frames, first 12 skipped): **1 draw call**, frame p50 2.86 ms / p95 4.12 ms, GPU p50 1.14 ms, update p50
0.17 ms, 0/108 frames over the 60 Hz budget. The audit baseline for the same scene was 79 draws (64-object window).
This is the W4-BATCH target (5000 objects under 100 calls) met with margin.

Reference table from the same machine (120 frames, first 12 skipped, `spark bench --json`):

| Scene | Objects | Draw calls | Frame p50 / p95 | GPU p50 | Over 60 Hz |
|---|---:|---:|---|---:|---:|
| 5000 instanced cubes | 5000 | **1** | 2.86 / 4.12 ms | 1.14 ms | 0/108 |
| 5000 instanced cubes, 1920x1080 | 5000 | 1 | 3.65 / 4.62 ms | 1.67 ms | 0/108 |
| 300 point lights on a floor (256 kept) | 301 | 1 | 2.59 / 3.47 ms | 2.26 ms | 0/108 |
| `examples/08-scenes` | 8 | 4 | 0.55 / 0.81 ms | 0.33 ms | 0/108 |
| `examples/physics-rigs` | 12 | 7 | 0.79 / 1.25 ms | 0.39 ms | 1/108 |
| `examples/cutscene` | 5 | 4 | 0.61 / 0.97 ms | 0.35 ms | 0/108 |

Headless `spark check` on this machine (warm debug build, 60 frames): `examples/03-physics` mean **148.5 ms** over 5
runs (174 / 136 / 155 / 137 / 140), `examples/01-hello` **136.3 ms**. The roadmap budget is 2 s.

Wave 1 evidence is kept below.

| ID | Task | State | Evidence |
|---|---|---|---|
| P0-1 | Create `dev-1` and preserve `dev` at `22d3a12` | done | `git branch -a`; `git diff dev` only the 1.0 commits |
| P0-2 | Squash 1–2 file commits from the last six hours | done | history rebuilt, `76a0394` tree matches `22d3a12` |
| P0-3 | Move the workspace to 1.0.0 | done | `Cargo.toml`, templates, docs, `llms.txt` |
| P0-4 | Record FUZZ-01 as an external blocker | done | `docs/dev/AUDIT.md` |
| P0-5 | Full crate and repo audit | done | `docs/dev/audit/1.0/*.md` |
| P0-6 | Rewrite roadmap and create this board | done | this file, `ROADMAP.md` |
| P0-7 | Fix repository hygiene and CI findings | done | `16d0f79` |
| P0-8 | Quick gate on the consolidated audit commit | not run | no artifact; the only quick receipt on the line is `target/release-gate/verify-quick.json`, a failed working-tree run at `1ada2cd` from before the format and Clippy fixes |

## Queue

Ordered by leverage. A worker takes the first item whose state is `ready`.

| ID | Workstream | Task | State | Owner |
|---|---|---|---|---|
| Q0 | W1-DX | `spark build` validates the game before packaging (TOOL-04) | done | eng-ai-mcp |
| Q0b | W1-DX | `spark check` reports why the run stopped (TOOL-06) | done | eng-ai-mcp |
| Q1 | W1-REPO | Remove dead files, duplicated verify logic, branch-specific CI triggers | ready | eng-docs-clean |
| Q2 | W2-CODES | Define `SPK-` error code registry and route public errors through it | ready | eng-ai-mcp |
| Q3 | W2-DIAG | `spark diagnose` + MCP `spark_diagnose` | done | eng-ai-mcp |
| Q4 | W2-REPLAY | Replay file format and `--replay` on check/inspect/screenshot | done (`crates/spark-cli/src/replay.rs`, `635d0d0`) | eng-ai-mcp |
| Q5 | W2-DIFF | Structured run/scene diff | done (`crates/spark-cli/src/state_diff.rs`) | eng-ai-mcp |
| Q6 | W2-MAP | Semantic scene map JSON | done (superseded by Q27) | eng-ai-mcp |
| Q7 | W3-PROFILE | Per-system CPU frame report with JSON export | done | eng-render |
| Q8 | W4-PASS | Declarative pass graph | ready | eng-render |
| Q9 | W4-BATCH | Instancing and batching past the 64-object window | done | eng-render |
| Q10 | W5-PHYS | Joints, ragdoll, character controller, CCD | running | eng-systems |
| Q11 | W6-PROFILER | Editor profile panel fed by the same frame report | running | editor-lead |
| Q12 | W7-BENCH | Record baseline frame/load/memory numbers | running | qa-agent |
| Q13 | W3-CLOCK | One clock: real / simulation / fixed time, honest frame accounting (RT-01, RT-02, RT-11, RT-18) | running | eng-systems |
| Q14 | W5-PHYS | World-space axes, 2D `on_collision`, named joint limits (SYS-01, SYS-02, SYS-03) | done | eng-systems |
| Q15 | W5-SCENE | Reject non-instance `[node.overrides]` instead of silently dropping them (SYS-05) | done | eng-systems |
| Q16 | W5-PHYS | Layer budget lives in core and rejects a 33rd name from every path (SYS-04, SYS-10) | done | eng-systems |
| Q17 | W3-EXIT | One shutdown path for window close, errors, headless runs (RT-09, RT-10, RT-20) | running | eng-systems |
| Q18 | W5-SCENE | Environment survives staging and additive loads; `on_destroy` errors surface (SYS-06, SYS-07) | ready | eng-systems |
| Q19 | W4-BATCH | Instance buffer: one draw per batch, 5000 objects under 100 calls (RD-01, RD-05) | done | eng-render |
| Q20 | W4-LIGHT | Lights in a storage buffer with an honest `lights_dropped` (RD-03, RD-04) | done | eng-render |
| Q21 | W2-DOCS | Split the API reference into routed pages (DOC-09, DOC-10, DOC-13, DOC-20) | done (DOC-09, DOC-10) | eng-ai-mcp |
| Q22 | W2-TOOLS | `spark logs`, `spark schema`, `spark state-diff` + MCP (W2) | done | eng-ai-mcp |
| Q23 | W3-PROFILE | Per-system CPU frame report with JSON export | done | eng-render |
| Q24 | W7-AGENT | AI playtest of the 20-task benchmark on the current binary | running | qa-agent |
| Q25 | W4-PBR | Metallic-roughness BRDF and IBL from the scene sky (RD-10) | running | eng-render |
| Q26 | W4-POST | GTAO, bloom, velocity-TAA, ACES tone mapping as ordered passes (RD-20..RD-23) | running | eng-render |
| Q27 | W2-MAP | Semantic scene map JSON + MCP `spark_map` (Q6) | done (`eb2ffd8`) | eng-ai-mcp |
| Q28 | W1-REPO | One owner per proof; dead tools removed; CI triggers cleaned (Q1) | running | eng-docs-clean |
| Q29 | W4-CULL | Hi-Z occlusion culling and a depth prepass (RD-06) | ready | eng-render |
| Q30 | W4-DEBUG | Debug views: overdraw, normals, light complexity, culling (W4-DEBUG) | ready | eng-render |
| Q31 | W4-TEX | BC5/BC7 compressed textures through the importer (RD-29) | ready | eng-render |
| Q32 | W4-PASS | Declarative pass graph that orders everything above (Q8) | ready | eng-render |
| Q33 | W5-SCENE | `SYS-06` additive load skips the ignored environment; `on_destroy` failures surface (Q18) | ready | eng-systems |
| Q34 | W3-ASSETS | GUID asset identity (ADR 0013) so a rename cannot break a scene | running | eng-systems |
| Q35 | W3-WORLD | World ownership: subsystems with explicit update phases instead of one public-field bag | ready | arch-lead |
| Q36 | W2-DOCS | Commit `docs/MCP.md` (DOC-13) and `docs/PITFALLS.md` (DOC-20) so Q21 can close | ready | eng-docs-clean |

Q2 (W2-CODES) stays `ready`: `SPK-1403` closes the `spark map` gap and the drift test covers `map_cmd.rs` now, but a
generic CLI failure still carries its code only inside the message text (`crates/spark-cli/src/util.rs` builds
`{"error": "<string>"}` with no structured `code` field), so "every public error has a code" is not true yet.

Q21 ships DOC-09 and DOC-10. Its DOC-13 (`docs/MCP.md`) and DOC-20 (`docs/PITFALLS.md`) pages are delivered in the
working tree and are not committed, so the row does not close them yet.

### Wave 4 queue

Rows are in dependency order: a row starts only when every row it depends on is `done`. Its first deliverable and
its acceptance test are in the [roadmap](ROADMAP.md#wave-4-rd-plan) and its slice is in [RND](RND.md). Two ADRs are
the decisions these rows build on: [0012](adr/0012-clustered-lighting.md) raises the device gate to three storage
buffers for clustered lighting, [0013](adr/0013-asset-identity.md) makes the GUID the asset identity with the path as
its alias.

| ID | Workstream | Task | State | Depends on | Owner |
|---|---|---|---|---|---|
| R1 | RND-TELEMETRY | `spark report --json` and MCP `spark_report` over profile, render stats and physics | ready | W3-PROFILE (Q23 done), W4-BATCH (Q19 done) | eng-ai-mcp |
| R2 | RND-SEMANTIC | `spark diagnose --why` over physics, animation, render and script state | blocked | R1, W2-DIAG (Q3 done), W3-CLOCK (Q13) | eng-ai-mcp |
| R3 | W4-LIGHT | Clustered lighting: the gate rises to three storage buffers, the cluster block goes to group 0 binding 10 | blocked | W4-PASS (Q32), ADR 0012 accepted | eng-render |
| R4 | RND-AUTOFIX | `spark assets --validate --json`; the packer refuses an invalid asset with a code and a repair | blocked | W3-ASSETS, ADR 0013 | editor-lead |
| R5 | RND-TIMETRAVEL | Frame snapshot ring and `spark state-diff --restore` | blocked | W3-WORLD, W2-REPLAY (Q4) | eng-ai-mcp |
| R6 | RND-STREAM | 32 m cells with a background loader and a frame budget | blocked | W3-WORLD, W3-ASSETS, R1 | eng-systems |
| R7 | RND-GEN | Seeded generator plus a validator that proves a level is completable | blocked | W5-NAV, W2-REPLAY (Q4), R4 | eng-systems |
| R8 | RND-GPU | Cluster builder and a GPU cull pass after R3 | blocked | W4-CULL (Q29), R3 | eng-render |

Order between them: R1 before R2, R4 and R6, which read their number from the report; R3 before R8; R4 before R7,
because the generator validator is the same asset and scene contract. W3-WORLD must be `done` before R5 and R6, and
W2-REPLAY (Q4) before R5 and R7.

W3-WORLD and W3-ASSETS have no row on this board yet. W3-ASSETS is the wave task in flight that lands ADR 0013;
W3-WORLD is a roadmap row without a board entry. R4, R5 and R6 stay `blocked` until a director adds those rows and
they reach `done` — not when the code merely looks close. Q2, Q13, Q17 and the other `running` rows keep their
current state; this table is the queue behind them.

## Build queue

Cargo requests are serialized here. Only `qa-agent` executes them.

| Request | Command | State | Result |
|---|---|---|---|
| B1 | `cargo check --workspace --all-targets -j 4` | not run | no artifact for this tree; `f74f5ed` is the last workspace-wide clean build ("make the workspace clean under cargo fmt and clippy -D warnings") |
| B2 | `cargo test --locked --workspace -j 4 -- --show-output` (the gate's debug workspace step) | not run | the earlier `-p spark-project -p spark-devtools -p spark-api` run is no evidence here: it never covered `spark-cli`, `spark-render`, `spark-editor` or `spark-core`, the crates this wave changed |
| B3 | `tools/verify.ps1 -Quick -Jobs 4` | ready | — |

## Audit reports

| Report | Scope | State |
|---|---|---|
| `audit/1.0/core.md` | core, reflect | done |
| `audit/1.0/runtime.md` | app, window, audio | done |
| `audit/1.0/render.md` | renderer | done |
| `audit/1.0/systems.md` | physics, scene, script | running |
| `audit/1.0/tooling.md` | CLI, MCP, devtools | done |
| `audit/1.0/editor.md` | editor | done |
| `audit/1.0/platform.md` | project, api, net, deps | done |
| `audit/1.0/docs.md` | AI and game docs | done |
| `audit/1.0/ci-repo.md` | CI, tools, hygiene | done |
| `audit/1.0/tests.md` | test coverage | done |

## External blockers

| ID | Needs | Impact |
|---|---|---|
| CI-BILLING | The GitHub account behind `dimskoff/Spark` is locked for billing; Actions refuses to start any runner (`"The job was not started because your account is locked due to a billing issue."`, check-run annotation on `a55b52c`), so `matrix` fails in 3 s with zero steps and the desktop gate is skipped. Nothing in the repository can fix this. | Hosted CI, and with it the only cross-platform evidence |
| FUZZ-01 | A Linux/macOS/CI host where `cargo fuzz` links | Coverage-guided fuzz campaigns |
| XPLAT-01 | Native Linux and macOS hosts | Cross-platform gate and editor smoke |
| MSRV-01 | Toolchains on each accepted platform | Minimum Rust version claims |
| PKG-01 | Controllable power-loss hardware | Durability guarantee |
| AUDIO-01 | A real audio device matrix | Mixer and device-loss acceptance |
| AGENT-01 | An independent benchmark participant | Agent performance claims |
| EDITOR-01 | Interactive desktop sessions | Editor acceptance on each platform |

## Rules

- Never open two cargo builds. The 16 GiB machine fails with `os error 1455`.
- Do not rewrite the public Luau API or `game.toml` without a changelog entry and a deprecation.
- Do not add a test in place of a feature. A test that cannot fail proves nothing.
- Keep `dev` untouched; all work lands on `dev-1`.
