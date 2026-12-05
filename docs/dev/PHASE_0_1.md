# Phase 0.1 continuation: engineering gates

Baseline: local overhaul/phase-0-1 at 7c0b8b4, 4 December 2026.
Spark is a pre-alpha engine with 17 crates, Luau, scenes, physics, rendering, tooling, packages and networking.
The objective is reliable autonomous game and application development, not feature parity at any cost.
Breadth is not proof of integration. Existing ROADMAP sections remain the feature inventory; AUDIT owns defects,
STATUS owns verified results and AI_EXPERIENCE owns agent trials.

> Progress and open items per gate: [HANDOFF.md](HANDOFF.md). Gate 1 engine work is done (benchmark specified in AGENT_BENCHMARK.md, not run); Gate 2 is partly done (asset registry, ids, async loading, widgets, text selection) and NOT closed: see the open list in HANDOFF.md.

## Gate 0: correctness and reproducibility

- Resolve all open AUDIT findings, starting with object identity, package transactions and replication.
- Test stale handles across destroy, restart, scene replacement, prefab reload and undo. Persist NodeId, not runtime handles.
- Define frame/lifecycle order: input, initialization, fixed simulation, callbacks, deferred mutations, replication, rendering, cleanup.
- Test callbacks that create/destroy/reparent objects, scene transactions, external conflicts, failed writes and rollback.
- Verify package compatibility, locked content, interrupted installation and concurrent modifications.
- Exercise network deltas with large fields, loss, reordering, starvation, reconnect and late join.
- Run format, clippy, workspace tests, examples, golden images and end-to-end checks; record revision, platform and outcome.
- Restore CI and verify Windows/Linux/macOS, fuzzers and minimum Rust version. Billing and signing are owner prerequisites.

Exit: each known critical defect has a regression test; no unresolved high-severity correctness issues; verification matrix green or explicitly blocks release.

## Gate 1: agent observability and feedback

- Machine-readable API metadata: arguments, units, ranges, runtime/editor/headless availability, lifecycle, errors, examples, version status.
- Static checks for unknown names even in unexecuted branches; structured errors with source, code, actual value and suggestions.
- CLI/MCP read-only inspection of objects, components, hierarchy, transforms, contacts, camera visibility, scripts, UI, resources and performance.
- Deterministic input injection, semantic widget IDs, screenshot assertions, simulated audio and bounded run/step/pause/stop.
- Genre templates: FPS, 2D platformer, top-down, puzzle, multiplayer, desktop application.
- Repeatable 20-task agent benchmark: completion, invented calls, runtime failures, retries, human interventions and time.

Exit: agents build, run, inspect and correct representative projects without guessing invisible state; published API examples are executable.

## Gate 2: resources and application-grade UI

- Stable asset IDs, dependency graph, import metadata, content hashes, cache, reimport and rename tracking.
- Async loading with progress/cancellation, explicit errors, lifetime and memory accounting.
- Import processing: texture compression/mips, mesh tangents/LODs, model/animation data, reproducible exports.
- Retained widgets interoperable with immediate UI: anchors, flex/grid, scroll, themes, reusable styles.
- Tabs, dropdowns, modals, trees, tables, virtual lists and semantic focus navigation.
- Unicode shaping, selection, IME, clipboard, localization, keyboard/gamepad/touch, accessibility.
- Application services: bounded asynchronous jobs, safe networking/storage, dialogs and window management.

Exit: desktop reference app handles resize, localization, long lists, text editing and persistence; 50-model loading benchmark records frame stalls and memory.

The [task board](../../examples/desktop-task-board) and [loading benchmark](../../tools/bench/model_loading.py) cover these
scenarios on Windows. The remaining feature and platform work is tracked in [HANDOFF.md](HANDOFF.md).

## Gate 3: game systems and editor integration

