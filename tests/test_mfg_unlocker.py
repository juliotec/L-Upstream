"""MFG Unlocker in the FPS counter (gpu/vk/mfg_unlocker_rules.h, vk_stats.cpp, the stats' framegen_with, longshot/stats'
frameGenerationWith, the fps-counter mod's line) and in the menu (the Frame gen. multiplier's help box first names the
multipliers only the mod makes, by GPU: caps.cpp's LS_ROW_MFG_UNLOCKER_FROM_*, facts.rs mfg_unlocker_line), without a GPU,
Windows or the mod: the rules, compiled and run (tests/mfg_unlocker_rules_test.cpp); the renderer fills framegen_with only
through them, and only on Windows; the field is the C header's, host-sys's mirror's, the API schema's and the counter's.

python -I -B tests/test_mfg_unlocker.py [--cxx g++]
"""
import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[1]


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


def need(ok, what):
    if not ok:
        raise SystemExit("test_mfg_unlocker: " + what)


def check_source():
    caps = read("game/settings_caps.h")
    stats = caps[caps.index("typedef struct LsFrameStats"):caps.index("} LsFrameStats;")]
    need(re.search(r"uint32_t framegen_with;", stats) is not None, "LsFrameStats has framegen_with")
    need("reserved" not in stats, "LsFrameStats's reserved field is framegen_with now")
    link = read("game/crates/host-sys/src/settings_link.rs")
    mirror = link[link.index("pub struct LsFrameStats"):]
    mirror = mirror[:mirror.index("}")]
    need("pub framegen_with: u32," in mirror and "reserved" not in mirror, "host-sys mirrors framegen_with")
    vk = read("gpu/vk/vk_stats.cpp")
    need('#include "mfg_unlocker_rules.h"' in vk, "vk_stats.cpp uses the rules")
    need("work.framegen_with = mfg_unlocker_rules::framegen_with(" in vk, "vk_stats.cpp fills framegen_with by the rules")
    loaded = vk[vk.index("bool mfg_unlocker_loaded() {"):]
    need(loaded.index("#else") > loaded.index("K32EnumProcessModules"), "the modules are read on Windows only")
    need("dlss && mfg_unlocker_loaded()" in vk, "the DLLs are looked at only while DLSS FG makes the frames")
    caps_cpp = read("gpu/vk/settings/caps.cpp")
    need("mfg_from != 0 && dlss_fg_unavailable() == 0 && mfg_unlocker_loaded()" in caps_cpp,
         "the menu's tag: the DLLs looked at only on an RTX 20, 30 or 40 where DLSS FG can run")
    need("mfg && mfg_from == 2 ? LS_ROW_MFG_UNLOCKER_FROM_2X" in caps_cpp
         and "mfg && mfg_from == 3 ? LS_ROW_MFG_UNLOCKER_FROM_3X" in caps_cpp, "each GPU's bit")
    need("mfg_unlocker_rules::experimental_from(as != 0 ? mfg_unlocker_rules::arch_of_series(as) : dev.facts.arch())"
         in vk, "the GPU's tag by the rules (RX_VK_MFG_UNLOCKER_AS, a test, names another GPU's)")
    graphics = read("game/mods/graphics/mod.toml")
    mult = graphics[graphics.index('id = "frame_generation_multiplier"'):]
    mult = mult[:mult.index("[[settings]]")]
    need('{ from = "framegen.multiplierHint" }' in mult and "textWhen" not in mult,
         "the Frame gen. multiplier's hint is the provider's, its values their own text")
    facts = read("game/crates/api/src/settings/facts.rs")
    lines = ("^! %dx-%dx EXPERIMENTAL - Enabled by MFG Unlocker", "^! %dx EXPERIMENTAL - Enabled by MFG Unlocker")
    need(all('"%s"' % line in facts for line in lines), "MFG Unlocker's line, its multipliers up to the slider's top")
    need("Some(line) => join_hints(line, hint)," in facts, "the line first in the multiplier's hint")
    need('choice_top("dlssFgMost"' in facts and "s.fg_unavailable & 0x80 != 0" in facts,
         "the line follows the slider's top and DLSS FG forced by RX_VK_DLSS_FG=1")
    view = read("game/mods/menu/src/view.ts")
    need("return fitHelp(d.help, [rest, s.locked], lead);" in view, "the menu shows a ^ paragraph first")
    need('new Set(["system/graphics:frame_generation_multiplier"])' in view, "on the multiplier's row alone")
    # (every menu catalog: both lines, each still a lead (^) warning (! ) with its numbers' slots)
    catalogs = sorted((ROOT / "game" / "mods" / "menu" / "strings").glob("*.json"))
    need(len(catalogs) >= 13, "the menu's catalogs")
    for path in catalogs:
        texts = json.loads(path.read_text(encoding="utf-8"))
        for line in lines:
            said = texts.get(line)
            need(said is not None, "%s has %r" % (path.name, line))
            need(said.startswith("^! ") and said.count("%d") == line.count("%d"),
                 "%s: %r starts with ^! and keeps its %%d slots" % (path.name, said))
    by = graphics[graphics.index('id = "frame_generation_by"'):]
    need("noteWhen" not in by[:by.index("[[settings]]")], "Frame generation by's DLSS FG has no tag of its own")
    rules = read("gpu/vk/mfg_unlocker_rules.h")
    need("CompareStringOrdinal(" in rules, "folders compare by Windows' own table on Windows")
    need("LOAD_LIBRARY_SEARCH_SYSTEM32" in loaded, "version.dll comes from System32 alone")
    need("LoadLibrary" not in loaded.replace('LoadLibraryExW(L"version.dll"', ""), "the renderer loads nothing else")
    schema = read("game/modapi/schema/types.toml")
    frame = schema[schema.index('name = "FrameStats"'):]
    frame = frame[:frame.index("]\n")]
    need('name = "frameGenerationWith"' in frame, "longshot/stats' FrameStats has frameGenerationWith")
    rust = read("game/crates/api/src/services/stats.rs")
    need("frame_generation_with:" in rust and "MFG_UNLOCKER" in rust, "stats.rs fills frameGenerationWith")
    counter = read("game/mods/fps-counter/src/counter.ts")
    need("export function withText(" in counter, "the counter has the line")
    head = counter[counter.index("export function drawHead("):]
    need(head.index("withText(st)") > head.index("baseText(st)"), "the line is under the frame generation line")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    check_source()
    with tempfile.TemporaryDirectory(prefix="mfg-unlocker-") as tmp:
        exe = Path(tmp) / "mfg_unlocker_rules"
        subprocess.run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(ROOT / "tests" / "mfg_unlocker_rules_test.cpp"), "-o", str(exe)], check=True)
        subprocess.run([str(exe)], check=True, timeout=120)


if __name__ == "__main__":
    sys.exit(main())
