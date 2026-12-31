"""The Direct3D 12 back end finds the game's data files where the Vulkan back end does, game-free: read from the sources.

On 4.x the builder puts the files it makes from the game (the shader list longshot_shaders.bin, image.bin, ...) in the game
folder's data/ (an organized game, gpu/vk/vk_paths.h organized_game); the Vulkan back end opens each through data_file(),
which looks there. A D3D12 source that builds one of those names from game_folder_path() instead looks beside the
executable, finds nothing, and quietly does without it (RX_D3D12_PREPARE: "no shader list at ...", nothing prepared).

    python -I -B gpu/d3d12/tests/test_d3d12_data_files.py
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def main():
    names = set()
    for p in sorted((ROOT / "gpu" / "vk").rglob("*.[ch]*")):
        names.update(re.findall(r'data_file\("([^"]+)"\)', p.read_text(encoding="utf-8", errors="replace")))
    if "longshot_shaders.bin" not in names:
        print("FAIL: the Vulkan back end opens no longshot_shaders.bin through data_file(): this check reads it wrong")
        return 1
    bad = []
    for p in sorted((ROOT / "gpu" / "d3d12").glob("*.[ch]*")):
        for n, line in enumerate(p.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            for m in re.finditer(r'game_folder_path\(\) \+ "([^"]+)"', line):
                if m.group(1) in names:
                    bad.append("%s:%d builds %s from game_folder_path(): open it with data_file(), as gpu/vk does" % (
                        p.relative_to(ROOT).as_posix(), n, m.group(1)))
    for b in bad:
        print("FAIL: " + b)
    if bad:
        return 1
    print("ok: the Direct3D 12 back end opens the game's data files (%d names) where the Vulkan back end does" % len(names))
    return 0


if __name__ == "__main__":
    sys.exit(main())
