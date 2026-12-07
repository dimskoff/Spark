"""Installed-CLI acceptance for `spark check --types`: the pinned analyzer catches what names cannot."""

import json
import os
import subprocess
import sys
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check(spark, work, analyzer):
    analyzer = Path(analyzer)
    env = os.environ.copy()
    env["PATH"] = str(analyzer.parent) + os.pathsep + env.get("PATH", "")

    def run(*argv, code=0, env=env):
        proc = subprocess.run(argv, cwd=work, env=env, capture_output=True, encoding="utf-8", errors="replace", timeout=60)
        require(proc.returncode == code,
                f"{subprocess.list2cmdline(argv)}: wanted {code}, got {proc.returncode}\n{proc.stdout}\n{proc.stderr}")
        return proc

    game = work / "type game"
    run(spark, "new", game, "--template", "empty")

    # Both files are valid names and valid runtime code, so the static and startup checks pass. Only the
    # type checker knows that `pressed` wants a Key, not any string, and that a Color is not a number.
    # `Key` and `ParticleSpec` are exported aliases: a game can annotate them, and a wrong value is caught.
    broken = """--!strict
local key: Key = "nope"
local spec: ParticleSpec = { rate = "fast" }
local c: Color = 5
local s = "space"
if false and input.pressed(s) then end
function update(dt) end
"""
    (game / "main.luau").write_text(broken, encoding="utf-8")

    plain = json.loads(run(spark, "check", game, "--frames", "0", "--json", code=0).stdout)
    require(plain["ok"] is True, f"the static check already failed: {plain}")

    bad = json.loads(run(spark, "check", game, "--types", "--frames", "0", "--json", code=1).stdout)
    require(bad["ok"] is False, f"the type checker accepted a broken game: {bad}")
    types = bad["types"]
    require(types["requested"] is True and types["ran"] is True and types["tool"] == "luau-lsp",
            f"the report does not say which analysis ran: {types}")
    require(types["version"], f"the analyzer version is missing: {types}")
    messages = " ".join(error["message"] for error in bad["errors"])
    require("Expected this to be" in messages, f"the wrong key was not reported: {messages}")
    require("Color" in messages, f"the typed value was not reported: {messages}")
    require("number" in messages, f"the wrong particle option was not reported: {messages}")

    clean = """--!strict
local key: Key = "space"
if input.pressed(key) then end
local spec: ParticleSpec = { rate = 1, ["local"] = true }
local _ = spec
local c: Color = Color.rgb(1, 0, 0)
local _ = c
function update(dt) end
"""
    (game / "main.luau").write_text(clean, encoding="utf-8")
    good = json.loads(run(spark, "check", game, "--types", "--frames", "0", "--json", code=0).stdout)
    require(good["ok"] is True and good["types"]["ran"] is True, f"the clean game was not accepted: {good}")

    # A missing analyzer is an error, never a silent green check.
    empty = work / "no-analyzer"
    empty.mkdir(exist_ok=True)
    missing = json.loads(run(spark, "check", game, "--types", "--frames", "0", "--json", code=1,
                             env={**env, "PATH": str(empty)}).stdout)
    require(missing["types"]["ran"] is False, f"a missing analyzer reported a run: {missing}")
    require(any("luau-lsp" in error["message"] for error in missing["errors"]),
            f"a missing analyzer was not an error: {missing}")


if __name__ == "__main__":
    check(sys.argv[1], Path(sys.argv[2]), sys.argv[3])
