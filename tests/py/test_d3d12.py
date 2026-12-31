# The Direct3D 12 back end's checks, gpu/d3d12/tests/test_*.py: each is a program of its own (an exit status, its
# arguments in RUN_ALL_ARGS, a tool in braces), run here as one test each. A check whose tool or header is missing here,
# or that its RUN_ALL_SKIP leaves out on this OS, is skipped with the reason. Each compiles its own programs in a folder of
# its own, 1170 s in all on CI one after another, so tests/test.py runs them side by side (EACH_APART).
import ast
import os
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

from tests.py.support import ROOT

EACH_APART = True

CHECKS = ROOT / "gpu" / "d3d12" / "tests"
OS_NAME = "windows" if os.name == "nt" else "linux"


def header_dir(env, probe, package):
    """The include folder that holds `probe`: $env's, Homebrew's, the system's, the build tools' (CPM packages) or the
    repository's"""
    roots = [Path(os.environ[env])] if os.environ.get(env) else []
    roots += [Path("/opt/homebrew/include"), Path("/usr/local/include"), Path("/usr/include")]
    roots += sorted((ROOT / "tools" / "headers").glob(package + "/*/include"))
    roots += [ROOT / "third_party" / package / "include"]
    for root in roots:
        for d in (root, root / "include"):
            if (d / probe).is_file():
                return str(d)
    return None


def tools():
    cxx = os.environ.get("CXX") or next((t for t in ("clang++", "g++", "c++") if shutil.which(t)), None)
    cc = os.environ.get("CC") or next((t for t in ("clang", "gcc", "cc") if shutil.which(t)), None)
    return {"cxx": cxx, "cc": cc, "spirv_val": shutil.which("spirv-val"),
            "spirv_headers": header_dir("LONGSHOT_SPIRV_HEADERS", "spirv/unified1/spirv.h", "spirv-headers"),
            "directx_headers": header_dir("LONGSHOT_DIRECTX_HEADERS", "directx/d3d12.h", "directx-headers")}


def declared(path):
    """A check's RUN_ALL_ names, read without running it"""
    return {t.id: ast.literal_eval(node.value) for node in ast.parse(path.read_text(encoding="utf-8")).body
            if isinstance(node, ast.Assign) for t in node.targets
            if isinstance(t, ast.Name) and t.id.startswith("RUN_ALL_")}


def check(path):
    def test(self):
        found = declared(path)
        if OS_NAME in found.get("RUN_ALL_SKIP", {}):
            self.skipTest(found["RUN_ALL_SKIP"][OS_NAME])
        args = found.get("RUN_ALL_ARGS", [])
        if isinstance(args, dict):
            args = args.get(OS_NAME, [])
        have, out = tools(), []
        for arg in args:
            for name in [n for n in have if "{%s}" % n in arg]:
                if not have[name]:
                    self.skipTest("no %s here" % name)
                arg = arg.replace("{%s}" % name, have[name])
            out.append(arg)
        run = subprocess.run([sys.executable, "-I", "-B", str(path), *out], cwd=ROOT, capture_output=True, text=True,
                             encoding="utf-8", errors="replace", timeout=900)
        self.assertEqual(run.returncode, 0, "\n" + (run.stdout + run.stderr)[-6000:])
    return test


class D3D12(unittest.TestCase):
    def test_every_check_is_listed(self):
        self.assertTrue(list(CHECKS.glob("test_d3d12_*.py")))


for _path in sorted(CHECKS.glob("test_d3d12_*.py")):
    setattr(D3D12, _path.stem, check(_path))
