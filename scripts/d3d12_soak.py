#!/usr/bin/env python3
"""A soak run of the Direct3D 12 back end: start a game folder through the control bridge with RX_D3D12=1, load a save,
teleport through areas for a given time (walking and swinging the camera in each, memtour.py's tour), and say whether
it held: no out-of-video-memory error, no device lost, no crash, the tour done. For "D3D12 runs out of VRAM on an 8 GB
card in Kokiri Forest, then the device is lost" (PR #2040), and for each change meant to fix it: one command, no one
playing, and a verdict a script can act on.

    python -I scripts/d3d12_soak.py GAME_DIR [--repo-save kokiri-start | --save FOLDER [--slot NN]] [--minutes 30]
        [--dests 0,1,2,3,5,19] [--dwell 60] [--settle 30] [--options FILE] [--env NAME=VALUE ...] [--vulkan]
        [--out DIR] [--launch-timeout 1800]

The run plays a profile of its own (`longshot_ctl.py launch`'s): a copy of the save, the settings from --options (a
settings.ini / longshot_options.ini; default: every row at its default), no sound, and an empty env file, so only
RX_D3D12=1 and --env's switches apply (--vulkan leaves RX_D3D12 out: the same tour on the Vulkan back end, to compare).
The game is shown in a window: the Direct3D 12 back end has no headless mode. The tour repeats --dests until --minutes
have passed (Kokiri Forest is destination 0; `longshot_ctl.py teleport` lists them all).

Written to OUT (default `runs/d3d12-soak-<time>` in the development folder; a new folder):
    vram.csv     the Direct3D 12 back end's `d3d12: video memory at present N:` lines as they come (every 150 presents):
                 VRAM used and its budget, system memory, the textures held and let go, the render targets, and
                 `vram_other`, the VRAM the line's own parts (textures, render targets) do not cover; where the back end
                 names them, the pipelines held, the mesh batches' records, the VRAM mirrors and `vram_rest`, what is
                 left once all of those are taken out
    marks.csv    the tour's events with wall times (memtour.py's)
    problems.txt every out-of-memory (0x8007000e), device-lost, removed, hung, FATAL and crash line, with its time
    summary.md   the verdict (PASS or FAIL and why), the peaks, each area's peak VRAM, the counts
    run/         the control run's folder (manifest, log.txt: the game's whole log; keep it on the PC, it is not scrubbed)

Exit status 0: PASS. 1: FAIL (the game had a problem). 2: the soak could not run (bad arguments, no game). Standard
library only."""
import argparse
import csv
import json
import os
import re
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import longshot_bridge  # noqa: E402
import memtour  # noqa: E402

DEFAULT_DESTS = "0,1,2,3,5,19"   # Kokiri Forest, Hyrule Field, Kakariko Village, Market, Lost Woods, Inside the Deku Tree

# (gpu/d3d12/d3d_texture.cpp textures_line: the back end's video memory line, every 150 presents)
VRAM_LINE = re.compile(r"d3d12: video memory at present (\d+): (\d+) MB of a budget of (\d+) MB in VRAM, (\d+) MB of (\d+) MB "
                       r"in system memory; textures: (\d+) held, (\d+) MB; (\d+) let go \((\d+) MB\).*?render targets: (\d+) at "
                       r"\d+ addresses, (\d+) MB;")
# (and, where the back end counts them, the pipelines it holds: every one takes the driver's VRAM for its code)
PIPES = re.compile(r"pipelines: (\d+) graphics, (\d+) compute held, (\d+) put out of use")
# (the textures' heaps: the VRAM they hold that no texture is placed in yet counts in none of the line's parts either)
HEAPS = re.compile(r"(\d+) heaps of (\d+) MB held \((\d+) MB of them free\)")
# (and the mesh batches' record slots, 128 MB each, and the VRAM mirrors of guest memory: VRAM no other part counts)
MORE = re.compile(r"mesh batches: (\d+) slots of records, (\d+) MB, a payload of (\d+) MB; VRAM mirrors: (\d+) MB held")
VRAM_COLUMNS = ["wall", "present", "vram", "vram_budget", "sysmem", "sysmem_budget", "textures", "textures_mb",
                "let_go", "let_go_mb", "targets", "targets_mb", "pipes_graphics", "pipes_compute", "pipes_retired", "heaps_free_mb", "vram_other",
                "mesh_slots", "mesh_mb", "mirrors_mb", "vram_rest"]
