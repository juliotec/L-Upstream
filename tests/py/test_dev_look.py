# `dev.py look` (scripts/devtools/look.py), game-free: a place's steps, the way to the places asked for, the columns of a
# comparison, a walk against a made-up game, and the sheet. Run: python3 -m unittest tests.py.test_dev_look
import argparse
import contextlib
import io
import os
import tempfile
import unittest
from unittest import mock

from devtools import games, look

PLACES = {"title": {"steps": ["wait 0"]}, "menu": {"from": "title", "steps": ["A"]}, "play": {"from": "menu", "steps": []},
          "options": {"from": "title"}, "market": {"save": True, "scene": "market"}, "field": {"save": True, "scene": "field"}}


class Steps(unittest.TestCase):
    def test_what_each_one_is(self):
        self.assertEqual(look.parse("wait 2.5"), ("wait", {"seconds": 2.5}))
        self.assertEqual(look.parse("wait in_play"), ("wait", {"event": "in_play"}))
        self.assertEqual(look.parse("A"), ("press", {"buttons": ["A"], "player": 1, "seconds": look.HELD}))
        self.assertEqual(look.parse("2:L+R 0.5"), ("press", {"buttons": ["L", "R"], "player": 2, "seconds": 0.5}))
        self.assertEqual(look.parse("stick L 0 -1 2"), ("stick", {"stick": "L", "x": 0, "y": -1, "seconds": 2}))
        self.assertEqual(look.parse("pads 3"), ("ask", {"cmd": "controllers", "count": 3}))
        self.assertEqual(look.parse("menu insert"), ("ask", {"cmd": "menu_key", "key": "insert"}))
        self.assertEqual(look.parse({"cmd": "teleport", "to": 4}), ("ask", {"cmd": "teleport", "to": 4}))
        what, a = look.parse("A until 10 20 30 40 #0a0b0c 5")
        self.assertEqual((what, a["box"], a["rgb"], a["near"], a["buttons"]), ("until", (10, 20, 30, 40), (10, 11, 12), 5, ["A"]))
        self.assertIsNone(look.parse("until 10 20 30 40 #0a0b0c")[1]["buttons"])

    def test_one_that_is_none_is_refused(self):
        for bad in ("", "wait", "wait long", "a", "A B", "A until 1 2 3 #000000", "until 1 2 3 4 000000", "stick U 0 0 1", {"to": 4}):
            with self.assertRaises(ValueError, msg=repr(bad)):
                look.parse(bad)

    def test_every_packages_places_can_be_walked(self):
        for game in games.packages():
            places = look.places_of(game)
            for name in list(places) + game.tools.get("look", []):
                look.routes_to(places, [name])
                for step in places[name].get("steps", ()):
                    look.parse(step)
            for step in game.tools.get("first_start", {}).get("steps", ()):
                look.parse(step)


class Ways(unittest.TestCase):
    def test_places_in_a_row_are_one_start(self):
        self.assertEqual(look.routes_to(PLACES, ["title", "menu", "play"]), [(False, ["title", "menu", "play"])])
        self.assertEqual(look.routes_to(PLACES, ["play"]), [(False, ["title", "menu", "play"])])
        self.assertEqual(look.routes_to(PLACES, ["market", "field"]), [(True, ["market", "field"])])

    def test_another_way_is_another_start(self):
        self.assertEqual(look.routes_to(PLACES, ["menu", "options", "market"]),
                         [(False, ["title", "menu"]), (False, ["title", "options"]), (True, ["market"])])
        self.assertEqual(look.routes_to(PLACES, ["play", "menu"]), [(False, ["title", "menu", "play"])])

    def test_no_such_place_and_a_ring(self):
        with self.assertRaises(ValueError):
            look.routes_to(PLACES, ["moon"])
        with self.assertRaises(ValueError):
            look.routes_to({"a": {"from": "b"}, "b": {"from": "a"}}, ["a"])


    def test_the_way_to_play_of_a_game_with_no_save(self):
        """What smoke walks: a package's `play` from its start, nothing for a game that has none"""
        ways = {g.id: look.way_to_play(g) for g in [*games.packages(), games.Package("generic")]}
        self.assertEqual(ways["generic"], [])
        for game in games.packages():
            self.assertEqual(bool(ways[game.id]), "play" in game.tools.get("places", {}), game.id)


