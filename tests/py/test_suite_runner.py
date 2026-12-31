"""The suite's own runner (tests/test.py): what it gives CMake, and what CMake keeps of it"""
import os
import re
import unittest
from unittest import mock

from tests.py.support import ROOT, load, tmpdir

runner = load("tests/test.py", "ls_test_runner")


class Configure(unittest.TestCase):
    def setUp(self):
        self.build = tmpdir(self)
        self.found = {"LS_VULKAN_HEADERS": "/headers/include", "LS_GLSLANG": "/tools/glslang", "LS_SPIRV_VAL": ""}
        self.path = {name: "/llvm/" + name for name in ("cmake", "ninja", "clang", "clang++")}
        self.empties = 0   # (how many of the next cmakes meet a compiler that moved)

    def cmake(self, cmd):
        """A cmake that keeps what it is given, but empties its cache, that included, when given a moved compiler"""
        held = dict(arg[2:].split("=", 1) for arg in cmd if arg.startswith("-D"))
        if self.empties and "-DCMAKE_CXX_COMPILER=clang++" in cmd:
            self.empties -= 1   # (what tests/CMakeLists.txt declares comes back as it says it, the rest is gone)
            says = {"LS_STRICT": "OFF", "LS_PCH": "ON", "LS_COVERAGE": "OFF"}
            held = {k: says.get(k, "") for k in held if k.startswith("LS_")}
        (self.build / "CMakeCache.txt").write_text("".join("%s:STRING=%s\n" % kv for kv in held.items()))

    def programs(self, strict=False, coverage=False, pch="1", cxx=None, failing=None, why=None):
        """The programs configure() starts; failing: the number of the one that fails; why: what configure() says"""
        def started(cmd, **_):
            if run.call_count == failing:
                return mock.Mock(returncode=1)
            if cmd[0] == self.path["cmake"]:
                self.cmake(cmd)
            return mock.Mock(returncode=0)
        with mock.patch.object(runner, "tools", lambda: dict(self.found)), \
                mock.patch.object(runner, "which", self.path.get), \
                mock.patch.dict(os.environ, {"LS_PCH": pch, "CXX": cxx or ""}), \
                mock.patch.object(runner.subprocess, "run", side_effect=started) as run:
            if not cxx:
                del os.environ["CXX"]
            self.assertEqual(runner.configure(self.build, strict, coverage), why)
        return [re.sub(".*/", "", c.args[0][0]) for c in run.call_args_list]

    def test_what_a_moved_compiler_empties_is_given_again(self):
        # (else the checks that need the headers are gone from this run, and a --strict one is no longer strict)
        for empties, ran in ((0, ["cmake", "ninja"]), (1, ["cmake", "cmake", "ninja"])):
            with self.subTest(empties=empties):
                self.empties = empties
                programs = self.programs(strict=True, pch="0")
                for name, value in dict(self.found, LS_STRICT="ON", LS_PCH="OFF").items():
                    self.assertEqual(runner.cached(self.build, name), value)
                self.assertEqual(programs, ran)

    def test_coverage_a_moved_compiler_empties_is_given_again(self):
        self.empties = 1
        # (coverage is clang's, whatever CXX says)
        programs = self.programs(coverage=True, cxx="g++")
        self.assertEqual(runner.cached(self.build, "LS_COVERAGE"), "ON")
        self.assertEqual(programs, ["cmake", "cmake", "ninja"])

    def test_a_configure_that_fails_is_said(self):
        failed = "cmake's configure failed (above)"
        for empties, failing, why, ran in (
                (0, 1, failed, ["cmake"]), (0, 2, failed, ["cmake", "ninja"]), (1, 2, failed, ["cmake", "cmake"]),
                (2, None, "cmake does not keep what it is given", ["cmake", "cmake"])):
            with self.subTest(empties=empties, failing=failing):
                self.empties = empties
                self.assertEqual(self.programs(strict=True, failing=failing, why=why), ran)


