# Spark status

Spark 1.0.0 is the first stable, AI-first engine line. The first supported release target is Windows desktop.
The [roadmap](ROADMAP.md) defines release scope. The [audit](AUDIT.md) tracks known problems.

## Available today

- **Game runtime.** Luau scripting, one frame loop for windowed and headless workflows, scene
  reload and restart, timers, object events and separate 2D and 3D physics. The frame's phases are data
  (`crates/spark-core/src/phases.rs`): `frame_schedule` declares the order, `World::phases()` reports what ran, and a
  test holds the executed list equal to the declaration for a windowed, a headless, a `check` and a `test` frame
  ([ADR 0014](adr/0014-world-phases.md)). `World` itself is still a public-field bag; the subsystems move behind
  accessors one slice at a time.
- **Authoring.** Text scenes and prefabs, stable document IDs, the desktop editor, undo/redo,
  recovery drafts, asset references and previews. File-based MCP can read and apply commands to
  scenes with a revision check. When Spark writers conflict, the rejected editor edit can be
  recovered without overwriting the newer file.
- **Game systems.** Rendering and shaders, glTF and FBX import, async asset loading and caches,
  navigation, animation, 2D drawing, Tiled maps, UI, audio, localization and persistent game data.
  An asset has one identity: a GUID the engine keeps in `spark.import_cache`, so renaming or moving the
  file keeps a scene loading (a path stays the alias), two references to one asset share one copy, and
  unloading is observable. `spark assets --validate [--json]` reads the files, the registry and the import cache and
  reports each defect (a missing file, a stale or foreign-format cache, an unknown or duplicated GUID, a row whose kind
  is not its extension, a reference to a deleted asset) with a code, the file, the cause and a repair, and `spark build`
  refuses to pack a game that has one unless `--allow-broken`. Some systems are driven by Luau. Editor authoring and
  serialization vary by component.
- **Particles.** An emitter is the object's `particles` component: authored in a scene file as `[node.particles]`,
  saved and reloaded with the scene, undoable through the command layer, and seeded, so the same document makes the
  same particles in every run. `obj:particles()` returns the emitter the object already has, the editor inspector and
  MCP `scene_apply` edit its `particles.*` paths, and the runtime starts a saved emitter before any script runs.
  Simulated on the CPU; a GPU simulation is not implemented.
- **Animation machines.** A state machine is the object's `animator` component: authored in a scene file as
  `[node.animator]` with `initial`, `states` (a clip, or a `blend_space` with one or two axes and its samples),
  `transitions` (`when` conditions, `after`, `fade`), `triggers` and `events` (markers with a payload), saved and
  reloaded with the scene, edited by the inspector and the `animator.*` command paths, and undone exactly. A saved
  machine starts before any script runs, `obj:animate()` still starts one from Luau, and a marker reaches the
  `animation_event` callback with its payload. Layered animation is code-only; the editor has no machine preview yet.
- **Sound.** A mid-session device loss is survivable: when the output device goes away (a headset unplugged, a driver
  reset, the default output switched) the engine detects it, reopens the new default device, re-sends the mixer the game
  configured (bus volumes, effects and pause state) and resumes each playing playlist on the track it was on, so a device
  change is not a track skip; the silence is a bounded gap and the event carries a stable slug. `spark report --json`
  exposes that mixer under its `audio` member (the device, its status, the buses and the live streams), and a host with no
  output device is the coded `unavailable`/`no-device` state, not a panic. The real-device matrix on each desktop
  platform is still open (AUDIO-01).
- **UI menus.** Widgets and retained-view nodes take named styles: `ui.define_style` names `background`, `border`, `text`,
  `text_size`, `pad` and `gap`, `extends` chains styles, and a node uses one by name. A field resolves lowest first: the
  `ui.theme` palette, the `extends` chain (root first), the text colour and size a parent node hands down, then the node's own
  fields; `pad` and `gap` stay per node. An unknown name is the coded error `ui.style.unknown_style`, raised while a tree is
  mounted and naming the styles that do exist. Focus navigation is deterministic and the same on every device: the first
  focusable widget takes the initial focus, a direction picks the nearest widget that way and wraps to the farthest one behind,
  `ui.focus_skip` passes over a widget, and the arrow keys, the d-pad and a left-stick push take the same steps. Rows, columns
  and grids lay out through the flex solver. What is missing: focus history, and a stick repeat rate other than one step per push.
