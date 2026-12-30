# `dev.py smoke`'s judgement (scripts/devtools/smoke.py), game-free: which bridge replies and log lines make a run
# PASS or FAIL, and its plan. Run: python3 -m unittest tests.py.test_dev_smoke
import contextlib
import io
import os
import tempfile
import unittest
from unittest import mock

from devtools import fakeheadset, games, gametests, smoke

PLAY = {"state": "play", "stalled": False}
MENU = {"state": "play", "overlays": {"menu_open": True, "hosted": "system/menu"}}

class Verdict(unittest.TestCase):
    def test_pass(self):
        self.assertEqual(smoke.verdict(True, PLAY, MENU, [], frames=True, shots=True), [])

    def test_never_in_play(self):
        fails = smoke.verdict(False, None, None, [], frames=True, shots=True)
        self.assertEqual(len(fails), 1)
        self.assertIn("did not reach play", fails[0])

    def test_stalled_or_left_play(self):
        self.assertIn("stalled", smoke.verdict(True, dict(PLAY, stalled=True), MENU, [], frames=True, shots=True)[0])
        title = dict(PLAY, state="title")
        self.assertIn("state title", smoke.verdict(True, title, MENU, [], frames=True, shots=True)[0])

    def test_menu(self):
        closed, no_page = {"overlays": {"menu_open": False}}, {"overlays": {"menu_open": True, "hosted": None}}
        self.assertIn("did not open the menu", smoke.verdict(True, PLAY, closed, [], frames=True, shots=True)[0])
        self.assertEqual(smoke.verdict(True, PLAY, closed, [], frames=True, shots=True, by="the held Menu button"),
                         ["the held Menu button did not open the menu"])
        self.assertIn("without its page", smoke.verdict(True, PLAY, no_page, [], frames=True, shots=True)[0])
        self.assertIn("did not open the menu", smoke.verdict(True, PLAY, None, [], frames=True, shots=True)[0])

    def test_the_frames_and_the_pictures_are_required(self):
        self.assertEqual(smoke.verdict(True, PLAY, MENU, [], frames=False, shots=True),
                         ["it did not present the frames in time"])
        self.assertEqual(smoke.verdict(True, PLAY, MENU, [], frames=True, shots=False), ["the pictures were not taken"])

    def test_log_lines_fail_a_run_that_looked_fine(self):
        self.assertEqual(smoke.verdict(True, PLAY, MENU, ["FATAL: x"], frames=True, shots=True), ["its log: FATAL: x"])

    def test_a_game_with_no_save_need_not_be_in_play(self):
        title = dict(PLAY, state="unknown")
        run = dict(frames=True, shots=True, from_save=False)
        self.assertEqual(smoke.verdict(True, title, MENU, [], **run), [])
        self.assertIn("stalled", smoke.verdict(True, dict(title, stalled=True), MENU, [], **run)[0])
        self.assertIn("frames in time", smoke.verdict(True, title, MENU, [], **dict(run, frames=False))[0])

class BadLines(unittest.TestCase):
    def test_lines(self):
        with tempfile.TemporaryDirectory() as d:
            log = os.path.join(d, "log.txt")
            with open(log, "w", encoding="utf-8") as f:
                f.write("vk: fine\nhost: FATAL: no image\nscript runtime: the built-in mod system/menu did not start\n"
                        "an unhandled exception in x\nFATALITY is a word\n")
            self.assertEqual(smoke.bad_lines(log), ["host: FATAL: no image",
                                                    "script runtime: the built-in mod system/menu did not start",
                                                    "an unhandled exception in x"])
            self.assertEqual(smoke.bad_lines(os.path.join(d, "none.txt")), [])

class Plan(unittest.TestCase):
    def test_plan(self):
        a = type("A", (), {"runtime": "/x/rt-mine", "save": "kokiri-start", "frames": 900, "timeout": 300,
                           "window": False, "desc": None})()
        p = smoke.plan_of(a)
        self.assertEqual(p["runtime"], os.path.abspath("/x/rt-mine"))
        self.assertTrue(p["headless"])
        self.assertEqual(p["env"]["LONGSHOT_SET"], "system/skip-title:skip_title_screen=1")
        self.assertEqual(p["env"]["RX_VK_SHOT_MENU"], "1")
        self.assertIn("rt-mine", p["desc"])
        self.assertIn(os.path.join("runs", "smoke"), p["folder"])


    def test_the_game_may_live_longer_than_every_wait(self):
        """The supervisor's clock starts before the first frame: the start, the way to play and the frames all fit in it"""
        import longshot_bridge
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()), \
                mock.patch.object(longshot_bridge, "start_session", side_effect=longshot_bridge.Failed("no game", 2)) as start:
            plan = {"folder": os.path.join(d, "run"), "desc": "", "save": "a-save", "env": {}, "runtime": "/x", "headless": True,
                    "timeout": 1200, "frames": 36000}
            self.assertEqual(smoke.run(plan), 2)
        given = start.call_args.kwargs
        self.assertGreater(given["longest"], given["timeout"] + plan["timeout"] + plan["frames"] / 10)

    def test_a_game_with_no_package_runs_from_its_start(self):
        with tempfile.TemporaryDirectory() as rt:
            with open(os.path.join(rt, games.NOTE), "w") as f:
                f.write("0" * 63 + "1\n")
            p = smoke.plan_of(type("A", (), {"runtime": rt, "save": None, "frames": 900, "timeout": 300, "window": False,
                                             "desc": None})())
        self.assertIsNone(p["save"])
        self.assertNotIn("LONGSHOT_SET", p["env"])
        self.assertIn("from its start", p["desc"])


