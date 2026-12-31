"""`dev.py route`: routes, input recordings that can be committed (games/<id>/routes/), for tests and `dev.py ab --route`
(docs/dev/reference/input.md, *Routes*). Python's standard library only.

    dev.py route record --save NAME --name ROUTE [--runtime DIR]   play it once: recorded from the save's load, to
                                                                    the game's routes/ROUTE.jsonl when it is closed
    dev.py route check [FILE ...]                                  every route (or these) holds only what a route may
    dev.py route list                                              the routes, their save, map and length

A route is recorded by the game itself (host/input_movie.c, HOS_INPUT_ROUTE=1) from a repository save's load: the
controller, motion, the mouse camera's turns, the Debug tools' actions and rows, the loads (anchors), Link's positions
and the camera's angles, as numbers, plus stock pause tab names. A route holds no guest words (the camera's state
block, its inputs), no addresses (the menu mouse's screens and buttons), no texts but the format's. That
is what `check` holds it to, as tests/py/test_routes.py does in CI, so a route can be committed like a play profile.
"""
import argparse
import json
import os
import re
import shutil
import sys
import tempfile
import time

from . import common, games

WHO = "dev.py route"
FORMAT = "ls-input-recording/2"
# (format 3: format 2 whose action lines may hold a teleport's own arrival; the game makes a recording's header 3 at
# its first such line, so a build that reads format 2 alone refuses it: host/input_movie.h MOVIE_FORMAT_ENTRANCE)
FORMAT_ENTRANCE = "ls-input-recording/3"
# (what a route's lines may hold, field by field: host/input_movie.h's lines with HOS_INPUT_ROUTE; nothing else)
HEADER = {"format", "fps", "start", "source", "from", "build", "fixed_time", "step", "camera_before", "link_before",
          "clock", "map", "age", "profile", "save"}
# (the header's texts, each to what the game writes there: no room for anything else)
HEADER_TEXT = {"format": re.compile(r"^ls-input-recording/[23]$"), "source": re.compile(r"^longshot$"),
               "from": re.compile(r"^(play|boot)$"), "build": re.compile(r"^[A-Za-z0-9 ._+()/-]{0,80}$"),   # (build-compile's version describe)
               "fixed_time": re.compile(r"^[0-9]{0,12}$"), "step": re.compile(r"^(per frame|wall clock)$"),
               "map": re.compile(r"^[0-9A-Za-z_-]{0,48}$"), "age": re.compile(r"^(child|adult|)$"),
               "profile": re.compile(r"^(route|full)$"), "save": re.compile(r"^[a-z0-9-]*$")}
LINES = {
    "pad": {"f", "cmd", "frames", "bits", "buttons", "lx", "ly", "rx", "ry", "fl", "fc", "fh", "cancel", "reorder", "rolls"},
    "tab": {"f", "cmd", "page"},
    "cam": {"f", "cmd", "n", "i", "native", "free", "held", "last", "dyaw", "dpitch"},
    "gyro": {"f", "cmd", "c", "i", "live", "top", "upto"},
    "motion": {"f", "cmd", "n", "dt", "v"},
    "frames": {"f", "cmd", "count", "reads", "read"},
    "view": {"f", "cmd", "n", "i", "yaw", "pitch"},
    "mark": {"f", "cmd", "n", "i", "pos", "face", "vel"},
    "action": {"f", "cmd", "a", "e"},
    "option": {"f", "cmd", "id", "v"},
    "anchor": {"f", "cmd", "n", "gap"},
}
TEXT = {"bits", "buttons", "fl", "fc"}   # Hex words and button names. Stock pause tab names are checked separately.
# (a teleport's own arrival on an action line, a mod's entrance, is its id "e" in the repository's table, game-core's
# travel.rs ROUTE_ENTRANCES, read between its marker lines: a route holds no names; 0 is one the recording could not
# hold)
TRAVEL_RS = games.default().path("crates", "game-core", "src", "travel.rs")
ENTRANCE_ROW = re.compile(r'^\s*RouteEntrance \{ id: ([0-9]+), dest: ([0-9]+), map: "[0-9A-Za-z_.-]+", '
                          r'start: "[0-9A-Za-z_.-]+" \},$')
# (a teleport's action: 1000 + its destination, game-core's debug.rs TELEPORT_ACTION; an entrance belongs to the one
# through its row's dest)
TELEPORT_ACTION = 1000


