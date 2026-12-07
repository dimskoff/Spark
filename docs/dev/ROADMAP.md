# Spark roadmap

Spark's first supported release target is Windows desktop. A developer and an agent should be able
to create a small project, change it in code and the existing editor, verify the behavior and export
a playable build. Small projects and scenarios provide acceptance evidence for the engine. The
first game developed by the maintainer will provide feedback for the next milestone.

| Order | Milestone | What proves it |
|---|---|---|
| 1 | Reproducible Windows verification | The full desktop gate builds and installs binaries from a clean commit. The installed editor opens a scene, the installed CLI exports a game, and the standalone build runs. |
| 2 | Safe project changes and distribution | Two writers cannot silently overwrite one another. Interrupted installs recover. Preview self-update stays disabled until a trusted update path is accepted. |
| 3 | Reliable agent workflow | An agent can look up an API, reproduce a problem, change a project and verify the resulting state and frame. |
| 4 | Complete the engine's first desktop release scope | Small fixtures cover the supported systems through save, reload, runtime and export. A clean Windows machine passes the installation workflow. |
| Later | Wider platform support, editor UX, larger worlds and ecosystem | Each extension has a tested user workflow and its own acceptance criteria. |

[Status](STATUS.md) records what has passed. [Open issues](AUDIT.md) tracks known problems.
[Release checklist](RELEASING.md) owns the build, platform and publishing procedure.

## 1. Reproducible Windows verification

Use the shared desktop matrix locally and in CI. Verify dependencies, the minimum Rust versions,
locked release binaries, installation, GPU rendering, templates and game exports. Keep the quick
development check separate. Preserve the verification report and archive for each release candidate.

## 2. Safe project changes and distribution

- **Scene writes.** Share an expected-revision transaction between the editor and file-based MCP.
  Lock the read, revision comparison and atomic write together. Report a structured conflict and keep
  the losing edit recoverable. Exercise two writers with the same starting revision and verify the
  surviving bytes, draft recovery, undo/redo, migration and nested prefabs.
- **Updates.** The preview refuses self-update. Before re-enabling it, validate release versions and verify a
  signature against a trusted key before running an installer or replacing files. Pass arguments directly.
  Exercise refusal of tampered and unsigned artifacts, and confirm rollback after a failed replacement.
- **Packages.** Verify checked-in lockfiles, changed local path packages, interruption and recovery
  across process restarts. Explain what can change with a path dependency and how to get a reproducible build.
- **Multiplayer.** Exercise local and LAN fixtures, including loss, reassignment, reconnect and bounded
  load. Measure behavior on every claimed platform. Public internet support has a separate acceptance
  gate for authentication, encryption, replay protection and abuse limits.

## 3. Reliable agent workflow

- **Diagnostics.** Give tool callers stable error codes, source ranges, phase and a fixable cause.
  Distinguish static checks, startup checks and frames actually run. Test zero frames, unexecuted input
  branches, object field typos, aliases and string-key access.
- **API contracts.** Start with scenes, transforms, physics, input and UI. Describe units, coordinate
  spaces, lifetime, defaults and error cases beside the API. Check signatures and option keys against
  the running engine. Ship or pin a usable Luau analyzer and state the boundaries of static checking.
- **Observe a run.** Bind scripted input, inspection and screenshots to the same run, seed, frame and
  viewport. Check a visible result and a gameplay condition in the same small scenario. Expose scene
  diffs, previews and revision conflicts through MCP. Add progress and cancellation where a measured
  long operation blocks the workflow.
- **Agent documentation.** Keep the game entry point short. Use search and topical sections for
  detail. Verify templates install the matching docs, and execute the published examples.
- **Evaluation.** Use small engine fixtures first. Before making a comparative claim about agent
  performance, run the [independent agent benchmark](AGENT_BENCHMARK.md) and report first-attempt
  success, final success and false passes.

## 4. First Windows desktop release

Use focused fixtures and extend existing examples where they cover the same behavior:

| Area | Acceptance scenario |
|---|---|
| Scenes and assets | Open an authored scene, import an asset, rename it, save, reopen and run it. References survive the edit and the export contains the assets it uses. |
| Physics and navigation | A character moves and collides in 2D and 3D. A 3D agent takes a valid path around an obstacle. Check outcomes from runtime state. |
| Animation and effects | An animated or timed action reaches the expected state. Its authorable settings survive save, reopen and undo/redo. |
| UI and input | A scripted keyboard or gamepad action reaches the intended control and changes visible state. Check resize, focus and a rendered frame. Verify native input and dialogs on the target device where supported. |
| Audio and persistence | A representative effect plays on a real device. Game state survives closing and reopening a fresh process. |
| Export | Create a game with the installed CLI, open it in the installed editor, export it and launch the exported build outside the source folder. Repeat on a clean Windows machine without the Rust development toolchain. |

For new authorable features, wire the current inspector, serialization, undo/redo and runtime together.
The maintainer's editor redesign covers layout, interaction and visual polish as a separate project.
The release scope uses focused engine fixtures, with a full game scheduled after the engine milestone.

A first release is ready when the advertised Windows workflows pass on the candidate commit,
the release checklist is satisfied, and the owner approves distribution. Compatibility and migration
instructions cover the supported API and project formats. Draw larger scope from issues observed
while building with the engine.

## After the first release

1. **Portability and toolchains.** Run the same desktop gate on Linux and macOS, then exercise the
   platform-specific editor, input, audio, install and export workflows before claiming support.
   Qualify web, Android and iOS independently with real devices or browsers and packaged examples.
2. **Editor usability.** Use the maintainer's real project to design the next editor layout and
   workflows. Prioritize project navigation, asset editing, animation, profiling and accessibility
   according to the work done most often. Preserve the document and command contracts during the redesign.
3. **Performance and large worlds.** Start with a repeatable stress world and measure frame-time
   percentiles, loading, RAM/VRAM, pass costs, skinning, build times and edit-to-frame latency. Use
   those results to set budgets and sequence zone streaming, visibility and level-of-detail work,
   terrain, vegetation, shadows and lighting. Prove rendering changes with measured prototypes and
   frame comparisons before committing to a broad rewrite.
4. **Networking and ecosystem.** Qualify public transport and platform services on the platforms
   they support. Expand package resolution or registry hosting when real projects need them. Keep
   platform-specific integrations behind explicit interfaces.
5. **Maintenance and compatibility.** Track fuzzing, crash recovery, power-loss durability,
   resource lifetime and performance regressions in the audit. Review compatibility and document
   supported platforms and workflows for every release.

Finishing these milestones completes their defined release scope. Future releases can add scope
based on evidence from projects built with Spark.
