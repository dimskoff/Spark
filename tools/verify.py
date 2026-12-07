"""Run the desktop gate and record evidence for the current Git commit."""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools"
MATRIX = tomllib.loads((TOOLS / "release-matrix.toml").read_text(encoding="utf-8"))
PIN = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
WINDOWS = platform.system() == "Windows"
SUFFIX = ".exe" if WINDOWS else ""
RELEASE = TARGET / "release"
DIST = ROOT / "target/release-gate"
FILES = ["spark" + SUFFIX, "spark-editor" + SUFFIX, "LICENSE", "THIRD_PARTY_LICENSES.md", "README.md"]


def run(*args, cwd=ROOT, env=None, capture=False, timeout=None):
    cmd = [str(arg) for arg in args]
    out = subprocess.run(
        cmd, cwd=cwd, env=env, timeout=timeout, check=False,
        stdout=subprocess.PIPE if capture else None,
    )
    if out.returncode:
        if out.stdout:
            print(out.stdout.decode("utf-8", errors="replace"), flush=True)
        raise ValueError(f"{subprocess.list2cmdline(cmd)} exited with code {out.returncode}")
    return out.stdout.decode("utf-8", errors="replace").strip() if capture else None


class Gate:
    def __init__(self, mode):
        self.report = {
            "sha": run("git", "rev-parse", "HEAD", capture=True),
            "platform": platform.platform(),
            "architecture": platform.machine(),
            "mode": mode,
            "gpu": None,
            "completed": False,
            "passed": False,
            "checks": [],
        }

    def check(self, name, action, *, needs=True, required=True):
        print(f"== {name}", flush=True)
        started = time.monotonic()
        reason = None
        if needs is not True:
            status, reason = "skipped", needs or "prerequisite failed"
        else:
            try:
                reason = action()
                status = "passed"
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                status, reason = "failed", str(error)
        row = dict(name=name, status=status, required=required, seconds=round(time.monotonic() - started, 2))
        if reason is not None:
            row["detail"] = reason
        self.report["checks"].append(row)
        self.save()
        print(f"   {status}" + (f" ({reason})" if reason is not None else ""), flush=True)
        return status == "passed"

    def save(self):
        DIST.mkdir(parents=True, exist_ok=True)
        name = "verify-quick.json" if self.report["mode"] == "quick" else "report.json"
        path = DIST / name
        partial = path.with_suffix(".tmp")
        partial.write_text(json.dumps(self.report, indent=2) + "\n", encoding="utf-8")
        partial.replace(path)
        return path

    def finish(self):
        passed = all(row["status"] == "passed" for row in self.report["checks"] if row["required"])
        self.report.update(completed=True, passed=passed)
        path = self.save()
        print(f"verify ({self.report['mode']}): {'passed' if passed else 'FAILED'} [{self.report['sha']}]")
        print(f"Report: {path}")
        return 0 if passed else 1


def clean(sha):
    if run("git", "rev-parse", "HEAD", capture=True) != sha:
        raise ValueError("HEAD changed during verification")
    status = run("git", "status", "--porcelain", "--untracked-files=all", capture=True)
    if status:
        raise ValueError(f"use a clean checkout\n{status}")


def local_platform():
    arch = platform.machine().lower()
    arch = "x86_64" if arch == "amd64" else arch
    for name, info in MATRIX["platform"].items():
        if (info["os"], info["arch"]) == (platform.system(), arch):
            return name, info
    raise ValueError(f"no desktop gate for {platform.system()}/{arch}")


def file(path):
    if not path.is_file():
        raise ValueError(f"required file missing: {path}")
    return path


def require_scenario(project, name):
    file(project / "tests" / f"{name}.luau")