# (what makes a run fail: the lines the back end writes when it runs out of memory, loses the device or the game stops)
PROBLEMS = [("out_of_memory", re.compile(r"0x8007000e|E_OUTOFMEMORY", re.I)),
            ("device_lost", re.compile(r"d3d12: device lost(?!:   )")),
            ("removed", re.compile(r"0x887a0005|DXGI_ERROR_DEVICE_REMOVED", re.I)),
            ("hung", re.compile(r"0x887a0006|the device hung", re.I)),
            ("reset", re.compile(r"0x887a0007", re.I)),
            ("fatal", re.compile(r"\bFATAL\b")),
            # (the host's crash report, host/host_glue.c: the game can fault in the tour's last seconds, the tour then "done")
            ("crash", re.compile(r"\bCRASH: exception\b"))]
# (the game went on with Vulkan: what the run shows is not the Direct3D 12 back end's)
VULKAN_LINE = re.compile(r"Vulkan instead|rx: renderer: Vulkan")
BACKEND_LINE = re.compile(r"d3d12: started on|rx: renderer|Vulkan instead|did not start")


def parse_vram(line):
    """{column: int} for a `d3d12: video memory at present` line, or None"""
    m = VRAM_LINE.search(line)
    if not m:
        return None
    v = [int(x) for x in m.groups()]
    row = dict(zip(VRAM_COLUMNS[1:12], v))
    p = PIPES.search(line, m.end())
    row.update(zip(VRAM_COLUMNS[12:15], [int(x) for x in p.groups()] if p else [""] * 3))
    h = HEAPS.search(line, m.start())
    row["heaps_free_mb"] = int(h.group(3)) if h else ""
    row["vram_other"] = row["vram"] - row["textures_mb"] - row["targets_mb"]
    more = MORE.search(line, m.end())
    if more:
        slots, records, payload, mirrors = (int(x) for x in more.groups())
        row.update(mesh_slots=slots, mesh_mb=records + payload, mirrors_mb=mirrors)
        # (what is left once every part the line names is taken out: the rings, the page tables, the pipelines' code)
        row["vram_rest"] = row["vram_other"] - (row["heaps_free_mb"] or 0) - records - payload - mirrors
    else:
        row.update(mesh_slots="", mesh_mb="", mirrors_mb="", vram_rest="")
    return row


def problems_in(line):
    """The PROBLEMS kinds a log line shows (a line can be several: a device lost that says 0x887a0006)"""
    return [kind for kind, rx in PROBLEMS if rx.search(line)]


class LogWatch(threading.Thread):
    """Follows the game's log as it is written: vram.csv rows, problems.txt lines and their counts, the back end's start"""

    def __init__(self, log, out, interval=1.0, clock=time.time):
        super().__init__(daemon=True)
        self.log, self.out, self.interval, self.clock = Path(log), Path(out), interval, clock
        self.rows, self.counts, self.first, self.backend = [], {}, {}, []
        self.on_vulkan = False
        self.stopping = threading.Event()
        self.lost = threading.Event()   # (a device lost, removed or hung: the tour stops, nothing more is drawn)
        self.pos, self.rest = 0, b""
        self.vram = open(self.out / "vram.csv", "w", buffering=1, newline="")
        self.vram_w = csv.writer(self.vram)
        self.vram_w.writerow(VRAM_COLUMNS)
        self.problems = open(self.out / "problems.txt", "w", buffering=1, encoding="utf-8")

    def feed(self, text):
        wall = self.clock()
        for line in text.splitlines():
            row = parse_vram(line)
            if row:
                row["wall"] = round(wall, 1)
                self.rows.append(row)
                self.vram_w.writerow([row[c] for c in VRAM_COLUMNS])
            kinds = problems_in(line)
            for k in kinds:
                self.counts[k] = self.counts.get(k, 0) + 1
                self.first.setdefault(k, line.strip()[:400])
            if kinds:
                self.problems.write(f"{wall:.1f} {','.join(kinds)} {line.strip()[:400]}\n")
            if {"device_lost", "removed", "hung", "reset", "fatal", "crash"} & set(kinds):
                self.lost.set()
            self.on_vulkan |= bool(VULKAN_LINE.search(line))
            if len(self.backend) < 4 and BACKEND_LINE.search(line):
                self.backend.append(line.strip()[:300])

    def poll(self):
        try:
            with self.log.open("rb") as f:
                f.seek(self.pos)
                data = f.read()
        except OSError:
            return
        self.pos += len(data)
        data = self.rest + data
        cut = data.rfind(b"\n") + 1
        self.rest = data[cut:]
        if cut:
            self.feed(data[:cut].decode("utf-8", "replace"))

    def run(self):
        while not self.stopping.wait(self.interval):
            self.poll()

    def stop(self):
        self.stopping.set()
        if self.is_alive():
            self.join(10)
        self.poll()
        if self.rest:
            self.feed(self.rest.decode("utf-8", "replace") + "\n")
            self.rest = b""
        self.vram.close()
        self.problems.close()


