# Developing Spark

This directory contains the durable engineering documentation for the engine. It does not contain session logs,
agent prompts or handoff notes. Git records history; these files describe the current project.

| Start here | Purpose | Update when |
|---|---|---|
| [STATUS.md](STATUS.md) | What works, what is verified, and what is blocked | verified project state changes |
| [ROADMAP.md](ROADMAP.md) | Gates, priorities and acceptance criteria | priorities or criteria change |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crates, data flow, frame order and invariants | the design changes |
| [AUDIT.md](AUDIT.md) | Open defects with evidence and acceptance criteria | a defect is found or closed |
| [AI_EXPERIENCE.md](AI_EXPERIENCE.md) | Observed agent usability, including silent mistakes | an agent trial produces evidence |
| [AGENT_BENCHMARK.md](AGENT_BENCHMARK.md) | Repeatable 20-task benchmark protocol | the protocol or a recorded run changes |
| [POSITIONING.md](POSITIONING.md) | Product goal and explicit non-goals | product direction changes |
| [RELEASING.md](RELEASING.md) | Local verification, packaging, signing and publishing | release process changes |
| [adr/](adr) | Architectural decisions and their reasons | a durable decision is made |

Engine contributors and coding agents start at [AGENTS.md](../../AGENTS.md), then read only the files relevant to
their task. Game-building agents start at [docs/AI_GUIDE.md](../AI_GUIDE.md).

## Source of truth

One fact has one owner:

- Current capability and verification: `STATUS.md`.
- Future work and gate criteria: `ROADMAP.md`.
- Open bugs and risks: `AUDIT.md`.
- User-visible changes: `CHANGELOG.md`.
- Design rationale: an ADR.
- Historical command output, test counts and work sessions: git or local build logs, never these documents.

A completed change moves from the roadmap or audit into status and changelog. Do not copy the same state into several
files.

## Local release gate

GitHub Actions is optional. Run the same release gate locally:

```powershell
pwsh tools/verify.ps1 -Jobs 2
```

```sh
JOBS=2 sh tools/verify.sh
```

Use `-Quick` / `--quick` while iterating. The full gate checks formatting, Clippy, workspace tests, examples, golden
images and the end-to-end distribution flow. Record only platform and outcome in `STATUS.md`; keep raw logs local.
