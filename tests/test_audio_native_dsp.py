"""The mixer on the Rust kernels (HOS_NATIVE_AUDIO_DSP) gives its own C loops' samples and state, and how long each takes.

host/nn_audio.c from its constants to render_frame's end is cut out and compiled around authored voices
(tests/audio_native_dsp_test.c): ADPCM and PCM16 at steps below, at and above 1, looping, wave buffers that end within a
frame, formats the kernels leave to the C, volumes ramped and at 0, clipping, values that are not numbers, a splitter
with filters, sub mixes, the effects, the limiter, the pad's speaker, ADPCM whose header, coefficients and history no
encoder writes (the decoder's sum passes 32 bits), a wave buffer of one frame that loops. Each scene runs with the
switch off, on, and flipped every frame (as HOS_AB may flip it), and with the kernels held to each CPU level below this
CPU's (hos_audio_dsp_tier_cap): every PCM sample and the state after every frame must be the same bits. The kernels
are game/crates/hos-audio-dsp's, built here as the game's are (cargo, the game profile) and linked as a library.

The fixture also counts the kernels' calls (a voice whose runs come to nothing is not asked about at every sample; a
channel's silence is looked for once, and not at all where no volume takes it) and reads the mixer's log: the line
that says which loops run, and at which CPU level, said once.

Then the C loops and the kernels at each level the CPU has are timed on 64 voices, in turn, five rounds each on a
monotonic clock, and the medians and every round printed: a look, never a failure. The CPU level of each side is its
own: --c-march for the C, --rust-cpu for the kernels, --march for both (the C with no contraction either way, as the
game's). A release compiles the C for x86-64-v3 and carries its Rust at Rust's baseline (scripts/longshot_builder.py),
so its pairing is --c-march x86-64-v3 --rust-cpu x86-64; a build from the checkout gives the Rust the C's level (the
builder's rust.rs cc_env), --march x86-64-v3. Whatever they are built for, the kernels run in the build for the CPU's
level (the crate's tier.rs: x86-64 alone, SSE4.1, AVX2 + FMA); the crate's own tests hold every level the CPU
has to the baseline too, kernel by kernel (all_supported_isa_tiers_match_baseline).

The fixture runs without the shell's HOS_ variables: the mixer reads HOS_NATIVE_AUDIO_DSP itself (the fixture checks it
finds the default, on), and a shell that set it to 0, or any other of the mixer's switches, must not change what is
compared.

Each change of BROKEN to the cut source must make the fixture fail: the comparison has teeth.
No game, no audio device.

python -I -B tests/test_audio_native_dsp.py [--cc clang] [--cargo cargo] [--march x86-64-v3]
    [--c-march x86-64-v3] [--rust-cpu x86-64]
(the compiler: --cc, else $CC; then on Windows LONGSHOT_MINGW's or the checkout's tools/llvm-mingw's clang, the one that
links the kernels' x86_64-pc-windows-gnullvm library; else clang or cc on PATH)
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (tests/srccut.py: python -I leaves this folder off the path)
from compiler_command import parse_compiler   # noqa: E402
from srccut import between   # noqa: E402

# (windows: no --cc. {clang} is $CLANG or PATH's, which may be MSVC's or not there at all; compiler() takes llvm-mingw's)
RUN_ALL_ARGS = {"linux": ["--cc", "{cc}", "--cargo", "{cargo}"], "windows": ["--cargo", "{cargo}"]}
RUN_ALL_READS = ["game/crates/hos-audio-dsp/**", "host/audio_dsp.h", "host/pad_speaker.h", "host/audio_source.h"]

ROOT = Path(__file__).resolve().parents[1]
ENV_ON_H = ROOT / "gpu/vk/compat/longshot_env.h"   # (env_on_or, the switches' rule, before the code cut out)

# (what the change breaks, the text, what it becomes: each must make the fixture fail)
BROKEN = [
    ("a run's source frames not counted as played",
     "                v->played += run.pos - v->pos;\n", ""),
    ("the ADPCM history not taken back from a run",
     ", v->yn1 = run.yn1, v->yn2 = run.yn2;", ";"),
    ("a run asked for before the wave buffer's start is set up",
     "if (runs && !stepped && v->nwb && v->started_wb) {", "if (runs && !stepped && v->nwb) {"),
    ("a voice whose runs come to nothing asked about at every sample",
     "            if (n < 4) runs = 0;\n", ""),
    ("a channel's silence looked for again at each of a splitter's destinations",
     "                        if (samples != filtered) plain_zeros[ch] = zeros;\n", ""),
    ("a channel's silence looked for where no buffer has a volume for it",
     "            int zeros = -1;\n", "            int zeros = au_native && hos_audio_dsp_silent(out[ch], FRAME);\n"),
    ("the C's ADPCM sum not wrapped at 32 bits, as the kernel's is",
     "    int32_t val = (int32_t)sum >> 11;\n",
     "    int32_t val = (int32_t)(((int64_t)(nibble * scale) * 2048 + c1 * v->yn1 + (int64_t)(c2 * v->yn2) + 1024) >> 11);\n"),
    ("a ramp that starts a sample early",
     "hos_audio_dsp_mix_ramp(m->buf[b], out[ch], FRAME, g0, dg);", "hos_audio_dsp_mix_ramp(m->buf[b], out[ch], FRAME, g0 - dg, dg);"),
    ("the limiter's envelope not kept",
     "lim_env = hos_audio_dsp_limit(", "(void)hos_audio_dsp_limit("),
    ("the C's own filter changed (the kernels are held to the C, not the C to them)",
     "        z1 = b[2] * x + a[1] * y;\n", "        z1 = b[2] * x - a[1] * y;\n"),
]


def run(command, **more):
    flags = subprocess.CREATE_NO_WINDOW | subprocess.BELOW_NORMAL_PRIORITY_CLASS if os.name == "nt" else 0
    return subprocess.run(command, creationflags=flags, capture_output=True, text=True, encoding="utf-8",
                          errors="replace", **more)


def compiler(given):
    """The C compiler's command: --cc, else $CC; then on Windows the llvm-mingw's clang (LONGSHOT_MINGW, which
    tests/run_all.py sets to the checkout's tools/llvm-mingw, else that folder): the kernels are built for
    x86_64-pc-windows-gnullvm, which a stock clang found on PATH may compile for MSVC and fail to link. Else clang or cc
    on PATH; [] for none"""
    for configured in (given, os.environ.get("CC")):
        if configured:
            return parse_compiler(configured)
    if os.name == "nt":
        for mingw in (os.environ.get("LONGSHOT_MINGW", ""), str(ROOT / "tools" / "llvm-mingw")):
            clang = os.path.join(mingw, "bin", "clang.exe")
            if mingw and os.path.isfile(clang):
                return [clang]
    found = shutil.which("clang") or shutil.which("cc")
    return [found] if found else []


def fixture_environment(environ, cc=""):
    """The fixture's environment: the shell's without the HOS_ switches (HOS_NATIVE_AUDIO_DSP, HOS_AB, HOS_AUDIO_*, ...),
    so the mixer reads its defaults and the test alone says which loops a frame runs on; and the compiler's folder
    first on the path (llvm-mingw's runtime, libunwind.dll, is beside its clang: a compiler found through
    LONGSHOT_MINGW is not on the path, and the fixture then did not start)"""
    env = {name: value for name, value in environ.items() if not name.upper().startswith("HOS_")}
    folder = os.path.dirname(cc)
    if folder:
        path = next((name for name in env if name.upper() == "PATH"), "PATH")
        env[path] = folder + os.pathsep + env.get(path, "")
    return env


def c_flags(c_march, windows):
    """The fixture's flags that depend on the CPU level and the system. Off Windows, _POSIX_C_SOURCE on the command
    line: the forced include (longshot_env.h) brings <stdlib.h> in before the fixture's own lines, and glibc under
    -std=c11 has then chosen its features without clock_gettime and CLOCK_MONOTONIC"""
    return [*(["-march=" + c_march] if c_march else []), *([] if windows else ["-D_POSIX_C_SOURCE=200809L"])]


def sibling_rustc(cargo_path, _resolve=lambda p: p.resolve()):
    """Find rustc beside cargo_path first (preserving shim directories and symlinks as an absolute path), then beside its resolved target."""
    ext = ".exe" if os.name == "nt" else ""
    p = Path(cargo_path)
    if not p.is_absolute():
        p = Path.cwd() / p
    for base in (p, _resolve(p)):
        cand = base.with_name("rustc" + ext)
        if cand.is_file():
            return str(cand)
    return None


def resolve_rustc(cargo_arg):
    """Resolve rustc from an explicit --cargo / LONGSHOT_CARGO toolchain, or from PATH when unset."""
    explicit = cargo_arg or os.environ.get("LONGSHOT_CARGO")
    if explicit:
        found = shutil.which(explicit)
        return sibling_rustc(found) if found else None
    found_cargo = shutil.which("cargo")
    if found_cargo:
        found_rustc = sibling_rustc(found_cargo)
        if found_rustc:
            return found_rustc
    return shutil.which("rustc")


def kernels(rustc_cmd, march, out_dir):
    """Build the dependency-free hos-audio-dsp crate directly with rustc (using [profile.game] flags) so offline
    container runs never need Cargo workspace registry resolution."""
    ws = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    ed = re.search(r'^edition\s*=\s*"(\d+)"', ws, re.M)
    edition = ed.group(1) if ed else "2024"
    library = str(Path(out_dir) / "libhos_audio_dsp.a")
    command = [
        rustc_cmd, str(ROOT / "game/crates/hos-audio-dsp/src/lib.rs"),
        "--crate-name", "hos_audio_dsp",
        "--crate-type", "staticlib",
        "--edition", edition,
        "-C", "opt-level=3",
        "-C", "panic=abort",
        "-C", "overflow-checks=no",
        "-C", "lto=thin",
        "-C", "codegen-units=1",
        "-o", library,
    ]
    if os.name == "nt":   # (llvm-mingw's Windows, the target the game's C and Rust are built for)
        command += ["--target", "x86_64-pc-windows-gnullvm"]
    if march:
        command += ["-C", "target-cpu=" + march]
    result = run(command, cwd=ROOT, timeout=300)
    if result.returncode or not Path(library).is_file():
        print(result.stderr, end="", file=sys.stderr)
        raise SystemExit("the kernels did not build: " + " ".join(command))
    return library


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cc", default=None)
    parser.add_argument("--cargo", default=None)
    parser.add_argument("--march", default=None, help="the CPU level both sides are built for: --c-march and --rust-cpu in one")
    parser.add_argument("--c-march", default=None, help="the C's CPU level (a release's: x86-64-v3)")
    parser.add_argument("--rust-cpu", default=None, help="the kernels' CPU level (a release's: x86-64, Rust's baseline)")
    parser.add_argument("--source", type=Path, default=ROOT / "host/nn_audio.c")
    parser.add_argument("--bench", action="store_true", help="also run the 5-round 64-voice timing loop")
    args = parser.parse_args()
    c_march, rust_cpu = args.c_march or args.march, args.rust_cpu or args.march
    cc = compiler(args.cc)
    rustc = resolve_rustc(args.cargo)
    # (the environment's own rule, checked here: a shell's switch at 0 is not the fixture's)
    assert fixture_environment({"HOS_NATIVE_AUDIO_DSP": "0", "HOS_AB": "x", "hos_audio_stats": "1", "PATH": "p"}) == {"PATH": "p"}
    assert c_flags("x86-64-v3", False) == ["-march=x86-64-v3", "-D_POSIX_C_SOURCE=200809L"] and c_flags(None, True) == []
    assert resolve_rustc("__nonexistent_cargo_path__") is None
    with tempfile.TemporaryDirectory(prefix="audio-shim-") as shim_tmp:
        ext = ".exe" if os.name == "nt" else ""
        shim_dir, real_dir = Path(shim_tmp) / "shim", Path(shim_tmp) / "real"
        shim_dir.mkdir(), real_dir.mkdir()
        shim_cargo, shim_rustc = shim_dir / ("cargo" + ext), shim_dir / ("rustc" + ext)
        real_disp = real_dir / ("rustup" + ext)
        shim_cargo.write_text("", encoding="utf-8")
        shim_rustc.write_text("", encoding="utf-8")
        real_disp.write_text("", encoding="utf-8")
        os.chmod(shim_cargo, 0o755)
        assert sibling_rustc(str(shim_cargo), _resolve=lambda _: real_disp) == str(shim_rustc)
        old_cwd = os.getcwd()
        try:
            os.chdir(shim_dir)
            expected_rel = str(Path.cwd() / shim_rustc.name)
            rel_hit = sibling_rustc("./cargo" + ext, _resolve=lambda _: real_disp)
            assert rel_hit == expected_rel and os.path.isabs(rel_hit)
            rel_res = resolve_rustc("./cargo" + ext)
            assert rel_res == expected_rel and os.path.isabs(rel_res)
        finally:
            os.chdir(old_cwd)
        shim_rustc.unlink()
        assert sibling_rustc(str(shim_cargo), _resolve=lambda _: real_disp) is None
    if not cc or not rustc:
        raise SystemExit("FAIL: no C compiler or no rustc/cargo (set --cc / LONGSHOT_MINGW and --cargo / LONGSHOT_CARGO)")
    source = args.source.read_text(encoding="utf-8")
    mixer = between(source, "#define FRAME 240", "/* (the output's platform parts")
    system = ["-lntdll", "-luserenv", "-lws2_32", "-lbcrypt"] if os.name == "nt" else ["-lpthread", "-ldl", "-lm"]
    with tempfile.TemporaryDirectory(prefix="audio-native-dsp-") as temporary:
        folder = Path(temporary)
        library = kernels(rustc, rust_cpu, folder)

        def fixture(text, name, extra_args=()):
            (folder / "audio_native_dsp.inc").write_text(text, encoding="utf-8")
            executable = folder / (name + ".exe")
            command = [*cc, "-std=c11", "-O2", "-ffp-contract=off", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                       "-Wno-unused-variable", "-Wno-unused-parameter", "-Wno-unused-but-set-variable",
                       *c_flags(c_march, os.name == "nt"),
                       "-include", str(ENV_ON_H), "-I" + str(folder), str(ROOT / "tests/audio_native_dsp_test.c"),
                       library, *system, "-lm", "-o", str(executable)]
            built = run(command, timeout=300)
            if built.returncode:
                print(built.stdout + built.stderr, end="", file=sys.stderr)
                raise SystemExit("the fixture did not compile (%s)" % name)
            return run([str(executable), *extra_args], timeout=600,
                       env=fixture_environment(os.environ, shutil.which(cc[0]) or cc[0]))

        result = fixture(mixer, "fixture", ("--bench",) if args.bench else ())
        print(result.stdout, end="")
        print(result.stderr, end="", file=sys.stderr)
        if result.returncode:
            raise SystemExit("the fixture failed: exit code %d (0x%X)" % (result.returncode, result.returncode & 0xFFFFFFFF))
        for number, (what, old, new) in enumerate(BROKEN):
            if mixer.count(old) != 1:
                raise SystemExit("broken variant %r: its text is in the mixer %d times, not once" % (what, mixer.count(old)))
            result = fixture(mixer.replace(old, new), "broken%d" % number)
            if result.returncode == 0 or "FAIL" not in result.stderr:
                raise SystemExit("broken variant %r passed: the comparison does not see it" % what)
            print("  caught: " + what + " (" + result.stderr.strip().splitlines()[-1] + ")")
    print("PASS: %d broken variants caught" % len(BROKEN))


if __name__ == "__main__":
    main()
