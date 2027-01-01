"""The author's own Blender on their file (`mod catalog --open`), with all that Longshot adds to it in one tab of the 3D
view's sidebar (N, Longshot): the game's objects (stand_ins.py) and what a map starts from (settings.py).

What both show comes from Longshot (catalog.rs, map/panel.rs). Python because Blender's scripts can be nothing else; what
can be decided without Blender is in Rust."""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import settings
import stand_ins


def start(given):
    stand_ins.start(given["catalog"], given["note"])
    settings.start(given["map"])


if __name__ == "__main__":
    with open(sys.argv[-1], encoding="utf-8") as ask:
        start(json.load(ask))
