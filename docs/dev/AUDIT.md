# Open engineering risks

Only unresolved defects and verification gaps belong here. Closed findings live in git and `CHANGELOG.md`; test
counts and command transcripts do not. Severity describes possible user impact, not implementation effort.

## Correctness risks

| ID | Severity | Evidence | Risk | Closure criterion |
|---|---|---|---|---|
| SCN-01 | High | Editor save and file-based MCP read the on-disk revision separately from atomic replacement | Two Spark writers can both accept the same revision and the later write can discard edits | The editor and MCP share a revision transaction; a two-writer test proves the conflict and draft recovery |
| REL-02 | High | The updater runs a downloaded installer before authenticating it against a trusted key | A substituted installer can run on a release user's machine | Preview disables updates until version validation, trusted signature verification and rollback have local acceptance tests |
| AI-01 | High | The audit reproduced property typos, aliases and string-key access missed by static checking; optional type checking needs luau-lsp | An agent can receive a green check for a broken input path | A clean installation has reproducible type checking and reports which analysis ran; tests cover known static cases |
| AI-02 | Medium | A zero-frame check can report success after startup; inspection clamps zero to one frame | Callers can mistake startup success for completed gameplay checks | Report the validation profile and requested and executed frames; cover zero-frame behavior through the CLI |
| AI-03 | Medium | Names and signatures are searchable, while parts of the API lack units, ownership, phase and errors | Agents guess behavior across system boundaries | Check the contracts and executable examples for the first supported API areas |
| AI-04 | Medium | Inspection's camera flag is a bounds check and MCP operations run serially | A bounds check can be mistaken for visible pixels; a long request can delay inspection | Correlate input, inspection and actual renders by run and frame; measure and address long-operation blocking |
| PERF-01 | Medium | Cargo serializes work in a shared build directory; the full gate includes several profiles | Cold verification time and link memory can obscure the bottleneck | Measure cold and warm builds, linking and edit-to-frame latency on named hardware |
| PKG-01 | High | Windows process-kill and recovery tests pass; storage power removal has not been exercised | A package install may be lost or partially visible if the filesystem or device does not honour flush and atomic-rename guarantees during sudden power loss | Run the documented fault-injection plan on Windows, Linux and macOS filesystems; after every cut point the previous or new package set opens, the lock is consistent and no mixed state is observable |
| NET-03 | Medium | Conditioned loopback and Windows UDP tests pass | Replication ordering, reconnect and fairness may differ on Unix socket implementations | Run the ADR 0010 acceptance matrix on Linux and macOS, including loss, reorder, starvation, reconnect, late join and 100 moving objects |
| XPLAT-01 | High | The full local release gate passed on Windows; Linux and macOS acceptance is open | Filesystem case rules, renderer backends, audio, input and process handling can fail on Linux or macOS | Full `tools/verify.sh` passes on both platforms, followed by editor, audio and input smoke checks |
| MSRV-01 | Medium | The repository declares Rust 1.89 for CLI and 1.95 for editor, and both declared minimums passed on Windows | A dependency or language feature can make the declared minimum versions false | Run the declared toolchains on each platform being accepted |
| FUZZ-01 | Medium | Five fuzz targets exist; deterministic mutation tests pass | Parsers, package tails and command JSON can still panic, hang or allocate without bound on adversarial bytes | Each target runs for at least one hour without a crash; add a network-frame target before public multiplayer acceptance |

## Product verification gaps

| ID | Severity | Gap | Closure criterion |
|---|---|---|---|
| AGENT-01 | High | The 20-task agent benchmark has never been run | Run the [independent protocol](AGENT_BENCHMARK.md), report the agreed metrics and support claims with recorded results |
| EDITOR-01 | Medium | Interactive panels, gizmos, native dialogs and crash recovery are lightly automated | Complete the editor acceptance scenario on every desktop platform and add one integration test per public command family, not per widget action |
| AUDIO-01 | Medium | Tests validate routing and streaming logic but do not hear a device | Run a device loopback/manual acceptance matrix for output, spatialisation, device loss and restart on every desktop platform |
| API-01 | Medium | Registry drift checks cover names better than option keys, argument types and semantics | Generate `spark.d.luau` from structured registry metadata and check argument types, option keys, units, ranges and examples |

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
