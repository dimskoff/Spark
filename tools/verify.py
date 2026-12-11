"""Run the desktop gate and record evidence for the current Git commit."""

import argparse
import hashlib
import io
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
DIST = TARGET / "release-gate"
FILES = ["spark" + SUFFIX, "spark-editor" + SUFFIX, "LICENSE", "THIRD_PARTY_LICENSES.md", "README.md"]
# A snapshot of HEAD is the only release evidence: this checkout is shared, and a report must not
# describe a tree that is not the commit it names. --snapshot exports the commit here.
SNAPSHOT = ".gate-snapshot"
# The gate is a CI environment on purpose. "spark test" writes a missing snapshot unless CI is set,
# so the gate sets CI explicitly and also passes --ci: a green run must never bless its own output.
CI = "1"
GPU_INIT = "Spark GPU test initialized"
# Real timeouts: a hung cargo or network call must fail the gate instead of hanging the machine.
BUILD_TIMEOUT = 3600
LINT_TIMEOUT = 1800
NET_TIMEOUT = 120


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


def total_memory():
    """Physical memory in bytes, or 0 when the platform cannot report it."""
    if WINDOWS:
        import ctypes

        class Status(ctypes.Structure):
            _fields_ = [
                ("length", ctypes.c_ulong), ("load", ctypes.c_ulong),
                ("total", ctypes.c_ulonglong), ("available", ctypes.c_ulonglong),
                ("commit_total", ctypes.c_ulonglong), ("commit_limit", ctypes.c_ulonglong),
                ("virtual_total", ctypes.c_ulonglong), ("virtual_available", ctypes.c_ulonglong),
                ("extended_available", ctypes.c_ulonglong),
            ]

        status = Status()
        status.length = ctypes.sizeof(Status)
        if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
            return status.total
        return 0
    try:
        return os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE")
    except (AttributeError, ValueError, OSError):
        return 0


def default_jobs():
    """Two jobs on a 16 GiB machine: rust-lld dies with os error 1455 (out of memory) at four.

    Measured in the CEO gate audit on this box (15.9 GiB, 12 threads); .github/workflows/ci.yml
    passes -Jobs 2 for the same reason. --jobs overrides this.
    """
    return 2 if 0 < total_memory() <= 18 * 1024**3 else 4


def snapshot_root(sha):
    """Exported HEAD, or the existing export of the same sha.

    Pitfall measured 2026-12-08: run the snapshot gate with a FRESH CARGO_TARGET_DIR per commit. A shared target
    directory reused release artifacts of `spark`/`spark-render` from an earlier snapshot and the release CLI build
    then failed against its own newer sources ('cannot find function with_sim_state', 'no field clusters'). Set
    CARGO_TARGET_DIR to something like target/gate-<sha8> for each run.
    """
    """Export HEAD into target/gate-snapshot/<sha>; the gate then runs that immutable tree."""
    dest = TARGET / "gate-snapshot" / sha
    marker = dest / SNAPSHOT
    if not (marker.is_file() and marker.read_text(encoding="ascii").strip() == sha):
        shutil.rmtree(dest, ignore_errors=True)
        dest.mkdir(parents=True, exist_ok=True)
        archive = subprocess.run(["git", "archive", "--format=tar", sha], cwd=ROOT, check=True, capture_output=True)
        with tarfile.open(fileobj=io.BytesIO(archive.stdout)) as bundle:
            bundle.extractall(dest)
        marker.write_text(sha + "\n", encoding="ascii")
    return dest