def route_entrances(path=TRAVEL_RS):
    """The route entrance table (game-core's travel.rs ROUTE_ENTRANCES), {id: dest}: each entrance's id and the
    destination its teleport goes through; dies when its block is not as the table writes it"""
    with open(path, encoding="utf-8") as f:
        text = f.read()
    begin, end = "// route-entrances: begin\n", "// route-entrances: end\n"
    if text.count(begin) != 1 or text.count(end) != 1:
        die("%s: the route entrance table's marker lines are not there once each" % path)
    ids, rows = [], {}
    for row in text.split(begin, 1)[1].split(end, 1)[0].splitlines():
        row = row.strip()
        if not row or row.startswith(("//", "#[rustfmt::skip]", "pub const ROUTE_ENTRANCES")) or row == "];":
            continue
        m = ENTRANCE_ROW.match(row)
        if not m:
            die("%s: %r is no row of the route entrance table" % (path, row))
        ids.append(int(m.group(1)))
        rows[int(m.group(1))] = int(m.group(2))
    if len(set(ids)) != len(ids) or 0 in ids:
        die("%s: the route entrance table's ids are not unique and above 0" % path)
    return rows


HEX = re.compile(r"^0x[0-9a-f]{1,16}$")
BUTTONS = re.compile(r"^([A-Z]{1,5}|b[0-9]{1,2})(\+([A-Z]{1,5}|b[0-9]{1,2}))*$|^$")
SAVE_NAME = re.compile(r"^[a-z0-9-]+$")


def die(text):
    raise SystemExit("%s: %s" % (WHO, text))


