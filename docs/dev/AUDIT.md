# Open engineering risks

Only unresolved defects and verification gaps belong here. Closed findings live in git and `CHANGELOG.md`; test
counts and command transcripts do not. Severity describes possible user impact, not implementation effort.

## Correctness risks

| ID | Severity | Evidence | Risk | Closure criterion |
|---|---|---|---|---|
| PKG-01 | High | Windows process-kill and recovery tests pass; storage power removal has not been exercised | A package install may be lost or partially visible if the filesystem or device does not honour flush and atomic-rename guarantees during sudden power loss | Run the documented fault-injection plan on Windows, Linux and macOS filesystems; after every cut point the previous or new package set opens, the lock is consistent and no mixed state is observable |
| NET-03 | Medium | Conditioned loopback and Windows UDP tests pass | Replication ordering, reconnect and fairness may differ on Unix socket implementations | Run the ADR 0010 acceptance matrix on Linux and macOS, including loss, reorder, starvation, reconnect, late join and 100 moving objects |
| XPLAT-01 | High | No gate receipt is committed at HEAD. The only report in this checkout is a Windows pass at `22d3a12`, the preserved `dev` tip from before the 1.0 line, not this branch (`target/release-gate/report.json`, untracked); Linux and macOS acceptance is open | Filesystem case rules, renderer backends, audio, input and process handling can fail on Linux or macOS | Full `tools/verify.sh` passes on both platforms, followed by editor, audio and input smoke checks |
| MSRV-01 | Medium | The workspace and `spark-cli` declare Rust 1.89 (`Cargo.toml`) and `spark-editor` declares 1.95 (`crates/spark-editor/Cargo.toml`); neither toolchain has a committed run at HEAD | A dependency or language feature can make the declared minimum versions false | Run the declared toolchains on each platform being accepted |
| SYMLINK-01 | Low | On Unix the packer is asserted not to follow file or directory symlinks; on Windows creating one needs SeCreateSymbolicLinkPrivilege (or Developer Mode). Without it the test asserts the link-free tree instead (regular files collected, no links reported) and records this limit; SPARK_REQUIRE_SYMLINKS=1 demands the full assertions | A packer run on an unprivileged Windows host could follow a link out of the game folder and no automated test on that host would notice | Run the gate on a Windows host with symlink privilege and SPARK_REQUIRE_SYMLINKS=1, or replace the test's links with directory junctions, which need no privilege |
| FUZZ-01 | Medium | Six fuzz targets exist, including network frames; deterministic mutation tests for every target run in the desktop gate. Coverage-guided `cargo fuzz` cannot link on Windows: MSVC and `rust-lld` do not synthesize the sancov section bounds, and the GNU COFF layout (`.SCOV`/`.SCOVP`) is not what the runtime registers, so this is an external blocker on a Linux/macOS/CI host | Parsers, package tails, command JSON and session frames can still panic, hang or allocate without bound on adversarial bytes | Each target runs for at least one hour without a crash on a Linux, macOS or CI host where `cargo fuzz` links; `tools/fuzz.sh` is the acceptance command |

## Product verification gaps

| ID | Severity | Gap | Closure criterion |
|---|---|---|---|
| AGENT-01 | High | All 20 tasks of the [independent protocol](AGENT_BENCHMARK.md) have been played by agents at one revision (`292a154`, one fresh folder and one agent session per task, 40 calls / 30 min each, scored on a copy with the evaluator's own tests): 20 of 20 run by an agent and 0 scored-only (`tools/bench/results/agent-runs.jsonl`: 217 tool calls, 128 agent-minutes). 14 of 20 passed on the first and only attempt, 17 of 20 with three later-corrected fixtures, with no invented API name (`SPK-1102`) in 24 scored runs, and every acceptance still fails on an untouched baseline. Every fixture also has a passing `reference/` (20 of 20), so no task is unachievable by construction. Remaining failures: 4 (the game drags the player along while it stands on the floor near the platform), 11 (the task text never said how a run ends - corrected after the run, so no run covers the corrected text yet), 14 (the explosion covers 1.7 % of the frame against a 2 % threshold; the same run also hit a one-off wgpu `unmap` panic in `spark inspect` that did not reproduce in 3 repeats, so the GPU readback path should be checked for a concurrency defect). Three fixtures (2, 8, 18) demanded behaviour their prompts never stated: corrected, re-baselined and the same unmodified workspaces re-scored (`rescore.jsonl`). Rows 10 and 13 are still scored on a state the game publishes rather than on engine state, row 10 cannot observe a fresh process, and the sample is one agent model on one Windows machine | Run the 20 tasks again at every supported revision and platform against the corrected fixture set, move rows 10 and 13 onto engine state, and keep the records committed so a capability claim can be compared across revisions |
| EDITOR-01 | Medium | The workspace command layer has integration tests for the file, scene and view/project families; interactive panels, gizmos, native dialogs and crash recovery remain lightly automated | Complete the editor acceptance scenario on every desktop platform and keep one integration test per public command family, not per widget action |
| AUDIO-01 | Medium | Routing, streaming and the no-device state are covered by unit and integration tests, and device loss is now simulated instead of heard: `crates/spark-audio/tests/recovery.rs` installs the injected `SilentDevice`, loses it, reopens it as a different device and reads `Audio::mixer_dump()` (status `recovered`, `recoveries` 1, the bus volume and effect the game set, the same playlist index and still playing); real output, spatialisation and restart are still unheard | Run a device loopback/manual acceptance matrix for output, spatialisation, device loss and restart on every desktop platform |
| GOLD-01 | Medium | 11 of 15 examples compare a committed golden; `physics-rigs`, `cutscene`, `desktop-task-board` and `strategy-navmesh` are only checked for load and compile (two also run a scenario), so a renderer regression in them has no picture to fail | Commit a golden per supported backend for the four examples, add each to `tools/release-matrix.toml`, and make the gate compare them |

## Known hard limits

Limits are not defects when they fail explicitly or are documented. Silent quality degradation must become visible in
inspection and profiling before 1.0.

| Limit | Current value | Behaviour |
|---|---:|---|
| Lights drawn | 256, including 8 shadow casters | nearest lights retained and `lights_dropped` counted; expose selection in inspection |
| Objects per draw | one storage instance binding of `max_storage_buffer_binding_size` / 208 B records (about 645,000 at 128 MiB) | a frame that needs more fails explicitly with `SPK-1502` (registration pending) |
| Collision layers | 32 | explicit error |
| Particles per emitter | 20,000 | births skipped after the cap |
| Navigation cells | 1,000,000 | explicit error |
| Image side | 16,384 pixels | explicit error |
| Luau VM memory / callback time | 1 GiB / 5 s | explicit error |
| Values in one `save.set` | 100,000 | explicit error |
| Decoded sound cache | 256 entries; files above 512 KiB stream | cache can be cleared |
| Hierarchy depth in files and commands | 256 | explicit error |
| Live scene snapshot | 20,000 objects, 8 MiB per line | response is truncated and marked |

## Audit procedure

An audit reads one area end to end, reproduces suspected failures with the built engine, and records only confirmed
open risks here. A code fix closes an item when user behaviour works, one regression test proves the original failure,
and the relevant local release gate passes. Platform or hardware verification gaps remain open even when the code is
implemented.
