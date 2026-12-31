"""The start-up screen's view on the Direct3D 12 back end (gpu/d3d12/d3d_startup.cpp, LsVkRenderer.startup_view): the game
reads the Insert menu's banner (the version, a run's name) and the menu's language from it (longshot-game ui.rs). Without it
a Direct3D 12 run had no version on the banner and its menu stayed in English whatever the Menu language row said.

  - the API table answers startup_view with startup_fill, and the view is never on (no start-up screen shows here);
  - the menu's languages are gpu/vk/vk_lang.cpp's, the same codes in the same order (the Menu language row's places);
  - the status carries the menu's language (the game reads its texts' language there: English without it) and the
    capabilities the two rows' lists, vk_lang.cpp's names in its order (without them both rows listed only Auto);
  - the language, cut out of d3d_startup.cpp and run: the row's choice, else Auto from the language the game plays in (its
    code, else its first part, else English), as vk_lang.cpp lang_now; a field cut at a character, never inside one.

    python -I -B gpu/d3d12/tests/test_d3d12_startup_view.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
STARTUP = ROOT / "gpu" / "d3d12" / "d3d_startup.cpp"
API = ROOT / "gpu" / "d3d12" / "d3d_api.cpp"
CAPS = ROOT / "gpu" / "d3d12" / "d3d_caps.cpp"
LANG = ROOT / "gpu" / "vk" / "vk_lang.cpp"

HARNESS = r"""
#include <algorithm>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <string>

namespace d3d {
namespace {
@langs@
@same_code@
@put@
}  // namespace
@menu_lang_code@
}  // namespace d3d

int bad = 0;
void expect(bool ok, const char* what) {
    if (!ok) printf("FAIL: %s\n", what), bad++;
}
bool is(const char* got, const char* want) { return got && strcmp(got, want) == 0; }

int main() {
    using d3d::menu_lang_code;
    expect(is(menu_lang_code(0, "fr-CA"), "fr"), "Auto, the game in fr-CA: not the menu's fr");
    expect(is(menu_lang_code(0, "pt-br"), "pt-BR"), "Auto, the game in pt-br: not pt-BR (any case)");
    expect(is(menu_lang_code(0, "es-419"), "es-419"), "Auto, the game in es-419: not es-419");
    expect(is(menu_lang_code(0, "en-GB"), "en"), "Auto, the game in en-GB: not English");
    expect(is(menu_lang_code(0, "zh-Hant"), "zh-Hant"), "Auto, the game in zh-Hant: not zh-Hant");
    expect(is(menu_lang_code(0, "sv-SE"), "en"), "Auto, a language the menu has not: not English");
    expect(is(menu_lang_code(0, nullptr), "en") && is(menu_lang_code(0, ""), "en"), "Auto, no language from the host: not English");
    expect(is(menu_lang_code(11, "fr"), "ja"), "the row at its 11th language: not Japanese, or Auto's language");
    expect(is(menu_lang_code(1, "ja"), "en"), "the row at English: not English");
    expect(is(menu_lang_code(99, nullptr), "zh-Hant"), "a row past the list: not its last language");
    char f[8];
    d3d::put(f, sizeof f, "abc\xe6\x97\xa5\xe6\x9c\xac");   // ("abc日本": 9 bytes into 7)
    expect(strcmp(f, "abc\xe6\x97\xa5") == 0, "a field cut inside a character");
    d3d::put(f, sizeof f, "short");
    expect(strcmp(f, "short") == 0, "a short text not put whole");
    return bad ? 1 : 0;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    problems = []
    startup = STARTUP.read_text(encoding="utf-8")
    api = API.read_text(encoding="utf-8")
    if not re.search(r"\.startup_view = api_startup_view,", api) or \
            not re.search(r"int api_startup_view\(LsStartupView\* out\) \{ return startup_fill\(out\); \}", api):
        problems.append("d3d_api.cpp does not answer startup_view with startup_fill")
    fill = block(startup, "int startup_fill(LsStartupView* out) {")
    if re.search(r"out->on\s*=", fill):
        problems.append("startup_fill sets on: no start-up screen shows on Direct3D 12")
    lang = LANG.read_text(encoding="utf-8")
    pairs = re.compile(r'\{"([A-Za-z0-9-]+)",\s*"([^"]+)"\}')
    for what, theirs, ours in (("menu's", "constexpr Lang kLangs[] = {", "constexpr Lang kMenuLangs[] = {"),
                               ("game's", "constexpr GameLang kGameLangs[] = {", "constexpr Lang kGameLangs[] = {")):
        vk, here = pairs.findall(between(lang, theirs, "};")), pairs.findall(between(startup, ours, "};"))
        if len(vk) < 14 or vk != here:
            problems.append("the %s languages differ from gpu/vk/vk_lang.cpp's: %s against %s" % (what, here, vk))
    caps = CAPS.read_text(encoding="utf-8")
    if "put(out->menu_lang, sizeof out->menu_lang, menu_lang_now());" not in block(caps, "int status_fill(LsRendererStatus* out) {"):
        problems.append("status_fill gives no menu_lang: the menu and the mods' texts are English whatever the row says")
    if "lang_lists(out);" not in block(caps, "int caps_fill(LsCapabilities* out) {"):
        problems.append("caps_fill gives no languages: the Menu language and Game language rows list only Auto")
    for problem in problems:
        print("FAIL: " + problem)
    code = HARNESS
    cuts = {
        "langs": between(startup, "struct Lang {", "constexpr Lang kGameLangs[] = {"),
        "same_code": block(startup, "bool same_code(const std::string& a, const char* b) {"),
        "put": block(startup, "void put(char* to, size_t cap, const std::string& t) {"),
        "menu_lang_code": block(startup, "const char* menu_lang_code(int menu_language, const char* played) {"),
    }
    for name, cut in cuts.items():
        code = code.replace("@" + name + "@", cut)
    static = ["-static"] if os.name == "nt" else []
    failed = bool(problems)
    with tempfile.TemporaryDirectory(prefix="d3d12-startup-view-") as temporary:
        src = Path(temporary) / "startup_view_test.cpp"
        exe = Path(temporary) / "startup_view_test.exe"
        src.write_text(code, encoding="utf-8")
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", str(src),
                            "-o", str(exe)] + static, capture_output=True, text=True, timeout=300)
        if r.returncode:
            print((r.stdout + r.stderr).strip())
            print("FAIL: the start-up view check does not build")
            return 1
        r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
        if r.stdout.strip():
            print(r.stdout.strip())
        failed = failed or r.returncode != 0
    if failed:
        print("FAIL: the start-up view on Direct3D 12")
        return 1
    print("PASS: startup_view answered on Direct3D 12 (never on), its menu languages vk_lang.cpp's, the row and Auto's "
          "language as Vulkan works them out, a field cut at a character")
    return 0


if __name__ == "__main__":
    sys.exit(main())