def check_catalog():
    example_root = ROOT / "examples"
    games = {p.parent.relative_to(example_root).as_posix() for p in example_root.rglob("main.luau")}
    listed_games = set(MATRIX["examples"])
    if games != listed_games:
        raise ValueError(f"example manifest drift: missing {sorted(games - listed_games)}, extra {sorted(listed_games - games)}")
    goldens = {p.stem for p in (example_root / "_golden").glob("*.png")}
    listed_goldens = {entry["golden"] for entry in MATRIX["examples"].values() if "golden" in entry}
    if goldens != listed_goldens:
        raise ValueError(f"golden manifest drift: unlisted {sorted(goldens - listed_goldens)}, missing {sorted(listed_goldens - goldens)}")
    scenarios = {p.relative_to(example_root).as_posix() for p in example_root.glob("**/tests/*.luau")}
    listed_scenarios = {f"{name}/tests/{entry['scenario']}.luau" for name, entry in MATRIX["examples"].items() if "scenario" in entry}
    if scenarios != listed_scenarios:
        raise ValueError(f"scenario manifest drift: unlisted {sorted(scenarios - listed_scenarios)}, missing {sorted(listed_scenarios - scenarios)}")
    return f"{len(games)} examples, {len(scenarios)} scenarios, {len(goldens)} goldens"


def artifact_env(work):
    env = os.environ.copy()
    for key in list(env):
        if key.upper().startswith(("CARGO", "RUST", "SPARK_")):
            del env[key]
    if WINDOWS:
        system = Path(env["SYSTEMROOT"])
        env["PATH"] = os.pathsep.join(map(str, [system / "System32", system]))
    else:
        env["PATH"] = "/usr/bin:/bin"
    env["TMPDIR" if not WINDOWS else "TEMP"] = str(work)
    if WINDOWS:
        env["TMP"] = str(work)
    for tool in ("cargo", "rustc", "rustup"):
        if shutil.which(tool, path=env["PATH"]):
            raise ValueError(f"{tool} is visible in the artifact smoke environment")
    return env


def checksum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def make_archive(path):
    inputs = [file(RELEASE / name) for name in FILES[:2]] + [file(ROOT / name) for name in FILES[2:]]
    if WINDOWS:
        with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for src in inputs:
                archive.write(src, src.name)
    else:
        with tarfile.open(path, "w:gz") as archive:
            for src in [*inputs, file(ROOT / "install.sh")]:
                archive.add(src, arcname=src.name)
    digest = checksum(path)
    # Always LF: the release workflow verifies these files with `sha256sum` on Linux, and a
    # CRLF line makes the parsed filename carry a trailing '\r'.
    path.with_name(path.name + ".sha256").write_text(f"{digest}  {path.name}\n", encoding="ascii", newline="\n")
    return digest


