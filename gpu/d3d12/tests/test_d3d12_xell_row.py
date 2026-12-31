"""Intel XeLL's row on 4.x (the Direct3D 12 back end's), game-free: read from the sources.

In #2040 the row was the C++ menu's (gpu/vk/menu/framegen.cpp); 4.x's settings are the game's declarations, so the row
is game/mods/graphics/mod.toml's intel_xell, shown where the renderer says XeLL runs (the xell capability), and locked while
XeSS Frame Generation runs, which paces its frames through XeLL. It checks:

- the declaration: intel_xell, Off/On, needs "xell", applies at the next start (restart), read by the renderer (abi);
- the capability: LS_CAP_XELL in game/settings_caps.h, and "xell" at that bit's place in both of the game's lists of the
  capabilities' names (host-sys CAP_NAMES, api CAPABILITIES), so the declaration's "needs" reads that bit;
- another maker's card: neither XeLL nor XeSS-FG starts, and d3d_caps.cpp locks their rows (needs_intel_gpu);
- XeSS-FG that fails after it started XeLL for itself puts the row's mode back;
- the back end: d3d_caps.cpp sets LS_CAP_XELL where Intel's libxell.dll is found, and while XeSS-FG runs locks
  intel_xell with the reason xefg_keeps_xell, which the game words (renderer_reasons.rs), the row reading On meanwhile
  (fgMaker 5, or 6 paused); d3d_settings.cpp reads the row
  as the run started, which d3d_present.cpp's XeLL start takes.

    python -I -B gpu/d3d12/tests/test_d3d12_xell_row.py
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def text(rel):
    return (ROOT / rel).read_text(encoding="utf-8")


def main():
    bad = []

    def need(ok, why):
        if not ok:
            bad.append(why)

    toml = text("game/mods/graphics/mod.toml")
    rows = [b for b in toml.split("[[settings]]") if re.search(r'^id = "intel_xell"$', b, re.M)]
    need(len(rows) == 1, "game/mods/graphics/mod.toml: one intel_xell row, not %d" % len(rows))
    if rows:
        row = rows[0]
        for line, why in ((r'^type = "choice"$', "a choice"), (r'^options = \["Off", "On"\]$', "Off and On"),
                          (r'^needs = "xell"$', 'shown by the xell capability (needs = "xell")'),
                          (r"^restart = true$", "applied at the next start (restart = true)"),
                          (r'^abi = \[[^\]]*"renderer"', "read by the renderer (abi)"),
                          (r'\{ when = "value == 0 && \(status\.fgMaker == 6 \|\| status\.fgMaker == 7\)", text = "On" \}',
                           "reads On while XeSS-FG keeps it on (fgMaker 5, or 6 paused), as the Reflex row under Streamline")):
            need(re.search(line, row, re.M), "intel_xell: " + why)

    caps = text("game/settings_caps.h")
    m = re.search(r"LS_CAP_XELL = 1u << (\d+),", caps)
    need(m, "game/settings_caps.h: no LS_CAP_XELL bit")
    bit = int(m.group(1)) if m else -1
    for rel, name in (("game/crates/host-sys/src/settings_link.rs", "CAP_NAMES"),
                      ("game/crates/api/src/settings/decl.rs", "CAPABILITIES")):
        src = text(rel)
        lst = re.search(r"pub const %s: [^=]+= &?\[(.*?)\];" % name, src, re.S)
        names = re.findall(r'"(\w+)"', lst.group(1)) if lst else []
        need(0 <= bit < len(names) and names[bit] == "xell",
             "%s %s: \"xell\" is not at LS_CAP_XELL's place (%d)" % (rel, name, bit))

    d3d_caps = text("gpu/d3d12/d3d_caps.cpp")
    need("out->fg_maker = xefg_making() ? 6 : xefg_state() == 1 ? 7 : 0;" in d3d_caps,
         "d3d_caps.cpp does not report XeSS-FG as the frame maker (6 making, 7 paused) for the row's text")
    need(re.search(r'if \(!intel_gpu\(\) \|\| intel_library_found\("libxell\.dll"\)\) bits \|= LS_CAP_XELL;', d3d_caps),
         "d3d_caps.cpp does not offer XeLL where Intel's libxell.dll is found")
    lock = re.search(r"if \(xefg_state\(\) == 1\) \{(.*?)\n    \}", d3d_caps, re.S)
    need(lock and '"intel_xell"' in lock.group(1) and '"xefg_keeps_xell"' in lock.group(1),
         "d3d_caps.cpp does not lock intel_xell with xefg_keeps_xell while XeSS-FG runs")
    other = re.search(r"if \(!intel_gpu\(\)\) \{(.*?)\n    \}", d3d_caps, re.S)
    need(other and all('"%s"' % k in other.group(1) for k in ("frame_generation", "frame_generation_multiplier", "intel_xell",
                                                              "needs_intel_gpu")),
         "d3d_caps.cpp does not lock the frame generation and XeLL rows on a card that is not Intel's")
    need('("needs_intel_gpu", ' in text("game/crates/api/src/services/renderer_reasons.rs"),
         "renderer_reasons.rs has no words for needs_intel_gpu")
    for rel, name, first in (("gpu/d3d12/d3d_xell.cpp", "void xell_start(XellMode mode) {", "intel_library(kLibrary"),
                             ("gpu/d3d12/d3d_xefg.cpp", "bool xefg_start() {", "xell_start(XellMode::kReduce)")):
        body = text(rel).split(name, 1)[1]
        need(0 < body.find("if (!intel_gpu())") < body.find(first), "%s: starts on a card that is not Intel's" % rel)
    need('("xefg_keeps_xell", ' in text("game/crates/api/src/services/renderer_reasons.rs"),
         "renderer_reasons.rs has no words for xefg_keeps_xell")

    need(re.search(r'"gpu_clock"\);\s.*"gpu_clock_driver"\);', d3d_caps),
         "d3d_caps.cpp does not lock GPU performance (AMD's Linux driver's alone), as Vulkan does on Windows")
    settings = text("gpu/d3d12/d3d_settings.cpp")
    xell = re.search(r"bool options_xell\(\) \{(.*?)\n\}", settings, re.S)
    need(xell and "settings_at_start().intel_xell" in xell.group(1),
         "d3d_settings.cpp options_xell does not read the row as the run started")
    xell_cpp, xefg = text("gpu/d3d12/d3d_xell.cpp"), text("gpu/d3d12/d3d_xefg.cpp")
    mode = re.search(r"XellMode xell_row_mode\(\) \{(.*?)\n\}", xell_cpp, re.S)
    need(mode and "options_xell()" in mode.group(1) and "xell_start(xell_row_mode());" in text("gpu/d3d12/d3d_present.cpp"),
         "d3d_present.cpp does not start XeLL by the row")
    # (XeSS-FG starts XeLL whatever the row says: each way out after that without XeSS-FG puts the row's mode back)
    start = xefg.split("bool xefg_start() {", 1)[1].split("\n}\n", 1)[0].split("if (!xell) {", 1)[1].split("return false;", 1)[1]
    make = xefg.split("bool xefg_swap_make(", 1)[1].split("\n}\n", 1)[0].split("g.api->init(", 1)[1]
    for what, body, ways in (("xefg_start", start, 4), ("xefg_swap_make", make, 2)):
        outs = body.split("return xell_back_to_row(), false;")
        n = len(outs) - 1
        for part in "".join(outs).split("return false;")[:-1]:
            need("xell_back_to_row();" in part.rsplit("{", 1)[-1], "d3d_xefg.cpp %s: fails with XeLL left on, its row Off" % what)
            n += 1
        need(n == ways, "d3d_xefg.cpp %s: %d ways out after XeLL started, this check knows %d" % (what, n, ways))
    back = re.search(r"void xell_back_to_row\(\) \{(.*?)\n\}", xell_cpp, re.S)
    need(back and "xell_row_mode()" in back.group(1) and "x.destroy(std::exchange(x.ctx, nullptr));" in back.group(1),
         "d3d_xell.cpp xell_back_to_row does not end XeLL where the row is Off")

    for b in bad:
        print("FAIL: " + b)
    if bad:
        return 1
    print("ok: the Intel XeLL row is declared, shown by its capability, locked by XeSS-FG, and read at the start")
    return 0


if __name__ == "__main__":
    sys.exit(main())