class Command(unittest.TestCase):
    def plan(self, build, *args):
        """What `look --dry-run` prints for the game of main's build id `build`"""
        parser = argparse.ArgumentParser()
        look.add_commands(parser.add_subparsers())
        with tempfile.TemporaryDirectory() as game:
            with open(os.path.join(game, games.NOTE), "w", encoding="utf-8") as f:
                f.write(build)
            a = parser.parse_args(["look", "--dry-run", "--runtime", game, *args])
            with contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()):
                status = a.func(a)
        return status, dict(line.split(": ", 1) for line in out.getvalue().splitlines())

    def test_a_game_with_no_package_is_watched(self):
        status, plan = self.plan("ab" * 32, "--every", "8", "--steps", "wait 4; A")
        self.assertEqual((status, plan["watch"], plan["every"], plan["save"]), (0, "True", "8.0", "None"))
        self.assertIn("generic", plan["folder"])

    def test_a_step_that_is_none_runs_nothing(self):
        self.assertEqual(self.plan("ab" * 32, "--steps", "press a")[0], 2)


class Game:
    """A session that only counts: a game that is up until it is stopped"""
    def __init__(self):
        self.state, self.followed, self.folder = "running", True, "/x"

    def info(self):
        return {"state": self.state, "log": os.devnull}

    def stop(self, **_):
        self.state = "finished"

    def unfollow(self):
        self.followed = False


class Ends(unittest.TestCase):
    """No game stays up but the last one of --keep, whatever went wrong"""
    def run_look(self, visit, keep, starts=1, save=None, game=None, places=PLACES):
        up, self.launched = [], []

        def launch(*_, **how):
            self.launched.append(how)
            self.assertFalse([g for g in up if g.state == "running"], "two games at once")
            up.append(Game())
            return up[-1]
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(look, "launch", launch), \
                mock.patch.object(look, "visit", visit), mock.patch.object(look, "say"), mock.patch.object(look.signal, "signal"):
            plan = {"folder": os.path.join(folder, "run"), "watch": False, "keep": keep, "fresh": False, "headless": True, "extra": [],
                    "env": {}, "desc": "", "longest": 60, "save": save, "names": ["menu"],
                    "starts": starts if isinstance(starts, list) else [(False, ["menu"])] * starts,
                    "runs": [{"runtime": "/x", "sets": [], "label": "x"}]}
            try:
                look.run(plan, game or games.Package("generic"), places)
            except (KeyboardInterrupt, TypeError, SystemExit):
                pass
        return [(g.state, g.followed) for g in up]

    def test_every_way_out(self):
        def ends(error):
            def visit(*_):
                if error:
                    raise error
            return visit
        for error in (None, look.Lost("no menu")):
            self.assertEqual(self.run_look(ends(error), False), [("finished", True)])
            self.assertEqual(self.run_look(ends(error), True, starts=2), [("finished", True), ("running", False)])
        for error in (TypeError("a bug"), KeyboardInterrupt(), SystemExit(143)):
            for keep in (False, True):
                self.assertEqual(self.run_look(ends(error), keep), [("finished", True)], repr(error))


    def test_only_a_start_from_the_save_gets_it(self):
        """The title and the menu of a package that has a save too are a new player's"""
        starts = look.routes_to(PLACES, ["title", "menu", "market"])
        self.run_look(lambda *_: None, False, save="a-save", starts=starts)
        self.assertEqual([how["save"] for how in self.launched], [None, "a-save"])

    def test_a_way_of_steps_from_the_save_sees_the_title(self):
        """Only a scene's start skips it: Ocarina's menu is Continue, behind its title"""
        game = next(g for g in games.packages() if "skip_title" in g.tools)
        places = look.places_of(game)
        starts = look.routes_to(places, ["title", "menu", "kokiri-forest"])
        self.run_look(lambda *_: None, False, save=game.tools["save"], starts=starts, game=game, places=places)
        self.assertEqual([(how["save"], game.tools["skip_title"] in how["sets"]) for how in self.launched],
                         [(game.tools["save"], False), (game.tools["save"], True)])