def number(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and v == v and v not in (float("inf"), float("-inf"))


def strict_json(text):
    """A line as JSON, refused (ValueError) when a key is there twice (the first one's value would ride along unseen) or
    a number is NaN or an infinity"""
    def pairs(items):
        keys = [k for k, _ in items]
        if len(keys) != len(set(keys)):
            raise ValueError("a key twice")
        return dict(items)

    def constant(name):
        raise ValueError("%s is no number" % name)
    return json.loads(text, object_pairs_hook=pairs, parse_constant=constant)


def check_lines(lines, saves=None, entrances=None):
    """The problems of a route's lines (a list of strings, as the file holds them): [] when it holds only what a route
    may. saves: the folders of repository saves, one of which has the one its header names (none given: every package's).
    entrances: the route entrance table, {id: dest} (the table's when None)"""
    saves = saves or [game.saves for game in games.packages()]
    problems = []
    if not lines:
        return ["empty"]
    if "\\" in lines[0]:
        # (as every line: no header field holds an escape, and the game's reader refuses a key with one)
        return ["line 1: an escape, which no route header holds"]
    try:
        head = strict_json(lines[0])
    except ValueError as e:
        return ["line 1: not JSON as a route's: %s" % e]
    if not isinstance(head, dict) or head.get("format") not in (FORMAT, FORMAT_ENTRANCE):
        return ["line 1: not an %s or %s header" % (FORMAT, FORMAT_ENTRANCE)]
    version3 = head.get("format") == FORMAT_ENTRANCE
    extra = set(head) - HEADER
    if extra:
        problems.append("the header: fields a route does not hold: %s" % ", ".join(sorted(extra)))
    if head.get("profile") != "route":
        problems.append("the header: profile %r, not route (record it with HOS_INPUT_ROUTE=1: dev.py route record)" %
                        head.get("profile"))
    save = head.get("save")
    if not isinstance(save, str) or not SAVE_NAME.match(save) or not any(os.path.isdir(os.path.join(d, save)) for d in saves):
        problems.append("the header: save %r is not a repository save" % (save,))
    if head.get("from") != "play":
        problems.append("the header: from %r: a route starts at Link's first update after the save's load" % head.get("from"))
    for k, v in head.items():
        if k in HEADER_TEXT:
            if not isinstance(v, str) or not HEADER_TEXT[k].match(v):
                problems.append("the header: %s is not what the game writes there" % k)
        elif k in HEADER and not number(v):
            problems.append("the header: %s is not a number" % k)
    last_tab_frame = 0
    for n, text in enumerate(lines[1:], 2):
        if not text.strip():
            continue
        if "\\" in text:
            # (no route field holds an escape; the game's reader refuses a key with one, which JSON reads as another)
            problems.append("line %d: an escape, which no line of a route holds" % n)
            continue
        try:
            e = strict_json(text)
        except ValueError as err:
            problems.append("line %d: not JSON as a route's: %s" % (n, err))
            continue
        cmd = e.get("cmd") if isinstance(e, dict) else None
        if cmd not in LINES:
            problems.append("line %d: %r is no line a route holds" % (n, cmd))
            continue
        extra = set(e) - LINES[cmd]
        if extra:
            problems.append("line %d (%s): fields a route does not hold: %s" % (n, cmd, ", ".join(sorted(extra))))
        if cmd == "tab":
            if e.get("page") not in ("collection", "equipment", "items", "system"):
                problems.append("line %d (tab): page must name a stock pause tab" % n)
            frame = e.get("f")
            if type(frame) is not int or not 0 <= frame <= 0x7fffffff:
                problems.append("line %d (tab): invalid frame" % n)
            elif frame < last_tab_frame:
                problems.append("line %d (tab): frame %d is before the previous tab frame %d" % (n, frame, last_tab_frame))
            else:
                last_tab_frame = frame
            continue
        held = e.get("e")
        if cmd == "action" and "e" in e:
            if entrances is None:
                entrances = route_entrances()
            if not version3:
                problems.append("line %d (action): an entrance in a %s file (one with them is %s, which a build "
                                "before them refuses)" % (n, FORMAT, FORMAT_ENTRANCE))
            elif type(held) is not int or held not in entrances:
                problems.append("line %d (action): entrance %r is not in the route entrance table (game-core travel.rs "
                                "ROUTE_ENTRANCES)%s" % (n, e["e"], ": 0, one the recording could not hold" if e["e"] == 0 else ""))
            elif e.get("a") != TELEPORT_ACTION + entrances[held]:
                problems.append("line %d (action): entrance %d belongs to the teleport through destination %d (action "
                                "%d), not to action %r" % (n, held, entrances[held], TELEPORT_ACTION + entrances[held],
                                                           e.get("a")))
        for k, v in e.items():
            if k == "cmd":
                continue
            if (cmd, k) in (("pad", "cancel"), ("pad", "reorder"), ("pad", "rolls"), ("cam", "last")):
                if type(v) is not int or v not in (0, 1):
                    problems.append("line %d (%s): %s must be the integer 0 or 1" % (n, cmd, k))
                continue
            if k in TEXT:
                ok = isinstance(v, str) and (BUTTONS.match(v) if k == "buttons" else HEX.match(v))
            elif k in ("v", "pos", "vel"):
                ok = isinstance(v, list) and all(number(x) for x in v) if cmd in ("motion", "mark") else number(v)
            else:
                ok = number(v)
            if not ok:
                problems.append("line %d (%s): %s is not a number%s" % (n, cmd, k, " or a hex word" if k in TEXT else ""))
        if len(problems) > 40:
            problems.append("and more")
            break
    return problems


def read_route(path):
    """{path, name, save, map, frames, seconds, header} of a route file, or die with its problems"""
    with open(path, encoding="utf-8") as f:
        lines = f.read().splitlines()
    problems = check_lines(lines)
    if problems:
        die("%s is not a route: %s" % (path, "; ".join(problems[:6])))
    head = json.loads(lines[0])
    frames = 0
    for text in lines[1:]:
        if text.strip():
            e = json.loads(text)
            if e["cmd"] == "pad":
                frames = max(frames, e["f"] + e["frames"])
    name = os.path.splitext(os.path.basename(path))[0]
    return {"path": os.path.abspath(path), "name": name, "save": head["save"], "map": head.get("map", ""),
            "frames": frames, "seconds": frames / 60.0, "header": head}


def files_of(game):
    """The files of a package's routes"""
    have = sorted(os.listdir(game.routes)) if os.path.isdir(game.routes) else []
    return [os.path.join(game.routes, f) for f in have if f.endswith(".jsonl")]


def every_file():
    return [f for game in games.packages() for f in files_of(game)]


def route_file(name, game):
    """A route's file: a path, or the name of one of the package `game`"""
    if os.path.isfile(name):
        return name
    path = os.path.join(game.routes, name if name.endswith(".jsonl") else name + ".jsonl")
    if not os.path.isfile(path):
        have = [os.path.basename(f)[:-6] for f in files_of(game)]
        die("no route %r (%s: %s)" % (name, game.shown("routes"), ", ".join(have) or "none yet"))
    return path


def cmd_check(a):
    files = a.files or every_file()
    bad = 0
    for path in files:
        with open(path, encoding="utf-8") as f:
            problems = check_lines(f.read().splitlines())
        print("%s: %s" % (os.path.relpath(path, common.ROOT), "ok" if not problems else "; ".join(problems[:8])))
        bad += bool(problems)
    if not files:
        print("no routes")
    return 1 if bad else 0


def cmd_list(a):
    for f in every_file():
        r = read_route(f)
        print("%-24s %5.1f s  from %-16s %s" % (r["name"], r["seconds"], r["save"], r["map"]))
    return 0


def cmd_record(a):
    """The game started from the repository save through the queue (shared), recording a route from its load until it is
    closed; the file checked and put in the game's routes/"""
    import longshot_bridge
    from devtools import ab, build
    if not re.match(r"^[a-z0-9-]+$", a.name):
        die("a route's name: a-z, 0-9 and -")
    rt = os.path.abspath(a.runtime) if a.runtime else build.default_runtime()
    if not os.path.isdir(rt):
        die("no runtime at %s: dev.py rt makes one, or name one with --runtime" % rt)
    game = games.of_folder(rt)
    a.save = game.save(a.save)
    out = os.path.join(game.routes, a.name + ".jsonl")
    if os.path.exists(out) and not a.replace:
        die("%s exists: --replace to record it again" % os.path.relpath(out, common.ROOT))
    d = tempfile.mkdtemp(prefix="route-", dir=common.dev_path("runs"))
    rec = os.path.join(d, a.name + ".jsonl")
    opts = os.path.join(d, "options.ini")
    ab.pin_options(game, None, opts, False, True)
    # (--here: nothing recorded from the load; the player takes Link where the route starts and presses Debug, Record
    # input, which in this session records a route to rec (HOS_INPUT_HERE))
    env = {("HOS_INPUT_HERE" if a.here else "HOS_INPUT_RECORD"): rec, "HOS_INPUT_ROUTE": "1", "HOS_INPUT_SAVE": a.save,
           "LONGSHOT_SET": "system/gameplay:game_speed=0",
           "HOS_FIXED_TIME": "1767225600", "HOS_FPS_MAX": "60"}
    wrapper = [sys.executable, "-I", os.path.join(common.SCRIPTS, "dev.py"), "queue", "run", "route-" + a.name, "--mode",
               "shared", "--desc", "recording the route %s" % a.name, "--"]
    if a.here:
        print("%s: the game starts from %s, not recording. Take Link where the route starts (Insert, Debug: Teleport), stand "
              "still, then Insert, Debug, Record input; play the route; Record input again (or close the game) to stop"
              % (WHO, a.save), flush=True)
    else:
        print("%s: the game starts from %s; play the route, then close the game (its window, or the menu's Quit)" % (WHO, a.save),
              flush=True)
    session = longshot_bridge.start_session(rt, run=os.path.join(d, "game"),
                                            user=os.path.join(d, "user"), repo_save=a.save, options=opts, env=env,
                                            ready="present", timeout=1800, wrapper=wrapper)
    while session.info()["state"] == "running":
        time.sleep(1)
    if not os.path.isfile(rec):
        die("the game wrote no recording (its log: %s)" % session.info().get("log"))
    r = read_route(rec)
    os.makedirs(game.routes, exist_ok=True)
    shutil.copyfile(rec, out)
    print("%s: %s, %.1f s from %s (%s)" % (WHO, os.path.relpath(out, common.ROOT), r["seconds"], r["save"], r["map"]))
    return 0


def add_commands(sub):
    """`dev.py route`"""
    p = sub.add_parser("route", help="routes (games/<id>/routes/): record one, check them, list them", description=__doc__,
                       formatter_class=argparse.RawDescriptionHelpFormatter, allow_abbrev=False)
    s = p.add_subparsers(dest="route_cmd", required=True)
    r = s.add_parser("record", help="play a route once from a repository save; it goes to the game's routes/")
    r.add_argument("--save", help="the repository save it starts from (default: the game's, its tools/play.toml)")
    r.add_argument("--here", action="store_true", help="record from where Link stands when Debug, Record input is pressed, "
                   "not from the save's load (a route starting anywhere: teleport there first)")
    r.add_argument("--name", required=True, help="its name: routes/<name>.jsonl of the game's package")
    r.add_argument("--runtime", metavar="DIR", help="the runtime to play (default rt-<checkout>, else rt-base)")
    r.add_argument("--replace", action="store_true", help="record over a route of that name")
    r.set_defaults(func=cmd_record)
    c = s.add_parser("check", help="every route (or these files) holds only what a route may")
    c.add_argument("files", nargs="*")
    c.set_defaults(func=cmd_check)
    s.add_parser("list", help="the routes").set_defaults(func=cmd_list)