class FakeSwitches(unittest.TestCase):
    """--fake NAME=VALUE: the fake runtime's own switches reach the run, and the run's own paths, presses and shell strip
    stay its own"""

    def args(self, headset=True, view="third", fake=("FOV_FIXED=1",), desc=None, dry_run=True):
        return type("A", (), {"runtime": "/x/rt-mine", "save": "kokiri-start", "frames": 900, "timeout": 300,
                              "window": False, "desc": desc, "headset": headset, "view": view,
                              "fake": list(fake), "dry_run": dry_run})()

    def quiet(self):
        # (the command says what it refused and what it planned: the test wants the status, not the noise)
        return contextlib.redirect_stdout(io.StringIO())

    def test_the_names_the_runtime_gives_them(self):
        self.assertEqual(smoke.fake_env([]), {})
        self.assertEqual(smoke.fake_env(None), {})
        self.assertEqual(smoke.fake_env(["FOV_FIXED=warn"]), {"FAKE_XR_FOV_FIXED": "warn"})
        self.assertEqual(smoke.fake_env(["cant=5", "FAKE_XR_TURN=30"]), {"FAKE_XR_CANT": "5", "FAKE_XR_TURN": "30"})
        self.assertEqual(smoke.fake_env(["FOV_FIXED=1", "FOV_FIXED=warn"]), {"FAKE_XR_FOV_FIXED": "warn"})
        self.assertEqual(smoke.fake_env(["shot=menu,12"]), {"FAKE_XR_SHOT": "menu,12"})   # (= inside the value)

    def test_what_is_not_one(self):
        for bad in ("FOV_FIXED", "fov fixed=1", "=1", "FOV.X=1", "pıtch=1",   # (a name that only folds into letters)
                    "FAKE_XR_=1", "FAKE_XR_FAKE_XR_TURN=1",                   # (the prefix once, and a name after it)
                    "LOG=x", "DUMP=/tmp/d", "INPUT=p", "DUMP_S=0.1", "PRESS=A",   # (the run's own: log, dumps, presses)
                    "FOV_FIXED=",          # (empty: the runtime would keep its default, and the run would read as plain)
                    "FOV_FIXED=1\n2"):     # (a value the runtime's one-line table cannot hold)
            self.assertRaises(ValueError, smoke.fake_env, [bad])

    def test_the_headset_plan_takes_them_and_keeps_its_own_paths(self):
        p = smoke.plan_of(self.args(), "/fake/build")
        self.assertEqual(p["env"]["FAKE_XR_FOV_FIXED"], "1")
        self.assertIn(fakeheadset.HEADSET_ON, p["env"]["LONGSHOT_SET"])
        self.assertIn(fakeheadset.THIRD_PERSON, p["env"]["LONGSHOT_SET"])
        self.assertTrue(p["env"]["FAKE_XR_LOG"].endswith("fake_xr.txt"))
        self.assertEqual(p["env"]["FAKE_XR_DUMP"], os.path.dirname(p["env"]["FAKE_XR_LOG"]))
        self.assertNotIn("FAKE_XR_PRESS", p["env"])
        self.assertNotIn("RX_VK_SHOT_MENU", p["env"])   # (the menu opens in the headset with no debug switch)
        self.assertIn("FOV_FIXED=1", p["desc"])   # (a comparison's runs tell apart in the queue)

    def test_the_switches_show_in_the_generated_name_only(self):
        # (a name written by hand is kept as written; a blank --desc falls back to the generated one, which names them)
        self.assertIn("FOV_FIXED=1", smoke.plan_of(self.args(desc=""), "/f")["desc"])
        self.assertEqual(smoke.plan_of(self.args(desc="mine"), "/f")["desc"], "mine")

    def test_a_run_without_the_headset_has_none_of_them(self):
        self.assertNotIn("FAKE_XR_FOV_FIXED", smoke.plan_of(self.args(headset=False, view="screen"))["env"])

    def test_the_command_refuses_before_it_builds_anything(self):
        def boom(*a, **k):
            raise AssertionError("a fake runtime was built for a run that was refused, or for a dry run")
        real, smoke.fakeheadset.build = smoke.fakeheadset.build, boom
        try:
            with self.quiet():
                self.assertEqual(smoke.cmd_smoke(self.args(headset=False, view="screen")), 2)   # --fake without it
                self.assertEqual(smoke.cmd_smoke(self.args(fake=("LOG=x",))), 2)                 # the run's own log
                self.assertEqual(smoke.cmd_smoke(self.args(fake=("FOV.X=1",))), 2)               # not a switch name
                self.assertEqual(smoke.cmd_smoke(self.args(fake=("DUMP_S=0.1",))), 2)            # timed dumps
                self.assertEqual(smoke.cmd_smoke(self.args()), 0)                                # (a dry run builds nothing)
        finally:
            smoke.fakeheadset.build = real

    def test_the_run_gets_the_switch_asked_for_and_not_the_one_in_the_shell(self):
        os.environ["FAKE_XR_FOV"] = "1.2"
        try:
            with gametests.without_switches() as left_out:
                self.assertIn("FAKE_XR_FOV", left_out)
                p = smoke.plan_of(self.args(fake=("FOV_FIXED=1",)), "/f")
                self.assertEqual(p["env"]["FAKE_XR_FOV_FIXED"], "1")
                self.assertNotIn("FAKE_XR_FOV", os.environ)     # (the launch inherits no FAKE_XR_* of its own)
                self.assertNotIn("FAKE_XR_FOV", p["env"])       # (only what --fake asked for is in the plan)
        finally:
            del os.environ["FAKE_XR_FOV"]
