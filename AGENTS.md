# Working on the Spark engine

This file is for anyone (person or agent) changing the engine itself. Making a game with Spark is a different job:
read `docs/AI_GUIDE.md` instead.

## The goal of a change

Ship working behavior. A change is done when the feature works end to end for its user (a game author, an agent
using the CLI/MCP, or a person in the editor), and a test proves it. The test is the evidence, not the goal.

- Build the whole feature, not the smallest slice that turns one checkbox green. A feature that touches the
  core, the Luau binding, the docs and an example is one change.
- Prefer one larger coherent commit over five tiny ones that each leave the feature half-usable.
- Do not stop at "tests pass" if the behavior a user would try is still missing.

## Test budget

- Bug fix: one test that fails before the fix. Extend an existing test file when one covers the area.
- New feature: tests for its public behavior (Luau API, CLI output, file format) plus one scenario that uses it
  the way a game would. Not one test per internal step.
- Do not test trivial getters, formatting, or code already covered by a scenario.
- Before adding a test, look for one you can extend. Fewer, broader tests beat many narrow ones.
- Never write a test instead of the feature.

## Before you commit

```sh
pwsh tools/verify.ps1 -Quick   # Windows; or: sh tools/verify.sh --quick
```

`-Quick` runs exactly: format, Clippy, the gate's own regressions and the debug workspace tests (with the strict
GPU policy). It is the iteration loop, not release evidence.

The full gate refuses a dirty tree, because a report must describe the commit it names. Run it on an exported
snapshot of the commit instead of the shared checkout:

```sh
pwsh tools/verify.ps1 -Snapshot        # Windows; or: sh tools/verify.sh --snapshot
```

That exports HEAD into `target/gate-snapshot/<sha>` and runs the full gate there. It verifies dependencies, minimum
Rust versions, release binaries, examples and strict golden images, the measurement budgets, and the installed user
workflow. It needs a machine with an adapter (a skipped GPU test fails). See [the release
checklist](docs/dev/RELEASING.md) for prerequisites and evidence.

## What to read

| Need | File |
|---|---|
| Code rules (errors, VFS, numbers from Luau) | [CONTRIBUTING.md](CONTRIBUTING.md) |
| How the engine is built | [docs/dev/ARCHITECTURE.md](docs/dev/ARCHITECTURE.md) |
| What works and what does not, right now | [docs/dev/STATUS.md](docs/dev/STATUS.md) |
| What to build next, in order | [docs/dev/ROADMAP.md](docs/dev/ROADMAP.md) |
| Known defects | [docs/dev/AUDIT.md](docs/dev/AUDIT.md) |
| Why things are the way they are | [docs/dev/adr/](docs/dev/adr) |

Read only what your task needs. The Luau API a game sees is in `docs/SPARK_API.md` and `docs/spark.d.luau`;
change both when you change a binding (drift tests will tell you).

## Do not

- Break the public Luau API or `game.toml` without a CHANGELOG entry and a deprecation.
- Add a second scripting language, UI system or input system.
- Put session logs, prompts or test counts into the docs. Results belong in commit messages.
