# Spark roadmap

Spark is an AI-first game engine. Its differentiator is not that it reproduces another engine's feature list,
but that an AI agent can build, verify and ship a working game with fewer attempts, fewer tokens and fewer
silent wrong turns. Feature parity with Unreal, Unity and Godot matters because agents need the systems those
engines provide; it is not the finish line.

This document owns priorities. [Status](STATUS.md) owns what works today, [Audit](AUDIT.md) owns open risks and
the [1.0 board](PLAN_1_0.md) owns current task state. Results belong in commit messages, not here.

## Product rules

Every change is judged against these, in order:

1. **Observable behavior.** A feature is done when a game author or an agent can use it and a test proves the
   result. Internal elegance without a user-visible path is not progress.
2. **Determinism.** The same seed, input, viewport and frame count must produce the same state and image.
   Non-determinism is a defect, not a platform detail.
3. **One obvious way.** One scripting language (Luau), one UI system, one input system, one scene format,
   one frame loop. New abstractions need a measured reason and an ADR.
4. **Feedback over documentation.** The engine should explain a mistake at the point of failure with a stable
   code, `file:line`, the cause and the fix. Docs answer "what exists"; diagnostics answer "what is wrong".
5. **Architecture ethics.** `spark-core` owns simulation and knows no GPU, window, sound device or Luau VM.
   Backends implement interfaces; integrations adapt. No dependency cycles and no second copy of a subsystem.

## Baseline at 1.0.0

| Area | What exists | What keeps it from parity |
|---|---|---|
| Core | `World`, reflective components, commands with exact inverses, stable node IDs, text scenes | `World` is a bag of public fields; several subsystems keep side tables keyed by transient `ObjectId` |
| Frame loop | One `run_frame` for windowed, headless, editor, `check` and `test`; fixed steps and interpolation | No frame budget enforcement, no structured per-system timing, no frame capture/replay |
| Render | `wgpu` PBR with image-based lighting and cascaded sun shadows, an 11-effect post chain with a plan and quality profile, storage instancing (one draw per mesh, pipeline and texture set), 2D canvas, GPU skinning, LOD selection and custom WGSL | No pass graph, no clustered lighting, no occlusion or GPU-driven culling |
| Physics | 2D and 3D Rapier, colliders, events, queries | Joints, ragdoll, character controller and CCD are missing or Luau-only |
| Animation | State machine, blending, root motion, IK, CPU skinning | No authorable blend spaces or animation events in scenes; preview is minimal |
| Audio | Kira backend, buses, spatialization | Mixer/effect authoring and device-loss behavior are not first-class |
| Scripting | Sandboxed Luau, modules, object scripts, scenario tests, strict globals | API tables are plain tables; errors are strings with no stable codes; types are hand-written |
| AI tooling | `spark check/test/inspect/screenshot/bench`, MCP, docs lookup, golden images | No one-command diagnosis, no structured state diff, no semantic scene map, no deterministic replay file |
| Editor | Scene/code/project workspace, inspector, gizmos, undo/redo, recovery, live link | No reliable embedded profiler/console, limited prefab and asset workflows |
| Platform | Windows desktop gate; Linux/macOS paths exist but are unverified | Cross-platform acceptance, fuzzing and power-loss durability are external blockers |

## Workstreams

Work IDs are stable. An ID moves to `done` only with its acceptance evidence committed.

### W1. Release truth and repository hygiene

Make the repository look and behave like a product, not a prototype.

| ID | Work | Acceptance |
|---|---|---|
| W1-REPO | Remove stale files, dead scripts, duplicated verification logic and branch-specific CI triggers | `git ls-files` has no orphan artifacts; CI triggers on every protected branch; one verification implementation with thin platform wrappers |
| W1-CI | Make the desktop gate reproducible and cached on Windows, Linux and macOS | A clean checkout passes the same gate on all three runners; artifacts are uploaded on failure too |
| W1-DOCS | One index for humans, one for agents, no duplicated prose | Every doc is reachable from `docs/README.md`; `llms.txt` and `AGENTS.md` agree; drift tests cover generated docs |

### W2. AI-native toolchain (the main differentiator)

An agent should be able to ask the engine what is wrong and get a machine-actionable answer.