class Watch(unittest.TestCase):
    """--watch, on a clock of its own"""
    def watch(self, picture, frame=60, ends_after=None):
        now, game = [0.0], Game()

        def sleep(s):
            now[0] += s
            if ends_after is not None and now[0] >= ends_after:
                game.state = "finished"
        game.request = lambda *_, **__: {"frame": frame}
        pictures = {}
        with mock.patch.object(look.Walk, "picture", picture), mock.patch.object(look, "say"), \
                mock.patch.object(look.time, "monotonic", lambda: now[0]), mock.patch.object(look.time, "sleep", sleep):
            look.watch(game, [], 5, 10, pictures, "/x/")
        return list(pictures)

    def test_a_picture_at_each_interval(self):
        self.assertEqual(self.watch(lambda _, name: name), ["0 s", "5 s", "10 s"])

    def test_no_picture_is_no_success(self):
        def refused(*_):
            raise look.Lost("no shot")
        with self.assertRaisesRegex(look.Lost, "no picture in 10 s"):
            self.watch(refused)
        with self.assertRaisesRegex(look.Lost, "no picture in 10 s"):
            self.watch(lambda _, name: name, frame=0)

    def test_a_game_that_ends_after_its_last_picture(self):
        with self.assertRaisesRegex(look.Lost, "ended within 10 s"):
            self.watch(lambda _, name: name, ends_after=15)


class Columns(unittest.TestCase):
    def labels(self, *args):
        return [c["label"] for c in look.columns(*args)]

    def test_builds_sizes_and_values(self):
        self.assertEqual(self.labels(["/x/new"], [], []), ["new"])
        self.assertEqual(self.labels(["/x/new", "/x/old"], [], ["a/b:c=on"]), ["new", "old"])
        self.assertEqual(self.labels(["/x/new"], ["1280x720", "800x600"], ["a/b:c=on,off"]),
                         ["1280x720, c=on", "1280x720, c=off", "800x600, c=on", "800x600, c=off"])
        self.assertEqual(look.columns(["/x"], ["800x600"], [r"a/b:c=1\,2"])[0]["sets"], [look.OUTPUT + "=800x600", r"a/b:c=1\,2"])
        with self.assertRaises(ValueError):
            look.columns(["/x"], [], ["vsync=on"])


    def test_a_size_s_pictures_are_as_large(self):
        self.assertEqual(look.shot_size([look.OUTPUT + "=2560x1080", "a/b:c=1"]), {"RX_VK_SHOT_W": "2560", "RX_VK_SHOT_H": "1080"})
        self.assertEqual(look.shot_size(["a/b:c=1"]), {})


try:
    from PIL import Image
except ImportError:
    Image = None


@unittest.skipUnless(Image, "Pillow makes the pictures")
class StartedBy(unittest.TestCase):
    def test_the_builder_and_the_package_are_said(self):
        with tempfile.TemporaryDirectory() as d:
            log = os.path.join(d, "game.log")
            with open(log, "w") as f:
                f.write("longshot\nenv: the game's package: A Racing Game (racer)\n")
            self.assertEqual(look.started_by({"builder": "/b/longshot-builder", "log": log}),
                             "started by /b/longshot-builder, as the package: A Racing Game (racer)")
            with open(log, "w") as f:   # (a builder from before the line)
                f.write("longshot\n")
            self.assertIn("as the package: not said", look.started_by({"builder": "/b", "log": log}))
        self.assertIn("not known", look.started_by({"builder": None, "log": log}))