def installer(archive, install, work, env):
    env = {**env, "SPARK_BIN": str(install), "SPARK_NO_PATH": "1"}
    if WINDOWS:
        exe = Path(env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        return [exe, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ROOT / "install.ps1"], {**env, "SPARK_ZIP": str(archive)}
    return ["/bin/sh", ROOT / "install.sh"], {**env, "SPARK_ARCHIVE": str(archive)}


def install_archive(archive, install, work, env):
    command, install_env = installer(archive, install, work, env)
    run(*command, cwd=work, env=install_env, timeout=180)
    pair = [install / name for name in FILES[:2]]
    expected = [checksum(RELEASE / path.name) for path in pair]
    if [checksum(file(path)) for path in pair] != expected:
        raise ValueError("installed pair differs from the release build")
    run(*command, cwd=work, env=install_env, timeout=180)
    broken = work / archive.name
    if WINDOWS:
        with zipfile.ZipFile(broken, "w") as bad:
            bad.write(pair[0], pair[0].name)
            bad.writestr(pair[1].name, b"not an executable")
    else:
        with tarfile.open(broken, "w:gz") as bad:
            bad.add(pair[0], arcname=pair[0].name)
            stub = work / pair[1].name
            stub.write_text("#!/bin/sh\nexit 1\n", encoding="ascii")
            stub.chmod(0o755)
            bad.add(stub, arcname=stub.name)
    command, bad_env = installer(broken, install, work, env)
    bad_result = subprocess.run(command, cwd=work, env=bad_env, check=False, timeout=180)
    if bad_result.returncode == 0 or [checksum(file(path)) for path in pair] != expected:
        raise ValueError("broken archive was accepted or changed the installed pair")
    return "fresh install, reinstall, and rejection of a broken editor"


def check_preview_update(spark, work, env, archive):
    def installed_pair():
        pair = [file(spark.parent / name) for name in FILES[:2]]
        return [(path.stat().st_ino, path.stat().st_mtime_ns, checksum(path)) for path in pair]

    before = installed_pair()
    corrupt = work / f"corrupt-{archive.name}"
    corrupt.write_bytes(b"not a Spark archive\n")
    # Exercise the old local-archive inputs without putting a downloader or shell on PATH.
    empty_path = work / "empty PATH"
    empty_path.mkdir(exist_ok=True)
    override = "SPARK_ZIP" if WINDOWS else "SPARK_ARCHIVE"
    for label, candidate, args in (("unsigned", archive, []), ("corrupt", corrupt, ["v0.1.0", "--json"])):
        local = {**env, "PATH": str(empty_path), "SPARK_BIN": str(spark.parent), "SPARK_NO_PATH": "1", override: str(candidate)}
        proc = subprocess.run([spark, "update", *args], cwd=work, env=local, capture_output=True, encoding="utf-8", timeout=15)
        message = proc.stderr
        if "--json" in args:
            body = json.loads(proc.stdout)
            if (not isinstance(body, dict) or body.get("command") != "update" or body.get("ok") is not False
                    or body.get("exit_code") != 1 or not isinstance(body.get("stderr"), str)):
                raise ValueError(f"unexpected update JSON: {body}")
            message = body["stderr"]
        if proc.returncode != 1 or "self-update is disabled in this preview" not in message:
            raise ValueError(f"preview did not refuse the {label} update: {message.strip()}")
        if installed_pair() != before:
            raise ValueError(f"the {label} update changed the installed pair")
    return "unsigned and corrupt local inputs refused; installed binaries unchanged"


def probe_gpu(spark, work, env, gate):
    proc = subprocess.run([spark, "doctor", "--json"], cwd=work, env=env, timeout=60, capture_output=True, check=False)
    report = json.loads(proc.stdout.decode("utf-8", errors="replace"))
    gpu = next((item for item in report["checks"] if item["name"] == "gpu"), {})
    detail = gpu.get("detail", "doctor did not report an adapter")
    gate.report["gpu"] = detail
    if gpu.get("status") not in {"ok", "warn"}:
        raise ValueError(detail)
    if proc.returncode:
        raise ValueError(f"doctor failed: {report['checks']}")
    return detail


def test_project(spark, project, scenario, work, env):
    require_scenario(project, scenario)
    run(spark, "test", project, cwd=work, env=env, timeout=120)


def find_shell():
    if not WINDOWS:
        return Path("/bin/sh")
    git = shutil.which("git")
    roots = [Path(git).resolve().parent.parent] if git else []
    roots += [Path(os.environ["ProgramFiles"]) / "Git"]
    for root in roots:
        shell = root / "bin/sh.exe"
        if shell.is_file():
            return shell
    raise ValueError("Git for Windows with bin/sh.exe is required for end-to-end")


def check_templates(spark, work, env, gate, installed):
    def template_catalog():
        rejected = subprocess.run(
            [spark, "new", "--template", "release-gate-invalid-template"], cwd=work, env=env,
            capture_output=True, timeout=30, check=False,
        )
        message = rejected.stderr.decode("utf-8", errors="replace")
        match = re.search(r"unknown template '[^']+' \(use ([^)]+)\)", message)
        if rejected.returncode != 1 or not match or set(match[1].split(", ")) != set(MATRIX["templates"]):
            raise ValueError(f"template manifest drift: {message.strip()}")
        return f"{len(MATRIX['templates'])} templates"

    gate.check("template catalog", template_catalog, needs=installed)
    for name, scenario in MATRIX["templates"].items():
        game = work / f"game-{name}"

        def create_and_check():
            run(spark, "new", game, "--template", name, cwd=work, env=env, timeout=30)
            run(spark, "check", game, "--frames", MATRIX["checks"]["check_frames"], cwd=work, env=env, timeout=120)

        created = gate.check(f"template/{name}", create_and_check, needs=installed)
        if scenario:
            gate.check(f"template/{name}/scenario", lambda: test_project(spark, game, scenario, work, env), needs=created)
    return work / "game-scene"


def check_examples(spark, work, env, gate, installed, gpu):
    checks = MATRIX["checks"]
    for name, entry in MATRIX["examples"].items():
        source = ROOT / "examples" / name
        project = work / "examples" / name
        copied = gate.check(f"example/{name}/fixture", lambda: copy_example(source, project), needs=installed)
        gate.check(f"example/{name}", lambda: run(spark, "check", project, "--frames", checks["check_frames"],
                                                 cwd=work, env=env, timeout=120), needs=copied)
        if "scenario" in entry:
            gate.check(f"example/{name}/scenario", lambda: test_project(spark, project, entry["scenario"], work, env), needs=copied)
        if "golden" in entry:
            golden = ROOT / "examples" / "_golden" / f"{entry['golden']}.png"
            gate.check(f"example/{name}/golden",
                       lambda: run(spark, "golden", project, "--golden", file(golden),
                                   "--frames", checks["golden_frames"], "--size", checks["golden_size"],
                                   "--tolerance", checks["golden_tolerance"], "--max-bad", checks["golden_max_bad"],
                                   cwd=work, env=env, timeout=120),
                       needs=copied and gpu or "example fixture or GPU probe failed")


def copy_example(source, project):
    file(source / "main.luau")
    shutil.copytree(source, project, ignore=shutil.ignore_patterns("screenshots", "dist", "spark-crash.log", "error.log"))


def pack_and_launch(spark, scene, work, env):
    output = work / "build output"
    run(spark, "build", scene, "--out", output, cwd=work, env=env, timeout=180)
    elsewhere = work / "outside the project"
    elsewhere.mkdir()
    packed = elsewhere / (scene.name + SUFFIX)
    shutil.copy2(file(output / packed.name), packed)
    screenshot = elsewhere / "packed.png"
    run(packed, "--headless", "--frames", 5, "--screenshot", screenshot, cwd=elsewhere, env=env, timeout=120)
    if file(screenshot).stat().st_size == 0:
        raise ValueError("packed game did not produce an image")
    return "rendered from a directory containing only the exported executable"


def test_gpu(cargo, jobs, env):
    strict = {**env, "SPARK_REQUIRE_GPU_TESTS": "1"}
    output = run(*cargo, "test", "--locked", "--release", "-p", "spark-render", "--lib", "-j", jobs,
                 "--", "--show-output", env=strict, capture=True)
    count = output.count("Spark GPU test initialized")
    if not count:
        raise ValueError("no renderer tests used a GPU")
    return f"{count} renderer tests initialized a GPU"


def analysis_tool():
    """The pinned `luau-lsp` for this platform, downloaded once into target/tools."""
    spec = MATRIX["analysis_tools"]["luau-lsp"]
    name, _ = local_platform()
    entry = spec[name]
    version = spec["version"]
    dest = TARGET / "tools" / f"luau-lsp-{version}"
    dest.mkdir(parents=True, exist_ok=True)
    exe = dest / ("luau-lsp.exe" if WINDOWS else "luau-lsp")
    if not exe.is_file():
        archive = dest / entry["asset"]
        if not archive.is_file():
            url = f"https://github.com/JohnnyMorganz/luau-lsp/releases/download/{version}/{entry['asset']}"
            urllib.request.urlretrieve(url, archive)
        digest = checksum(archive)
        if digest != entry["sha256"]:
            archive.unlink()
            raise ValueError(f"luau-lsp {version} checksum is {digest}, expected {entry['sha256']}")
        with zipfile.ZipFile(archive) as bundle:
            bundle.extractall(dest)
        found = [path for path in dest.rglob(exe.name) if path.is_file()]
        if not found:
            raise ValueError(f"{entry['asset']} has no {exe.name}")
        exe = found[0]
        if not WINDOWS:
            exe.chmod(0o755)
    got = run(exe, "--version", capture=True).strip()
    if got != version:
        raise ValueError(f"luau-lsp is {got}, expected {version}")
    return exe


def install_tools(jobs):
    for name, version in MATRIX["dependency_tools"].items():
        run("cargo", f"+{PIN}", "install", "--locked", name, "--version", version, "-j", jobs)
    print(f"luau-lsp {MATRIX['analysis_tools']['luau-lsp']['version']}: {analysis_tool()}", flush=True)


def workspace_tests(cargo, jobs, env):
    """Run the debug tests and report how many renderer tests actually reached a GPU.

    A silent skip is not a pass: the count is recorded so `verify-quick.json` says whether the
    graphics path was exercised at all, instead of leaving a green result indistinguishable from
    one where every GPU test skipped.
    """
    output = run(*cargo, "test", "--locked", "--workspace", *jobs, "--", "--show-output",
                 env=env, capture=True)
    count = output.count("Spark GPU test initialized")
    if not count:
        return "no renderer test found a GPU adapter (expected on a machine without a GPU)"
    return f"{count} renderer tests initialized a GPU"


def development_checks(gate, cargo, jobs, env):
    gate.check("format", lambda: run(*cargo, "fmt", "--all", "--check", env=env))
    gate.check("Clippy", lambda: run(*cargo, "clippy", "--locked", "--workspace", "--all-targets", *jobs, "--", "-D", "warnings", env=env))
    gate.check("debug workspace tests", lambda: workspace_tests(cargo, jobs, env))


def verify(args):
    gate = Gate("quick" if args.quick else "desktop")
    env = {**os.environ, "CARGO_INCREMENTAL": "0", "CARGO_TARGET_DIR": str(TARGET)}
    cargo = ("cargo", f"+{PIN}")
    jobs = ("-j", args.jobs)
    sha = gate.report["sha"]
    ready = True
    if not args.quick:
        ready = gate.check("clean checkout", lambda: clean(sha))
        if not ready:
            return gate.finish()
        if not gate.check("native platform", lambda: local_platform()[0]):
            return gate.finish()
        gate.check("example and golden catalog", check_catalog)
    gate.check("release verifier regressions", lambda: run(sys.executable, "-B", TOOLS / "test_verify.py"))
    if args.quick:
        development_checks(gate, cargo, jobs, env)
        gate.check("desktop release checks", lambda: None, needs="quick development mode", required=False)
        return gate.finish()

    for name, checks in (("audit", ()), ("deny", ("--locked", "check", "--hide-inclusion-graph", "licenses", "bans", "sources"))):
        gate.check(f"dependency/{name}", lambda: run(*cargo, name, *checks, env=env))
    for package, manifest, features in (
        ("spark-cli", ROOT / "Cargo.toml", ()),
        ("spark-editor", ROOT / "crates/spark-editor/Cargo.toml", ("--features", "gui")),
    ):
        manifest_key = "workspace" if package == "spark-cli" else "package"
        config = tomllib.loads(manifest.read_text(encoding="utf-8"))[manifest_key]
        msrv = config["package"]["rust-version"] if package == "spark-cli" else config["rust-version"]
        version = msrv if msrv.count(".") == 2 else f"{msrv}.0"

        def check_msrv():
            run("rustup", "toolchain", "install", version, "--profile", "minimal", "--no-self-update")
            run("cargo", f"+{version}", "check", "--locked", "-p", package, *features, *jobs,
                env={**env, "CARGO_TARGET_DIR": str(TARGET / ("msrv-" + package.removeprefix("spark-")))})

        gate.check(f"MSRV/{package}/{msrv}", check_msrv)
    built_cli = gate.check("locked release CLI", lambda: run(*cargo, "build", "--locked", "--release", "-p", "spark-cli", *jobs, env=env))
    built_editor = gate.check("locked release GUI editor", lambda: run(*cargo, "build", "--locked", "--release", "-p", "spark-editor",
                                                                     "--features", "gui", *jobs, env=env))
    archive = DIST / local_platform()[1]["archive"]
    archive.parent.mkdir(parents=True, exist_ok=True)
    archive.unlink(missing_ok=True)
    archive.with_name(archive.name + ".sha256").unlink(missing_ok=True)
    packaged = gate.check("release archive", lambda: make_archive(archive), needs=built_cli and built_editor)
    with tempfile.TemporaryDirectory(prefix="spark desktop gate ") as tmp:
        work = Path(tmp)
        install = work / "installed Spark"
        spark, editor = (install / name for name in FILES[:2])
        isolated = {}
        def isolate():
            isolated.update(artifact_env(work))
        isolated_ok = gate.check("artifact environment without Rust on PATH", isolate)
        installed = gate.check("install release archive", lambda: install_archive(archive, install, work, isolated),
                               needs=packaged and isolated_ok)
        gate.check("installed CLI launch", lambda: run(spark, "--version", cwd=work, env=isolated, timeout=30), needs=installed)
        analyzer = {}

        def pinned_analyzer():
            analyzer["path"] = analysis_tool()
            return str(analyzer["path"])

        analyzer_ok = gate.check("pinned type analyzer", pinned_analyzer, needs=installed)
        gate.check(
            "type checking end to end",
            lambda: run(sys.executable, "-B", TOOLS / "e2e/typecheck.py", spark, work, analyzer["path"],
                        cwd=work, env=isolated, timeout=180, capture=True),
            needs=analyzer_ok,
        )
        gate.check("preview self-update refusal", lambda: check_preview_update(spark, work, isolated, archive), needs=installed)
        gpu = gate.check("GPU adapter", lambda: probe_gpu(spark, work, isolated, gate), needs=installed)
        gate.check("locked package checkout and recovery",
                   lambda: run(sys.executable, "-B", TOOLS / "e2e/packages.py", spark,
                               shutil.which("git") or "git", work, cwd=work, env=isolated, timeout=150, capture=True),
                   needs=installed and gpu)
        gate.check("required GPU renderer tests", lambda: test_gpu(cargo, args.jobs, env), needs=gpu)
        scene = check_templates(spark, work, isolated, gate, installed)
        check_examples(spark, work, isolated, gate, installed, gpu)
        game_ready = (scene / "game.toml").is_file()
        gate.check("installed editor opens and renders a project",
                   lambda: run(editor, "--smoke", scene, cwd=work, env=isolated, timeout=120), needs=installed and game_ready)
        gate.check("export and run installed-CLI pack", lambda: pack_and_launch(spark, scene, work, isolated),
                   needs=installed and game_ready and gpu)
        gate.check("CLI and MCP end to end", lambda: run(find_shell(), (TOOLS / "e2e/e2e.sh").as_posix(), spark.as_posix(), timeout=300), needs=installed and gpu)
        gate.check("MCP answers a long tool without blocking the next one",
                   lambda: run(sys.executable, "-B", TOOLS / "e2e/mcp_parallel.py", spark.as_posix(),
                               cwd=work, env=isolated, timeout=180, capture=True),
                   needs=installed and gpu)
    gate.check("release workspace tests", lambda: run(*cargo, "test", "--locked", "--release", "--workspace", *jobs, env=env))
    development_checks(gate, cargo, jobs, env)
    gate.check("checkout unchanged", lambda: clean(sha))
    return gate.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--quick", action="store_true")
    mode.add_argument("--matrix", action="store_true", help="print the GitHub Actions runner matrix")
    mode.add_argument("--install-tools", action="store_true", help="install the pinned Cargo dependency checkers")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    if args.matrix:
        print(json.dumps({"include": [dict(name=name, **info) for name, info in MATRIX["platform"].items()]}))
        return 0
    if args.install_tools:
        install_tools(args.jobs)
        return 0
    return verify(args)


if __name__ == "__main__":
    sys.exit(main())
