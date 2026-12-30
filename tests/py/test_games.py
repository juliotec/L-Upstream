# The game packages as the tools find them (scripts/devtools/games.py): the one a game folder is of, and what it lacks.
import contextlib
import io
import os
import unittest

from tests.py.support import ROOT, tmpdir
from devtools import games

BUILD = "00112233445566778899aabbccddeeff"


class Packages(unittest.TestCase):
    def setUp(self):
        self.root = str(tmpdir(self))
        for name, text in (("first", "default = true\nbuilds = ['%s']\n" % ("1" * 40)), ("racer", "builds = ['%s']\n" % BUILD)):
            os.makedirs(os.path.join(self.root, "games", name))
            with open(os.path.join(self.root, "games", name, "game.toml"), "w") as f:
                f.write(text)
        os.makedirs(os.path.join(self.root, "games", "src"))   # (a folder of games/ that is no package)

    def built(self, build, *folder):
        game = os.path.join(self.root, "built-" + build[:4])
        os.makedirs(os.path.join(game, *folder), exist_ok=True)
        with open(os.path.join(game, *folder, games.NOTE), "w") as f:
            f.write(build.ljust(64, "0") + "\n")
        return games.of_folder(game, self.root).id

    def refused(self, what, *args):
        said = io.StringIO()
        with contextlib.redirect_stderr(said), self.assertRaises(SystemExit) as e:
            what(*args)
        self.assertEqual(e.exception.code, 2)
        return said.getvalue()

    def test_the_package_of_a_game_folder(self):
        self.assertEqual(self.built(BUILD, "data"), "racer")
        self.assertEqual(self.built("1" * 40), "first")
        self.assertEqual(self.built("2" * 40, "data"), "generic")
        self.assertEqual(games.of_folder("/not/built/yet", self.root).id, "first")

    def test_what_a_package_lacks_is_said(self):
        racer = games.packages(self.root)[1]
        self.assertEqual(racer.skip_title(), [])
        self.assertIn("games/racer/tools/play.toml has no `ab`", self.refused(racer.need, "ab"))
        self.assertIn("no games/racer/tools/tour.py", self.refused(racer.tour))
        self.assertIn("no such repository save (games/racer/saves: none)", self.refused(racer.save, "start"))

    def test_a_save_is_one_of_the_package_s(self):
        first = games.Package("first", self.root)
        os.makedirs(first.path("saves", "start"))
        self.assertEqual(first.save("start"), "start")
        for name in ("", "..", "../first", "Start"):
            self.refused(first.save, name)

    def test_the_tree_s_tools_tables_have_only_known_keys(self):
        for game in games.packages(str(ROOT)):
            self.assertLessEqual(set(game.tools), {"save", "skip_title", "memtour", "look", "places", "first_start", "ab", "parity"},
                                 game.id)
