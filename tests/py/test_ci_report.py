"""scripts/ci_report.py, CI's job summaries: a failed command's errors in $GITHUB_STEP_SUMMARY, its exit code kept"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "ci_report.py"


class CiReport(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.summary = self.dir / "summary.md"

    def report(self, *args):
        env = dict(os.environ, GITHUB_STEP_SUMMARY=str(self.summary))
        return subprocess.run([sys.executable, "-I", str(SCRIPT), *args], env=env, capture_output=True, text=True)

    def command(self, output, code, kind):
        program = "import sys; print(%r); sys.exit(%d)" % (output, code)
        return self.report("run", "--title", "A check", "--kind", kind, "--", sys.executable, "-c", program)

    def test_a_passing_command_writes_no_summary(self):
        r = self.command("all good", 0, "generic")
        self.assertEqual((r.returncode, r.stdout), (0, "all good\n"))
        self.assertFalse(self.summary.exists())

    def test_a_failed_command_keeps_its_code_and_shows_the_compiler_errors_alone(self):
        out = "   Compiling a\nerror[E0308]: mismatched types\n --> a.rs:1:1\n\n   Compiling b"
        r = self.command(out, 101, "cargo")
        self.assertEqual(r.returncode, 101)
        self.assertIn(out, r.stdout)
        said = self.summary.read_text(encoding="utf-8")
        self.assertIn("A check (exit 101)", said)
        self.assertIn("mismatched types\n --> a.rs:1:1", said)
        self.assertNotIn("Compiling", said)

    def test_precommit_drops_the_hooks_that_passed(self):
        self.command("check yaml.....Passed\nruff.....Failed\na.py:1:1: F401", 1, "precommit")
        said = self.summary.read_text(encoding="utf-8")
        self.assertNotIn("check yaml", said)
        self.assertIn("a.py:1:1: F401", said)

    def test_output_cannot_close_its_code_block(self):
        self.command("````\n<b>bold</b>", 1, "generic")
        self.assertIn("`````text\n````\n<b>bold</b>\n`````", self.summary.read_text(encoding="utf-8"))

    def test_a_long_generic_log_keeps_its_end(self):
        self.command("\n".join(["progress"] * 500 + ["the failure"]), 1, "generic")
        said = self.summary.read_text(encoding="utf-8")
        self.assertIn("the failure", said)
        self.assertIn("Cut short", said)

    def test_log_and_text_take_the_file_after_the_options(self):
        log = self.dir / "kept.log"
        log.write_text("ERROR: test_a\nboom\n")
        for args in (["log", "--title", "A log", "--kind", "unittest", "--fix", "x"], ["text", "--title", "A file"]):
            r = self.report(*args, str(log))
            self.assertEqual(r.returncode, 0, r.stderr)
        said = self.summary.read_text(encoding="utf-8")
        self.assertIn("A log", said)
        self.assertIn("A file", said)

    def test_junit_names_the_failed_tests(self):
        xml = self.dir / "junit.xml"
        xml.write_text('<testsuite><testcase classname="c" name="good"/><testcase classname="c" name="bad">'
                       '<failure message="boom"/></testcase></testsuite>')
        self.assertEqual(self.report("junit", str(xml), str(self.dir / "none.xml")).returncode, 0)
        said = self.summary.read_text(encoding="utf-8")
        self.assertIn("1 of 2 tests failed", said)
        self.assertIn("c bad", said)
        self.assertIn("boom", said)


if __name__ == "__main__":
    unittest.main()