| ID | Work | Acceptance |
|---|---|---|
| W2-DIAG | `spark diagnose` and MCP `spark_diagnose`: one call explains why an object is invisible, not moving, not colliding or not scripted | Returns stable codes, the failing system, `file:line`, a minimal fix and the next command to run |
| W2-DIFF | Structured state diff between two runs or two scene revisions | JSON patch with paths, old/new values and a human summary; stable ordering |
| W2-REPLAY | Deterministic replay file (`seed + input + viewport + frames + engine version`) usable by `check/inspect/screenshot` | Replaying a file reproduces state hash and screenshot hash |
| W2-MAP | Semantic scene map: objects, components, visibility, camera relation and script wiring in one compact JSON | Bounded size, stable IDs, documented schema |
| W2-CODES | Replace stringly engine errors with stable `SPK-` codes carried through CLI, MCP and the error screen | Every public error has a code, a cause and a fix; a test rejects uncoded new errors |
| W2-TYPES | Generate `spark.d.luau` from the binding registry instead of hand-maintaining it | Regeneration is byte-stable; option keys and types are checked against parsers |
| W2-ERRORS | Luau-callable `spark.diagnose(object)` and structured runtime error objects | A game can inspect why its own object is idle and print a fix |

### W3. Core architecture hardening

Pay down the structural debt that slows every feature.

| ID | Work | Acceptance |
|---|---|---|
| W3-WORLD | Split `World` into owned subsystems with explicit update phases; no public field bag | Systems expose narrow APIs; a phase diagram and an ADR describe ownership; no behavior change in existing scenarios |
| W3-LIFETIME | Prove handle lifetime rules for every subsystem that stores `ObjectId` | Reentrant callbacks, restart, prefab reload, scene replacement and network authority changes have tests |
| W3-ASSETS | One asset identity model: stable GUID, import cache, unload and compressed target formats | Loading the same asset twice shares GPU memory; unloading is observable; scenes reference GUIDs |
| W3-IMPORT | Move FBX/glTF import out of `spark-core` into an importer crate | Core has no importer dependencies; the importer has a standalone test corpus |
| W3-PROFILE | Per-system CPU/GPU frame timing with JSON export | A frame report names every system, its time and its share; overhead is below the frame budget target |

### W4. Renderer at parity

| ID | Work | Acceptance |
|---|---|---|
| W4-PASS | Declarative render-pass graph with resource lifetimes | Adding a pass is data, not edits in three places; passes can be reordered and disabled |
| W4-BATCH | Indirect draws and a GPU-built draw list; storage instancing already draws one call per mesh, pipeline and texture set | A scene with thousands of objects renders in bounded indirect draws with no per-object CPU submission; measured frame time improves |
| W4-LIGHT | Clustered/tiled lighting over the shipped 256-light storage list | Hundreds of lights render correctly; light debug heatmap exists |
| W4-SHADOW (done) | Cascaded shadow maps with stable fitting and filtering | Committed evidence: `sun_cascades` and `shadow_cascades` in `lighting.rs`/`uniforms.rs`, sphere-fitted and texel-snapped cascades in `cascade_view_proj`, and the cascade tests in `tests.rs` |
| W4-PBR (done) | PBR/IBL: prefiltered environment maps, roughness/metalness | Committed evidence: the CPU irradiance cube, GGX-prefiltered specular cube and split-sum BRDF LUT in `ibl.rs`, consumed by `sky.wgsl` and `surface.wgsl`, with the IBL tests in `ibl.rs` and the render tests |
| W4-POST (done) | Post-processing stack: SSAO, bloom, tonemap, color grading, FXAA/TAA | Committed evidence: the 11 built-ins in `PostFxKind` (`spark-core/src/shader.rs`), the stage plan and quality profile in `post.rs`, and the golden and pipeline tests |
| W4-CULL | Occlusion and GPU-driven culling; frustum culling and LOD selection already ship | Culling statistics are exported; hidden objects cost no draw time |
| W4-DEBUG | Wireframe, bounds, colliders, navmesh, light heatmap, overdraw views | Each debug view is toggleable from the editor and headless screenshot |

W4-SHADOW, W4-PBR and W4-POST moved to done with committed code and tests, named in each row, as the section rule requires.

### W5. Gameplay systems

