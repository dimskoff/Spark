#!/usr/bin/env python3
"""Evaluator acceptance (owner: benchmark, not the game) for task 14: destroying the box makes an
explosion that is visible for a moment and then gone.

Run: python accept/check.py   (SPARK_BIN, GAME, SEED and APPDATA come from the environment)

There is no particle count in spark inspect --json and spark test cannot see pixels, so the only
objective surface is the picture. Three frames of the same run are compared with spark diff:

  before   -- no input, the box is still there
  after    -- the box is destroyed and its particles are alive
  expired  -- the particles have expired

The explosion must be a transient: the "after" frame differs from both neighbours, the "expired"
frame is much closer to "before" than "after" is (only the removed box is missing), and the box is
gone from the scene afterwards (spark inspect).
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
TIMEOUT = 600

# The box has to be destroyed by the game. The prompt does not name the input, so the evaluator presses
# the keys a "break this" interaction would use (space / e / f / enter) and a left click on the screen
# centre, spread over a few frames.
INPUT_EVENTS = [
    "6 mouse 640 360",
    "10 key down space",
    "10 mouse_button down left",
    "14 key up space",
    "14 mouse_button up left",
    "16 key down e",
    "18 key up e",
    "20 key down f",
    "22 key up f",
    "24 key down enter",
    "26 key up enter",
]

problems = []


def say(line):
    print(line, flush=True)


def fail(message):
    problems.append(message)
    say("FAIL  " + message)


def ok(message):
    say("ok    " + message)


def run(argv, cwd=None):
    try:
        done = subprocess.run(
            [str(part) for part in argv],
            cwd=cwd or GAME,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=TIMEOUT,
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


def tail(text, lines=6):
    rows = [row for row in (text or "").strip().splitlines() if row.strip()]
    return "\n".join(rows[-lines:])


def names_of(report):
    objects = (report or {}).get("scene", {}).get("objects") or []
    names = []
    for item in objects:
        if isinstance(item, dict) and item.get("name"):
            names.append(str(item["name"]))
    return names


def diff(a, b):
    """bad_fraction + mean_error of two pictures, or None when spark diff could not compare them."""
    code, out, err = run([BIN, "diff", a, b, "--json"])
    report = first_json(out)
    if report is None:
        fail(f"spark diff could not compare {Path(a).name} and {Path(b).name} (exit {code}): {tail(err) or tail(out)}")
        return None
    return {
        "exit": code,
        "same": code == 0,
        "bad_fraction": float(report.get("bad_fraction") or 0.0),
        "mean_error": float(report.get("mean_error") or 0.0),
    }


def main():
    scratch = Path(tempfile.mkdtemp(prefix="spark-bench-14-"))
    input_file = scratch / "destroy.txt"
    input_file.write_text("\n".join(INPUT_EVENTS) + "\n", encoding="utf-8")
    before_png = scratch / "before.png"
    after_png = scratch / "after.png"
    expired_png = scratch / "expired.png"

    say(f"task 14: game={GAME} bin={BIN} seed={SEED}")

    code, out, err = run([BIN, "inspect", GAME, "--frames", "4", "--seed", SEED, "--json"])
    report = first_json(out)
    if code != 0 or report is None:
        fail(f"spark inspect failed (exit {code}): {tail(err) or tail(out)}")
        return 1
    if "box" not in names_of(report):
        fail("the scene has no object named 'box' at frame 4 (names: " + ", ".join(sorted(set(names_of(report)))) + ")")
        return 1
    ok("the scene has an object named 'box'")

    code, out, err = run([BIN, "inspect", GAME, "--frames", "30", "--seed", SEED, "--input", str(input_file), "--json"])
    report_after = first_json(out)
    if code != 0 or report_after is None:
        fail(f"spark inspect with the destroy input failed (exit {code}): {tail(err) or tail(out)}")
        return 1

    shots = [
        ("before", before_png, ["--frames", "6", "--out", str(before_png)]),
        ("after", after_png, ["--frames", "32", "--input", str(input_file), "--out", str(after_png)]),
        ("expired", expired_png, ["--frames", "150", "--input", str(input_file), "--out", str(expired_png)]),
    ]
    for label, path, extra in shots:
        code, out, err = run([BIN, "screenshot", GAME, "--seed", SEED, "--json", *extra])
        if code != 0 or not path.is_file():
            fail(f"spark screenshot ({label}) failed (exit {code}): {tail(err) or tail(out)}")
            return 1
    ok("three frames rendered: before the explosion, just after it, and after the particles expired")

    if "box" in names_of(report_after):
        fail("the box is still in the scene at frame 30: nothing was destroyed (names: " + ", ".join(sorted(set(names_of(report_after)))) + ")")
    else:
        ok("the box is gone from the scene after the destroy input")

    before_after = diff(str(before_png), str(after_png))
    after_expired = diff(str(after_png), str(expired_png))
    before_expired = diff(str(before_png), str(expired_png))
    if before_after is None or after_expired is None or before_expired is None:
        return 1
    for label, value in (
        ("before vs after", before_after),
        ("after vs expired", after_expired),
        ("before vs expired", before_expired),
    ):
        say(f"      {label}: bad_fraction={value['bad_fraction']:.4f} mean_error={value['mean_error']:.4f}")

    # 1. the explosion is visible: the frame just after the destruction changed a real part of the picture
    if before_after["same"] or before_after["bad_fraction"] < 0.02:
        fail(
            "the frame just after the destruction is (almost) the same as the frame before it: "
            f"bad_fraction={before_after['bad_fraction']:.4f}, need at least 0.02 - no explosion was drawn"
        )
    else:
        ok("the explosion changes the picture (bad_fraction %.4f of the frame)" % before_after["bad_fraction"])

    # 2. the explosion is gone again: after the particles expired the picture changed back, only the box is missing
    if after_expired["same"] or after_expired["bad_fraction"] < 0.01:
        fail(
            "the picture did not change after the particles expired: "
            f"bad_fraction={after_expired['bad_fraction']:.4f}, need at least 0.01 - nothing was drawn for a moment only"
        )
    else:
        ok("the explosion is gone again: after vs expired differs (bad_fraction %.4f)" % after_expired["bad_fraction"])

    # 3. the permanent change (the removed box) is smaller than the transient (the explosion)
    if before_expired["bad_fraction"] >= before_after["bad_fraction"]:
        fail(
            "the expired frame differs from the frame before the explosion at least as much as the "
            f"explosion frame does ({before_expired['bad_fraction']:.4f} vs {before_after['bad_fraction']:.4f}): "
            "the change was not a transient"
        )
    else:
        ok("the explosion frame differs from the frame before it more than the expired frame does "
           f"({before_after['bad_fraction']:.4f} vs {before_expired['bad_fraction']:.4f})")

    if problems:
        say("")
        say(f"task 14 acceptance: FAILED ({len(problems)} problem(s))")
        return 1
    say("")
    say("task 14 acceptance: PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())