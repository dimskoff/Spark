# Spark status

Spark 1.0.0 is the first stable, AI-first engine line. The first supported release target is Windows desktop.
The [roadmap](ROADMAP.md) defines release scope. The [audit](AUDIT.md) tracks known problems.

## Available today

- **Game runtime.** Luau scripting, one frame loop for windowed and headless workflows, scene
  reload and restart, timers, object events and separate 2D and 3D physics.
- **Authoring.** Text scenes and prefabs, stable document IDs, the desktop editor, undo/redo,
  recovery drafts, asset references and previews. File-based MCP can read and apply commands to
  scenes with a revision check. When Spark writers conflict, the rejected editor edit can be
  recovered without overwriting the newer file.
- **Game systems.** Rendering and shaders, glTF and FBX import, async asset loading and caches,
  navigation, animation, 2D drawing, Tiled maps, UI, audio, localization and persistent game data.
  Some systems are driven by Luau. Editor authoring and serialization vary by component.
- **Agent workflow.** Templates ship version-matched docs. The CLI and MCP expose API lookup,
  checks, scenarios, inspection, screenshots, diagnosis and game export. `spark diagnose` explains why an
  object is invisible, still or detached with stable `SPK-` codes and a fix. Static typing requires luau-lsp
  when requested, reports the analyzer that ran and ships pinned definitions. The first API areas
  have written contracts that the gate executes. A check, an inspection and a screenshot can share
  a seed, input, frame and viewport, and the MCP server answers other requests while a long tool runs.
  The generated spawn, body, collider and light spec tables are checked against the script parsers, so every
  documented key must reach a typed converter.
  The independent [agent benchmark](AGENT_BENCHMARK.md) has yet to run.
- **Packages and multiplayer.** Checked-in `spark.lock` and `packages/` support offline run and
  build; a path dependency can drift and is refreshed deliberately. Package mutations use a lock and
  recovery journal, and `spark install --recover` finishes an interrupted operation without the
  source. UDP and loopback support replication and reconnect. Public multiplayer acceptance remains open.

## Verification

The full [desktop gate](RELEASING.md) passed on Windows x64, including a locked release build,
installed CLI and editor, a rendered game export, golden comparisons and the Windows MSRV checks.
The installer smoke used an isolated PATH without Rust tools. Preview builds refuse `spark update`
without downloading or running an installer; install release archives manually and check the published
SHA-256 (it proves integrity, not the publisher). A separate clean Windows machine, manual input and
audio acceptance, and the Linux and macOS desktop runs remain open.

GPU skinning and visibility checks exist. Large-world targets and budgets need measured
acceptance. Web and mobile exports are later work.

For implementation details, use the [architecture](ARCHITECTURE.md) and [design decisions](adr/).