| ID | Work | Acceptance |
|---|---|---|
| W5-PHYS | Joints, ragdoll, character controller, CCD, shape casts | A ragdoll and a character controller scenario pass in 2D and 3D |
| W5-ANIM | Authorable blend spaces, animation events, layered animation | A locomotion blend tree and an event-driven footstep run from a scene |
| W5-AUDIO | Mixer graph, effects, device-loss recovery, occlusion | A real-device scenario survives device change and exposes a mixer dump |
| W5-NAV | NavMesh authoring, dynamic obstacles, crowd agents | Agents avoid dynamic obstacles and re-plan without frame spikes |
| W5-PARTICLES | Authorable particle systems with GPU simulation option | A particle system survives save/reopen and is reproducible under a seed |
| W5-UI | Flex layout, styles, focus/navigation, gamepad UI input | A menu is usable with keyboard, mouse and gamepad; layout is deterministic |
| W5-NET | Prediction, interpolation, rollback-ready input, authority model | Two clients reconcile under loss/reorder; late join and reconnect pass |
| W5-SAVE | Versioned save migration and atomic writes | Old saves migrate; a power-loss simulation leaves a valid save |
| W5-INPUT | Input actions, remapping, dead zones, multiple devices | One action map drives keyboard, mouse and gamepad without code changes |
| W5-CAMERA | Follow, orbit, shake, transitions, collision | A camera rig is authorable and deterministic |

### W6. Editor and pipeline

| ID | Work | Acceptance |
|---|---|---|
| W6-PREFAB | Nested prefab editing with overrides and revert | Overrides survive save/reload; revert is exact |
| W6-PREVIEW | Asset, material, animation and particle previews | Preview does not require running the game |
| W6-PROFILER | Embedded CPU/GPU profiler and console | The editor shows the same frame report the CLI exports |
| W6-ASSET | Asset browser, import settings, dependency view | Renaming/moving an asset rewrites references safely |
| W6-CRASH | Crash recovery and diagnostics export | A forced crash reopens with a recoverable draft and a report bundle |

### W7. Verification and release

| ID | Work | Acceptance |
|---|---|---|
| W7-CROSS | Linux and macOS gate plus editor/audio/input smoke | Full `tools/verify.sh` passes on native hosts |
| W7-FUZZ | Coverage-guided fuzzing on CI | Every target runs for an hour on a linking host without a crash |
| W7-POWER | Power-loss durability matrix | After every cut point the old or new package/save set opens |
| W7-BENCH | Engine benchmarks with budgets | Frame time, load time, memory and build time have recorded baselines and regression gates |
| W7-AGENT | Independent 20-task agent benchmark | First-attempt success, final success and false-pass rate are recorded |

### Audit intake (the two late 1.0 reports)

`runtime.md` and `systems.md` arrived after the workstream rows above were written. Their findings are the acceptance
detail behind those rows, not a separate plan.

| Report | IDs | Feeds |
|---|---|---|
| `audit/1.0/runtime.md` | RT-01..RT-25 (6 High) | W3-PROFILE, W3-LIFETIME, W5-AUDIO, W5-NET, W7 |
| `audit/1.0/systems.md` | SYS-01..SYS-20 (5 High) | W5-PHYS, W5-ANIM, W5-UI, W5-SAVE |

Next by leverage: RT-01/RT-02/RT-11/RT-18 (one clock and honest frame accounting), RT-09/RT-10/RT-20 (one shutdown
path), SYS-01/SYS-02/SYS-03 (world-space axes, the missing 2D collision callback, named joint limits), SYS-04/SYS-10
(one authoritative layer table). SYS-05 is done: an override on a node that is not a prefab instance is a load error.

## R&D intake (Wave 4+, after W2–W6 parity)

These start only when the workstream they build on is complete, and each one must name the metric it moves.

| ID | Work | First deliverable | Metric |
|---|---|---|---|
| RND-GPU | GPU-driven rendering: meshlet/cluster culling and indirect draws, no per-object CPU submission | Cluster builder + GPU cull pass for the reference scene | 5k objects under 25 draw calls; CPU submit under 1 ms |
| RND-STREAM | Streaming worlds: cell-based scene streaming with budgets and background loading | A 4 km² world that streams in 32 m cells without a hitch over 16 ms | Load latency and frame-time spike budget |
| RND-GEN | Procedural level generation from a seed, with a validator that plays the result | Seeded generator + solver that proves a level is completable | Generated levels pass the validator 100% of runs |
| RND-SEMANTIC | Semantic gameplay debugger: explain why an object did not move, was invisible, or an event did not fire, in one call | `spark diagnose --why` covering physics, animation, render and script state | Agent answers without reading source |
| RND-TIMETRAVEL | Instant diff and rollback: snapshot any frame, diff two states, restore one | Ring of frame snapshots + `spark state-diff --restore` | Restore under 16 ms for the reference scene |
| RND-AUTOFIX | Self-verifying assets and scenes: a generated asset is checked against its contract and repaired or rejected | Import validation with a machine-readable report | Zero invalid assets reach the packer |
| RND-TELEMETRY | Runtime telemetry an agent can read: frame report, counters, dropped work, all in one JSON | Unified `spark report` over profile, render stats and physics | One call replaces manual instrumentation |

