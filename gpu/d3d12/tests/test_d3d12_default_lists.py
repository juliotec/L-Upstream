#!/usr/bin/env python3
"""docs/d3d12.md section 10.2 says of every Direct3D 12 switch that is no diagnosis how its default was chosen: in the table of
comparisons, or named once in one of the lists under it (measured otherwise, never compared, a choice). A new switch left out,
one taken out and still named, or one in two places fails.
Usage: python3 gpu/d3d12/tests/test_d3d12_default_lists.py   ("PASS", or what differs and exit 1)"""
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def main():
    table = (ROOT / "gpu" / "vk" / "switches.def").read_text(encoding="utf-8")
    kinds = dict(re.findall(r"^SW\((RX_D3D12\w*), (\w+),", table, re.M))
    doc = (ROOT / "docs" / "d3d12.md").read_text(encoding="utf-8")
    part = doc[doc.index("### 10.2 "):]
    part = part[:min(i for i in (part.find("\n## "), part.find("\n### ", 1)) if i > 0)]   # (to the next section: 10.3 is its own)
    rows = set(re.findall(r"^\| `(RX_D3D12\w*)`", part, re.M))
    lists = "\n".join(line for line in part.split("\n") if not line.startswith("|"))
    named = Counter(re.findall(r"`(RX_D3D12\w*)`", lists)) + Counter(rows)
    fails = ["%s: not said how its default was chosen" % s for s, kind in kinds.items() if kind != "diag" and not named[s]]
    fails += ["%s: no such switch" % s for s in named if s not in kinds]
    fails += ["%s: in %d places" % (s, n) for s, n in named.items() if n > 1]
    for f in sorted(fails):
        print("FAIL: " + f)
    if fails or not rows:
        return 1
    print("PASS: each Direct3D 12 switch's default is said to be compared, measured otherwise, never compared or a choice")
    return 0


if __name__ == "__main__":
    sys.exit(main())