class Ended(Exception):
    """The game is gone or its device is lost: the tour stops"""


class SoakTour(memtour.Tour):
    """memtour's tour, stopped as soon as the device is lost or the game ends, and repeated until a deadline"""

    def __init__(self, ctl, b, mark, watch, session, clock=time.time, sleep=time.sleep):
        super().__init__(ctl, b, mark, clock, sleep)
        self.watch, self.session = watch, session

    def request(self, cmd, **args):
        if self.watch.lost.is_set():
            raise Ended("the device was lost")
        if self.session.info()["state"] != "running":
            raise Ended("the game ended")
        return super().request(cmd, **args)

    def to_play(self, timeout=1200):
        """memtour's, but a press or a wait that runs out is not the end: the first minutes translate programs (a cold
        cache stalled the replay for 20 s at a time on an A750, and 60 presents took longer than 60 s)"""
        self.request("wait", event="frame", frame=1, timeout=900)
        end = self.clock() + timeout
        while True:
            if self.ctl.ready_status(self.request("status"), "play"):
                return
            if self.clock() > end:
                raise self.ctl.Failed("the save was not loaded after %d s" % timeout, 3)
            try:
                self.request("press", buttons="A", frames=8, timeout=30)
                self.request("wait", event="present", frames=60, timeout=60)
            except self.ctl.Failed as e:
                self.mark("slow_start", e)

    def soak(self, dests, dwell, settle, minutes):
        self.to_play()
        self.mark("in_play")
        end = self.clock() + minutes * 60   # (from the save's start: a first start can take longer than the tour)
        self.walk(settle)
        lap = 0
        while self.clock() < end:
            for d in dests:
                if self.clock() >= end:
                    break
                if self.teleport(lap, d):
                    self.mark("dwell", f"{lap}:{d}")
                    self.walk(min(dwell, max(0.0, end - self.clock())))
            lap += 1
        self.mark("tour_done", f"{lap} laps")


def areas(rows, marks):
    """[(area, peak VRAM, peak other)] in tour order, each area from its arrival to the next teleport"""
    spans, cur = [], None
    for wall, event, detail in marks:
        if event == "arrived":
            cur = (detail.split(":", 2)[-1], wall)
        elif event in ("teleport", "tour_done", "ended", "error") and cur:
            spans.append((cur[0], cur[1], wall))
            cur = None
    if cur:
        spans.append((cur[0], cur[1], float("inf")))
    out = []
    for name, t0, t1 in spans:
        inside = [r for r in rows if t0 <= r["wall"] < t1]
        if inside:
            out.append((name, max(r["vram"] for r in inside), max(r["vram_other"] for r in inside)))
    return out


def mb_per_pipeline(rows):
    """The slope of the VRAM the line's parts do not cover against the pipelines held (least squares), or None: what each
    pipeline costs, if pipelines are what that VRAM is"""
    xs = [r["pipes_graphics"] + r["pipes_compute"] for r in rows]
    ys = [r["vram_rest"] if r.get("vram_rest", "") != "" else r["vram_other"] for r in rows]
    if len(xs) < 3:
        return None
    mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
    sxx = sum((x - mx) ** 2 for x in xs)
    return None if not sxx else sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sxx