- **Rendering.** Instanced storage draws (5000 objects of one mesh = 1 draw call, measured p50 3.65 ms at
  1080p), up to 256 point/spot lights in a storage buffer, shaded through a clustered 16x9x24 view-space grid built
  into one storage buffer at group 0 binding 10 instead of a per-pixel 256-light loop, with an honest `lights_dropped`
  counter and a three-storage-buffer device gate (a device that grants two is refused with `SPK-1501`), GPU skinning
  with one palette per drawn instance, and a GPU limit profile chosen from the adapter. Cascaded sun shadows,
  PBR/IBL and the full 11-effect post chain ship. The frame's passes are data: a declarative pass graph
  (`crates/spark-render/src/pass_graph.rs`) declares each pass and the images it reads and writes, so adding,
  reordering or disabling a **post** pass is a data change (`Renderer::set_pass_enabled` reaches post effects; a new 3D
  pass still needs a `PassKind` variant and an executor arm in `scene.rs`). With `SPARK_PASS_TIMINGS=1` a debug build
  asserts the executed order against the declaration and lists the per-pass GPU time as `passes` with the render numbers. Frustum
  culling, LOD selection and Hi-Z occlusion culling ship: the previous frame's depth, reduced to a tile pyramid, hides
  an opaque object whose every covered tile is behind a nearer surface. The readback never waits for the GPU: a frame
  whose depth map has not landed yet culls nothing, exactly like the first frame, instead of paying for the GPU's latency.
  `spark inspect --json` and `spark bench --json`
  report what the color pass drew (`instances`) and what occlusion removed (`occluded`). `spark import` bakes block-compressed
  mip chains: BC5 for normal maps (two channels, z rebuilt in the shader, half the bytes of a four-channel codec) and BC3 or,
  with `--bc7`, BC7 for colour; the cache records the codec and a device without BC support loads the uncompressed chain.
- **Agent workflow.** Templates ship version-matched docs, now split into 17 routed pages under `docs/api/`
  with `llms.txt` pointing at the right one. The CLI and MCP expose API lookup, checks, scenarios, inspection,
  screenshots, diagnosis, game export, and the newer `spark logs`, `spark schema` (the machine-readable component,
  event and global contract), `spark state-diff` (what changed between two runs), `spark map` (the scene grouped by
  role, one bounded JSON an agent plans against), `spark profile` (per-system CPU frame time) and `spark report` (one
  headless run as one JSON: the CPU phases, the frame times, the render and physics counters, the resources, the scene
  and the run identity, so one invocation answers what used to take profile, bench and inspect). `spark check` says why a
  run stopped, and MCP serializes writers per game folder. `spark diagnose` explains why an object is
  invisible, still or detached with stable `SPK-` codes and a fix, and `--why --object NAME` answers for one object
  across physics, animation, render and script, naming the `cause` and the next command. Static typing requires
  luau-lsp when requested, reports the analyzer that ran and ships pinned definitions. The generated spawn, body,
  collider and light spec tables are checked against the script parsers, so every documented key must reach a typed
  converter. The [agent benchmark](AGENT_BENCHMARK.md) ran its first four tasks: 50% on the first attempt, 100% after
  the agent's own fixes; every retry was a doc gap, now tracked in `audit/1.0/playtest.md`.
- **Packages and multiplayer.** Checked-in `spark.lock` and `packages/` support offline run and
  build; a path dependency can drift and is refreshed deliberately. Package mutations use a lock and
  recovery journal, and `spark install --recover` finishes an interrupted operation without the
  source. UDP and loopback support replication and reconnect; a player's own object is predicted on
  its client (it moves on the frame of the input), acknowledged by the host and corrected without a
  snap (`net.correction_speed`, `net.snap_distance`, `net.prediction`), which a two-player
  `spark test` scenario proves over a 100 ms link with 5 % loss. Public multiplayer acceptance
  remains open.

## Verification

No [desktop gate](RELEASING.md) receipt is committed. The gate writes its only receipt to
`target/release-gate/report.json` inside the build tree and `target/` is not tracked, so the repository
holds no gate evidence at any commit. The report in this checkout names `22d3a12`, the preserved `dev`
tip from before the 1.0 line and not this branch: it records a completed pass with the locked release CLI
and editor, the artifact environment without Rust on PATH, the installed editor, the exported and run
packed game, the golden comparisons and the MSRV checks. The only quick receipt tied to the 1.0 line
(`target/release-gate/verify-quick.json`, a working-tree run at `1ada2cd`, from before the format and
Clippy fixes) records a failure in format, Clippy and the debug workspace tests. The board's B3 row for
the 1.0 quick gate is still `ready` ([board](PLAN_1_0.md)) and hosted CI cannot start a runner because
the account is billing-locked (`CI-BILLING` there). The desktop gate is unproven at HEAD.

Preview builds refuse `spark update` without downloading or running an installer; install release archives
manually and check the published SHA-256 (it proves integrity, not the publisher). The automated desktop
gate, a separate clean Windows machine, manual input and audio acceptance, and the Linux and macOS desktop
runs all remain open.

GPU skinning and visibility checks exist. Large-world targets and budgets need measured
acceptance. Web and mobile exports are later work.

For implementation details, use the [architecture](ARCHITECTURE.md) and [design decisions](adr/).