class Pictures(unittest.TestCase):
    """A made-up game: a picture whose left half turns green after three presses of A"""
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.now, self.presses, self.asked, self.drawn = 0.0, 0, [], {"width": 2560, "height": 720}

    def walk(self, needs=3):
        def ask(cmd, timeout=None, **a):
            self.asked.append(cmd)
            if cmd == "press":
                self.presses += 1
            if cmd == "shot":
                im = Image.new("RGB", (320, 90), "#ff0000")   # (32:9: the middle 16:9 is what counts)
                im.paste("#00ff00" if self.presses >= needs else "#0000ff", (80, 0, 160, 90))
                im.save(a["path"])
            return {"fps": 60, "game_picture": self.drawn}

        def sleep(s):
            self.now += s
        return look.Walk(ask, self.folder.name, sleep, lambda: self.now)

    def test_until_presses_till_the_colour_is_there(self):
        self.walk().step("A until 0 0 50 100 #00ff00")
        self.assertEqual(self.presses, 3)

    def test_a_picture_has_the_shape_the_game_drew(self):
        for drawn, size in ({"width": 2560, "height": 720}, (320, 90)), ({"width": 3840, "height": 2160}, (160, 90)), (None, (320, 90)):
            self.drawn = drawn
            with Image.open(self.walk().picture("x")) as im:
                self.assertEqual(im.size, size)

    def test_until_gives_up_and_says_what_it_saw(self):
        with self.assertRaisesRegex(look.Lost, "#0000ff"):
            self.walk(needs=10**6).step("A until 0 0 50 100 #00ff00")
        self.assertLess(self.now, look.WITHIN + 5)

    def test_only_the_places_asked_for_are_pictured(self):
        session, pictures = mock.Mock(request=self.walk().ask), {}
        with mock.patch.object(look.Walk, "picture", lambda _, name: name), mock.patch.object(look, "AFTER", 0):
            look.visit(session, None, PLACES, ["title", "menu", "play"], ["play"], [], pictures, os.path.join(self.folder.name, ""))
            self.assertEqual(list(pictures), ["play"])
            with mock.patch.object(look, "go", mock.Mock(side_effect=look.Lost("black"))), self.assertRaises(look.Lost) as lost:
                look.visit(session, None, PLACES, ["title"], ["play"], [], pictures, os.path.join(self.folder.name, ""))
        self.assertEqual((lost.exception.place, list(pictures)), ("title", ["play", "title"]))

    def test_the_sheet_has_a_row_a_place_and_a_column_a_run(self):
        a, b = (os.path.join(self.folder.name, n + ".png") for n in "ab")
        for p in (a, b):
            Image.new("RGB", (1280, 720), "#ffffff").save(p)
        runs = [{"label": "one", "pictures": {"title": a, "menu": b}}, {"label": "two", "pictures": {"title": b}}]
        out = os.path.join(self.folder.name, "sheet.jpg")
        self.assertEqual(look.sheet(runs, out), out)
        with Image.open(out) as im:
            self.assertEqual(im.size, (2 * look.PICTURE[0], 2 * (look.PICTURE[1] + 20)))
            self.assertGreater(im.getpixel((900, 200))[0], 200)
            self.assertLess(im.getpixel((900, 580))[0], 60)   # (the second run has no menu)
        self.assertIsNone(look.sheet([{"label": "none", "pictures": {}}], out))


class Lacks(unittest.TestCase):
    def test_the_functions_a_log_says_the_host_does_not_have_each_once(self):
        with tempfile.TemporaryDirectory() as d:
            log = os.path.join(d, "log.txt")
            with open(log, "w", encoding="utf-8") as f:
                f.write("[hos A] [a64] unimplemented import _ZN2nn3aoc5CountEv (lr 0x10)\n[a64] unimplemented import other (lr 0x20)\n"
                        "[hos A] nvn: nvnDeviceNew is not implemented: answered 0 (x0 0x1)\nplay: 3 frames\n"
                        "[hos B] [a64] unimplemented import _ZN2nn3aoc5CountEv (lr 0x30)\n")
            self.assertEqual(look.lacks(log), ["_ZN2nn3aoc5CountEv", "other", "nvnDeviceNew"])
            self.assertEqual(look.lacks(os.path.join(d, "none.txt")), [])


if __name__ == "__main__":
    unittest.main()
