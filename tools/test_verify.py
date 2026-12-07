"""Regressions for conditions that must block desktop acceptance."""

import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import verify


class VerifyTests(unittest.TestCase):
    def test_matrix_is_one_line_json_that_actions_can_expand(self):
        # ci.yml writes this into $GITHUB_OUTPUT and feeds it to fromJSON. A multi-line or empty answer fails the
        # matrix job in seconds and skips the whole desktop gate, which is exactly how a red run looks like no run.
        out = subprocess.run(
            [sys.executable, "-B", str(verify.TOOLS / "verify.py"), "--matrix"],
            capture_output=True, text=True, check=True,
        ).stdout
        self.assertEqual(out.count("\n"), 1, "the matrix must be a single line")
        matrix = json.loads(out)
        self.assertTrue(matrix["include"], "an empty matrix would skip the desktop gate")
        for entry in matrix["include"]:
            for key in ("name", "os", "arch", "runner", "archive"):
                self.assertIn(key, entry)
            self.assertTrue(entry["runner"], entry)

    def test_missing_playground_golden_is_manifest_drift(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(verify, "ROOT", Path(tmp)):
            examples = verify.ROOT / "examples"
            goldens = examples / "_golden"
            goldens.mkdir(parents=True)
            for name, spec in verify.MATRIX["examples"].items():
                project = examples / name
                project.mkdir(parents=True)
                (project / "main.luau").touch()
                if "scenario" in spec:
                    (project / "tests").mkdir()
                    (project / "tests" / f"{spec['scenario']}.luau").touch()
                if "golden" in spec:
                    (goldens / f"{spec['golden']}.png").touch()
            verify.check_catalog()
            (goldens / "playground.png").unlink()
            with self.assertRaisesRegex(ValueError, "missing.*playground"):
                verify.check_catalog()

    def test_checksums_end_with_lf_so_sha256sum_accepts_them(self):
        """The publish job verifies these on Linux; a CRLF line leaves a trailing \\r in the name."""
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            root, release = tmp / "root", tmp / "release"
            root.mkdir()
            release.mkdir()
            for name in verify.FILES[2:]:
                (root / name).write_bytes(b"x")
            for name in verify.FILES[:2]:
                (release / name).write_bytes(b"bin")
            archive = tmp / "spark-test.zip"
            with (patch.object(verify, "ROOT", root), patch.object(verify, "RELEASE", release),
                  patch.object(verify, "WINDOWS", True)):
                verify.make_archive(archive)
            data = archive.with_name(archive.name + ".sha256").read_bytes()
            self.assertNotIn(b"\r", data, "a CRLF checksum breaks sha256sum -c on the Linux publish job")
            self.assertTrue(data.endswith(b"\n"))

    def test_scenario_tests_run_with_ci_so_a_missing_snapshot_fails(self):
        # Without --ci, spark test writes a missing snapshot and exits 0: the first run blesses
        # whatever the game happens to render. The gate must pass --ci.
        with tempfile.TemporaryDirectory() as tmp:
            project = Path(tmp) / "game"
            (project / "tests").mkdir(parents=True)
            (project / "main.luau").touch()
            (project / "tests" / "sequence.luau").touch()
            calls = []
            with patch.object(verify, "run", lambda *args, **kwargs: calls.append([str(a) for a in args])):
                verify.test_project("spark", project, "sequence", Path(tmp), {})
            self.assertEqual(calls[0][:2], ["spark", "test"])
            self.assertIn("--ci", calls[0], "the gate must not let spark test write a snapshot")

    def test_a_gpu_run_below_the_baseline_is_not_a_pass(self):
        baseline = verify.gpu_minimum()
        self.assertGreater(baseline, 1, "a baseline of one test cannot tell a skip from a pass")
        with self.assertRaisesRegex(ValueError, "reached a GPU adapter"):
            verify.gpu_reached(baseline - 1)
        self.assertIn(str(baseline), verify.gpu_reached(baseline))

    def test_workspace_tests_fail_when_every_gpu_test_skipped(self):
        # The old step returned the prose "no renderer test found a GPU adapter" as a PASS.
        with patch.object(verify, "run", lambda *args, **kwargs: "test result: ok. 63 passed"):
            with self.assertRaisesRegex(ValueError, "GPU adapter"):
                verify.workspace_tests(("cargo",), "2", {})

    def test_measurement_budget_step_refuses_an_empty_ignored_run(self):
        with patch.object(verify, "run", lambda *args, **kwargs: "test result: ok. 0 passed; 0 failed"):
            with self.assertRaisesRegex(ValueError, "no measurement test ran"):
                verify.measurement_budgets(("cargo",), "2", {})

    def test_snapshot_marker_is_immutable_evidence_for_its_commit(self):
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / verify.SNAPSHOT
            marker.write_text("a" * 40 + "\n", encoding="ascii")
            with patch.object(verify, "ROOT", Path(tmp)):
                self.assertEqual(verify.head_sha(), "a" * 40)
                self.assertIn("immutable snapshot", verify.clean("a" * 40))
                with self.assertRaisesRegex(ValueError, "does not name HEAD"):
                    verify.clean("b" * 40)

    def test_default_jobs_keeps_a_16_gib_machine_at_two(self):
        # rust-lld died with os error 1455 at -j 4 on the 15.9 GiB gate machine.
        with patch.object(verify, "total_memory", lambda: 16 * 1024**3):
            self.assertEqual(verify.default_jobs(), 2)
        with patch.object(verify, "total_memory", lambda: 32 * 1024**3):
            self.assertEqual(verify.default_jobs(), 4)

    def test_goldens_stay_strict_enough_to_see_an_object_vanish(self):
        # 0.15 passed while 19,440 of 129,600 px (a 139x139 object) differed arbitrarily.
        checks = verify.MATRIX["checks"]
        self.assertLessEqual(checks["golden_max_bad"], 0.01, "a loose golden hides a missing object")
        self.assertLessEqual(checks["golden_tolerance"], 0.01)
        for target in verify.MATRIX["budgets"]["target"]:
            self.assertIn("package", target)
            self.assertIn("test", target)

    def test_unavailable_required_gpu_work_blocks_release(self):
        with (tempfile.TemporaryDirectory() as tmp, patch.object(verify, "DIST", Path(tmp)),
              contextlib.redirect_stdout(io.StringIO())):
            gate = verify.Gate("desktop")
            gate.check("golden", lambda: self.fail("GPU prerequisite failed"), needs="no graphics adapter")
            self.assertEqual(gate.finish(), 1)
            report = json.loads((verify.DIST / "report.json").read_text(encoding="utf-8"))
            self.assertFalse(report["passed"])
            self.assertEqual(report["checks"][0]["status"], "skipped")
            self.assertEqual(report["checks"][0]["detail"], "no graphics adapter")


if __name__ == "__main__":
    unittest.main()
