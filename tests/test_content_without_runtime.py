"""`content` builds without its `runtime` feature, as longshot-game's build script uses it.

longshot-game's build script depends on `content` with `default-features = false`: the formats alone, no host-sys (a
build script has no C host to link; tests/test_build_scripts_host.py). The modules behind `runtime` (layers, merge,
restbl, texts) are then left out, so a module that is always built may not name one of them. #3762's `plan::is_zs`
called `crate::merge::is_zs`, and every build from source stopped in longshot-game's build script with E0433 (could not
find `merge` in the crate root), fixed by #3769; until this check, no check built `content` without `runtime`.

The check builds the crate's library that way (`cargo check -p content --no-default-features --lib`).

Run: python -I tests/test_content_without_runtime.py [--cargo cargo]

With --cargo (as run_all.py gives it, which fails the check under --strict when there is no cargo), every failure to
build fails the check. Without it, run alone, it is skipped when there is no cargo, or when cargo says the crates are
not in its cache (an offline fetch's own words, no compiler error), and fails otherwise.
"""

import argparse
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RUN_ALL_ARGS = ["--cargo", "{cargo}"]
# (what the check builds: a change there runs it under --changed)
RUN_ALL_READS = ["game/crates/content/**", "Cargo.toml", "Cargo.lock"]

CARGO = None   # (--cargo: the runner's, every failure counts)

# Cargo's own words for a crate missing from its cache with --offline (cargo/core/resolver and the HTTP client)
NOT_CACHED = ("you're using offline mode (--offline)", "attempting to make an HTTP request, but --offline was specified")


class ContentWithoutRuntimeTest(unittest.TestCase):

    def test_content_builds_without_its_runtime_feature(self):
        cargo = CARGO or shutil.which("cargo")
        if not cargo:
            self.skipTest("no cargo")
        r = subprocess.run([cargo, "check", "-p", "content", "--no-default-features", "--lib", "--locked", "--offline",
                            "--message-format", "short"],
                           cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace", timeout=1200)
        if (r.returncode != 0 and CARGO is None and "error[" not in r.stderr
                and any(words in r.stderr for words in NOT_CACHED)):
            self.skipTest("the crates are not in cargo's cache (run cargo fetch)")
        self.assertEqual(r.returncode, 0, "content does not build without `runtime`:\n" + r.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--cargo")
    args, rest = parser.parse_known_args()
    CARGO = args.cargo
    unittest.main(argv=[sys.argv[0]] + rest)
