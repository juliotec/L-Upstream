#!/usr/bin/env python3
"""A target folder made smaller before CI saves it as a cache (.forgejo/workflows/ci.yml: the quick, rust,
build and rust-release jobs' cargo caches).

What goes is what no later run reads: the tests' scratch (target/test-scratch, a folder per test and process, and
target/tmp, CARGO_TARGET_TMPDIR) and each profile's incremental state (CI builds with CARGO_INCREMENTAL=0, so there is none, unless a step asked for it). The workspace's own crates are
kept: CI dates a restored checkout's unchanged files back (scripts/ci_source_times.py `record` before the save, `apply`
after the restore), so cargo takes them as built and compiles again only the crates whose files changed.

--keep FILE (as often as needed) keeps only the units the builds named in FILE use, FILE being what cargo prints for
them with --message-format=json. A target that is restored, built in and saved again on every push otherwise keeps every
unit it ever built: a crate built with other features, flags or dependencies is a new unit beside the old one, and
cargo removes none (main's release tests went from 23 GB to 51 GB so). A FILE that names no unit is an error, and
nothing is removed.

--deps-only removes the workspace's own outputs too, keeping only the registry crates' (the cache before
ci_source_times.py): for a cache that is saved without `record`. Removing too much only costs a rebuild, never a wrong
build.

  python3 -I scripts/ci_cargo_prune.py [--deps-only] [--keep FILE]... [target]      (from the workspace's root; target/ by default)
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

# (ci_source_times.py's record of the sources, in the folder that is saved: target/release is a profile's folder too)
RECORD = "source-hashes.json"
# (<name>-<16 hex digits>, then an extension or nothing: cargo's metadata hash in an output's name)
HASHED = re.compile(r"^(?P<stem>.+)-[0-9a-f]{16}(?:\..*)?$")


def workspace_names() -> tuple[set[str], set[str]]:
    """The workspace's package names, and every crate name its targets build under (lib, bins, tests, examples...)."""
    out = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--offline"],
        check=True, capture_output=True, text=True,
    ).stdout
    packages, crates = set(), set()
    for p in json.loads(out)["packages"]:
        packages.add(p["name"])
        crates.add(p["name"].replace("-", "_"))
        for t in p["targets"]:
            crates.add(t["name"].replace("-", "_"))
    return packages, crates


def remove(path: Path) -> None:
    if path.is_dir() and not path.is_symlink():
        shutil.rmtree(path)
    else:
        path.unlink()


def prune_profile(profile: Path, packages: set[str], crates: set[str]) -> int:
    """One profile's folder (target/debug, target/release, target/<triple>/debug...): what the workspace built goes
    (--deps-only)."""
    n = 0
    for sub in ("incremental", "examples"):
        if (profile / sub).exists():
            shutil.rmtree(profile / sub)
            n += 1
    # (the uplifted programs and libraries, longshot-builder, liblongshot_rs.a, and their .d files)
    for f in profile.iterdir():
        if f.is_file():
            remove(f)
            n += 1
    for sub, names in ((".fingerprint", packages), ("build", packages), ("deps", crates)):
        folder = profile / sub
        if not folder.is_dir():
            continue
        for entry in folder.iterdir():
            m = HASHED.match(entry.name)
            if not m:
                continue
            stem = m["stem"]
            if sub == "deps" and stem.startswith("lib") and stem[3:] in names:
                stem = stem[3:]
            if stem in names:
                remove(entry)
                n += 1
    return n


def unit_hash(name: str) -> str | None:
    """The unit a file or folder of a profile is of, by the hash in its name; None for one without."""
    return name.split(".")[0][-16:] if HASHED.match(name) else None


def file_id(path: Path) -> tuple[int, int]:
    s = path.stat()
    return s.st_dev, s.st_ino


