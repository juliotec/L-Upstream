"""The plain tour: parts, each a list of stops by name. A game's tools/tour.py that is one gives, and no more:

    PARTS     {part: [stop, ...]}: what a tour can be asked for, each stop a name of its own (dev.py's --first takes it)
    begin(g, part, stops)   from the start of the game to where the first of `stops`, this game's, can be gone to
    visit(g, part, stop)    there, and what is done there

and what it needs of these:

    TOUR_PARTS  the parts a tour runs when none are named (all of them, in PARTS' order)
    SETTINGS    the mods' settings of its runs, "<mod>:<key>=<value>" each
    INI, ENV    options and switches of its runs, over the shared ones
    SETTLE_QUIET, SETTLE_MAX    a stop's settle, in frames
    CHUNK       the stops a game, before a fresh one
    MISSES      the stops missed in a row that end a game (3); 1: the next stop then starts a fresh one
    MEM         the memory guard's limits over scripts/tours/memory.py's, for a game that holds more

g is a tours.drive.Game. A stop that cannot be reached raises tours.drive.Failed: it is said in the report and the next one gone
to; the third in a row (MISSES) ends the run. What the rest of the tour asks of a game (scripts/pipeline_tour.py) is made of these
here (Route); a game whose route is more than that gives those functions itself, as Ocarina's does."""
from tours.drive import Failed, NextGame
from tours.memory import MemoryStop

SETTLE_QUIET, SETTLE_MAX = 60, 600
MISSES = 3   # (stops missed in a row that end a run)


class Route:
    def __init__(self, game):
        self.game, self.PARTS = game, game.PARTS
        self.TOUR_PARTS = getattr(game, "TOUR_PARTS", tuple(game.PARTS))
        self.INI, self.ENV = getattr(game, "INI", {}), getattr(game, "ENV", {})
        self.CHUNK, self.MISSES = getattr(game, "CHUNK", None), getattr(game, "MISSES", MISSES)
        self.MEM = getattr(game, "MEM", {})
        self.SETTLE_QUIET, self.SETTLE_MAX = getattr(game, "SETTLE_QUIET", SETTLE_QUIET), getattr(game, "SETTLE_MAX", SETTLE_MAX)
        twice = sorted({s for stops in self.PARTS.values() for s in stops if stops.count(s) > 1})
        if twice:
            raise SystemExit("pipeline_tour: a stop twice in a part: %s" % ", ".join(twice))

    def actions(self):
        return None

    def settings(self, part, skip_opening):
        return list(getattr(self.game, "SETTINGS", ()))

    def watches_opening(self, part, parts, k):
        return False

    def check_part(self, part):
        if part != "all" and part not in self.PARTS:
            raise SystemExit("pipeline_tour: no part %r (all, %s)" % (part, ", ".join(self.PARTS)))

    def plan_stops(self, a, part="all", stops=None, first=None):
        """A part's stops, [(part, stop)]; all: every part's"""
        self.check_part(part)
        plan = [(p, s) for p in (self.TOUR_PARTS if part == "all" else [part]) for s in self.PARTS[p]]
        if first:
            at = [k for k, (_, s) in enumerate(plan) if s == first]
            if not at:
                raise SystemExit("pipeline_tour: no stop %r in this part" % first)
            plan = plan[at[0]:]
        return plan if stops is None else plan[:stops]

    def route(self, a, part="all", stops=None, first=None):
        return [("begin", part)] + [("visit", p, s) for p, s in self.plan_stops(a, part, stops, first)]

    def stop_labels(self, a, steps):
        return [step[2] for step in steps if step[0] == "visit"]

    def describe(self, a, step):
        return " ".join(step) if step[0] == "begin" else "visit %s (%s)" % (step[2], step[1])

    def settles(self, args):
        quiet, most = getattr(args, "settle_quiet", None), getattr(args, "settle_max", None)
        return self.SETTLE_QUIET if quiet is None else quiet, self.SETTLE_MAX if most is None else most

    def play(self, g, a, steps, rows_out, count, args):
        quiet, most = self.settles(args)
        misses, mine = 0, [step[2] for step in steps if step[0] == "visit"]
        if steps and steps[0][1] == "all":
            raise Failed("a game of this tour is of one part: --part")
        for at, step in enumerate(steps):
            g.at = at
            if step[0] == "begin":
                self.game.begin(g, step[1], mine)
                if g.profile is not None and not g.dry:
                    g.profile.reset()
                    g.note("vk profile: counters cleared")
                count("begin")
                continue
            held = g.held() if g.mem and not g.dry and at > 1 else None
            if held is not None and held > g.mem["soft_mb"]:   # (between stops: a fresh game does the rest)
                raise MemoryStop("the game holds %d MB after a stop, a fresh game from here on (over %d)" % (held, g.mem["soft_mb"]),
                                 soft=True)
            _, part, stop = step
            try:
                self.game.visit(g, part, stop)
            except Failed as e:
                misses += 1
                g.note("missed: %s" % e)
                count("%s: MISSED" % stop)
                if self.MISSES == 1 and at > 1:   # (its first stop missed: a fresh game is no help)
                    raise NextGame("%s missed: %s" % (stop, e))
                if misses >= self.MISSES or not g.alive():
                    raise Failed("%d stops in a row missed: %s" % (misses, e))
                continue
            misses = 0
            g.settle(quiet, most)
            count(stop)


def of(game):
    """What the tour asks of a game: its tools/tour.py's own functions, or a Route of its plain ones"""
    return game if hasattr(game, "route") else Route(game)
