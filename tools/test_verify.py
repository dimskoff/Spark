"""Regressions for conditions that must block desktop acceptance."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import verify


class VerifyTests(unittest.TestCase):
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
