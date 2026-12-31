"""scripts/d3d12_soak.py without a game: the Direct3D 12 back end's video memory line read into columns (and what it does
not cover), the problem lines told apart from the ones that only look like them, the log followed while it is written
(a line cut in two by a read), the tour stopped once the device is lost, each area's peak cut out by the marks, and the
verdict.

python -I -B gpu/d3d12/tests/test_d3d12_soak.py
"""
import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts"))


def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / f"{name}.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


soak = load("d3d12_soak")

# (a line as gpu/d3d12/d3d_texture.cpp textures_line writes it, from an A750 run)
LINE = ("[hos Presentation Thread] d3d12: video memory at present 19500: 5786 MB of a budget of 7329 MB in VRAM, 5823 MB of "
        "7476 MB in system memory; textures: 343 held, 1357 MB; 1309 let go (4723 MB), 340 of them made again; 0 made where "
        "one of another upload is held; 1535 placed in heaps, 19 heaps of 64 MB held (782 MB of them free), 25 made, 6 let "
        "go; 52 moved (40 MB), 6 heaps emptied; render targets: 175 at 161 addresses, 917 MB; 118 not used in 600 presents "
        "(679 MB);")


def vram_line(present, used, textures=1000, targets=500, budget=7000):
    return LINE.replace("present 19500: 5786 MB of a budget of 7329", f"present {present}: {used} MB of a budget of {budget}") \
        .replace("343 held, 1357 MB", f"343 held, {textures} MB").replace("161 addresses, 917 MB", f"161 addresses, {targets} MB")


class Lines(unittest.TestCase):
    def test_vram_line(self):
        r = soak.parse_vram(LINE)
        self.assertEqual((r["present"], r["vram"], r["vram_budget"], r["sysmem"], r["sysmem_budget"]), (19500, 5786, 7329, 5823, 7476))
        self.assertEqual((r["textures"], r["textures_mb"], r["let_go"], r["let_go_mb"]), (343, 1357, 1309, 4723))
        self.assertEqual((r["targets"], r["targets_mb"]), (175, 917))
        self.assertEqual(r["heaps_free_mb"], 782)
        self.assertEqual(r["vram_other"], 5786 - 1357 - 917)
        self.assertEqual(r["pipes_graphics"], "")   # (a back end that does not count its pipelines)
        r = soak.parse_vram(LINE + " 3 dead ones; pipelines: 2210 graphics, 75 compute held, 12 put out of use not let go yet, 0 "
                            "made again waiting")
        self.assertEqual((r["pipes_graphics"], r["pipes_compute"], r["pipes_retired"]), (2210, 75, 12))
        self.assertEqual(r["vram_rest"], "")
        r = soak.parse_vram(LINE + " 3 dead ones; pipelines: 2210 graphics, 75 compute held, 12 put out of use not let go yet, 0 "
                            "made again waiting; mesh batches: 6 slots of records, 768 MB, a payload of 64 MB; VRAM mirrors: "
                            "1536 MB held")
        self.assertEqual((r["mesh_slots"], r["mesh_mb"], r["mirrors_mb"]), (6, 832, 1536))
        self.assertEqual(r["vram_rest"], 5786 - 1357 - 917 - 782 - 832 - 1536)

    def test_not_a_vram_line(self):
        self.assertIsNone(soak.parse_vram("[hos Presentation Thread] vk: VRAM: 5786 MB used of 7329 MB allowed"))
        self.assertIsNone(soak.parse_vram("d3d12: textures: a budget of 4723 MB of VRAM (the card's 8098 MB, 7329 MB allowed)"))

    def test_problems(self):
        self.assertEqual(soak.problems_in("d3d12: draws: program 1a2b: no pipeline (0x8007000e)"), ["out_of_memory"])
        lost = ("d3d12: device lost: CreateHeap (sampled textures) failed (0x887a0005): the device was removed (0x887a0007). "
                "Nothing more is drawn")
        self.assertEqual(soak.problems_in(lost), ["device_lost", "removed", "reset"])
        hung = "d3d12: device lost: ID3D12GraphicsCommandList::Close failed (0x887a0005): the device was removed (0x887a0006)"
        self.assertIn("hung", soak.problems_in(hung))
        # (DRED's lines under a device lost add detail, not another loss)
        self.assertEqual(soak.problems_in("d3d12: device lost:   draw 12: an allocation, freed"), [])
        self.assertEqual(soak.problems_in("FATAL: indirect call to an address with no function"), ["fatal"])
        # (the host's crash report: one line of it counts, not each)
        self.assertEqual(soak.problems_in("[hos Resource Memory] CRASH: exception 0xc0000005 (read 0x1000000000a0, guest 0xa0) at "
                                          "longshot-game.exe+0x2bcc74"), ["crash"])
        self.assertEqual(soak.problems_in("[hos Resource Memory] CRASH: thread Resource Memory, sp 0x10065b8c80"), [])
        self.assertEqual(soak.problems_in("d3d12: textures: 3 let go"), [])