def verdict(counts, tour_done, exit_code, why_not_done="", fell_back=False):
    """(PASS or FAIL, reasons); fell_back: a run meant for Direct3D 12 whose log says Vulkan ran"""
    reasons = ["the game ran on Vulkan, not Direct3D 12"] if fell_back else []
    for kind in ("device_lost", "removed", "hung", "reset", "fatal", "crash", "out_of_memory"):
        if counts.get(kind):
            reasons.append(f"{counts[kind]} {kind.replace('_', ' ')} line(s)")
    if not tour_done:
        reasons.append("the tour did not finish" + (f" ({why_not_done})" if why_not_done else ""))
    if exit_code not in (0, None):
        reasons.append(f"the game exited {exit_code}")
    return ("FAIL" if reasons else "PASS"), reasons


def summarize(header, rows, marks, watch, result, reasons):
    lines = [header, "", f"**{result}**" + (": " + "; ".join(reasons) if reasons else ""), ""]
    if watch.backend:
        lines += ["Back end: " + " / ".join(watch.backend), ""]
    if rows:
        peak = max(rows, key=lambda r: r["vram"])
        over = sum(1 for r in rows if r["vram"] > r["vram_budget"])
        lines += ["| | peak | at present |", "|---|---|---|",
                  f"| VRAM used (MB) | {peak['vram']} of {peak['vram_budget']} | {peak['present']} |",
                  f"| textures (MB) | {max(r['textures_mb'] for r in rows)} | |",
                  f"| render targets (MB) | {max(r['targets_mb'] for r in rows)} | |",
                  f"| VRAM not in textures or targets (MB) | {max(r['vram_other'] for r in rows)} | |",
                  f"| free space in the textures' heaps (MB) | {max((r['heaps_free_mb'] or 0) for r in rows)} | |",
                  f"| system memory (MB) | {max(r['sysmem'] for r in rows)} | |"]
        more = [r for r in rows if r["mesh_mb"] != ""]
        if more:
            lines += [f"| mesh batches' records and payload (MB) | {max(r['mesh_mb'] for r in more)} | |",
                      f"| VRAM mirrors (MB) | {max(r['mirrors_mb'] for r in more)} | |",
                      f"| VRAM no part of the line names (MB) | {max(r['vram_rest'] for r in more)} | |"]
        piped = [r for r in rows if r["pipes_graphics"] != ""]
        if piped:
            lines.append(f"| pipelines held (graphics + compute) | {max(r['pipes_graphics'] + r['pipes_compute'] for r in piped)} | |")
            per = mb_per_pipeline(piped)
            if per is not None:
                lines.append(f"| VRAM not in textures or targets, per pipeline held (MB, least squares) | {per:.2f} | |")
        lines += ["",
                  f"{over} of {len(rows)} video memory lines over the budget.", ""]
        per = areas(rows, marks)
        if per:
            lines += ["| area | peak VRAM (MB) | peak not in textures or targets (MB) |", "|---|---|---|"]
            lines += [f"| {n} | {v} | {o} |" for n, v, o in per]
            lines.append("")
    else:
        lines += ["No `d3d12: video memory` line in the log (was it the Direct3D 12 back end?).", ""]
    if watch.first:
        lines += ["First line of each problem:", ""] + [f"- {k}: `{v}`" for k, v in watch.first.items()] + [""]
    return "\n".join(lines)