class OmittedChecks(unittest.TestCase):
    """Checks omitted at configure time (missing NEEDS) must be surfaced when -R matches them."""

    def setUp(self):
        self.build = tmpdir(self)
        (self.build / "bin").mkdir()
        (self.build / "tests.tsv").write_text("renderer/framegen_hold\tframegen_hold\t%s\n" % (self.build / "bin" / "framegen_hold"),
                                              encoding="utf-8")
        (self.build / "omitted.tsv").write_text(
            "renderer/framegen_holds_2d\tvulkan_headers\n"
            "host/linux_only\tlinux\n",
            encoding="utf-8",
        )

    def _run(self, areas, regex, chosen):
        args = mock.Mock(coverage=False, build=str(self.build), strict=False, mutants=False,
                         L=[], R=regex, jobs=1, changed=False, junit=None)
        results, lines = [], []

        def fake_run(cmd, **_):
            if "ctest" in str(cmd[0]):
                return mock.Mock(returncode=0, stdout="100% tests passed, 0 tests failed out of 1\n")
            return mock.Mock(returncode=0, stdout="")

        with mock.patch.object(runner, "configure", return_value=None), \
                mock.patch.object(runner, "listed", return_value=chosen), \
                mock.patch.object(runner, "which", lambda name: name), \
                mock.patch.object(runner, "say", lines.append), \
                mock.patch.object(runner.subprocess, "run", side_effect=fake_run):
            finish = runner.run_cpp(args, areas, results, 1)
            if callable(finish):
                finish()
        return results, lines

    def test_omitted_check_is_reported_when_filter_runs_a_lookalike(self):
        chosen = {"renderer/framegen_hold": (self.build / "bin" / "framegen_hold", set())}
        results, lines = self._run(["renderer"], "holds_2d|framegen", chosen)
        self.assertIn("OMITTED: renderer/framegen_holds_2d (needs vulkan_headers)", lines)
        self.assertFalse(any("host/linux_only" in l for l in lines))
        self.assertIn("1 omitted (needs vulkan_headers)", results[-1][3])

    def test_omitted_check_is_reported_when_nothing_else_matched(self):
        results, lines = self._run(["renderer"], "framegen_holds_2d", {})
        self.assertIn("OMITTED: renderer/framegen_holds_2d (needs vulkan_headers)", lines)
        self.assertIn("1 omitted (needs vulkan_headers)", results[-1][3])

    def test_invalid_regex_in_R_does_not_crash_omitted_lookup(self):
        results, lines = self._run(["renderer"], "[", {})
        self.assertEqual(lines, [])
        self.assertEqual(results[-1][1], "none")


class PythonUnits(unittest.TestCase):
    """What run_py runs: a module a process, an EACH_APART module a process per test, never fewer tests"""

    BODY = "import unittest\n%s\nclass T(unittest.TestCase):\n    def test_a(self): pass\n    def test_b(self): %s\n"

    def setUp(self):
        self.root = tmpdir(self)
        (self.root / "tests" / "py").mkdir(parents=True)
        for d in ("tests", "tests/py"):
            (self.root / d / "__init__.py").write_text("")
        for name, says, b in (("whole", "", "pass"), ("apart", "EACH_APART = True", "self.fail('b broke')"),
                              ("broken", "EACH_APART = True\nimport no_such_module", "pass")):
            (self.root / "tests" / "py" / ("test_%s.py" % name)).write_text(self.BODY % (says, b))
        for name, value in (("ROOT", self.root), ("TESTS", self.root / "tests")):
            p = mock.patch.object(runner, name, value)
            p.start()
            self.addCleanup(p.stop)
        self.files = {f.stem: f for f in (self.root / "tests" / "py").glob("test_*.py")}

    def units(self, name, R=None):
        return [u[0] for u in runner.py_units([self.files[name]], R)]

    def test_each_test_of_an_apart_module_is_a_unit(self):
        self.assertEqual(self.units("test_apart"), ["test_apart.T.test_a", "test_apart.T.test_b"])
        self.assertEqual(self.units("test_whole"), ["test_whole"])

    def test_a_module_that_does_not_load_is_run_whole_and_fails(self):
        self.assertEqual(self.units("test_broken"), ["test_broken"])
        self.assertEqual(self.run_py()[1], "FAIL")

    def test_R_picks_a_module_or_its_tests(self):
        self.assertEqual(self.units("test_apart", "apart"), ["test_apart.T.test_a", "test_apart.T.test_b"])
        self.assertEqual(self.units("test_apart", "test_b"), ["test_apart.T.test_b"])
        self.assertEqual(self.units("test_apart", "nothing"), [])

    def run_py(self, skip=(), R=None):
        args, results, self.lines = mock.Mock(changed=False, build=str(self.root / "b"), R=R, skip=list(skip)), [], []
        with mock.patch.object(runner, "say", self.lines.append):
            runner.run_py(args, results, 4)
        return results[0]

    def test_a_failing_test_of_an_apart_module_fails_the_run(self):
        self.assertEqual(self.run_py(skip=["test_broken"])[1::2], ("FAIL", "1 of 2 modules failed"))
        self.assertIn("b broke", self.lines[0])
        self.assertEqual(self.run_py(skip=["test_broken"], R="T.test_a")[1::2], ("ok", "2 modules"))

    def test_skip_leaves_out_a_module_that_exists(self):
        self.assertEqual(self.run_py(skip=["test_broken", "test_apart"])[1::2], ("ok", "1 modules"))
        name, status, _, detail = self.run_py(skip=["test_gone"])
        self.assertEqual((status, detail), ("FAIL", "--skip names no module: test_gone"))

    def test_the_d3d12_checks_run_apart(self):   # (each of gpu/d3d12/tests, none lost)
        with mock.patch.object(runner, "ROOT", ROOT):
            units = runner.py_units([ROOT / "tests" / "py" / "test_d3d12.py"])
        ran = {u[0].rsplit(".", 1)[1] for u in units}
        self.assertEqual(ran - {"test_every_check_is_listed"},
                         {p.stem for p in (ROOT / "gpu" / "d3d12" / "tests").glob("test_d3d12_*.py")})
        self.assertGreater(len(ran), 100)


if __name__ == "__main__":
    unittest.main()
