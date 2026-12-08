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
| Render | `wgpu` PBR with image-based lighting and cascaded sun shadows, clustered lighting over a fixed 16x9x24 view-space grid (one cluster storage buffer at group 0 binding 10, the device gate at three storage buffers), an 11-effect post chain with a plan and quality profile, a declarative pass graph whose passes are data (`crates/spark-render/src/pass_graph.rs` in this wave), storage instancing (one draw per mesh, pipeline and texture set), 2D canvas, GPU skinning, LOD selection, Hi-Z occlusion culling (`crates/spark-render/src/occlusion.rs` in this wave) and custom WGSL | No GPU-driven indirect culling (W4-BATCH) |
| Physics | 2D and 3D Rapier, colliders, events, queries, fixed/ball/hinge/slider/rope/spring joints (`crates/spark-physics/src/lib.rs`), ragdoll from a skinned model's bones (`crates/spark-core/src/physics.rs`), a kinematic character controller, shape casts and CCD | Joints are single-body impulse joints (`insert_impulse_joint`), so a multi-body chain has no solver; the ragdoll and character-controller acceptance scenarios are still open (W5-PHYS) |
| Animation | State machine, blending, root motion, IK, CPU skinning, and an authored machine as the `animator` component (`crates/spark-core/src/anim_graph.rs` in this wave): states with a clip or a 1D/2D blend space, transitions, triggers and event markers with a payload, saved in the scene, undoable and visible in the inspector | Layered animation is code-only (a layer cannot be authored in a scene) and the editor has no animation preview |
| Audio | Kira backend, buses, spatialization | Mixer/effect authoring and device-loss behavior are not first-class |
| Scripting | Sandboxed Luau, modules, object scripts, scenario tests, strict globals | API tables are plain tables; errors are strings with no stable codes; types are hand-written |
| AI tooling | `spark check/test/inspect/screenshot/bench`, `logs`, `schema`, `profile`, `diagnose`, `state-diff`, `map` and `replay record|verify`, MCP, docs lookup, golden images | Errors still reach a caller with their code inside the message text (`crates/spark-cli/src/util.rs`), so "every public error has a code" (W2-CODES, Q2) is unmet |
| Editor | Scene/code/project workspace, inspector, gizmos, undo/redo, recovery, live link | No reliable embedded profiler/console, limited prefab and asset workflows |
| Platform | Windows desktop build and gate scripts; Linux/macOS paths exist but are unverified | The desktop gate has no committed receipt at HEAD ([status](STATUS.md#verification)); cross-platform acceptance, fuzzing and power-loss durability are external blockers |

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
| W3-WORLD | Split `World` into owned subsystems with explicit update phases; no public field bag | Systems expose narrow APIs; a phase diagram and an ADR describe ownership; no behavior change in existing scenarios. First slice: ADR 0014 and `crates/spark-core/src/phases.rs` declare the frame's phases, `run_frame` runs exactly that declaration and a test holds the executed list equal to it for a windowed, a headless, a `check` and a `test` frame; the `World` fields, the accessors and the per-subsystem cleanup move in the slices the ADR lists; slice 2 done: the 3D physics field is crate-private behind `World::physics()` / `physics_mut()` (`crates/spark-core/src/world.rs:79`), its call sites in `spark-script` and `spark-physics` migrated receiver-only, and ADR 0014 records the compile-time proof |
| W3-LIFETIME | Prove handle lifetime rules for every subsystem that stores `ObjectId` | Reentrant callbacks, restart, prefab reload, scene replacement and network authority changes have tests |
| W3-ASSETS (done) | One asset identity model: a stable GUID per asset, the import cache, and unloading | A GUID (`guid:<32 hex>`) names the asset and a path is its alias, so renaming or moving the file cannot break a scene; two references share one handle; unloading is observable. Committed evidence: `AssetGuid` + `GuidStore` + the `spark.import_cache` sidecar in `crates/spark-core/src/assets/guid.rs`, `Assets::load_texture_ref`/`import_stats`/`unload_reference` in `crates/spark-core/src/assets.rs:1291`, the reference wiring in `crates/spark-core/src/doc.rs:453`, the reader checks in `crates/spark-scene/src/read.rs:178`, the scenarios in `crates/spark-scene/tests/guid_refs.rs` and `crates/spark-core/tests/asset_identity.rs`, and the `spark assets` surface in `crates/spark-cli/src/assets_cmd.rs` |
| W3-ASSETS-BC | Compressed and transcoded target formats behind the import cache (the other half of W3-ASSETS) | A target format is written once per asset, keyed by the GUID and the source hash; a packed build loads it without falling back to the source, and `spark import --check` proves it |
| W3-IMPORT | Move FBX/glTF import out of `spark-core` into an importer crate | Core has no importer dependencies; the importer has a standalone test corpus |
| W3-PROFILE | Per-system CPU/GPU frame timing with JSON export | A frame report names every system, its time and its share; overhead is below the frame budget target |

W3-ASSETS moved to done with committed code and tests named in its row; the compressed target formats it also covered are
W3-ASSETS-BC, which is still open.

### W4. Renderer at parity

| ID | Work | Acceptance |
|---|---|---|
| W4-PASS (done) | Declarative render-pass graph with resource lifetimes | Adding, reordering or disabling a post pass is data, not edits in three places; a new 3D pass still needs a `PassKind` variant and an executor arm in `scene.rs`, and `Renderer::set_pass_enabled` reaches post effects today. Committed evidence: the declaration, resource lifetimes and validation in `crates/spark-render/src/pass_graph.rs` with its graph tests `scene_passes_are_declared_in_execution_order`, `a_missing_input_is_refused`, `post_stages_extend_the_graph_in_plan_order`, `insert_after_places_the_pass_at_the_declared_position` and `a_disabled_pass_leaves_no_trace_in_the_graph`; the executed-order, disable and insert tests `executed_pass_order_matches_the_declared_graph`, `disabling_a_post_pass_removes_it_and_its_effect` and `inserting_a_copy_pass_changes_the_executed_order` in `crates/spark-render/src/tests.rs`; the opt-in per-pass timings `pass_count` and `passes` in `FrameStats` (`crates/spark-render/src/stats.rs`), which `spark inspect --json` exports as the render member's `passes` array (`crates/spark/src/app.rs`) |
| W4-BATCH | Indirect draws and a GPU-built draw list; storage instancing already draws one call per mesh, pipeline and texture set | A scene with thousands of objects renders in bounded indirect draws with no per-object CPU submission; measured frame time improves |
| W4-LIGHT (clusters shipped; heatmap open) | Clustered lighting over the shipped 256-light storage list: a fixed 16x9x24 view-space grid (16 x 9 screen tiles x 24 logarithmic depth slices, 3,456 clusters) built on the CPU each frame into one `array<u32>` storage buffer at group 0 binding 10 (header, per-cluster ranges, a fixed 32-index page), and the surface shader walks a cluster's list instead of the 256-light loop; the device gate is three storage buffers and a device that grants two is refused with `SPK-1501` (ADR `adr/0012-clustered-lighting.md`) | Hundreds of lights render correctly, and a light past a cluster's 32 entries is counted in `lights_dropped`; the light debug heatmap (W4-DEBUG) is still open |
| W4-SHADOW (done) | Cascaded shadow maps with stable fitting and filtering | Committed evidence: `sun_cascades` and `shadow_cascades` in `lighting.rs`/`uniforms.rs`, sphere-fitted and texel-snapped cascades in `cascade_view_proj`, and the cascade tests in `tests.rs` |
| W4-PBR (done) | PBR/IBL: prefiltered environment maps, roughness/metalness | Committed evidence: the CPU irradiance cube, GGX-prefiltered specular cube and split-sum BRDF LUT in `ibl.rs`, consumed by `sky.wgsl` and `surface.wgsl`, with the IBL tests in `ibl.rs` and the render tests |
| W4-POST (done) | Post-processing stack: SSAO, bloom, tonemap, color grading, FXAA/TAA | Committed evidence: the 11 built-ins in `PostFxKind` (`spark-core/src/shader.rs`), the stage plan and quality profile in `post.rs`, and the golden and pipeline tests |
| W4-TEX (done) | BC5 for two-channel normal maps and BC7 for colour, selectable at import, with an uncompressed fallback | A normal map imports as BC5 (half the bytes of a four-channel codec, z rebuilt when sampled) and colour as BC3, or BC7 with `--bc7`; the cache names the codec it holds and the report prints it. Committed evidence: `Format`/`compile`/`decode` and the format-keyed header in `crates/spark-core/src/texture_import.rs` (`format_codes_and_chain_lengths_agree`, `bc5_cache_records_its_format_and_keeps_a_unit_normal_chain`, `colour_and_fallback_caches_are_what_the_request_says`), the mode-6 BC7 encoder and its decoder in `crates/spark-core/src/bc7.rs`, the role/flag selection and per-asset report in `crates/spark-cli/src/import_cmd.rs`, the end-to-end `spark import` tests in `crates/spark-cli/tests/import_textures.rs`, the upload plan, the BC5 data-texture path and the fallback report in `crates/spark-render/src/assets.rs` with its GPU tests (`a_bc5_normal_map_lights_like_an_uncompressed_one`, `a_bc7_colour_texture_round_trips`, `a_bc5_chain_falls_back_to_the_uncompressed_pixels`), and z reconstruction in `crates/spark-core/src/shaders/surface.wgsl` (`sample_normal_map`) |
| W4-CULL (occlusion shipped) | Occlusion culling from the previous frame's depth: a tile pyramid of eye distances rejects an opaque object whose every covered tile is behind a nearer surface; frustum culling and LOD selection already ship, GPU-driven indirect draws stay under W4-BATCH | Hidden objects cost no draw time: a covered object leaves the color pass, and `spark inspect --json` / `spark bench --json` export `instances` (records the color pass drew) and `occluded` (objects occlusion rejected, never counted in `culled`) |
| W4-DEBUG | Wireframe, bounds, colliders, navmesh, light heatmap, overdraw views | Each debug view is toggleable from the editor and headless screenshot |

W4-SHADOW, W4-PBR and W4-POST moved to done with committed code and tests, named in each row, as the section rule requires.

### W5. Gameplay systems

| ID | Work | Acceptance |
|---|---|---|
| W5-PHYS | Joints, ragdoll, character controller, CCD, shape casts | A ragdoll and a character controller scenario pass in 2D and 3D. Ragdolls hang on single-body impulse joints today; a solver for multi-body joint chains is the remaining work (no `multibody` in the tree) |
| W5-ANIM (authoring shipped; layered animation open) | Authorable animation: the state machine, its blend spaces and its event markers are the `animator` component (`spark_core::anim_graph::AnimMachine`), written as a `[node.animator]` table with `initial`, `states` (a clip or a `blend_space` with its axes and samples), `transitions`, `triggers` and `events`, saved and reopened with the scene, edited by the inspector and the `animator.*` command paths, undoable with exact inverses, and played by `animation::sync` from the document before any script runs while `obj:animate()` keeps working | A locomotion blend tree and an event-driven footstep run from a scene: `crates/spark-scene/tests/anim.rs` proves the file round-trips byte-identically, `crates/spark-core/tests/commands.rs` proves the exact inverse of a transition and a blend-sample edit, and `crates/spark-script/tests/anim_scene.rs` plays the saved machine and receives the marker payload |
| W5-AUDIO | Mixer graph, effects, device-loss recovery, occlusion | A device change survives with its mixer and its place in the playlist: `crates/spark-audio/tests/recovery.rs` drives the injected `SilentDevice` through a loss and a reopen as a different device on a machine with no speaker and reads `Audio::mixer_dump()` (status `recovered`, the bus volume and effect the game set, the same playlist index), and `spark report --json` exposes the mixer under its `audio` member. Still open: the real-device matrix on every desktop platform (hearing it) |
| W5-NAV | NavMesh authoring, dynamic obstacles, crowd agents | Agents avoid dynamic obstacles and re-plan without frame spikes |
| W5-PARTICLES (authoring shipped; GPU simulation open) | Authorable particle systems: the emitter is the `particles` component (`spark_core::particles::ParticleSpec`), written as a `[node.particles]` table, saved and reopened with the scene, edited by `obj:particles()`, the inspector, the `particles.*` command paths and `scene_apply`, and undoable like any other command | A particle system survives save/reopen and is reproducible under a seed: the component round-trips through the registry-driven scene read/write and the capture/instantiate in `doc.rs`, `particles::sync` starts a saved emitter before any script runs, and the RNG starts from `seed` (splitmix64). GPU simulation is not part of this change: particles are simulated on the CPU today |
| W5-UI (flex layout, named styles and focus navigation shipped) | Flex layout, named styles and themes, focus/navigation with keyboard and gamepad | A menu is usable with keyboard, mouse and gamepad and layout is deterministic; the focus order is documented and identical on arrows and d-pad: `crates/spark-script/tests/contracts.rs` proves named styles resolve exact colours, text sizes and padding at widget level, an unknown style is the coded `ui.style.unknown_style` error naming the allowed set, and an injected d-pad sequence walks a menu, wraps and activates a button exactly like the arrow keys. Not shipped: focus history (back/tab memory) and a stick repeat rate other than one step per push |
| W5-NET | Prediction, interpolation, rollback-ready input, authority model | Two clients reconcile under loss/reorder; late join and reconnect pass |
| W5-NET-PREDICT (done) | Client-side prediction and host reconciliation for a player's own body: the owner moves on the frame of its input, the host acknowledges the newest move it applied, a small disagreement is removed at `net.correction_speed` (no snap) and a refused move snaps back | Committed evidence: `crates/spark-script/tests/prediction.rs` asserts the owner and the host copy in one run over a 100 ms link with 5 % loss and a paused clock, and `crates/spark-cli/src/test.rs` runs the same scenario under `spark test -- players: 2` |
| W5-SAVE | Versioned save migration and atomic writes | Old saves migrate; a power-loss simulation leaves a valid save |
| W5-INPUT | Input actions, remapping, dead zones, multiple devices | One action map drives keyboard, mouse and gamepad without code changes |
| W5-CAMERA | Follow, orbit, shake, transitions, collision | A camera rig is authorable and deterministic |

### W6. Editor and pipeline

| ID | Work | Acceptance |
|---|---|---|
| W6-PREFAB | Nested prefab editing with overrides and revert | Overrides survive save/reload; revert is exact |
| W6-PREVIEW (done) | Asset, material, animation and particle previews | Preview does not require running the game: an image/model/sound asset resolves headlessly (`crates/spark-editor/src/preview/asset.rs`, `inspect`), the material preview rebuilds its scene description from the selected node on every field change (`preview/material.rs`, `resolve` and the panel's `rebuild`), the animation preview's scrub is a deterministic time-to-clip sample (`preview/anim.rs`, `sample_at`) and the particle preview runs the selected emitter in a world of its own, off the game loop (`preview/particles.rs`, `start`, and the seeded `simulate` its test drives). Editor tests: `an_image_reports_its_size_and_format`, `a_model_reports_its_counts`, `a_sound_reports_its_duration` and `a_missing_a_corrupt_and_an_unpreviewable_file_say_why` (preview/asset.rs), `the_preview_rebuilds_when_a_material_field_changes` and `nothing_selected_says_so` (preview/material.rs), `the_scrub_samples_the_clip_at_three_times`, `a_node_without_a_model_says_why` and `a_model_without_clips_says_why` (preview/anim.rs), `the_emitter_is_deterministic_under_its_seed` and `a_node_without_an_emitter_says_why` (preview/particles.rs); the three panels are docked in the editor's right leaf and translated (`workspace/mod.rs`, `locales/en.toml`, `locales/ru.toml`, `the_preview_panels_are_in_the_layout`). |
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

## Wave 4+ R&D plan

A row starts only when the workstream it builds on is committed, and it names the test that proves it and the number
it moves. State lives on the [1.0 board](PLAN_1_0.md); the smallest slice that proves each item, and how to read its
number, are in [RND](RND.md). Two decisions gate the wave: [ADR 0012](adr/0012-clustered-lighting.md) raises the
device gate to three storage buffers for clustered lighting, and [ADR 0013](adr/0013-asset-identity.md) makes the
GUID the asset identity with the path as its alias.

| ID | Work | First deliverable | Acceptance test (fails before the change) | Metric | Depends on | Owner |
|---|---|---|---|---|---|---|
| RND-TELEMETRY | One `spark report --json` and MCP `spark_report` over the per-system frame report, the render stats and the physics counters, which are three unrelated outputs today (`FrameReport::to_json` in `spark-core/src/profile.rs`, `FrameStats` in `spark-render/src/stats.rs`, `World::inspect_json` in `spark-core/src/world.rs`) | The merged document and the tool | `crates/spark-cli/tests/report.rs::one_report_is_a_superset_of_profile_bench_and_inspect` runs the three real commands and compares every key path of their output against one `spark report --json`, so a dropped or renamed field fails | One call replaces manual instrumentation: 3.0 KB for the hello example, 5.1 KB for `examples/03-physics` and 9.6 KB for the showcase playground, because the document carries the scene (measured 2026-12-08), and each row below reads its number from it | W3-PROFILE, W4-BATCH (both done) | ai-dx-lead / eng-ai-mcp |
| RND-SEMANTIC (done) | `spark diagnose --why --object NAME`: physics, animation, render and script verdicts in one JSON, each with a stable code, the state field it read, the value found, the problem and the next command; `cause` names the first system with an error verdict (`null` when the object works) and an unknown name is `SPK-DIAG-UNKNOWN-OBJECT`, never a panic | The four-system analysis in `crates/spark-cli/src/visual/why.rs` (`why`), `why/phys_anim.rs` and `why/render_script.rs`, over the one dump `spark inspect` prints, behind `--why` in `crates/spark-cli/src/visual.rs` and the `why` and `object` arguments of MCP `spark_diagnose` | Committed evidence: `why_blames_physics_when_the_body_is_never_simulated`, `why_blames_animation_when_the_game_is_paused`, `why_blames_render_when_the_material_is_transparent`, `why_blames_script_and_keeps_the_code_line_and_next_command`, `why_says_ok_when_the_object_works`, `why_rejects_an_unknown_object_with_a_code` and `why_codes_are_registered_and_the_report_is_bounded` in `crates/spark-cli/src/visual.rs`, each over a dump with one planted failure per system (zero gravity, a paused game, a transparent material, a failed callback) | 8 of 10 "why" tasks answerable without reading source ([benchmark](AGENT_BENCHMARK.md)); every verdict coded | W2-DIAG (done), RND-TELEMETRY, W3-CLOCK | ai-dx-lead / eng-ai-mcp |
| RND-AUTOFIX (done) | `spark assets --validate [--json]` plus a packer that refuses an invalid asset with a code, a cause and a repair (`--allow-broken` packages anyway) | Validation over the registry rows, the import cache (read as text, so a foreign format is a finding) and the references in scenes and prefabs, in `crates/spark-project/src/assets/validate.rs` | `crates/spark-project/tests/assets_validate.rs::an_invalid_asset_never_reaches_the_packer` plants one defect per class on the corpus `--update` writes (stale cache, missing file, unknown guid, wrong kind, duplicate guid, missing path) and asserts each fires exactly once with its code, file and line while the clean corpus stays silent, and `crates/spark-cli/src/dist.rs::an_invalid_asset_blocks_the_build_unless_overridden` proves the refusal, the exit code and the override; the direct tests of `texture_import` and `model_import` this row also asked for are still missing | Zero invalid assets in a built pack; every defect machine-readable (`SPK-1601`–`SPK-1605`, `SPK-1103`) | W3-ASSETS, ADR 0013 | editor-lead with eng-ai-mcp |
| RND-TIMETRAVEL | Snapshot any frame, diff two states, restore one: a snapshot ring in core and `spark state-diff --restore <snapshot>` | `World::snapshot` / `World::restore` over the simulation state (`World` is `Debug + Default` only today) behind the CLI flag (`spark state-diff` compares two saved reports today) | `crates/spark-core/src/snapshot.rs::a_restored_world_has_the_captured_state_hash` reuses the replay `state_hash`, and `crates/spark-core/src/snapshot.rs::restore_fits_the_frame_budget` pins the time | Restore p50 under 16 ms and one snapshot under 4 MiB for the 5000-instance reference scene | W3-WORLD, W2-REPLAY, W2-DIFF (done) | ai-dx-lead / eng-ai-mcp with eng-systems |
| RND-STREAM | Cell-based scene streaming with a per-frame budget: a 32 m grid over a 4 km² world and a background loader | The cell table and one load in flight while frames keep running, over the level handover that ships today (`take_level_assets` and `keep_for_level` in `spark-core/src/assets.rs`) | `crates/spark-scene/tests/streaming.rs::crossing_a_cell_boundary_costs_no_frame_over_the_budget`: 240 frames walking a diagonal across four cells, no frame over 16.7 ms, loaded set matches the view | Max frame from `spark report`, and per-cell load time off the frame thread | W3-WORLD, W3-ASSETS, RND-TELEMETRY | systems-lead / eng-systems |
| RND-GEN | Seeded procedural levels plus a validator that plays the result and proves it is completable | A generator that writes a `.scene` from a seed and a validator that walks it on the nav grid, in `spark-core` or a new `spark-gen` crate | `crates/spark-gen/tests/generate.rs::every_seed_in_a_thousand_is_completable` and `crates/spark-gen/tests/generate.rs::same_seed_writes_the_same_file` | 1000 of 1000 seeds complete; the same seed gives a byte-identical file; a 64x64 level generates under 200 ms | W2-REPLAY, W5-NAV, RND-AUTOFIX | systems-lead with qa-agent |
| RND-GPU | GPU-driven rendering: meshlet/cluster culling and indirect draws, no per-object CPU submission | Cluster builder and a GPU cull pass for the reference scene | `crates/spark-render/src/tests.rs::clusters_draw_the_reference_scene_in_one_indirect_call` | 5k objects under 25 draw calls (`draw_calls` in `spark bench --json`); CPU submit under 1 ms | W4-CULL, ADR 0012 | render-lead / eng-render |

Order between the rows is dependency, not preference:

1. **W4-PASS** first, because every later render row is data on the pass graph.
2. **W4-LIGHT clusters** after the ADR 0012 gate change, not before it.
3. **RND-TELEMETRY** next, because every row below states its metric through it.
4. **RND-SEMANTIC** on the shipped diagnosis, once the report carries render and physics counters.
5. **RND-AUTOFIX** when W3-ASSETS lands the GUID; the reference corpus is the registry it writes.
6. **RND-TIMETRAVEL** when W3-WORLD owns the simulation state; the state hash is already canonical.
7. **RND-STREAM** with the cell handover and the report in place.
8. **RND-GEN** last: its validator needs nav, deterministic replay and the AUTOFIX contract.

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
7. **R&D follows the parity it sits on.** Wave 4+ rows run in the order above, and each starts only when its
   dependency is committed and its number is measurable.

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