def parse(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("game_dir")
    where = ap.add_mutually_exclusive_group()
    where.add_argument("--save", help="a save folder: a copy is the run's save, the source is only read")
    where.add_argument("--repo-save", help="a repository save (games/oot/saves/NAME); default kokiri-start")
    ap.add_argument("--slot")
    ap.add_argument("--minutes", type=float, default=30, help="how long the tour goes on after the save is loaded")
    ap.add_argument("--dests", default=DEFAULT_DESTS, help="teleport indices, comma separated, repeated until --minutes")
    ap.add_argument("--dwell", type=float, default=60, help="seconds in each area")
    ap.add_argument("--settle", type=float, default=30, help="seconds where the save loads before the first teleport")
    ap.add_argument("--options", help="the run's settings (a settings.ini or longshot_options.ini; default: the defaults)")
    ap.add_argument("--env", action="append", default=[], metavar="NAME=VALUE")
    ap.add_argument("--vulkan", action="store_true", help="the Vulkan back end: RX_D3D12 left out")
    ap.add_argument("--out", help="a new or empty folder (default runs/d3d12-soak-<time> in the development folder)")
    ap.add_argument("--exe")
    ap.add_argument("--launch-timeout", type=float, default=1800, help="seconds to the bridge (shaders may be prepared)")
    a = ap.parse_args(argv)
    if a.minutes <= 0 or a.dwell <= 0 or a.settle < 0:
        ap.error("--minutes and --dwell are above 0, --settle is not negative")
    if not a.save and not a.repo_save:
        a.repo_save = "kokiri-start"
    if a.slot and not a.save:
        ap.error("--slot goes with --save")
    try:
        a.dest_list = [int(x) for x in a.dests.split(",") if x.strip()]
    except ValueError:
        ap.error("--dests: teleport indices, comma separated")
    if not a.dest_list:
        ap.error("--dests: at least one")
    return a


def main(argv=None):
    a = parse(argv)
    env = {}
    for kv in a.env:
        k, sep, v = kv.partition("=")
        if not sep or not k:
            print("d3d12_soak: --env NAME=VALUE", file=sys.stderr)
            return 2
        env[k] = v
    if not a.vulkan:
        env.setdefault("RX_D3D12", "1")
    out = Path(a.out or longshot_bridge.dev_home() / "runs" / ("d3d12-soak-" + time.strftime("%Y%m%d-%H%M%S"))).absolute()
    if out.is_symlink() or (out.exists() and (not out.is_dir() or any(out.iterdir()))):
        print(f"d3d12_soak: {out} is not a new or empty folder", file=sys.stderr)
        return 2
    out.mkdir(parents=True, exist_ok=True)
    empty = out / "empty-env.txt"
    empty.touch()
    env.setdefault("HOS_ENV_FILE", str(empty))   # (the game folder's env file left out: only these switches)
    env.setdefault("HOS_AUDIO", "0")
    mark = memtour.Marks(out / "marks.csv")
    session = bridge = watch = None
    tour_done, why, exit_code = False, "", None
    started = time.strftime("%Y-%m-%d %H:%M")
    try:
        session = longshot_bridge.start_session(a.game_dir, run=str(out / "run"), exe=a.exe, save=a.save, slot=a.slot,
                                                repo_save=a.repo_save, options=a.options, env=env,
                                                timeout=a.launch_timeout)
        info = session.info()
        mark("started", f'pid {info["pid"]}')
        watch = LogWatch(info["log"], out)
        watch.start()
        bridge = longshot_bridge.Bridge(info["socket"], 10)
        tour = SoakTour(longshot_bridge, bridge, mark, watch, session)
        tour.soak(a.dest_list, a.dwell, a.settle, a.minutes)
        tour_done = True
    except Ended as e:
        why = str(e)
        mark("ended", e)
    except longshot_bridge.Failed as e:
        why = str(e)
        mark("error", e)
        print(f"d3d12_soak: {e}", file=sys.stderr)
        if session is None:
            mark.close()
            return 2
    except KeyboardInterrupt:
        why = "interrupted"
        mark("interrupted")
    finally:
        if session:
            try:
                exit_code = session.stop(30, terminate=True).get("exit_code")
            except Exception as e:   # (the game is gone or going: the log is what matters)
                print(f"d3d12_soak: stop: {e}", file=sys.stderr)
        if watch:
            watch.stop()
        if bridge:
            bridge.close()
        mark.close()
    if watch is None:
        return 2
    result, reasons = verdict(watch.counts, tour_done, exit_code if not tour_done else None, why,
                              fell_back=watch.on_vulkan and not a.vulkan)
    header = (f"# D3D12 soak of {Path(a.game_dir).name}\n\n{'Vulkan' if a.vulkan else 'Direct3D 12'}, save "
              f"{a.save and Path(a.save).name or 'repo ' + a.repo_save}, dests {a.dests}, dwell {a.dwell:g} s, "
              f"{a.minutes:g} min, options {Path(a.options).name if a.options else 'defaults'}, "
              f"env {' '.join(f'{k}={v}' for k, v in env.items() if k != 'HOS_ENV_FILE')}, {started}")
    text = summarize(header, watch.rows, mark.rows, watch, result, reasons)
    (out / "summary.md").write_text(text, encoding="utf-8")
    (out / "verdict.json").write_text(json.dumps({"result": result, "reasons": reasons, "counts": watch.counts,
                                                  "tour_done": tour_done, "exit_code": exit_code}, indent=1),
                                      encoding="utf-8")
    print(text)
    return 0 if result == "PASS" else 1


if __name__ == "__main__":
    sys.exit(main())
