# Open engineering risks

Only unresolved defects and verification gaps belong here. Closed findings live in git and `CHANGELOG.md`; test
counts and command transcripts do not. Severity describes possible user impact, not implementation effort.

## Correctness risks

| ID | Severity | Evidence | Risk | Closure criterion |
|---|---|---|---|---|
| PKG-01 | High | Windows process-kill and recovery tests pass; storage power removal has not been exercised | A package install may be lost or partially visible if the filesystem or device does not honour flush and atomic-rename guarantees during sudden power loss | Run the documented fault-injection plan on Windows, Linux and macOS filesystems; after every cut point the previous or new package set opens, the lock is consistent and no mixed state is observable |
| NET-03 | Medium | Conditioned loopback and Windows UDP tests pass | Replication ordering, reconnect and fairness may differ on Unix socket implementations | Run the ADR 0010 acceptance matrix on Linux and macOS, including loss, reorder, starvation, reconnect, late join and 100 moving objects |
| XPLAT-01 | High | The full local release gate passed on Windows; Linux and macOS acceptance is open | Filesystem case rules, renderer backends, audio, input and process handling can fail on Linux or macOS | Full `tools/verify.sh` passes on both platforms, followed by editor, audio and input smoke checks |
| MSRV-01 | Medium | The repository declares Rust 1.89 for CLI and 1.95 for editor, and both declared minimums passed on Windows | A dependency or language feature can make the declared minimum versions false | Run the declared toolchains on each platform being accepted |
| FUZZ-01 | Medium | Six fuzz targets exist, including network frames; deterministic mutation tests for every target run in the desktop gate. Coverage-guided `cargo fuzz` cannot link on Windows: MSVC and `rust-lld` do not synthesize the sancov section bounds, and the GNU COFF layout (`.SCOV`/`.SCOVP`) is not what the runtime registers, so this is an external blocker on a Linux/macOS/CI host | Parsers, package tails, command JSON and session frames can still panic, hang or allocate without bound on adversarial bytes | Each target runs for at least one hour without a crash on a Linux, macOS or CI host where `cargo fuzz` links; `tools/fuzz.sh` is the acceptance command |

## Product verification gaps

| ID | Severity | Gap | Closure criterion |
|---|---|---|---|
| AGENT-01 | High | The 20-task agent benchmark has never been run | Run the [independent protocol](AGENT_BENCHMARK.md), report the agreed metrics and support claims with recorded results |
| EDITOR-01 | Medium | The workspace command layer has integration tests for the file, scene and view/project families; interactive panels, gizmos, native dialogs and crash recovery remain lightly automated | Complete the editor acceptance scenario on every desktop platform and keep one integration test per public command family, not per widget action |
| AUDIO-01 | Medium | Tests validate routing and streaming logic but do not hear a device | Run a device loopback/manual acceptance matrix for output, spatialisation, device loss and restart on every desktop platform |

## Known hard limits

Limits are not defects when they fail explicitly or are documented. Silent quality degradation must become visible in
inspection and profiling before 1.0.

| Limit | Current value | Behaviour |
|---|---:|---|
| Lights drawn | 64, including 8 shadow casters | nearest lights retained; expose selection in inspection |
| Objects per draw | 64 | additional draws |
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
