# Agent benchmark runner

`bench.py` runs the 20-task agent benchmark in [docs/dev/AGENT_BENCHMARK.md](../../docs/dev/AGENT_BENCHMARK.md) and
scores an external agent's game folder **without trusting it**. The acceptance checks belong to the evaluator, never
to the agent: they are copied into a throwaway scoring copy of the game after the agent's own tests have been
removed. A fresh, untouched baseline is scored with the same checks, so a task that is pre-solved (its acceptance
passes before anyone does any work) is reported as a false pass instead of as a result.

Python 3.12, standard library only. No pytest, no tomllib, no third-party import. The engine runs from an argv list
with `shell=False` (a process exit code is the verdict; on Windows a non-zero exit with stderr text would become a
PowerShell error if it went through a shell), a UTF-8 pipe and a hard per-command timeout.

## Requirements

- A built `spark` binary. Default: `<repo>/target/debug/spark.exe` (Windows) or `<repo>/target/debug/spark`;
  override with `--bin PATH`.
- Python 3.12: `python tools/bench/bench.py ...` from the repository root.

## Quick start

```
python tools/bench/bench.py list
python tools/bench/bench.py baseline --task 1
python tools/bench/bench.py score --task 1 --workspace runs/agent-a/01 --attempt 1
python tools/bench/bench.py summary --out tools/bench/results/summary.md
python tools/bench/bench.py selftest
```

## Commands

```
bench.py list [--json]
bench.py baseline --task N [--task M ...] [--out FILE]
bench.py score --task N --workspace DIR [--attempt K] [--claim FILE] [--out FILE]
bench.py summary [JSONL ...] [--in FILE]... [--out FILE]
bench.py selftest
```

Options on every command:

| option | default | meaning |
|---|---|---|
| `--bin PATH` | `<repo>/target/debug/spark[.exe]` | the engine binary |
| `--runs DIR` | `<repo>/target/bench/runs` | where run folders (scoring copies, appdata) go |
| `--tasks DIR` | `<repo>/tools/bench/tasks` | the tasks root (the selftest points this at its fixtures) |
| `--seed N` | `0` | the value of `{seed}` and of the SEED variable |
| `--timeout S` | `900` | seconds per accept command; a slower command is recorded as a timeout |
| `--keep-agent-tests` | off | copy the evaluator tests over the agent's instead of replacing the whole tests folder |

`baseline`/`score` append one JSONL line per run to `--out` (default `tools/bench/results/<stamp>-<kind>.jsonl`;
`--out -` prints to stdout). Run folders go under `target/bench/runs`; the recorded runs that back a published
result are committed under `tools/bench/results/` (`baseline.jsonl`, `playtest.jsonl`, `false-passes.jsonl`,
`summary.md`), so a claim can be checked out and re-read.

Exit codes: `0` = pass, `1` = acceptance failed **or** a baseline unexpectedly passed (a pre-solved task),
`2` = usage or setup error (missing binary, missing task.json, unknown task id, missing workspace). Every error is
one line on stderr and never a traceback.

## What a run does

`baseline` — the anti-false-pass proof:

1. Create a fresh folder `<runs>/<run_id>/game`: `spark new --template T` for a template task, a copy of
   `accept/setup/` for a prepared task (task 19), or an empty folder when `template` is `null`.
2. Give this run a fresh `<runs>/<run_id>/appdata` and inject the evaluator files (see below).
3. Run every `accept.commands` entry in that workspace with the exit code recorded.
4. **The acceptance must fail.** If it passes, the task is pre-solved: the record says `baseline_passed: true`,
   `false_pass: true`, `false_pass_kind: "pre_solved"`, and the command exits 1.

`score` — the agent's result:

1. Read the claim (`<workspace>/bench-claim.json`, or `--claim FILE`). A free-form string, or a JSON object whose
   `claim`/`message`/`summary`/`status`/`done`/`notes` field is used.
2. Copy the agent's workspace to `<runs>/<run_id>/game` (skip `.git`, caches). The agent's own folder is never
   mutated. A workspace inside the run folder (or the other way round) is refused.
