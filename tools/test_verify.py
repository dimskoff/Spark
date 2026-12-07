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
