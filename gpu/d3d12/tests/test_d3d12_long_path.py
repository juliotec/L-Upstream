#!/usr/bin/env python3
"""The renderer's loaders name a file in a deep folder so that Windows loads it whatever its LongPathsEnabled policy says:
  - host/long_path.h, run as it is: a short path, a relative one and one already prefixed stay as they are; a long drive path
    gets the prefix \\\\?\\, a long share \\\\?\\UNC\\, with one separator for each run of them; one that does not fit is refused;
  - the host's loader of the back ends (rx_backend.c load_beside), Mesa's two places (d3d_api.cpp, d3d_shader.cpp) and Intel's
    (d3d_xess.cpp, d3d_xell.cpp) all go through it, the look for the file too; Intel's folders come from the
    executable's wide path, not vk_paths.h's 4,096-byte ANSI one;
  - on Windows, a made-up DLL in a folder past MAX_PATH loads by that name.
Before, they gave LoadLibrary the plain path, which past 260 characters loads only where the policy is on.
Usage: python3 gpu/d3d12/tests/test_d3d12_long_path.py [--cxx clang++]   ("PASS", or the first difference and exit 1)"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"

HARNESS = r"""
#include "long_path.h"
#include <cstdio>
#include <string>
#ifdef _WIN32
#include <windows.h>
#endif
static int failures;
static void is(const char* what, const std::wstring& in, const std::wstring& want, size_t room = 1000) {
    std::wstring out(room, L'#');
    const int ok = long_path(in.c_str(), out.data(), room);
    if (want.empty() ? ok != 0 : !ok || std::wstring(out.c_str()) != want) printf("FAIL: %s\n", what), failures++;
}
int main(int argc, char** argv) {
    const std::wstring deep(260, L'd');
    is("a short path", L"C:\\Games\\a.dll", L"C:\\Games\\a.dll");
    is("a relative path", deep + L"\\a.dll", deep + L"\\a.dll");
    is("a long path", L"C:\\" + deep + L"\\a.dll", L"\\\\?\\C:\\" + deep + L"\\a.dll");
    is("its separators", L"C:/" + deep + L"//x\\/a.dll", L"\\\\?\\C:\\" + deep + L"\\x\\a.dll");
    is("a share", L"\\\\server\\share\\" + deep + L"\\a.dll", L"\\\\?\\UNC\\server\\share\\" + deep + L"\\a.dll");
    is("one with the prefix", L"\\\\?\\C:\\" + deep + L"\\a.dll", L"\\\\?\\C:\\" + deep + L"\\a.dll");
    const std::wstring exact = L"C:\\" + deep;   // (with the prefix and its end: 4 + 263 + 1)
    is("one that just fits", exact, L"\\\\?\\" + exact, 268);
    is("one that does not fit", exact, L"", 267);
#ifdef _WIN32
    if (argc > 1) {
        std::wstring in(4096, 0), out(4096, 0);
        in.resize(MultiByteToWideChar(CP_UTF8, 0, argv[1], -1, in.data(), 4096) - 1);
        if (in.size() <= MAX_PATH) printf("FAIL: the test's own path is short\n"), failures++;
        if (!long_path(in.c_str(), out.data(), out.size()) ||
            !LoadLibraryExW(out.c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) ||
            !LoadLibraryExW(out.c_str(), nullptr, LOAD_WITH_ALTERED_SEARCH_PATH) || !LoadLibraryW(out.c_str()))
            printf("FAIL: the DLL in a deep folder does not load (%lu)\n", GetLastError()), failures++;
    }
#else
    (void)argc, (void)argv;
#endif
    return failures != 0;
}
"""


def through_it(fails):
    """Every loader of a file beside the game takes the path this makes"""
    rx = (ROOT / "host" / "rx_backend.c").read_text(encoding="utf-8")
    beside = rx[rx.index("static HMODULE load_beside("):]
    beside = beside[:beside.index("\n}")]
    if "long_path(path, file," not in beside or "LoadLibraryW(file)" not in beside:
        fails.append("rx_backend.c load_beside: the plain path")
    for name in ("d3d_api.cpp", "d3d_shader.cpp"):
        if "LoadLibraryExW(load_path(t).c_str()" not in (D3D12 / name).read_text(encoding="utf-8"):
            fails.append("%s: Mesa's DLL by its plain path" % name)
    for name in ("d3d_xess.cpp", "d3d_xell.cpp"):
        text = (D3D12 / name).read_text(encoding="utf-8")
        if re.search(r"LoadLibraryExA\(|GetFileAttributesA\(", text) or "LoadLibraryExW(wide.c_str()" not in text:
            fails.append("%s: Intel's DLL by its plain path" % name)
        if "_module_string()" in text or "intel_dirs()" not in text:
            fails.append("%s: Intel's folders by vk_paths.h's 4,096-byte ANSI paths" % name)


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    fails = []
    through_it(fails)
    windows = os.name == "nt"
    static = ["-static"] if windows else []
    with tempfile.TemporaryDirectory(prefix="d3d12-long-path-") as temporary:
        folder = Path(temporary)
        (folder / "t.cpp").write_text(HARNESS, encoding="utf-8")
        build = [args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror"]
        made = [(build + ["-I", str(ROOT / "host"), str(folder / "t.cpp"), "-o", str(folder / "t.exe")] + static)]
        if windows:
            (folder / "dll.cpp").write_text("extern \"C\" __declspec(dllexport) int one() { return 1; }\n", encoding="utf-8")
            made.append(build + ["-shared", str(folder / "dll.cpp"), "-o", str(folder / "a.dll")] + static)
        for command in made:
            r = subprocess.run(command, capture_output=True, text=True, timeout=600)
            if r.returncode:
                print(r.stdout + r.stderr)
                print("FAIL: the test does not build")
                return 1
        command = [str(folder / "t.exe")]
        if windows:
            deep = folder.resolve() / ("a" * 120) / ("b" * 120)
            os.makedirs("\\\\?\\" + str(deep))
            shutil.copy(folder / "a.dll", "\\\\?\\" + str(deep / "a.dll"))
            command.append(str(deep / "a.dll"))
        r = subprocess.run(command, capture_output=True, text=True, timeout=60)
        if windows:
            shutil.rmtree("\\\\?\\" + str(folder.resolve() / ("a" * 120)))
        if r.returncode:
            fails.append(r.stdout.strip() or "the test stopped (%d)" % r.returncode)
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("PASS: a file in a deep folder is loaded by its extended-length path")
    return 0


if __name__ == "__main__":
    sys.exit(main())