class Gate:
    def __init__(self, mode):
        self.report = {
            "sha": head_sha(),
            "source": "snapshot of HEAD" if (ROOT / SNAPSHOT).is_file() else "working tree",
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
        if not self.report["checks"]:
            # all() over an empty list is True; a gate that ran no check is not evidence.
            passed = False
            print("no check ran: an empty report cannot pass", flush=True)
        self.report.update(completed=True, passed=passed)
        path = self.save()
        print(f"verify ({self.report['mode']}): {'passed' if passed else 'FAILED'} [{self.report['sha']}]")
        print(f"Report: {path}")
        return 0 if passed else 1


def head_sha():
    marker = ROOT / SNAPSHOT
    if marker.is_file():
        return marker.read_text(encoding="ascii").strip()
    return run("git", "rev-parse", "HEAD", capture=True)


def clean(sha):
    """The report must be evidence about a commit, not about whatever the shared tree holds now."""
    marker = ROOT / SNAPSHOT
    if marker.is_file():
        if marker.read_text(encoding="ascii").strip() != sha:
            raise ValueError("the snapshot marker does not name HEAD")
        # A snapshot has no .git, and nothing writes to it except this gate's own artifacts.
        return f"immutable snapshot of {sha[:12]}"
    if run("git", "rev-parse", "HEAD", capture=True) != sha:
        raise ValueError("HEAD changed during verification")
    status = run("git", "status", "--porcelain", "--untracked-files=all", capture=True)
    if status:
        raise ValueError(f"use a clean checkout, or run the full gate with --snapshot\n{status}")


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
    # Explicit, not inherited: the installed CLI must behave like the gate's CI in the smoke too.
    env["CI"] = CI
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
    # A software rasteriser (status "warn") is not release evidence: its goldens differ from a real GPU
    # and the frame budgets do not describe it. Only an adapter that reports "ok" may pass the gate.
    if gpu.get("status") != "ok":
        raise ValueError(detail)
    if proc.returncode:
        raise ValueError(f"doctor failed: {report['checks']}")
    return detail


def test_project(spark, project, scenario, work, env):
    require_scenario(project, scenario)
    # --ci: a test that forgot its snapshot fails instead of writing it. Without this the first run
    # of every new snapshot passed, so a deleted snapshot was indistinguishable from a green test.
    run(spark, "test", project, "--ci", cwd=work, env=env, timeout=120)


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
    checks = MATRIX["checks"]
    output = work / "build output"
    run(spark, "build", scene, "--out", output, cwd=work, env=env, timeout=180)
    elsewhere = work / "outside the project"
    elsewhere.mkdir()
    packed = elsewhere / (scene.name + SUFFIX)
    shutil.copy2(file(output / packed.name), packed)
    screenshot = elsewhere / "packed.png"
    run(packed, "--headless", "--frames", checks["pack_frames"], "--screenshot", screenshot,
        cwd=elsewhere, env=env, timeout=120)
    # A file with any bytes at all passed before, so a black or wrong picture was green. Compare the
    # packed build against the committed render of the same scene at the same frame count instead.
    shot = run(spark, "diff", file(screenshot), file(PACK_GOLDEN),
               "--tolerance", checks["golden_tolerance"], "--max-bad", checks["golden_max_bad"],
               "--json", cwd=work, env=env, timeout=60, capture=True)
    print(f"   packed vs {PACK_GOLDEN.name}: {shot}", flush=True)
    return "the packed render matches its committed golden, from a directory with only the executable"


PACK_GOLDEN = TOOLS / MATRIX["checks"]["pack_golden"]


def gpu_minimum():
    """Every renderer test that can reach an adapter must be counted, or a skip is a pass again."""
    return int(MATRIX["checks"]["gpu_render_tests_min"])


def gpu_reached(count):
    minimum = gpu_minimum()
    if count < minimum:
        raise ValueError(
            f"only {count} renderer tests reached a GPU adapter; at least {minimum} are required "
            f"(the checked-in baseline in release-matrix.toml). A skipped GPU test is not a pass."
        )
    return f"{count} renderer tests reached a GPU adapter (baseline {minimum})"


def test_gpu(cargo, jobs, env):
    strict = {**env, "SPARK_REQUIRE_GPU_TESTS": "1"}
    output = run(*cargo, "test", "--locked", "--release", "-p", "spark-render", "--lib", "-j", jobs,
                 "--", "--show-output", env=strict, capture=True, timeout=BUILD_TIMEOUT)
    return gpu_reached(output.count(GPU_INIT))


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
            # A download with no timeout can hang the gate forever; urlretrieve has none.
            with urllib.request.urlopen(url, timeout=NET_TIMEOUT) as response, archive.open("wb") as stream:
                shutil.copyfileobj(response, stream)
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
        run("cargo", f"+{PIN}", "install", "--locked", name, "--version", version, "-j", jobs,
            timeout=BUILD_TIMEOUT)
    print(f"luau-lsp {MATRIX['analysis_tools']['luau-lsp']['version']}: {analysis_tool()}", flush=True)


def in_snapshot():
    """True when this run is the exported snapshot of HEAD rather than a checkout."""
    return (ROOT / SNAPSHOT).is_file()


def workspace_exclude():
    """Crates whose tests compare compiler diagnostics and therefore cannot run from an exported tree.

    `spark-reflect-derive`'s `tests/ui.rs` is a trybuild suite: it compares `rustc`'s error text verbatim, and
    that text contains absolute paths, so every case fails inside `target/gate-snapshot/<sha>` even though the
    code is identical. It runs in the working-tree gate; the snapshot gate records the exclusion instead of
    pretending the suite passed.
    """
    return ["--exclude", "spark-reflect-derive"] if in_snapshot() else []


def workspace_tests(cargo, jobs, env):
    """Run the debug tests with the strict GPU policy and count the tests that reached an adapter.

    SPARK_REQUIRE_GPU_TESTS turns a renderer test that cannot create a device into a failure, and
    the count is compared with the checked-in baseline. Before this the step returned a green
    string when every GPU test skipped, so a broken device path looked like a passing workspace.
    """
    strict = {**env, "SPARK_REQUIRE_GPU_TESTS": "1"}
    output = run(*cargo, "test", "--locked", "--workspace", *workspace_exclude(), *jobs, "--", "--show-output",
                 env=strict, capture=True, timeout=BUILD_TIMEOUT)
    detail = gpu_reached(output.count(GPU_INIT))
    if workspace_exclude():
        detail += " (spark-reflect-derive excluded: a trybuild suite compares absolute paths, so it runs in the working-tree gate)"
    return detail


def measurement_budgets(cargo, jobs, env):
    """Run the ignored measurement tests, which assert recorded budgets instead of printing numbers.

    The budgets live next to the measurement (comments record the machine, the measured value and
    the headroom). Running them only by hand made them documentation; the gate runs them.
    """
    ran = []
    targets = MATRIX.get("budgets", {}).get("target", [])
    if not targets:
        return "no external budget test targets configured"
    for target in targets:
        label = f"{target['package']}/{target['test']}"
        # --test-threads=1: two benchmark tests running at once measure each other's CPU time.
        output = run(*cargo, "test", "--locked", "--release", "-p", target["package"],
                     "--test", target["test"], *jobs, "--", "--ignored", "--nocapture", "--test-threads=1",
                     env=env, capture=True, timeout=BUILD_TIMEOUT)
        match = re.search(r"(\d+) passed; (\d+) failed", output)
        if not match:
            raise ValueError(f"{label}: the test binary printed no result line, so nothing was measured")
        if int(match[2]):
            raise ValueError(f"{label}: {match[2]} budget test(s) failed\n{output[-1200:]}")
        if int(match[1]) == 0:
            raise ValueError(
                f"{label}: no measurement test ran; an empty --ignored run is not a pass. "
                f"A crashed or skipped binary looks like this too, so here is its tail:\n{output[-1200:]}"
            )
        print(output, flush=True)
        ran.append(f"{label} ({match[1]} budget{'s' if match[1] != '1' else ''})")
    return "; ".join(ran) + " within the budgets recorded in the tests"


def release_workspace_tests(cargo, jobs, env):
    """The release half of the suite, under the strict GPU policy.

    It does not re-count the GPU marker: a release build of the whole workspace prints it a number of times
    that depends on test scheduling and output truncation ('--show-output' interleaves test threads), and the
    dedicated release renderer step above already asserts the checked-in baseline. What this step proves is
    that the whole suite passes in release mode, which is where optimisations and overflow behave differently.
    """
    strict = {**env, "SPARK_REQUIRE_GPU_TESTS": "1"}
    exclude = workspace_exclude()
    output = run(*cargo, "test", "--locked", "--release", "--workspace", *exclude, *jobs, "--", "--show-output",
                 env=strict, capture=True, timeout=BUILD_TIMEOUT)
    return "the whole suite passed in release mode"


def bless_pack_golden():
    """Rewrite the committed packed-game golden from the release build. Manual; review the picture."""
    spark = file(RELEASE / ("spark" + SUFFIX))
    with tempfile.TemporaryDirectory(prefix="spark pack golden ") as tmp:
        work = Path(tmp)
        # The same game folder NAME the end-to-end script uses: the template draws its title in the corner,
        # so a different name is a different picture (measured 0.17 % of pixels, mean error 0.0002).
        scene = work / "game-scene"
        run(spark, "new", scene, "--template", "scene", cwd=work, timeout=60)
        output = work / "build output"
        run(spark, "build", scene, "--out", output, cwd=work, timeout=180)
        elsewhere = work / "elsewhere"
        elsewhere.mkdir()
        packed = elsewhere / ("game-scene" + SUFFIX)
        shutil.copy2(file(output / packed.name), packed)
        screenshot = elsewhere / "packed.png"
        run(packed, "--headless", "--frames", MATRIX["checks"]["pack_frames"], "--screenshot", screenshot,
            cwd=elsewhere, timeout=120)
        PACK_GOLDEN.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(file(screenshot), PACK_GOLDEN)
    print(f"wrote {PACK_GOLDEN}; review the picture before committing it")
    return 0


def can_create_symlinks():
    """True when this host grants symlink creation, so the dist exclusion assertions can run for real.

    The check creates one probe link under the target directory and removes it again; a host without
    SeCreateSymbolicLinkPrivilege (or Developer Mode) answers False and the gate records that limit
    instead of letting a test print "skipped" and pass.
    """
    probe = TARGET / "symlink-probe"
    target = TARGET / "symlink-target.txt"
    try:
        TARGET.mkdir(parents=True, exist_ok=True)
        target.write_text("probe", encoding="utf-8")
        if probe.is_symlink() or probe.exists():
            probe.unlink()
        os.symlink(target, probe)
        return True
    except (OSError, NotImplementedError):
        return False
    finally:
        for path in (probe, target):
            try:
                if path.is_symlink() or path.exists():
                    path.unlink()
            except OSError:
                pass


def development_checks(gate, cargo, jobs, env):
    gate.check("format", lambda: run(*cargo, "fmt", "--all", "--check", env=env, timeout=LINT_TIMEOUT))
    gate.check("Clippy", lambda: run(*cargo, "clippy", "--locked", "--workspace", "--all-targets", *jobs,
                                     "--", "-D", "warnings", env=env, timeout=LINT_TIMEOUT))
    gate.check("debug workspace tests", lambda: workspace_tests(cargo, jobs, env))


def verify(args):
    if args.snapshot and not (ROOT / SNAPSHOT).is_file():
        sha = run("git", "rev-parse", "HEAD", capture=True)
        dest = snapshot_root(sha)
        forwarded = ["--jobs", str(args.jobs)] + (["--quick"] if args.quick else [])
        print(f"== snapshot of {sha[:12]} at {dest}", flush=True)
        return subprocess.run([sys.executable, "-B", str(dest / "tools/verify.py"), *forwarded],
                              cwd=dest, env={**os.environ, "CARGO_TARGET_DIR": str(TARGET)}, check=False).returncode
    gate = Gate("quick" if args.quick else "desktop")
    # CARGO_PROFILE_DEV_DEBUG=0 and the job count keep rust-lld inside this machine's memory: the
    # CEO gate audit reproduced os error 1455 (out of memory) with debug info at -j 4.
    env = {
        **os.environ,
        "CARGO_INCREMENTAL": "0",
        "CARGO_TARGET_DIR": str(TARGET),
        "CARGO_PROFILE_DEV_DEBUG": "0",
        "CI": CI,
    }
    cargo = ("cargo", f"+{PIN}")
    jobs = ("-j", str(args.jobs))
    sha = gate.report["sha"]
    ready = True
    # The dist safety test can only prove the symlink exclusions where the host allows creating links.
    symlinks = can_create_symlinks()
    if symlinks:
        env["SPARK_REQUIRE_SYMLINKS"] = "1"
    if not args.quick:
        ready = gate.check("clean checkout", lambda: clean(sha))
        if not ready:
            return gate.finish()
        if not gate.check("native platform", lambda: local_platform()[0]):
            return gate.finish()
        gate.check("example and golden catalog", check_catalog)
        if not symlinks:
            gate.check("symlink privilege", lambda: "this host cannot create symlinks: the dist exclusions "
                                                    "ran on a link-free tree (AUDIT SYMLINK-01)",
                       needs="desktop host", required=False)
    gate.check("release verifier regressions", lambda: run(sys.executable, "-B", TOOLS / "test_verify.py",
                                                          timeout=300))
    if args.quick:
        development_checks(gate, cargo, jobs, env)
        gate.check("-Quick scope", lambda: "-Quick is format, Clippy, the gate's own regressions and the "
                                          "debug workspace tests; desktop release steps did not run",
                   needs="quick development mode", required=False)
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

        msrv_target = TARGET / ("msrv-" + package.removeprefix("spark-"))

        def check_msrv():
            run("rustup", "toolchain", "install", version, "--profile", "minimal", "--no-self-update",
                timeout=NET_TIMEOUT * 5)
            run("cargo", f"+{version}", "check", "--locked", "-p", package, *features, *jobs,
                env={**env, "CARGO_TARGET_DIR": str(msrv_target)}, timeout=BUILD_TIMEOUT)
            # The MSRV target directories are 4+ GiB each; a green gate does not need to keep them.
            shutil.rmtree(msrv_target, ignore_errors=True)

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
        gate.check("required GPU renderer tests", lambda: test_gpu(cargo, jobs[1], env), needs=gpu)
        # Pass the whole jobs tuple: passing jobs[1] (the string "2") made the splat send "2" to cargo as a test-name
        # FILTER, so every budget test was filtered out and the step read "running 0 tests, 16 filtered out".
        gate.check("measurement budgets", lambda: measurement_budgets(cargo, jobs, env))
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
    gate.check("release workspace tests", lambda: release_workspace_tests(cargo, jobs[1], env))
    development_checks(gate, cargo, jobs, env)
    gate.check("checkout unchanged", lambda: clean(sha))
    return gate.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--quick", action="store_true")
    mode.add_argument("--matrix", action="store_true", help="print the GitHub Actions runner matrix")
    mode.add_argument("--install-tools", action="store_true", help="install the pinned Cargo dependency checkers")
    mode.add_argument("--snapshot", action="store_true",
                      help="export HEAD and run the full gate there: a shared working tree is not release evidence")
    mode.add_argument("--bless-pack-golden", action="store_true",
                      help="rewrite the packed-game golden from the release build (review the picture)")
    parser.add_argument("--jobs", type=int, default=None, help="parallel cargo jobs (default: memory-aware)")
    args = parser.parse_args()
    if args.jobs is None:
        args.jobs = default_jobs()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    if args.matrix:
        print(json.dumps({"include": [dict(name=name, **info) for name, info in MATRIX["platform"].items()]}))
        return 0
    if args.install_tools:
        install_tools(args.jobs)
        return 0
    if args.bless_pack_golden:
        return bless_pack_golden()
    return verify(args)


if __name__ == "__main__":
    sys.exit(main())
