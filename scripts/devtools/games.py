"""The game packages (games/<id>) for the tools: which one a game folder is of, and what of it a tool works with. No tool
names a game: it asks here, for the game folder it runs (of_folder), else for the checkout's default package (default).

What the tools know of one game is its package's:
    tools/play.toml  the save a run starts from, what skips its title, the scenes dev.py ab measures ... (games/README.md)
    tools/tour.py    the pipeline tour's route through it
    saves/, routes/  its repository saves and input recordings
A game with none of them still runs: a tool that cannot work without one says which. Python's standard library only, and
nothing of the checkout's imported (scripts/longshot_bridge.py loads this file by its path)."""
import importlib.util
import os
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
NOTE = "longshot_game.txt"   # (main's build id, in a game folder: games::NOTE)


def toml(path):
    """A TOML file's table, {} with no file"""
    try:
        with open(path, "rb") as f:
            return tomllib.load(f)
    except FileNotFoundError:
        return {}


def refuse(text):
    """The game's package lacks what the tool was asked for: said, and exit status 2"""
    print(text, file=sys.stderr)
    sys.exit(2)


class Package:
    """games/<name>. A game with no package is one too, of a folder that is not there: no saves, no scenes"""
    def __init__(self, name, root=None):
        self.id, self.folder = name, os.path.join(root or ROOT, "games", name)
        self.game, self.tools = toml(self.path("game.toml")), toml(self.path("tools", "play.toml"))
        self.saves, self.routes, self.pipeline_states = self.path("saves"), self.path("routes"), self.path("pipeline_states")

    def path(self, *names):
        return os.path.join(self.folder, *names)

    def shown(self, *names):
        """A path of the package's as a message names it: games/<id>/..."""
        return "/".join(("games", self.id) + names)

    def need(self, key):
        """tools/play.toml's `key`, for a tool that does nothing without it"""
        if key not in self.tools:
            refuse("%s has no `%s`, which this tool needs (games/README.md)" % (self.shown("tools", "play.toml"), key))
        return self.tools[key]

    def save(self, name=None):
        """A repository save of its own, by name (none: the one tools/play.toml names), checked to be there"""
        name = self.need("save") if name is None else name
        have = sorted(e.name for e in os.scandir(self.saves) if e.is_dir()) if os.path.isdir(self.saves) else []
        if name not in have:
            refuse("--save %s: no such repository save (%s: %s)" % (name, self.shown("saves"), ", ".join(have) or "none"))
        return name

    def skip_title(self):
        """tools/play.toml's `skip_title` (system/<mod>:<setting>=<value>) as the options file's rows, [(setting, value)]: none
        for a game that has none"""
        row = self.tools.get("skip_title")
        return [tuple(row.partition(":")[2].split("=", 1))] if row else []

    def is_of(self, build):
        """Whether it is made for main's build id `build` (64 digits, which game.toml names without the zeros at the end)"""
        return any(b.ljust(64, "0") == build for b in self.game["builds"])

    def tour(self):
        """tools/tour.py, loaded once"""
        name = "game_tour_" + self.id
        if name not in TOURS:
            if not os.path.isfile(self.path("tools", "tour.py")):
                refuse("there is no %s: no tour of this game" % self.shown("tools", "tour.py"))
            spec = importlib.util.spec_from_file_location(name, self.path("tools", "tour.py"))
            TOURS[name] = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(TOURS[name])
        return TOURS[name]


TOURS = {}


def packages(root=None):
    """Every package of the checkout (root: another one), the default one first"""
    top = os.path.join(root or ROOT, "games")
    names = sorted(os.listdir(top)) if os.path.isdir(top) else []
    found = [Package(n, root) for n in names if os.path.isfile(os.path.join(top, n, "game.toml"))]
    return sorted(found, key=lambda p: not p.game.get("default"))


def default(root=None):
    """The package a tool takes when no game folder says one"""
    return next(iter(packages(root)), Package("generic", root))


def of_folder(game, root=None):
    """The package of the game built in the folder `game`, `generic` when none is made for its build. The default one for a
    folder that does not say (not built yet, or by a builder from before the note)"""
    for note in (os.path.join(game, "data", NOTE), os.path.join(game, NOTE)):
        try:
            with open(note, encoding="utf-8") as f:
                build = f.read().strip()
        except FileNotFoundError:
            continue
        return next((p for p in packages(root) if p.is_of(build)), Package("generic", root))
    return default(root)