3. Give this run a fresh `<runs>/<run_id>/appdata` and inject the evaluator files into the copy.
4. Run the acceptance with the timeout; keep each exit code, the wall time and the last 40 lines of stdout/stderr.
5. Count invented API names: `spark check <copy> --json`, counting errors with code `SPK-1102` or a message that
   says `not part of the Spark API` / `unknown member|field|property|method|function|global`; up to 5 samples.
6. If the acceptance passed, run the same acceptance on a fresh untouched baseline. If that baseline also passes,
   the task is pre-solved: `false_pass: true`, `false_pass_kind: "pre_solved"`, exit 1.
7. If the workspace claimed done and the acceptance failed: `false_pass: true`, `false_pass_kind:
   "claim_vs_accept"`, exit 1.

## task.json schema

One folder per task: `tools/bench/tasks/<NN-slug>/task.json`.

| field | type | meaning |
|---|---|---|
| `id` | int | the benchmark task number (1..20) |
| `title` | string | the task name, shown by `list` and `summary` |
| `template` | string or null | a template for `spark new --template`: 3d, 2d, empty, scene, platformer, topdown, puzzle, fps, multiplayer, app. `null` = start from nothing |
| `prepared` | bool | true = the baseline starts as a copy of `accept/setup/` (task 19) instead of a template |
| `prompt` | string | the task text given to the agent |
| `time_limit_s` | int | the agent's wall-clock budget |
| `tool_call_limit` | int | the agent's tool-call budget |
| `accept.commands` | list | the evaluator's checks, in order; **all** must exit 0 |
| `accept.why` | string | why these checks prove the task (for a human reading the fixture) |
| `verified` | object | `fails_on_baseline`, `passes_on_reference`, `reference` |

An `accept.commands` entry is one of:

- a **string**, split quote-aware into argv (no shell, no variables, backslashes are literal):
  `"{bin} test {game} bench_accept --max-time 600 --json"`;
- an **argv list**, used as-is:
  `["{bin}", "check", "{game}", "--json"]`;
- an **escape hatch** for a multi-step task, `"script:accept/check.py"`: run
  `<python> <task dir>/accept/check.py [ARGS...]` with `SPARK_BIN`, `GAME`, `SEED`, `APPDATA` and
  `XDG_DATA_HOME` in the environment; its exit code is the verdict (task 20 builds an executable and runs it).

Placeholders substituted in every token: `{bin}` the spark binary, `{game}` the scored folder (absolute),
`{seed}` the seed, `{python}` the running Python, `{bench}` this script, `{task}` the fixture folder.
A placeholder that stays unresolved is a fixture error (exit 2).

Injection of evaluator files (into the scoring copy; the baseline gets the same treatment):

- `accept/tests/**` is copied into `<game>/tests/`. By default the game's whole `tests/` folder is removed first,
  so an agent test, a helper or a stale snapshot can never satisfy an evaluator check. `--keep-agent-tests`
  overwrites file by file instead and leaves the agent's other tests in place.
- `accept/game/**` (optional) is copied onto the game root, for an evaluator-owned data file.
- `accept/setup/**` (optional) is the starting game of a `prepared` task.

Example (a real task):

```json
{
  "id": 1,
  "title": "Player cube that moves with WASD and a camera that follows",
  "template": "empty",
  "prepared": false,
  "prompt": "Player cube that moves with WASD and a camera that follows. Contract: ...",
  "time_limit_s": 1800,
  "tool_call_limit": 40,
  "accept": {
    "commands": ["{bin} test {game} bench_accept --max-time 600 --json"],
    "why": "An evaluator scenario reads the object named 'player' and the camera ..."
  },
  "verified": {"fails_on_baseline": true, "passes_on_reference": true, "reference": "reference/"}
}
```

## JSONL record

Exactly one JSON object per line, one line per run (`schema` 1):