- 2D physics/queries/controller, sprite ordering, pixel camera, atlases, parallax, tile groups/flips/infinite maps.
- 3D physics compound shapes, hierarchy semantics, materials, vehicle/ragdoll building blocks, debug views.
- Navigation mesh, links, areas/costs, crowd avoidance; preserve 2D grid.
- Animation layers/masks, events, blend spaces, retargeting, additive animation, GPU skinning and morph targets.
- Serializable reflective components for audio, particles, joints, animation, nav and render settings.
- Editors for UI, animation, tilemaps, materials, particles and assets; shared undo/redo and live link.
- Runtime debugger, breakpoints, profiler, references search, multi-scene workflow.

Exit: reference platformer, shooter and strategy use engine systems instead of bespoke substitutes.

## Gate 4: rendering and scale

- CPU/GPU pass timings, named hardware and scene baselines.
- GPU instancing, culling, pass graph, skinning, automatic LOD pipeline (manual LOD already exists).
- HDR/environment probes, clustered lights, transparency, shadows, quality presets.
- GPU particles, decals, terrain, water, volumetric fog; evaluate GI after fundamentals.

Exit: 10k-object, 100-character and 256-light benchmarks with frame-time percentiles, memory and visual regression coverage; goals are not claimed results.

## Gate 5: production networking, platforms, ecosystem

- Authenticated encryption and replay protection after dependency approval and protocol ADR.
- Prediction/reconciliation, input replay, lag compensation, authority transfer, rate limits and version negotiation.
- Network stress tests, session recovery, relevance, bandwidth fairness, NAT/relay and web transport.
- Optional platform services (Steam/EOS) behind interface, with owner SDK/terms.
- Reproducible desktop exports and updates, then Web, Android and iOS (platform ADR and signing).
- Package discovery, version ranges, compatibility, reproducibility, migration and deprecation.

Exit: multiplayer reference build works under measured loss/latency; platform export tests pass; no public-network security claim before independent verification.

## Working protocol

Small cohesive changes: reproduce, add regression, implement, format, run targeted tests, run broader checks,
update AUDIT/STATUS/CHANGELOG, commit. Untested features remain in progress. Do not rewrite solely to imitate
other engines. Preserve public API unless an ADR and migration justify a break.

Reference projects: FPS (movement, weapons, animation); platformer (tilemap, 2D physics); strategy
(navigation, many units); racer (vehicle, large environment); multiplayer survival (authority, inventory,
reconnect); desktop productivity app (layout, data, keyboard, persistence). Each needs scenario tests,
visual evidence, performance measurements and an agent trial.


## Acceptance matrix (maintained as work advances)

| Milestone | Required automated evidence | Required manual/visual evidence |
|---|---|---|
| Correctness | stale handles, transactional install, editor conflicts, snapshot identity, network fairness and packet loss | fresh examples and editor round-trip |
| Agent API | generated metadata drift, bad calls in unreachable branches, structured diagnostics | agent benchmark scored without hand editing |
| UI | resize/layout, focus, clipping, selection, IME, semantic click, state persistence | desktop reference application at small and large viewport |
| Asset pipeline | hash stability, dependency invalidation, rename, cancellation, corrupt source, memory reclamation | large import preview and load frame-time trace |
| Physics and navigation | hierarchy transforms, contact order, 2D queries, path links, crowd stress | collision and navigation debug overlays |
| Animation | state transitions, blend weights, masks, events, retarget and skinning parity | character locomotion and root-motion reference |
| Renderer | golden images with named tolerances, pass timings, resource recovery | shadow/transparent/HDR/terrain comparison scenes |
| Networking | loss, reorder, reconnect, late join, ownership, bandwidth, protocol mismatch, fuzz | multi-machine build and public-network security review |
| Platforms | export and launch matrix, asset reproducibility, migration, update | signed builds on target devices |

The project is not release-ready merely because all feature checkboxes are implemented: the acceptance matrix must be
reproducible, and any owner-dependent blocker stays visible. Early work may proceed in parallel with isolated feature
prototypes, but integration gates are evaluated in order. The desired end state is an engine that an agent can inspect,
modify, test, profile and deploy without relying on undocumented implementation details.
