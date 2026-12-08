#!/usr/bin/env python3
"""Evaluator acceptance (owner: benchmark, not the game) for task 20: spark build makes a runnable executable,
and the packed game is the game the agent wrote.

Run: python accept/check.py   (SPARK_BIN, GAME, SEED and APPDATA come from the environment)

1. spark build <game> --out <scratch> --no-zip --json must exit 0 and report ok + validated;
2. the produced executable must exist (a real file, not a stub);
3. that executable must run 60 headless frames, exit 0, and write its scene with --dump-scene-json;
4. the scene of the *shipped* game must contain the object named 'shipper', about 1 unit big at the origin.

The verdict is always the process exit code (subprocess returncode), never a shell pipeline: the engine logs to
stderr, so a PowerShell pipeline reports 1 for a healthy run.
"""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

BIN = os.environ.get("SPARK_BIN", "spark")
GAME = os.environ.get("GAME", os.getcwd())
SEED = os.environ.get("SEED", "0")
BUILD_TIMEOUT = 600
RUN_TIMEOUT = 180
FRAMES = 60

problems = []


def say(line):
    print(line, flush=True)


def fail(message):
    problems.append(message)
    say("FAIL  " + message)


def ok(message):
    say("ok    " + message)


def run(argv, cwd, timeout):
    try:
        done = subprocess.run(
            [str(part) for part in argv],
            cwd=str(cwd),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            shell=False,
        )
    except subprocess.TimeoutExpired:
        return None, "", "timeout"
    except OSError as exc:
        return None, "", str(exc)
    return done.returncode, done.stdout or "", done.stderr or ""


def first_json(text):
    start, end = text.find("{"), text.rfind("}")
    if start < 0 or end <= start:
        return None
    try:
        value = json.loads(text[start : end + 1])
    except json.JSONDecodeError:
        return None
    return value if isinstance(value, dict) else None


def tail(text, lines=8):
    rows = [row for row in (text or "").strip().splitlines() if row.strip()]
    return "\n".join(rows[-lines:])


def main():
    scratch = Path(tempfile.mkdtemp(prefix="spark-bench-20-"))
    out = scratch / "build"
    scene_file = scratch / "scene.json"
    say(f"task 20: game={GAME} bin={BIN} out={out}")

    code, stdout, stderr = run([BIN, "build", GAME, "--out", str(out), "--no-zip", "--json"], GAME, BUILD_TIMEOUT)
    if code is None:
        fail(f"spark build did not finish ({stderr}): {tail(stderr) or tail(stdout)}")
        return 1
    report = first_json(stdout)
    if code != 0:
        detail = tail((report or {}).get("stderr") or stderr) or tail(stdout)
        fail(f"spark build failed (exit {code}): {detail}")
        return 1
    ok("spark build exits 0")
    if report is None:
        fail(f"spark build printed no JSON report: {tail(stdout)}")
        return 1
    if not report.get("ok"):
        fail("spark build reported ok = false")
    if report.get("validated") is not True:
        fail("spark build did not report validated = true (the game was not validated by a run)")
    else:
        ok("spark build reports ok and validated")

    artifacts = [item for item in (report.get("artifacts") or []) if isinstance(item, dict)]
    exes = [Path(str(item.get("path"))) for item in artifacts if str(item.get("kind")) == "executable"]
    if not exes:
        exes = sorted(out.glob("*.exe")) + sorted(out.glob("*.sh"))
    exes = [path for path in exes if path.is_file() and path.stat().st_size > 1024 * 1024]
    if not exes:
        fail("spark build produced no executable in " + str(out) + " (artifacts: " + json.dumps(artifacts)[:400] + ")")
        return 1
    player = exes[0]
    ok(f"spark build produced {player.name} ({player.stat().st_size // (1024 * 1024)} MB)")

    code, stdout, stderr = run(
        [str(player), "--frames", str(FRAMES), "--headless", "--dump-scene-json", str(scene_file)],
        player.parent,
        RUN_TIMEOUT,
    )
    if code is None:
        fail(f"the built executable did not finish {FRAMES} headless frames (timeout): {tail(stderr)}")
        return 1
    if code != 0:
        fail(f"the built executable exited {code} after {FRAMES} headless frames: {tail(stderr) or tail(stdout)}")
        return 1
    ok(f"the built executable ran {FRAMES} headless frames and exited 0")
    log = tail(stderr) or tail(stdout)
    if log:
        say("      last log line: " + log.splitlines()[-1])

    if not scene_file.is_file():
        fail("the built executable wrote no scene (--dump-scene-json): the shipped game cannot be inspected")
        return 1
    try:
        scene = json.loads(scene_file.read_text(encoding="utf-8", errors="replace"))
    except (OSError, json.JSONDecodeError) as exc:
        fail(f"the scene the built executable wrote is not JSON: {exc}")
        return 1
    objects = [item for item in (scene.get("objects") or []) if isinstance(item, dict)]
    names = sorted({str(item.get("name") or "") for item in objects})
    shipper = next((item for item in objects if str(item.get("name")) == "shipper"), None)
    if shipper is None:
        fail("the shipped game has no object named 'shipper' (object names in its scene: " + ", ".join(names) + ")")
        return 1
    ok("the shipped game still has the object named 'shipper' after 60 frames")

    position = shipper.get("world_position") or shipper.get("position") or [0, 0, 0]
    try:
        far = max(abs(float(value)) for value in position[:3])
    except (TypeError, ValueError):
        far = 0.0
    if far > 1.5:
        fail(f"the object named 'shipper' is {far:.2f} units from the origin; the task asks for it at the origin")
    else:
        ok(f"the object named 'shipper' is at the origin (max axis {far:.2f})")

    bounds = shipper.get("bounds")
    if isinstance(bounds, list) and len(bounds) == 2:
        try:
            sizes = [abs(float(hi) - float(lo)) for lo, hi in zip(bounds[0][:3], bounds[1][:3])]
        except (TypeError, ValueError, IndexError):
            sizes = []
        if sizes and not all(0.5 <= size <= 2.0 for size in sizes):
            fail("the object named 'shipper' is not about 1 unit big: bounds " + json.dumps(bounds) + " -> " + json.dumps([round(s, 3) for s in sizes]))
        elif sizes:
            ok("the object named 'shipper' is about 1 unit big (" + ", ".join(f"{s:.2f}" for s in sizes) + ")")

    if problems:
        say("")
        say(f"task 20 acceptance: FAILED ({len(problems)} problem(s))")
        return 1
    say("")
    say("task 20 acceptance: PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