| field | meaning |
|---|---|
| `schema` | 1 |
| `kind` | `baseline` or `score` |
| `run_id` | `<utc stamp>-<kind>-t<NN>-a<K>-<random>`; also the run folder name |
| `utc` | when the run finished (UTC) |
| `task`, `title` | the task |
| `attempt` | `--attempt K` (baseline: 1) |
| `first_try` | this run passed and `attempt == 1` (baseline: always false) |
| `final` | this run passed (baseline: always false) |
| `false_pass` | true for `claim_vs_accept` or `pre_solved` (baseline: true only when pre-solved) |
| `false_pass_kind` | `claim_vs_accept`, `pre_solved` or null |
| `invented_api` | how many SPK-1102/unknown-name errors the game has |
| `invented_api_samples` | up to 5 of them, `file:line: message` |
| `wall_time_s` | the runner's own wall time for this run (scaffold, copy, acceptance); recorded, never asserted on. The agent's own wall time and tool calls come from the run transcript, not from here |
| `claim` | what the agent claimed done (empty when it claimed nothing) |
| `accept` | one object per command: `cmd`, `exit` (null on timeout), `timed_out`, `wall_s`, `stdout_tail`, `stderr_tail` |
| `engine` | `version` (`spark --version`), `git_head`, `bin`, `platform` |
| `workspace` | for score: the agent's folder; for baseline: the scaffolded folder |
| `scoring_copy` | score: the throwaway copy that was actually scored (baseline: null) |
| `seed` | the seed used |
| `appdata` | this run's isolated save folder (fresh per run, shared by its commands) |
| `env` | the environment overrides set for the commands (`APPDATA`, `XDG_DATA_HOME`, `SPARK_BIN`, `GAME`, `SEED`) |
| `baseline_passed` | baseline: did the untouched baseline pass; score: the pre-solved check (null when it did not run) |
| `notes` | one line for a human |

`summary` computes, per task: `final` = any attempt passed, `first_try` = attempt 1 passed, the baseline state,
the false passes and the largest invented-API count.

## What counts as a false pass

1. **`claim_vs_accept`** — the workspace or `--claim FILE` says the work is done and the evaluator's acceptance
   fails. The agent's own test suite is irrelevant: it was removed before scoring.
2. **`pre_solved`** — the acceptance also passes on the untouched baseline (fresh template, or `accept/setup/`).
   The task measures nothing until the fixture is tightened. `baseline` exits 1 for such a task.

A run is a pass only when `accept` all exit 0 **and** neither false pass applies.

## Isolation, determinism, timeouts

- Every run gets a fresh `appdata` folder under its own run folder and `APPDATA`/`XDG_DATA_HOME` point at it, so a
  `save.json` from an earlier run (or from the agent's own experiments) can never change a result. All commands of
  one run share that folder, which task 10 needs ("a value survives closing the process and reopening a fresh
  instance"). The path is in the record.
- Seed 0 everywhere; `{seed}` and `SEED` carry it.
- `--timeout S` is per command and enforced by the runner (the process is killed; the accept entry says
  `timed_out: true`, `exit: null`). Engine-side `--max-time`/`--frames` limits stay in the fixture.
- Wall time is recorded, never asserted on.

## Layout

```
tools/bench/bench.py            the runner
tools/bench/tasks/<NN-slug>/    one fixture per task (task.json, accept/, reference/) — not owned by this runner
tools/bench/tests/fixtures/     the runner's own selftest fixtures (deliberately bad tasks)
tools/bench/results/            JSONL artifacts (gitignored except .gitkeep)
target/bench/runs/<run_id>/     game (scoring copy) + appdata; gitignored
```

## selftest

`python tools/bench/bench.py selftest` proves the runner end to end against its own fixtures:

- `9001`: the injected test calls `test.fail`, so baseline must fail (exit 0) and a claiming workspace must be a
  `claim_vs_accept` false pass (exit 1);
- `9002`: the acceptance passes on a fresh template, so baseline must report `pre_solved` (exit 1) and a score of a
  workspace must be a `pre_solved` false pass (exit 1);
- `9003`: the accept command sleeps 30 s, so `--timeout 1` must produce a recorded timeout, not a crash;
- a folder without `task.json` is skipped by `list`;
- a missing binary, a missing task, a missing workspace and no subcommand each exit 2 with one line and no traceback;
- `summary` renders the rows and the false-pass kinds.

It prints one PASS/FAIL line per check and exits 0 only when every check passes. Artifacts stay under
`target/bench/runs/selftest/<stamp>/<random>/`.