## Metrics

Numbers are budgets, not claims. A release candidate must publish measured values.

| Metric | Target | Measured at 1.0.0 |
|---|---|---|
| Frame time, 1080p reference scene | p50 under 8 ms, p99 under 16 ms on the reference GPU | 3.65 ms p50 / 4.62 ms p95, 5000 cubes at 1920x1080 (GTX 1660 SUPER, Vulkan) |
| Draw calls, 5k static objects | Under 100 with automatic batching | **1** (instanced storage buffer; audit baseline 79) |
| Visible lights | 256 clustered lights at 60 fps in the reference scene | 300 lights in, 256 kept: p50 2.59 ms, GPU p50 2.26 ms, 0/108 frames over 60 Hz |
| Headless check of a small game | Under 2 s from a warm build | 148.5 ms mean (5 runs) for `examples/03-physics --frames 60`, 136.3 ms for `examples/01-hello`, warm debug build |
| Edit-to-frame latency | Under 500 ms for a scene value change | not yet measured (needs the editor on a live host) |
| Agent first-attempt success | Above 70% on the 20-task benchmark | 50% on the first 4-task playtest, 100% final; doc fixes in flight (`audit/1.0/playtest.md`) |
| Deterministic replay | Identical state and screenshot hashes across runs | not yet measured (replay format is W2-REPLAY/Q4) |
| Error actionability | 100% of public errors have a code, cause and fix | partial: `spark diagnose` errors carry `SPK-` codes; the registry (Q2) is open |

## Sequencing

1. **Truth first.** Finish W1 and the audit consolidation. No new subsystem starts on a broken gate.
2. **Make agents effective.** W2 ships before broad feature work: better diagnosis compounds on every later
   feature and every agent task.
3. **Debt with leverage.** W3 items that block W4/W5 (asset identity, world ownership, profiling) go first.
4. **Renderer and gameplay in parallel.** W4 and W5 are independent once W3-PROFILE lands.
5. **Editor follows the systems it edits.** W6 tracks W4/W5, not the reverse.
6. **Prove it in the open.** W7 runs continuously; cross-platform and fuzzing close only on real hosts.

## Release lines

| Line | Theme | Exit criteria |
|---|---|---|
| **1.0.x** | Stable AI-first baseline | Version and docs consistent; gate green; blockers recorded; no regressions |
| **1.1** | Agent feedback loop | W2 complete; every public error coded; replay and diagnose usable from CLI and MCP |
| **1.2** | Architecture and renderer | W3-WORLD/ASSETS/PROFILE and W4-PASS/BATCH/LIGHT complete with measured gains |
| **1.3** | Gameplay parity | W5 physics, animation, audio, nav, UI and input acceptance scenarios pass |
| **1.4** | Editor and pipeline | W6 prefab, previews, profiler, asset browser and crash recovery pass |
| **2.0** | Cross-platform, networked, benchmarked | W7-CROSS/FUZZ/POWER/BENCH/AGENT pass on supported platforms, with published evidence |

## Non-goals

- A second scripting language, UI toolkit, renderer abstraction or input system.
- A wholesale ECS rewrite without measured ownership requirements.
- Public marketing comparisons without a reproducible benchmark.
- Web or mobile exports before desktop parity is proven.

## External blockers

These cannot be closed on the current Windows workstation and are tracked in [AUDIT](AUDIT.md):

- Native Linux and macOS hosts for W7-CROSS and W7-FUZZ.
- Controllable power-loss hardware for W7-POWER.
- A real audio device matrix for W5-AUDIO.
- An independent participant for W7-AGENT.
- Interactive desktop acceptance for W6.
