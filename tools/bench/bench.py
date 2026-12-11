#!/usr/bin/env python3
"""Spark agent-benchmark runner: score an external agent's game folder without trusting it.

The benchmark is specified in docs/dev/AGENT_BENCHMARK.md. This runner implements it:

  * every task is a folder tools/bench/tasks/<NN-slug>/ with a task.json (the fixture author owns it);
  * the evaluator, not the agent, owns the acceptance checks: everything in accept/tests/ is copied
    into the scored game's tests/ (the agent's own tests are removed first), so an agent's test can
    never score the agent;
  * baseline scaffolds the untouched template (or copies accept/setup/) and runs the same acceptance:
    a correct task FAILS there. If it passes, the task is pre-solved and that is reported as a
    false pass instead of a result;
  * score copies the agent's workspace to a throwaway folder first (the agent's folder is never
    mutated), injects the evaluator files, runs the acceptance with a hard per-command timeout and
    records the exit codes, then counts invented API names with `spark check --json`;
  * each run gets a fresh APPDATA/XDG_DATA_HOME so a save file from an earlier run or an earlier
    command can never change a result, while the commands of one run share that one folder
    (task 10 proves a value survives "closing the process and reopening a fresh instance");
  * one JSON object per run is appended to a JSONL file; summary renders the table.

Python 3.12, standard library only. Windows-friendly: subprocess takes an argument list, shell=False,
capture_output=True, a timeout per command. Never run the engine through a shell: on Windows a
non-zero exit with stderr text becomes a PowerShell error, and the process exit code is the verdict.

Exit codes: 0 = pass, 1 = acceptance failed / a baseline unexpectedly passed, 2 = usage or setup error.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from datetime import datetime, timezone
from pathlib import Path

SCHEMA = 1
TAIL_LINES = 40
TAIL_CHARS = 8000
DEFAULT_TIMEOUT_S = 900.0
SCAFFOLD_TIMEOUT_S = 300.0
ENGINE_TIMEOUT_S = 60.0
SCRIPT_PREFIX = "script:"

BENCH_PY = Path(__file__).resolve()
BENCH_DIR = BENCH_PY.parent
REPO = BENCH_PY.parents[2]
DEFAULT_BIN = REPO / "target" / "debug" / ("spark.exe" if os.name == "nt" else "spark")
DEFAULT_TASKS = BENCH_DIR / "tasks"
DEFAULT_RUNS = REPO / "target" / "bench" / "runs"
RESULTS_DIR = BENCH_DIR / "results"

# A copy of an agent workspace never needs VCS metadata or caches. Everything else is copied, because
# a task may build into a folder of its own (task 20 runs the executable the agent produced).
COPY_IGNORE = shutil.ignore_patterns(".git", "__pycache__", "node_modules", ".venv", "*.pdb")

# What "invented API" means: the SPK-1102 static name check, plus the runtime "unknown ..." errors.
# Rule documented in README.md; keep the two in sync.
INVENTED_API = re.compile(
    r"SPK-1102|not part of the Spark API|unknown (?:member|field|property|method|function|global)",
    re.IGNORECASE,
)

PLACEHOLDERS = ("{bin}", "{game}", "{seed}", "{python}", "{bench}", "{task}")


class BenchError(Exception):
    """A setup or usage problem. Printed as one line, exit code 2, never a traceback."""


# --------------------------------------------------------------------------------------------
# small helpers
# --------------------------------------------------------------------------------------------


def eprint(*parts: object) -> None:
    print(*parts, file=sys.stderr)


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def stamp() -> str:
    return datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def new_run_id(kind: str, task_id: int, attempt: int) -> str:
    return f"{stamp()}-{kind}-t{task_id:02d}-a{attempt}-{uuid.uuid4().hex[:6]}"


def tail_text(text: str | None, lines: int = TAIL_LINES) -> str:
    if not text:
        return ""
    rows = text.splitlines()
    return chr(10).join(rows[-lines:])[-TAIL_CHARS:]


def as_text(value: object) -> str:
    if value is None:
        return ""
    if isinstance(value, bytes):
        return value.decode("utf-8", "replace")
    return str(value)


def parse_json_object(text: str) -> dict | None:
    """The first JSON object in a stream of text (the CLI may print a log line before the report)."""
    start = text.find("{")
    end = text.rfind("}")
    if start < 0 or end <= start:
        return None
    try:
        value = json.loads(text[start : end + 1])
    except json.JSONDecodeError:
        return None
    return value if isinstance(value, dict) else None


def append_jsonl(path: Path, record: dict, to_stdout: bool = False) -> None:
    line = json.dumps(record, ensure_ascii=False)
    if to_stdout:
        print(line)
        return
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a", encoding="utf-8") as fh:
            fh.write(line + chr(10))
    except OSError as exc:
        raise BenchError(f"cannot write {path}: {exc}") from exc


# --------------------------------------------------------------------------------------------
# command lines: quote-aware split, placeholder substitution
# --------------------------------------------------------------------------------------------


def split_argv(template: str) -> list[str]:
    """Split a command string into an argv list without a shell.

    Whitespace separates arguments; '...' and "..." group. Backslashes are literal, so Windows paths
    survive unchanged. No escapes, no variables: an unknown command line is a fixture bug, and a
    placeholder that is still unresolved is reported by substitute().
    """
    out: list[str] = []
    current: list[str] = []
    quote: str | None = None
    have = False
    for ch in template:
        if quote is not None:
            if ch == quote:
                quote = None
            else:
                current.append(ch)
                have = True
        elif ch in (chr(34), chr(39)):
            quote = ch
            have = True
        elif ch.isspace():
            if have:
                out.append("".join(current))
                current = []
                have = False
        else:
            current.append(ch)
            have = True
    if quote is not None:
        raise BenchError(f"unbalanced quote in accept command: {template!r}")
    if have:
        out.append("".join(current))
    return out


def substitute(tokens: list[str], task: dict, game: Path, bin_path: Path, seed: int) -> list[str]:
    mapping = {
        "{bin}": str(bin_path),
        "{game}": str(game),
        "{seed}": str(seed),
        "{python}": sys.executable,
        "{bench}": str(BENCH_PY),
        "{task}": str(task["dir"]),
    }
    out: list[str] = []
    for token in tokens:
        resolved = token
        for key, value in mapping.items():
            resolved = resolved.replace(key, value)
        for placeholder in PLACEHOLDERS:
            if placeholder in resolved:
                raise BenchError(f"task {task['id']}: unresolved placeholder {placeholder} in {token!r}")
        out.append(resolved)
    return out


def build_argv(entry: object, task: dict, game: Path, bin_path: Path, seed: int) -> list[str]:
    """One accept.commands entry -> argv. A string is split quote-aware; a list is already argv.

    "script:accept/check.py" runs <python> <task dir>/accept/check.py with SPARK_BIN, GAME, SEED and
    APPDATA in the environment; its exit code is the verdict. That is the escape hatch for a task
    whose check is more than one command (for example: build, then run the produced executable).
    """
    if isinstance(entry, list):
        tokens = [str(item) for item in entry]
    elif isinstance(entry, str):
        tokens = split_argv(entry)
    else:
        raise BenchError(f"task {task['id']}: an accept command must be a string or a list of strings")
    if not tokens:
        raise BenchError(f"task {task['id']}: empty accept command")
    if tokens[0].startswith(SCRIPT_PREFIX):
        rel = tokens[0][len(SCRIPT_PREFIX) :]
        script = Path(rel)
        if not script.is_absolute():
            script = task["dir"] / script
        script = script.resolve()
        if not script.is_file():
            raise BenchError(f"task {task['id']}: accept script not found: {script}")
        return substitute([sys.executable, str(script), *tokens[1:]], task, game, bin_path, seed)
    return substitute(tokens, task, game, bin_path, seed)


def entry_display(entry: object) -> str:
    return entry if isinstance(entry, str) else json.dumps(entry, ensure_ascii=False)


# --------------------------------------------------------------------------------------------
# processes and the run environment
# --------------------------------------------------------------------------------------------


def run_proc(argv: list[str], cwd: Path, env: dict, timeout: float) -> dict:
    """Run one command. The process exit code is the only verdict; a timeout is not an exception."""
    started = time.monotonic()
    try:
        completed = subprocess.run(
            argv,
            cwd=str(cwd),
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            shell=False,
        )
    except subprocess.TimeoutExpired as exc:
        return {
            "exit": None,
            "timed_out": True,
            "stdout": as_text(exc.stdout),
            "stderr": as_text(exc.stderr),
            "wall_s": round(time.monotonic() - started, 3),
        }
    except FileNotFoundError as exc:
        raise BenchError(f"cannot run '{argv[0]}': {exc.strerror or 'not found'}") from exc
    except OSError as exc:
        raise BenchError(f"cannot run '{argv[0]}': {exc}") from exc
    return {
        "exit": completed.returncode,
        "timed_out": False,
        "stdout": completed.stdout or "",
        "stderr": completed.stderr or "",
        "wall_s": round(time.monotonic() - started, 3),
    }


def run_env(appdata: Path, game: Path | None, bin_path: Path, seed: int) -> dict:
    """The environment of every child process of one run.

    APPDATA / XDG_DATA_HOME point at a folder that belongs to this run only, so a save.json from an
    earlier run (or from the agent's own experiments) can never change a result. All commands of one
    run share that folder, which is what task 10 needs.
    """
    env = {key: value for key, value in os.environ.items() if key.upper() not in ("APPDATA", "XDG_DATA_HOME")}
    try:
        appdata.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise BenchError(f"cannot create {appdata}: {exc}") from exc
    env["APPDATA"] = str(appdata)
    env["XDG_DATA_HOME"] = str(appdata)
    env["SPARK_BIN"] = str(bin_path)
    env["SEED"] = str(seed)
    if game is not None:
        env["GAME"] = str(game)
    return env


def resolve_bin(args: argparse.Namespace) -> Path:
    raw = args.bin or str(DEFAULT_BIN)
    path = Path(raw).expanduser()
    if path.is_file():
        return path.resolve()
    found = shutil.which(str(raw))
    if found:
        return Path(found).resolve()
    raise BenchError(f"spark binary not found: {raw} (build it, or pass --bin PATH)")


def resolve_runs(args: argparse.Namespace) -> Path:
    return Path(args.runs).expanduser().resolve() if args.runs else DEFAULT_RUNS


def resolve_tasks(args: argparse.Namespace) -> Path:
    root = getattr(args, "tasks_root", None)
    return Path(root).expanduser().resolve() if root else DEFAULT_TASKS


def engine_info(bin_path: Path) -> dict:
    """Engine identity for the record. spark --version has no commit hash, so git supplies it."""
    probe = Path(tempfile.mkdtemp(prefix="spark-bench-probe-"))
    try:
        result = run_proc([str(bin_path), "--version"], cwd=REPO, env=run_env(probe, None, bin_path, 0), timeout=ENGINE_TIMEOUT_S)
    finally:
        shutil.rmtree(probe, ignore_errors=True)
    first = (result["stdout"].strip().splitlines() or [""])[0].strip()
    head = "unknown"
    try:
        git = subprocess.run(
            ["git", "-C", str(REPO), "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=30,
            shell=False,
        )
        if git.returncode == 0 and git.stdout.strip():
            head = git.stdout.strip()
    except (OSError, subprocess.TimeoutExpired):
        pass
    return {"version": first, "git_head": head, "bin": str(bin_path), "platform": platform.platform()}



# --------------------------------------------------------------------------------------------
# tasks
# --------------------------------------------------------------------------------------------


def read_task(task_dir: Path) -> dict:
    path = task_dir / "task.json"
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise BenchError(f"{path}: {exc}") from exc
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise BenchError(f"{path}: not valid JSON ({exc})") from exc
    if not isinstance(data, dict):
        raise BenchError(f"{path}: the top level must be a JSON object")
    task_id = data.get("id")
    if not isinstance(task_id, int):
        raise BenchError(f"{path}: 'id' must be an integer")
    accept = data.get("accept")
    commands = accept.get("commands") if isinstance(accept, dict) else None
    if not isinstance(commands, list) or not commands:
        raise BenchError(f"{path}: accept.commands must be a non-empty list")
    for entry in commands:
        if not isinstance(entry, (str, list)):
            raise BenchError(f"{path}: every accept command must be a string or a list of strings")
    template = data.get("template")
    if template is not None and not isinstance(template, str):
        raise BenchError(f"{path}: 'template' must be a string or null")
    return {
        "id": task_id,
        "title": str(data.get("title") or ""),
        "template": template,
        "prepared": bool(data.get("prepared", False)),
        "prompt": str(data.get("prompt") or ""),
        "time_limit_s": data.get("time_limit_s"),
        "tool_call_limit": data.get("tool_call_limit"),
        "accept": {"commands": commands, "why": str((accept or {}).get("why") or "")},
        "verified": data.get("verified") or {},
        "dir": task_dir,
        "json": data,
    }


def index_tasks(root: Path) -> tuple[list[dict], list[dict]]:
    """Every valid task under root, sorted by id, plus the directories that were skipped and why."""
    tasks: list[dict] = []
    skipped: list[dict] = []
    if not root.is_dir():
        return tasks, skipped
    try:
        entries = sorted(root.iterdir(), key=lambda p: p.name.lower())
    except OSError as exc:
        raise BenchError(f"cannot read {root}: {exc}") from exc
    for entry in entries:
        if not entry.is_dir():
            continue
        if not (entry / "task.json").is_file():
            skipped.append({"dir": str(entry), "reason": "no task.json"})
            continue
        try:
            tasks.append(read_task(entry))
        except BenchError as exc:
            skipped.append({"dir": str(entry), "reason": str(exc)})
    tasks.sort(key=lambda task: task["id"])
    return tasks, skipped


def find_task(root: Path, task_id: int) -> dict:
    tasks, skipped = index_tasks(root)
    hits = [task for task in tasks if task["id"] == task_id]
    if not hits:
        detail = f" (skipped: {', '.join(item['dir'] for item in skipped)})" if skipped else ""
        raise BenchError(f"task {task_id}: no task.json with that id under {root}{detail}")
    if len(hits) > 1:
        where = ", ".join(str(task["dir"]) for task in hits)
        raise BenchError(f"task {task_id}: {len(hits)} task.json files claim the id: {where}")
    return hits[0]


# --------------------------------------------------------------------------------------------
# workspaces: scaffold, copy, inject the evaluator's files
# --------------------------------------------------------------------------------------------


def scaffold(task: dict, workspace: Path, bin_path: Path, env: dict) -> None:
    """A fresh workspace for the baseline: the named template, or a copy of accept/setup/."""
    workspace = workspace.resolve()
    if workspace.exists():
        try:
            shutil.rmtree(workspace)
        except OSError as exc:
            raise BenchError(f"cannot clear {workspace}: {exc}") from exc
    try:
        workspace.parent.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise BenchError(f"cannot create {workspace.parent}: {exc}") from exc
    if task["prepared"]:
        setup = task["dir"] / "accept" / "setup"
        if not setup.is_dir():
            raise BenchError(f"task {task['id']}: prepared = true, but {setup} is missing")
        try:
            shutil.copytree(setup, workspace)
        except OSError as exc:
            raise BenchError(f"task {task['id']}: cannot copy {setup}: {exc}") from exc
        return
    template = task["template"]
    if template:
        result = run_proc(
            [str(bin_path), "new", str(workspace), "--template", str(template)],
            cwd=workspace.parent,
            env=env,
            timeout=SCAFFOLD_TIMEOUT_S,
        )
        if result["exit"] != 0 or result["timed_out"]:
            detail = tail_text(result["stderr"]) or tail_text(result["stdout"])
            raise BenchError(
                f"task {task['id']}: 'spark new --template {template}' failed "
                f"(exit {result['exit']}): {detail}".strip()
            )
        return
    try:
        workspace.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise BenchError(f"cannot create {workspace}: {exc}") from exc


def inject_accept(task: dict, workspace: Path, keep_agent_tests: bool) -> None:
    """Put the evaluator's files into the scored game. The agent's tests never score the agent.

    accept/tests/** is copied into <game>/tests/ (any file of the agent at the same path is
    overwritten). Unless --keep-agent-tests is given, the whole tests/ folder of the game is removed
    first, so a stale agent test or snapshot cannot satisfy an evaluator check. accept/game/** is
    copied onto the game root for a task that needs an evaluator-owned data file.
    """
    tests_src = task["dir"] / "accept" / "tests"
    tests_dst = workspace / "tests"
    if not keep_agent_tests and tests_dst.exists():
        try:
            shutil.rmtree(tests_dst)
        except OSError as exc:
            raise BenchError(f"task {task['id']}: cannot clear {tests_dst}: {exc}") from exc
    if tests_src.is_dir():
        try:
            tests_dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copytree(tests_src, tests_dst, dirs_exist_ok=True)
        except OSError as exc:
            raise BenchError(f"task {task['id']}: cannot copy {tests_src}: {exc}") from exc
    game_src = task["dir"] / "accept" / "game"
    if game_src.is_dir():
        try:
            shutil.copytree(game_src, workspace, dirs_exist_ok=True)
        except OSError as exc:
            raise BenchError(f"task {task['id']}: cannot copy {game_src}: {exc}") from exc


def copy_workspace(source: Path, destination: Path) -> None:
    try:
        shutil.copytree(source, destination, ignore=COPY_IGNORE)
    except OSError as exc:
        raise BenchError(f"cannot copy {source} to {destination}: {exc}") from exc


# --------------------------------------------------------------------------------------------
# acceptance, invented API, claim
# --------------------------------------------------------------------------------------------


def run_accept(task: dict, workspace: Path, bin_path: Path, seed: int, timeout: float, env: dict) -> tuple[bool, list[dict]]:
    results: list[dict] = []
    ok = True
    for entry in task["accept"]["commands"]:
        argv = build_argv(entry, task, workspace, bin_path, seed)
        result = run_proc(argv, cwd=workspace, env=env, timeout=timeout)
        passed = result["exit"] == 0 and not result["timed_out"]
        ok = ok and passed
        results.append(
            {
                "cmd": entry_display(entry),
                "exit": result["exit"],
                "timed_out": result["timed_out"],
                "wall_s": result["wall_s"],
                "stdout_tail": tail_text(result["stdout"]),
                "stderr_tail": tail_text(result["stderr"]),
            }
        )
    return ok, results


def scan_invented_api(bin_path: Path, workspace: Path, env: dict, timeout: float) -> tuple[int, list[str], str]:
    """Count the errors that say the game used a name the engine does not have."""
    argv = [str(bin_path), "check", str(workspace), "--json"]
    try:
        result = run_proc(argv, cwd=workspace, env=env, timeout=timeout)
    except BenchError as exc:
        return 0, [], f"spark check did not run: {exc}"
    report = parse_json_object(result["stdout"])
    if report is None:
        note = tail_text(result["stderr"]) or tail_text(result["stdout"])
        return 0, [], f"spark check printed no JSON report (exit {result['exit']}): {note}".strip()
    errors = report.get("errors")
    if not isinstance(errors, list):
        return 0, [], "spark check reported no errors array"
    count = 0
    samples: list[str] = []
    for error in errors:
        if not isinstance(error, dict):
            continue
        code = str(error.get("code") or "")
        message = str(error.get("message") or "")
        if code == "SPK-1102" or INVENTED_API.search(message):
            count += 1
            if len(samples) < 5:
                first_line = message.splitlines()[0] if message else code
                samples.append(f"{error.get('file')}:{error.get('line')}: {first_line}")
    return count, samples, ""


def read_claim(workspace: Path, claim_file: str | None) -> str:
    """The agent's own success claim: bench-claim.json in its folder, or --claim FILE."""
    path = Path(claim_file).expanduser() if claim_file else workspace / "bench-claim.json"
    if not path.is_file():
        return ""
    try:
        text = path.read_text(encoding="utf-8", errors="replace").strip()
    except OSError:
        return ""
    if not text:
        return ""
    try:
        data = json.loads(text)
    except json.JSONDecodeError:
        return text[:2000]
    if isinstance(data, str):
        return data.strip()[:2000]
    if isinstance(data, dict):
        for key in ("claim", "message", "summary", "status", "done", "notes"):
            value = data.get(key)
            if isinstance(value, str) and value.strip():
                return value.strip()[:2000]
        return json.dumps(data, ensure_ascii=False)[:2000]
    return json.dumps(data, ensure_ascii=False)[:2000]


# --------------------------------------------------------------------------------------------
# baseline and score
# --------------------------------------------------------------------------------------------


def prepare_baseline(task: dict, root: Path, opts: argparse.Namespace, bin_path: Path, attempt: int = 1) -> tuple[bool, list[dict], Path, Path]:
    """Scaffold an untouched workspace, inject the evaluator files, run the acceptance."""
    workspace = root / "game"
    appdata = root / "appdata"
    scaffold(task, workspace, bin_path, run_env(appdata, None, bin_path, opts.seed))
    inject_accept(task, workspace, keep_agent_tests=opts.keep_agent_tests)
    env = run_env(appdata, workspace, bin_path, opts.seed)
    ok, results = run_accept(task, workspace, bin_path, opts.seed, opts.timeout, env)
    return ok, results, workspace, appdata


def print_accept(results: list[dict]) -> None:
    for item in results:
        label = "timeout" if item["timed_out"] else f"exit {item['exit']}"
        print(f"    {label:>9}  {item['cmd']}")


def do_baseline(args: argparse.Namespace) -> int:
    bin_path = resolve_bin(args)
    runs = resolve_runs(args)
    tasks_root = resolve_tasks(args)
    engine = engine_info(bin_path)
    tasks = [find_task(tasks_root, task_id) for task_id in args.tasks]
    out = results_out(args, "baseline")
    pre_solved: list[int] = []
    for task in tasks:
        run_id = new_run_id("baseline", task["id"], 1)
        root = runs / run_id
        started = time.monotonic()
        try:
            accepted, results, workspace, appdata = prepare_baseline(task, root, args, bin_path)
        except BenchError as exc:
            eprint(f"bench: {exc}")
            return 2
        wall = round(time.monotonic() - started, 2)
        baseline_passed = accepted
        if baseline_passed:
            pre_solved.append(task["id"])
        notes = (
            "pre-solved: the acceptance also passes on an untouched baseline"
            if baseline_passed
            else "baseline failed as required"
        )
        record = {
            "schema": SCHEMA,
            "kind": "baseline",
            "run_id": run_id,
            "utc": utc_now(),
            "task": task["id"],
            "title": task["title"],
            "attempt": 1,
            "first_try": False,
            "final": False,
            "false_pass": baseline_passed,
            "false_pass_kind": "pre_solved" if baseline_passed else None,
            "invented_api": 0,
            "invented_api_samples": [],
            "wall_time_s": wall,
            "claim": "",
            "accept": results,
            "engine": engine,
            "workspace": str(workspace),
            "scoring_copy": None,
            "seed": args.seed,
            "appdata": str(appdata),
            "env": {"APPDATA": str(appdata), "XDG_DATA_HOME": str(appdata), "SPARK_BIN": str(bin_path), "GAME": str(workspace), "SEED": str(args.seed)},
            "baseline_passed": baseline_passed,
            "notes": notes,
        }
        append_jsonl(out, record, to_stdout=args.out == "-")
        verdict = "PASSED (pre-solved!)" if baseline_passed else "FAILED (good)"
        print(f"task {task['id']} baseline: acceptance {verdict} on an untouched baseline  [{wall}s]")
        print_accept(results)
        if not args.out == "-":
            print(f"    record appended to {out}")
    return 1 if pre_solved else 0


def do_score(args: argparse.Namespace) -> int:
    bin_path = resolve_bin(args)
    runs = resolve_runs(args)
    tasks_root = resolve_tasks(args)
    task = find_task(tasks_root, args.task)
    if args.attempt < 1:
        raise BenchError("--attempt must be 1 or more")
    source = Path(args.workspace).expanduser().resolve()
    if not source.is_dir():
        raise BenchError(f"--workspace is not a folder: {source}")
    run_id = new_run_id("score", task["id"], args.attempt)
    root = runs / run_id
    if source == root or root.is_relative_to(source) or source.is_relative_to(root):
        raise BenchError(f"the workspace must not be inside the run folder ({root}), and the run folder must not be inside the workspace: {source}")
    claim = read_claim(source, args.claim)
    engine = engine_info(bin_path)
    out = results_out(args, "score")
    started = time.monotonic()
    scoring = root / "game"
    appdata = root / "appdata"
    if scoring.exists():
        shutil.rmtree(scoring)
    run_env(appdata, None, bin_path, args.seed)  # creates the folder before the copy
    copy_workspace(source, scoring)
    inject_accept(task, scoring, keep_agent_tests=args.keep_agent_tests)
    env = run_env(appdata, scoring, bin_path, args.seed)
    accepted, results = run_accept(task, scoring, bin_path, args.seed, args.timeout, env)
    invented, samples, invent_note = scan_invented_api(bin_path, scoring, env, args.timeout)
    pre_solved = False
    baseline_accept: list[dict] | None = None
    if accepted:
        # The anti-false-pass proof: the very same acceptance on an untouched baseline must fail.
        try:
            pre_solved, baseline_accept, _, baseline_appdata = prepare_baseline(
                task, root / "baseline-check", args, bin_path
            )
        except BenchError as exc:
            eprint(f"bench: task {task['id']}: the pre-solved check could not run: {exc}")
            return 2
    wall = round(time.monotonic() - started, 2)
    false_pass = False
    false_pass_kind: str | None = None
    if claim and not accepted:
        false_pass, false_pass_kind = True, "claim_vs_accept"
    elif accepted and pre_solved:
        false_pass, false_pass_kind = True, "pre_solved"
    notes_parts: list[str] = []
    if accepted:
        notes_parts.append("acceptance passed on this attempt")
        notes_parts.append("the untouched baseline also passed (pre-solved)" if pre_solved else "the untouched baseline failed, as it must")
    else:
        notes_parts.append("acceptance failed on this attempt")
    if claim:
        notes_parts.append("the workspace claimed done")
    if invent_note:
        notes_parts.append(invent_note)
    record = {
        "schema": SCHEMA,
        "kind": "score",
        "run_id": run_id,
        "utc": utc_now(),
        "task": task["id"],
        "title": task["title"],
        "attempt": args.attempt,
        "first_try": accepted and args.attempt == 1,
        "final": accepted,
        "false_pass": false_pass,
        "false_pass_kind": false_pass_kind,
        "invented_api": invented,
        "invented_api_samples": samples,
        "wall_time_s": wall,
        "claim": claim,
        "accept": results,
        "engine": engine,
        "workspace": str(source),
        "scoring_copy": str(scoring),
        "seed": args.seed,
        "appdata": str(appdata),
        "env": {"APPDATA": str(appdata), "XDG_DATA_HOME": str(appdata), "SPARK_BIN": str(bin_path), "GAME": str(scoring), "SEED": str(args.seed)},
        "baseline_passed": pre_solved if accepted else None,
        "notes": "; ".join(notes_parts),
    }
    append_jsonl(out, record, to_stdout=args.out == "-")
    verdict = "PASS" if accepted else "FAIL"
    extra = []
    if false_pass:
        extra.append(f"FALSE PASS ({false_pass_kind})")
    if invented:
        extra.append(f"invented API: {invented}")
    print(f"task {task['id']} attempt {args.attempt}: {verdict}  [{wall}s]{'  ' + '  '.join(extra) if extra else ''}")
    print_accept(results)
    if baseline_accept is not None:
        print("  untouched baseline (must fail):")
        print_accept(baseline_accept)
    if not args.out == "-":
        print(f"    record appended to {out}")
    return 0 if accepted and not false_pass else 1


def results_out(args: argparse.Namespace, kind: str) -> Path:
    if args.out == "-":
        return Path("-")
    if args.out:
        return Path(args.out).expanduser().resolve()
    return RESULTS_DIR / f"{stamp()}-{kind}.jsonl"


# --------------------------------------------------------------------------------------------
# list
# --------------------------------------------------------------------------------------------


def do_list(args: argparse.Namespace) -> int:
    root = resolve_tasks(args)
    tasks, skipped = index_tasks(root)
    if args.json:
        payload = {
            "tasks_root": str(root),
            "tasks": [
                {
                    "id": task["id"],
                    "title": task["title"],
                    "template": task["template"],
                    "prepared": task["prepared"],
                    "accept": task["accept"]["commands"],
                    "time_limit_s": task["time_limit_s"],
                    "tool_call_limit": task["tool_call_limit"],
                    "verified": task["verified"],
                    "reference_exists": (task["dir"] / "reference").is_dir()
                    or (task["dir"] / "accept" / "setup").is_dir(),
                    "path": str(task["dir"]),
                }
                for task in tasks
            ],
            "skipped": skipped,
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0
    if not tasks:
        print(f"no tasks under {root}")
        for item in skipped:
            print(f"  skipped {item['dir']}: {item['reason']}")
        return 0
    print(f"{'id':>3}  {'template':<10}  {'prepared':<8}  {'cmds':>4}  {'reference':<9}  title")
    for task in tasks:
        template = task["template"] or "-"
        reference = "yes" if (task["dir"] / "reference").is_dir() or (task["dir"] / "accept" / "setup").is_dir() else "no"
        print(
            f"{task['id']:>3}  {template:<10}  {('yes' if task['prepared'] else 'no'):<8}  "
            f"{len(task['accept']['commands']):>4}  {reference:<9}  {task['title']}"
        )
    for item in skipped:
        print(f"  skipped {item['dir']}: {item['reason']}")
    return 0


# --------------------------------------------------------------------------------------------
# summary
# --------------------------------------------------------------------------------------------


def load_records(files: list[Path]) -> list[dict]:
    records: list[dict] = []
    for path in files:
        if not path.is_file():
            raise BenchError(f"no such JSONL file: {path}")
        try:
            lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError as exc:
            raise BenchError(f"cannot read {path}: {exc}") from exc
        for number, line in enumerate(lines, 1):
            line = line.strip()
            if not line:
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError:
                eprint(f"bench: {path}:{number}: skipping a line that is not JSON")
                continue
            if isinstance(record, dict):
                record["_source"] = str(path)
                records.append(record)
    return records


def summarize(records: list[dict]) -> str:
    scores = [r for r in records if r.get("kind") == "score"]
    baselines = [r for r in records if r.get("kind") == "baseline"]
    ids = sorted({int(r["task"]) for r in records if isinstance(r.get("task"), int)})
    lines: list[str] = []
    lines.append("# Agent benchmark summary")
    lines.append("")
    lines.append(f"Generated {utc_now()} from {len(records)} record(s) in {len({r.get('_source') for r in records})} file(s).")
    engines = sorted({f"{r['engine'].get('version')} @ {r['engine'].get('git_head')}" for r in records if isinstance(r.get("engine"), dict)})
    if engines:
        lines.append(f"Engine: {', '.join(engines)}")
    lines.append("")
    lines.append("| # | Task | Baseline | Attempts | First try | Final | False pass | Invented API | Wall s |")
    lines.append("|---:|---|---|---|---|---|---|---:|---:|")
    final_count = 0
    first_try_count = 0
    false_passes: list[dict] = []
    for task_id in ids:
        task_scores = [r for r in scores if r.get("task") == task_id]
        task_baselines = [r for r in baselines if r.get("task") == task_id]
        title = next((r.get("title") for r in task_baselines + task_scores if r.get("title")), "")
        if any(r.get("baseline_passed") for r in task_baselines):
            baseline = "PRE-SOLVED"
        elif task_baselines:
            baseline = "fails (ok)"
        else:
            baseline = "-"
        attempts = len(task_scores)
        first_try = any(r.get("attempt") == 1 and r.get("final") is True for r in task_scores)
        final = any(r.get("final") is True for r in task_scores)
        first_try_count += 1 if first_try else 0
        final_count += 1 if final else 0
        task_false = [r for r in task_scores if r.get("false_pass")]
        false_passes.extend(task_false)
        kinds = sorted({str(r.get("false_pass_kind")) for r in task_false if r.get("false_pass_kind")})
        invented = max((int(r.get("invented_api") or 0) for r in task_scores), default=0)
        wall = round(sum(float(r.get("wall_time_s") or 0.0) for r in task_scores), 1)
        lines.append(
            f"| {task_id} | {str(title).replace('|', chr(92) + '|')} | {baseline} | {attempts} | "
            f"{'yes' if first_try else 'no'} | {'yes' if final else 'no'} | {', '.join(kinds) if kinds else 'no'} | {invented} | {wall} |"
        )
    lines.append("")
    lines.append(
        f"Totals: {final_count} of {len(ids)} task(s) passed, {first_try_count} on the first attempt, "
        f"{len(false_passes)} false pass(es)."
    )
    pre_solved_tasks = [str(r.get("task")) for r in baselines if r.get("baseline_passed")]
    if pre_solved_tasks:
        lines.append("")
        lines.append("Pre-solved tasks (the acceptance passes on an untouched baseline, so the task measures nothing):")
        lines.append("")
        lines.append("  task " + ", ".join(pre_solved_tasks))
    if false_passes:
        lines.append("")
        lines.append("False passes:")
        lines.append("")
        for record in false_passes:
            lines.append(f"  task {record.get('task')} attempt {record.get('attempt')}: {record.get('false_pass_kind')}")
    return chr(10).join(lines) + chr(10)


def do_summary(args: argparse.Namespace) -> int:
    if args.files:
        files = [Path(item).expanduser() for item in args.files]
    elif args.infile:
        files = [Path(item).expanduser() for item in args.infile]
    else:
        files = sorted(RESULTS_DIR.glob("*.jsonl"))
        if not files:
            eprint(f"bench: no JSONL records under {RESULTS_DIR} (run baseline/score, or pass files)")
    records = load_records(files)
    markdown = summarize(records)
    if args.out and args.out != "-":
        path = Path(args.out).expanduser().resolve()
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(markdown, encoding="utf-8")
        except OSError as exc:
            raise BenchError(f"cannot write {path}: {exc}") from exc
        print(f"summary written to {path}")
    else:
        print(markdown, end="")
    return 0


# --------------------------------------------------------------------------------------------
# selftest: prove the runner fails a bad task and passes a good one
# --------------------------------------------------------------------------------------------


def do_selftest(args: argparse.Namespace) -> int:
    bin_path = resolve_bin(args)
    fixtures = BENCH_DIR / "tests" / "fixtures"
    if not fixtures.is_dir():
        raise BenchError(f"the selftest fixtures are missing: {fixtures}")
    root = resolve_runs(args) / "selftest" / f"{stamp()}-{uuid.uuid4().hex[:6]}"
    root.mkdir(parents=True, exist_ok=True)
    checks: list[tuple[str, bool, str]] = []

    def check(name: str, condition: bool, detail: str = "") -> None:
        checks.append((name, bool(condition), detail))
        print(("PASS  " if condition else "FAIL  ") + name + (f"   [{tail_text(detail, 6)}]" if detail and not condition else ""))

    def bench_run(argv: list[str], timeout: float = 1800.0) -> tuple[int, str, str]:
        completed = subprocess.run(
            [sys.executable, str(BENCH_PY), *argv],
            cwd=str(REPO),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            shell=False,
        )
        return completed.returncode, completed.stdout or "", completed.stderr or ""

    def records_of(path: Path) -> list[dict]:
        if not path.is_file():
            return []
        out: list[dict] = []
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            line = line.strip()
            if line:
                try:
                    out.append(json.loads(line))
                except json.JSONDecodeError:
                    pass
        return out

    def common(_task_id: str, _out_file: Path, extra: list[str] | None = None) -> list[str]:
        argv = [
            "--tasks", str(fixtures),
            "--runs", str(root / "runs"),
            "--bin", str(bin_path),
            "--seed", "0",
        ]
        return [*extra, *argv] if extra else argv

    # -- fixtures are listed, malformed folders are skipped instead of crashing -----------------
    rc, out, err = bench_run(["list", "--json", "--tasks", str(fixtures)])
    listed = parse_json_object(out) or {}
    ids = [task.get("id") for task in listed.get("tasks", []) if isinstance(task, dict)]
    check("list: exits 0 and prints JSON", rc == 0 and bool(listed), err)
    check("list: finds the selftest tasks", {9001, 9002, 9003} <= set(ids), out)
    check("list: skips a folder without task.json", any("9004" in str(item.get("dir")) for item in listed.get("skipped", [])), out)
    check("list: no traceback", "Traceback" not in out + err)

    # -- baseline of a task whose acceptance always fails: must exit 0 (the baseline failed) ----
    b1 = root / "baseline-fails.jsonl"
    rc, out, err = bench_run(["baseline", "--task", "9001", "--out", str(b1), *common("9001", b1)])
    b1_records = records_of(b1)
    rec = b1_records[0] if b1_records else {}
    check("baseline(always-fails): exits 0", rc == 0, out + err)
    check("baseline(always-fails): says the acceptance failed", "FAILED (good)" in out, out)
    check("baseline(always-fails): record kind=baseline, baseline_passed=false", rec.get("kind") == "baseline" and rec.get("baseline_passed") is False, json.dumps(rec)[:600])
    check("baseline(always-fails): acceptance exit is non-zero", bool(rec.get("accept")) and rec["accept"][0].get("exit") not in (0, None), json.dumps(rec.get("accept"))[:600])
    check("baseline(always-fails): records an appdata folder that exists", bool(rec.get("appdata")) and Path(rec["appdata"]).is_dir(), str(rec.get("appdata")))
    check("baseline(always-fails): no traceback", "Traceback" not in out + err)

    # -- baseline of a task whose acceptance always passes: a pre-solved task, must exit 1 ------
    b2 = root / "baseline-passes.jsonl"
    rc, out, err = bench_run(["baseline", "--task", "9002", "--out", str(b2), *common("9002", b2)])
    b2_records = records_of(b2)
    rec2 = b2_records[0] if b2_records else {}
    check("baseline(always-passes): exits 1", rc == 1, out + err)
    check("baseline(always-passes): record says pre-solved", rec2.get("baseline_passed") is True and rec2.get("false_pass_kind") == "pre_solved", json.dumps(rec2)[:600])

    # -- score of a workspace that claims done and fails acceptance: false pass kind=claim_vs_accept
    workspace1 = fixtures / "9001-always-fails" / "workspace"
    s1 = root / "score-claim.jsonl"
    rc, out, err = bench_run(["score", "--task", "9001", "--workspace", str(workspace1), "--out", str(s1), *common("9001", s1)])
    s1_records = records_of(s1)
    rec3 = s1_records[0] if s1_records else {}
    scoring_copy = Path(rec3.get("scoring_copy") or "/nonexistent")
    check("score(claim): exits 1", rc == 1, out + err)
    check("score(claim): false pass is claim_vs_accept", rec3.get("false_pass") is True and rec3.get("false_pass_kind") == "claim_vs_accept", json.dumps(rec3)[:700])
    check("score(claim): first_try/final are false", rec3.get("first_try") is False and rec3.get("final") is False, json.dumps(rec3.get("notes")))
    check("score(claim): invented API is counted", int(rec3.get("invented_api") or 0) >= 1, json.dumps(rec3.get("invented_api_samples")))
    check("score(claim): the agent's own test was not copied into the scoring copy", not (scoring_copy / "tests" / "agent_test.luau").is_file(), str(scoring_copy))
    check("score(claim): the agent's folder was not mutated", (workspace1 / "tests" / "agent_test.luau").is_file() and (workspace1 / "bench-claim.json").is_file(), str(workspace1))
    check("score(claim): its appdata is fresh for the run", bool(rec3.get("appdata")) and rec3.get("appdata") != rec.get("appdata") and Path(rec3["appdata"]).is_dir(), str(rec3.get("appdata")))
    check("score(claim): no traceback", "Traceback" not in out + err)

    # -- score of a pre-solved task: acceptance passes, so the untouched baseline decides -------
    workspace2 = fixtures / "9002-always-passes" / "workspace"
    s2 = root / "score-presolved.jsonl"
    rc, out, err = bench_run(["score", "--task", "9002", "--workspace", str(workspace2), "--out", str(s2), *common("9002", s2)])
    s2_records = records_of(s2)
    rec4 = s2_records[0] if s2_records else {}
    check("score(pre-solved): exits 1", rc == 1, out + err)
    check("score(pre-solved): false pass is pre_solved", rec4.get("false_pass") is True and rec4.get("false_pass_kind") == "pre_solved", json.dumps(rec4)[:700])
    check("score(pre-solved): the acceptance itself passed", rec4.get("final") is True, json.dumps(rec4.get("accept"))[:500])

    # -- a hanging accept command is a timeout, not a crash ------------------------------------
    workspace3 = fixtures / "9003-timeout" / "workspace"
    s3 = root / "score-timeout.jsonl"
    rc, out, err = bench_run(["score", "--task", "9003", "--workspace", str(workspace3), "--timeout", "1", "--out", str(s3), *common("9003", s3)])
    s3_records = records_of(s3)
    rec5 = s3_records[0] if s3_records else {}
    first_accept = (rec5.get("accept") or [{}])[0]
    check("score(timeout): exits 1", rc == 1, out + err)
    check("score(timeout): the command is recorded as a timeout", first_accept.get("timed_out") is True and first_accept.get("exit") is None, json.dumps(first_accept)[:400])
    check("score(timeout): no traceback", "Traceback" not in out + err)

    # -- error paths: one clear line, exit 2, no traceback -------------------------------------
    rc, out, err = bench_run(["baseline", "--task", "9001", *common("9001", root / "x.jsonl"), "--bin", str(root / "no-such-spark")])
    check("missing binary: exits 2", rc == 2, out + err)
    check("missing binary: one clear line, no traceback", "not found" in err and "Traceback" not in out + err, err)
    rc, out, err = bench_run(["baseline", "--task", "424242", *common("424242", root / "y.jsonl")])
    check("missing task: exits 2", rc == 2, out + err)
    check("missing task: one clear line, no traceback", "no task.json" in err and "Traceback" not in out + err, err)
    rc, out, err = bench_run(["score", "--task", "9001", "--workspace", str(root / "no-such-workspace"), *common("9001", root / "z.jsonl")])
    check("missing workspace: exits 2", rc == 2, out + err)
    check("missing workspace: one clear line, no traceback", "not a folder" in err and "Traceback" not in out + err, err)
    rc, out, err = bench_run([])
    check("no subcommand: exits 2", rc == 2, out + err)

    # -- summary reads the records and reports the false passes --------------------------------
    summary_out = root / "summary.md"
    rc, out, err = bench_run(
        ["summary", str(b1), str(b2), str(s1), str(s2), str(s3), "--out", str(summary_out)]
    )
    text = summary_out.read_text(encoding="utf-8") if summary_out.is_file() else ""
    check("summary: exits 0 and writes markdown", rc == 0 and summary_out.is_file(), out + err)
    check("summary: lists the selftest tasks", all(f"| {task_id} |" in text for task_id in (9001, 9002, 9003)), text[:800])
    check("summary: names the false pass kinds", "claim_vs_accept" in text and "pre_solved" in text, text[:1200])
    check("summary: names the pre-solved task", "Pre-solved tasks" in text and "9002" in text, text[:1200])

    failed = [name for name, ok, _ in checks if not ok]
    print("")
    print(f"selftest: {len(checks)} check(s), {len(failed)} failed; artifacts in {root}")
    if failed:
        print("SELFTEST FAIL")
        return 1
    print("SELFTEST PASS")
    return 0


# --------------------------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--bin", default=None, help="the spark binary (default: <repo>/target/debug/spark[.exe])")
    common.add_argument("--runs", default=None, help="where run folders go (default: <repo>/target/bench/runs)")
    common.add_argument("--tasks", dest="tasks_root", default=None, help="the tasks root (default: <repo>/tools/bench/tasks)")
    common.add_argument("--seed", type=int, default=0, help="the seed for {seed} and the SEED variable (default 0)")
    common.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT_S, help=f"seconds per accept command (default {DEFAULT_TIMEOUT_S:g})")
    common.add_argument("--keep-agent-tests", action="store_true", help="copy the evaluator tests over the agent's instead of replacing the tests folder")

    parser = argparse.ArgumentParser(
        prog="bench.py",
        description="Score an external agent's game folder with evaluator-owned acceptance checks.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=chr(10).join(
            [
                "exit codes: 0 = pass, 1 = acceptance failed or a baseline unexpectedly passed, 2 = usage or setup error",
                "examples:",
                "  bench.py list",
                "  bench.py baseline --task 1 --task 11",
                "  bench.py score --task 7 --workspace ../runs/agent-c/7 --attempt 1",
                "  bench.py summary --out results/summary.md",
                "  bench.py selftest",
            ]
        ),
    )
    sub = parser.add_subparsers(dest="command", metavar="COMMAND")

    p_list = sub.add_parser("list", parents=[common], help="the tasks and what each one checks")
    p_list.add_argument("--json", action="store_true", help="machine-readable")
    p_list.set_defaults(func=do_list)

    p_base = sub.add_parser("baseline", parents=[common], help="an untouched baseline must fail the acceptance")
    p_base.add_argument("--task", action="append", type=int, required=True, dest="tasks", metavar="N", help="a task id (repeatable)")
    p_base.add_argument("--out", default=None, metavar="FILE", help="JSONL file to append to ('-' = stdout)")
    p_base.set_defaults(func=do_baseline)

    p_score = sub.add_parser("score", parents=[common], help="score an agent workspace on a throwaway copy")
    p_score.add_argument("--task", type=int, required=True, dest="task", metavar="N")
    p_score.add_argument("--workspace", required=True, metavar="DIR", help="the agent's game folder (never mutated)")
    p_score.add_argument("--attempt", type=int, default=1, metavar="K", help="the attempt number (default 1)")
    p_score.add_argument("--claim", default=None, metavar="FILE", help="the claim file (default: <workspace>/bench-claim.json)")
    p_score.add_argument("--out", default=None, metavar="FILE", help="JSONL file to append to ('-' = stdout)")
    p_score.set_defaults(func=do_score)

    p_sum = sub.add_parser("summary", parents=[common], help="a markdown table over JSONL records")
    p_sum.add_argument("files", nargs="*", metavar="JSONL", help="records to read (default: tools/bench/results/*.jsonl)")
    p_sum.add_argument("--in", action="append", dest="infile", metavar="FILE", help="a JSONL file to read (repeatable)")
    p_sum.add_argument("--out", default=None, metavar="FILE", help="write the markdown here instead of stdout")
    p_sum.set_defaults(func=do_summary)

    p_self = sub.add_parser("selftest", parents=[common], help="prove the runner: bad tasks fail, good ones pass")
    p_self.set_defaults(func=do_selftest)

    return parser


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help(sys.stderr)
        return 2
    try:
        return int(args.func(args))
    except BenchError as exc:
        eprint(f"bench: {exc}")
        return 2
    except KeyboardInterrupt:
        eprint("bench: interrupted")
        return 130


if __name__ == "__main__":
    sys.exit(main())
