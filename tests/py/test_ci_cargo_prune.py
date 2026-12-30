# scripts/ci_cargo_prune.py: what a cargo target folder loses before CI saves it: the tests' scratch always, and with
# --keep every unit the named builds don't use, while cargo still takes what is left as built.
import json
import os
import shutil
import subprocess
import sys
import unittest

from tests.py.support import ROOT, temp_repo

MANIFEST = '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n'


class CargoPrune(unittest.TestCase):
    def prune(self, *args, code=0):
        r = subprocess.run([sys.executable, "-I", str(ROOT / "scripts" / "ci_cargo_prune.py"), *map(str, args)], cwd=self.tree,
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def test_the_tests_scratch_goes(self):
        self.tree = t = temp_repo(self, {"target/debug/.fingerprint/a-0123456789abcdef/lib-a": "x",
                                         "target/debug/deps/liba-0123456789abcdef.rlib": "x",
                                         "target/debug/incremental/a/x": "x", "target/tmp/x": "x",
                                         "target/test-scratch/rust-store-23913/disk/big.bin": "x"})
        self.prune("target")
        self.assertEqual(sorted(p.name for p in (t / "target").iterdir()), ["debug"])
        self.assertEqual(sorted(p.name for p in (t / "target/debug").iterdir()), [".fingerprint", "deps"])

    @unittest.skipUnless(shutil.which("cargo"), "no cargo")
    def test_keep_leaves_what_the_builds_use(self):
        self.tree = t = temp_repo(self, {
            "Cargo.toml": '[workspace]\nresolver = "2"\nmembers = ["app", "dep"]\n',
            "app/Cargo.toml": MANIFEST % "app" + '[dependencies]\ndep = { path = "../dep" }\n',
            "app/src/main.rs": 'fn main() { println!("{}", dep::n()); }\n', "app/tests/t.rs": "#[test]\nfn t() {}\n",
            "dep/Cargo.toml": MANIFEST % "dep" + "[features]\nextra = []\n", "dep/build.rs": "fn main() {}\n",
            "dep/src/lib.rs": "pub fn n() -> u32 { 7 }\n"})
        env = {k: v for k, v in os.environ.items() if not k.startswith(("CARGO_TARGET", "CARGO_BUILD", "RUSTC_W"))}
        env["CARGO_INCREMENTAL"] = "0"

        def cargo(*args):
            r = subprocess.run(["cargo", *args, "--offline"], cwd=t, env=env, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r

        def units():
            return {p.name for p in (t / "target/debug/.fingerprint").iterdir()}

        cargo("build", "-p", "app")
        app = units()
        cargo("test", "--no-run", "-p", "app")   # (the tests' own units)
        cargo("build", "-p", "dep", "--features", "extra")   # (dep again, as other units: what a changed build leaves behind)
        self.assertGreater(len(units()), len(app) + 1)
        used = t / "used.json"
        used.write_text(cargo("build", "-p", "app", "--message-format=json").stdout, encoding="utf-8")
        self.prune("--keep", used, "target")
        self.assertEqual(units(), app)
        self.assertTrue((t / "target/debug" / ("app.exe" if os.name == "nt" else "app")).is_file())
        hashes = {n.rsplit("-", 1)[1] for n in app}
        for sub in ("deps", "build"):
            for p in (t / "target/debug" / sub).iterdir():
                self.assertTrue(any(h in p.name for h in hashes), p)
        again = cargo("build", "-p", "app", "--message-format=json").stdout
        built = [m for m in map(json.loads, again.splitlines()) if m["reason"] == "compiler-artifact"]
        self.assertTrue(built and all(m["fresh"] for m in built), again)

    def test_keep_leaves_the_record_of_the_sources(self):
        # (target/release is itself a profile's folder, saved as a cache of its own with ci_source_times.py's record in
        # it: without the record, a later run can't tell which files changed since)
        self.tree = t = temp_repo(self, {"target/release/.fingerprint/a-0123456789abcdef/lib-a": "x",
                                         "target/release/.fingerprint/b-fedcba9876543210/lib-b": "x",
                                         "target/release/old-program": "x", "target/release/source-hashes.json": "{}"})
        used = {"reason": "compiler-artifact", "filenames": [str(t / "target/release/deps/liba-0123456789abcdef.rlib")]}
        (t / "used.json").write_text(json.dumps(used) + "\n", encoding="utf-8")
        self.prune("--keep", "used.json", "target/release")
        self.assertEqual(sorted(p.name for p in (t / "target/release").iterdir()), [".fingerprint", "source-hashes.json"])
        self.assertEqual([p.name for p in (t / "target/release/.fingerprint").iterdir()], ["a-0123456789abcdef"])

    def test_keep_with_no_unit_named_removes_nothing(self):
        self.tree = t = temp_repo(self, {"target/debug/.fingerprint/a-0123456789abcdef/lib-a": "x", "used.json": ""})
        good = {"reason": "compiler-artifact", "filenames": [str(t / "target/debug/deps/libb-fedcba9876543210.rlib")]}
        (t / "good.json").write_text(json.dumps(good) + "\n", encoding="utf-8")
        self.assertIn("used.json names no unit", self.prune("--keep", "used.json", "target", code=1))
        self.assertIn("used.json names no unit", self.prune("--keep", "good.json", "--keep", "used.json", "target", code=1))
        self.assertTrue((t / "target/debug/.fingerprint/a-0123456789abcdef/lib-a").is_file())


if __name__ == "__main__":
    unittest.main()