class Watching(unittest.TestCase):
    def test_follows_a_log_being_written(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            log = d / "log.txt"
            log.write_text("[hos] d3d12: started on Intel(R) Arc(TM) A750 Graphics\n" + vram_line(150, 1200)[:80])
            w = soak.LogWatch(log, d, clock=lambda: 100.0)
            w.poll()
            self.assertEqual(w.rows, [])   # (the line is not whole yet)
            with log.open("a") as f:
                f.write(vram_line(150, 1200)[80:] + "\n" + "d3d12: draws: program 9: no pipeline (0x8007000e)\n")
            w.poll()
            self.assertEqual([r["vram"] for r in w.rows], [1200])
            self.assertEqual(w.counts, {"out_of_memory": 1})
            self.assertFalse(w.lost.is_set())   # (out of memory alone: the tour goes on)
            with log.open("a") as f:
                f.write("d3d12: device lost: Close failed (0x887a0005): the device was removed (0x887a0006)")
            w.stop()   # (the last line, with no newline, is read at the end)
            self.assertTrue(w.lost.is_set())
            self.assertEqual(w.counts["hung"], 1)
            self.assertIn("started on", w.backend[0])
            self.assertEqual((d / "vram.csv").read_text().splitlines()[0].split(","), soak.VRAM_COLUMNS)
            self.assertEqual(len((d / "problems.txt").read_text().splitlines()), 2)


class FakeSession:
    def __init__(self, state="running"):
        self.state = state

    def info(self):
        return {"state": self.state}


class FakeWatch:
    def __init__(self):
        import threading
        self.lost = threading.Event()


class Tour(unittest.TestCase):
    def tour(self, watch, session):
        sent = []

        class B:
            def request(_, cmd, **args):
                sent.append(cmd)
                return {"ok": True}

        return soak.SoakTour(soak.longshot_bridge, B(), lambda *a: None, watch, session), sent

    def test_stops_when_the_device_is_lost(self):
        w = FakeWatch()
        t, sent = self.tour(w, FakeSession())
        t.request("status")
        w.lost.set()
        with self.assertRaises(soak.Ended):
            t.request("status")
        self.assertEqual(sent, ["status"])

    def test_a_slow_start_is_waited_out(self):
        # (a cold cache: the 60 presents after a press took longer than the wait's 60 s; the save loads later)
        sent, marks, states = [], [], iter(["menu", "menu", "play"])

        class B:
            def request(_, cmd, **args):
                sent.append(cmd)
                if cmd == "status":
                    return {"ok": True, "frame": 900, "state": next(states), "stalled": False,
                            "game": {"event": False, "loading": False}}
                if cmd == "wait" and args.get("event") == "present":
                    return {"ok": False, "error": "timeout", "message": "not met in time"}
                return {"ok": True}

        t = soak.SoakTour(soak.longshot_bridge, B(), lambda *a: marks.append(a), FakeWatch(), FakeSession())
        t.to_play()
        self.assertEqual(sent.count("press"), 2)
        self.assertEqual([m[0] for m in marks], ["slow_start", "slow_start"])

    def test_the_minutes_are_counted_from_play(self):
        """a first start that prepares its shaders for longer than the tour still gets the whole tour"""
        now = [0.0]
        tour = soak.SoakTour(None, None, lambda *a: marks.append(a), FakeWatch(), FakeSession("running"),
                             clock=lambda: now[0], sleep=lambda s: None)
        marks, walked = [], []

        def walk(seconds):
            walked.append(seconds)
            now[0] += seconds

        tour.to_play = lambda: now.__setitem__(0, now[0] + 1800)
        tour.walk = walk
        tour.teleport = lambda lap, d: True
        tour.soak([0], 60, 30, 5)
        self.assertEqual(sum(walked), 300)

    def test_stops_when_the_game_ends(self):
        t, sent = self.tour(FakeWatch(), FakeSession("exited"))
        with self.assertRaises(soak.Ended):
            t.walk(5)   # (memtour's walk goes on past a refused input, not past this)
        self.assertEqual(sent, [])


class Summary(unittest.TestCase):
    def test_areas(self):
        rows = [dict(soak.parse_vram(vram_line(p, v, textures=t)), wall=w)
                for p, v, t, w in ((150, 3000, 1000, 10), (300, 7000, 3000, 20), (450, 4000, 1000, 40), (600, 4500, 900, 50))]
        marks = [(5, "arrived", "0:0:KokiriForest_Child"), (30, "teleport", "0:1:HyruleField_Child"),
                 (35, "arrived", "0:1:HyruleField_Child"), (60, "tour_done", "1 laps")]
        self.assertEqual(soak.areas(rows, marks), [("KokiriForest_Child", 7000, 3500), ("HyruleField_Child", 4500, 3100)])

    def test_mb_per_pipeline(self):
        rows = [{"pipes_graphics": g, "pipes_compute": 0, "vram_other": 500 + g // 2} for g in (100, 1100, 2100, 4100)]
        self.assertAlmostEqual(soak.mb_per_pipeline(rows), 0.5)
        self.assertIsNone(soak.mb_per_pipeline(rows[:2]))

    def test_verdict(self):
        self.assertEqual(soak.verdict({}, True, None), ("PASS", []))
        result, reasons = soak.verdict({"out_of_memory": 43}, True, None)
        self.assertEqual(result, "FAIL")
        self.assertEqual(reasons, ["43 out of memory line(s)"])
        result, reasons = soak.verdict({"device_lost": 1, "hung": 1}, False, 3, "the device was lost")
        self.assertEqual(result, "FAIL")
        self.assertEqual(reasons, ["1 device lost line(s)", "1 hung line(s)", "the tour did not finish (the device was lost)",
                                   "the game exited 3"])

    def test_a_crash_as_the_tour_ends_fails(self):
        """The game faulted in the last area's seconds: the tour was done, the exit status not looked at, and the run passed"""
        self.assertEqual(soak.verdict({"crash": 1}, True, None), ("FAIL", ["1 crash line(s)"]))

    def test_a_run_on_vulkan_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            w = soak.LogWatch(Path(tmp) / "log.txt", tmp)
            w.feed("rx: renderer: Direct3D 12 (longshot_d3d12.dll)\n")
            self.assertFalse(w.on_vulkan)
            w.feed("rx: the Direct3D 12 back end did not start: Vulkan instead\n")
            self.assertTrue(w.on_vulkan)
            w.stop()
        result, reasons = soak.verdict({}, True, None, fell_back=True)
        self.assertEqual((result, reasons), ("FAIL", ["the game ran on Vulkan, not Direct3D 12"]))

    def test_dests_and_defaults(self):
        a = soak.parse(["game"])
        self.assertEqual((a.repo_save, a.dest_list, a.minutes), ("kokiri-start", [0, 1, 2, 3, 5, 19], 30))
        with self.assertRaises(SystemExit):
            soak.parse(["game", "--dests", "a,b"])


if __name__ == "__main__":
    unittest.main(verbosity=1)