def used_units(messages: list[Path], profiles: list[Path]) -> tuple[set[str], set[tuple[int, int]]]:
    """The hashes of the units cargo's messages name, and the files they name (by device and inode)."""
    # (cargo names a program, and a workspace library, by its copy without the hash, target/debug/longshot-builder: a
    # hard link to the file in deps/ or examples/ that has it. Two builds that make one program differently share that
    # copy: the last one's is kept, and the other links it again, seconds)
    linked: dict[tuple[int, int], str] = {}
    for profile in profiles:
        for sub in ("deps", "examples"):
            for f in (profile / sub).glob("*"):
                if (h := unit_hash(f.name)) and f.is_file():
                    linked[file_id(f)] = h
    hashes, files = set(), set()
    for message in messages:
        named = set()
        for line in message.read_text(encoding="utf-8").splitlines():
            m = json.loads(line) if line.startswith("{") else {}
            paths = [*m.get("filenames", ()), *filter(None, (m.get("executable"), m.get("out_dir")))]
            found = set()
            for p in map(Path, paths):
                found |= {h for part in p.parts[-3:] if (h := unit_hash(part))}
                if p.is_file():
                    files.add(file_id(p))
                    found |= {linked[file_id(p)]} if file_id(p) in linked else set()
            if paths and not found:
                raise SystemExit(f"ci_cargo_prune: no unit found for {paths[0]}: nothing removed")
            named |= found
        # (each file on its own: a build whose list came out empty would lose its units to the others')
        if not named:
            raise SystemExit(f"ci_cargo_prune: {message} names no unit: nothing removed")
        hashes |= named
    return hashes, files


def keep_units(profile: Path, hashes: set[str], files: set[tuple[int, int]]) -> int:
    """One profile's folder with only the units of `hashes` left in it, and only the programs of `files`."""
    gone = []
    for sub in (".fingerprint", "build", "deps", "examples"):
        for entry in (profile / sub).glob("*"):
            h = unit_hash(entry.name)
            if h and h not in hashes:
                gone.append(entry)
    for folder in (profile, profile / "examples"):
        for f in folder.glob("*"):
            if f.is_file() and not unit_hash(f.name) and f.suffix != ".d" and not f.name.startswith(".") and f.name != RECORD:
                if file_id(f) not in files:
                    gone.append(f)
    for entry in gone:
        remove(entry)
    return len(gone)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="A cargo target folder made smaller before CI saves it")
    parser.add_argument("--deps-only", action="store_true")
    parser.add_argument("--keep", action="append", type=Path, default=[], metavar="FILE")
    parser.add_argument("target", nargs="?", type=Path, default=Path("target"))
    args = parser.parse_args(argv)
    deps_only, target = args.deps_only, args.target
    if not target.is_dir():
        print(f"ci_cargo_prune: no {target}: nothing to prune")
        return 0
    # (a profile's folder is any that has cargo's .fingerprint: target/<profile> or target/<triple>/<profile>)
    profiles = [
        f.parent
        for f in sorted(target.glob(".fingerprint")) + sorted(target.glob("*/.fingerprint")) + sorted(target.glob("*/*/.fingerprint"))
    ]
    used = used_units(args.keep, profiles) if args.keep else None
    for scratch in ("tmp", "test-scratch"):
        if (target / scratch).exists():
            shutil.rmtree(target / scratch)
    n = 0
    if used:
        n += sum(keep_units(profile, *used) for profile in profiles)
    if deps_only:
        packages, crates = workspace_names()
        for profile in profiles:
            n += prune_profile(profile, packages, crates)
    else:
        for profile in profiles:
            if (profile / "incremental").exists():
                shutil.rmtree(profile / "incremental")
                n += 1
    # (a file with two names, a program and its copy with the hash, is counted once, as the disk does)
    size = sum({file_id(f): f.stat().st_size for f in target.rglob("*") if f.is_file() and not f.is_symlink()}.values())
    kept = "the dependencies'" if deps_only else "the named builds'" if used else "the dependencies' and the workspace's"
    print(f"ci_cargo_prune: {n} outputs removed; {target} is {size / 1e6:.0f} MB, {kept}")
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
