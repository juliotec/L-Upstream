"""`dev.py look`: a game started, brought to places of its own and pictured there, in one command; the same of two builds, or at
several sizes and settings, side by side on one sheet.

    dev.py look [PLACE ...] [--runtime DIR ...] [--size 1280x720,2560x1080] [--set MOD:KEY=VALUE[,VALUE...]] [--keep]
    dev.py look --watch [--every 5] [--seconds 60]      any game, one with no package too: a picture every 5 seconds
    dev.py look --places [--runtime DIR]                the game's places

Places are the package's (games/<id>/tools/play.toml, `[places.<name>]`; games/README.md says how they are written): title,
menu and play in a game that has them, and Ocarina's scenes. Named, or all of `look`'s. A place goes on from the one it
is `from`, so one start visits them in a row. A game with none is watched (--watch).

Each --runtime, --size and value of a --set makes a column of the sheet, a run of its own; a place is a row. The runs go one
after another, each a shared job of the PC's queue, headless unless --window. --steps "A; wait 3; B" plays more steps after the
last place, as a place's are written, and pictures what they lead to; with --watch it plays them first.

A player's profile is never read or written. A game whose first start takes long (`[first_start]`) plays it once: that profile is
kept in the development folder's look/<id>/ and copied for each run (--fresh: played again).

Kept in the development folder's runs/look/<time>-<game>/: sheet.jpg, a picture of each place and run, and each run's log, with
what its run met of the console that Longshot lacks, by the log's own lines. They are pictures of a game: they
stay on your PC. --keep leaves the last run's game up and says how to go on with it.
No game outlives its tool otherwise: it ends with this command however that went, and --longest seconds after its start at the
latest, kept or not.
Exit status: 0; 1 when a place was not reached, or a log has a line `dev.py smoke` fails on; 2 when nothing was run.
"""
import argparse
import itertools
import os
import re
import shutil
import signal
import sys
import time

from . import build, common, games, gametests, runset, smoke

WHO = "dev.py look"
PACKAGE = "env: the game's package: "   # (the line builder/crates/build-core/src/game_env.rs writes)
SIZE = re.compile(r"\d{3,5}x\d{3,5}\Z")
OUTPUT = "system/graphics:output_res"
DEBUG = "system/cheats:debug_tools=1"
HELD, AFTER = 0.2, 1.0   # (a press lasts this long, and is given this long to be seen, in seconds)
AGAIN, WITHIN = 2.0, 90.0   # (`until`: its button pressed this often, for at most this long)
NEAR = 24   # (`until`: how far the picture's mean colour may be from the one it waits for, of 255)
IN_PLAY = 300
LONGEST = 900   # (a game of ours is ended after so many seconds whatever became of this tool: longshot_bridge's longest)
PICTURE = (640, 360)   # (one on the sheet)


class Lost(Exception):
    """A place was not reached: why, and which (the place `visit` was on its way to)"""
    def __init__(self, why, place=None):
        super().__init__(why)
        self.place = place


def say(text, err=False):
    common.say(WHO, text, err)


# ---- a place's steps ----

def parse(step):
    """One step as (what, its arguments); ValueError for one that is none. A table is a bridge request as it is sent"""
    if isinstance(step, dict):
        if not isinstance(step.get("cmd"), str):
            raise ValueError("step %r: a request needs its cmd" % step)
        return "ask", {k: v for k, v in step.items()}
    words = step.split()
    try:
        if words[0] == "wait" and len(words) == 2:
            return "wait", {"event": words[1]} if words[1] == "in_play" else {"seconds": float(words[1])}
        if words[0] == "pads" and len(words) == 2:
            return "ask", {"cmd": "controllers", "count": int(words[1])}
        if words[0] == "menu" and len(words) == 2:
            return "ask", {"cmd": "menu_key", "key": words[1]}
        if words[0] == "stick" and len(words) == 5 and words[1] in ("L", "R"):
            return "stick", {"stick": words[1], "x": float(words[2]), "y": float(words[3]), "seconds": float(words[4])}
        buttons = None
        if words[0] != "until":
            player, _, buttons = words.pop(0).rpartition(":")
            if not re.fullmatch(r"[A-Z]+(\+[A-Z]+)*", buttons):
                raise ValueError
            player = int(player or 1)
            if len(words) < 2:
                return "press", {"buttons": buttons.split("+"), "player": player, "seconds": float(words[0]) if words else HELD}
        if words[0] == "until" and len(words) in (6, 7) and re.fullmatch(r"#[0-9a-f]{6}", words[5]):
            colour = tuple(int(words[5][i:i + 2], 16) for i in (1, 3, 5))
            return "until", {"box": tuple(float(w) for w in words[1:5]), "rgb": colour, "near": float(words[6]) if words[6:] else NEAR,
                             "buttons": buttons.split("+") if buttons else None, "player": player if buttons else 1}
    except (ValueError, IndexError):
        pass
    raise ValueError("step %r: not one of games/README.md's" % step)


def pillow():
    try:
        from PIL import Image
        return Image
    except ImportError:
        common.die(WHO, "it needs Pillow for its pictures: python -m pip install pillow (or the distribution's package)")


def unsqueeze(path, width, height):
    """The shot at `path` in the shape of the picture the game drew, width x height: a shot has the size it was asked for"""
    if not width or not height:
        return
    with pillow().open(path) as im:
        wide = round(im.height * width / height)
        if abs(wide - im.width) > im.width / 100:
            im.resize((wide, im.height)).save(path)


def mean_colour(path, box):
    """The mean colour of `box` (x, y, width, height, in hundredths of the picture's middle 16:9)"""
    with pillow().open(path) as im:
        w, h = im.size
        wide = min(w, h * 16 / 9)
        high = wide * 9 / 16
        left, top = (w - wide) / 2, (h - high) / 2
        x, y, bw, bh = (v / 100 for v in box)
        at = (left + x * wide, top + y * high, left + (x + bw) * wide, top + (y + bh) * high)
        return im.convert("RGB").resize((1, 1), 4, box=at).getpixel((0, 0))   # (4: BOX, the mean)


class Walk:
    """A game being played by steps. ask(cmd, timeout, **arguments) gives the bridge's reply, and raises when it is refused"""
    def __init__(self, ask, folder, sleep=time.sleep, clock=time.monotonic):
        self.ask, self.folder, self.sleep, self.clock = ask, folder, sleep, clock

    def frames(self, seconds):
        fps = (self.ask("status") or {}).get("fps") or 60
        return max(3, round(seconds * max(20, fps)))

    def picture(self, name):
        path = os.path.join(self.folder, name + ".png")
        self.ask("shot", path=path)
        drawn = (self.ask("status") or {}).get("game_picture") or {}
        unsqueeze(path, drawn.get("width"), drawn.get("height"))
        return path

    def press(self, buttons, player, seconds):
        self.ask("press", buttons=buttons, player=player, frames=self.frames(seconds), wait=False)
        self.sleep(seconds + AFTER)

    def step(self, step):
        what, a = parse(step)
        if what == "ask":
            self.ask(a.pop("cmd"), timeout=60, **a)
        elif what == "wait" and "event" in a:
            self.ask("wait", timeout=IN_PLAY, event=a["event"])
        elif what == "wait":
            self.sleep(a["seconds"])
        elif what == "stick":
            self.ask("stick", stick=a["stick"], x=a["x"], y=a["y"], frames=self.frames(a["seconds"]), wait=False)
            self.sleep(a["seconds"])
        elif what == "press":
            self.press(**a)
        else:
            self.until(step, a)

    def until(self, step, a):
        end = self.clock() + WITHIN
        while True:
            seen = mean_colour(self.picture("until"), a["box"])
            if max(abs(s - w) for s, w in zip(seen, a["rgb"])) <= a["near"]:
                return
            if self.clock() > end:
                raise Lost("`%s`: the picture there stayed #%02x%02x%02x for %d s" % ((step,) + tuple(seen) + (WITHIN,)))
            if a["buttons"]:
                self.press(a["buttons"], a["player"], HELD)
            self.sleep(AGAIN - AFTER)


def walk_of(session, folder):
    return Walk(lambda cmd, timeout=None, **a: session.request(cmd, timeout=timeout, **a), folder)


# ---- the plan ----

def places_of(game):
    """The package's places by name: its `[places]`, and its scenes (`[ab.scenes]`), each from where its save loads"""
    out = {k: dict(v) for k, v in game.tools.get("places", {}).items()}
    for name, scene in game.tools.get("ab", {}).get("scenes", {}).items():
        out.setdefault(name, {"about": scene["about"], "scene": name, "save": True})
    return out


def routes_to(places, names):
    """The places to go through for `names`, as starts: [(from a save, [place, ...]), ...], each start's places in a row, each
    after the one it is from"""
    starts = []
    for name in names:
        chain, at = [], name
        while at:
            if at not in places:
                raise ValueError("no place %r: %s" % (at, ", ".join(places) or "this game has none"))
            if at in chain:
                raise ValueError("place %r comes from itself" % at)
            chain.insert(0, at)
            at = places[at].get("from")
        save = bool(places[chain[0]].get("save"))
        # (a place whose way begins with the whole way so far goes on in the same start; scenes all do: they are teleports)
        last = starts[-1] if starts else None
        if last and last[0] == save and (chain[:len(last[1])] == last[1] or all(places[p].get("scene") for p in chain + last[1])):
            last[1].extend(p for p in chain if p not in last[1])
        elif not any(s == save and way[:len(chain)] == chain for s, way in starts):
            starts.append((save, chain))
    return starts


def way_to_play(game):
    """The places of a game that keeps no save here, from its start to its `play`, for a tool that needs it in play; [] with none"""
    places = places_of(game)
    return [places[p] for p in routes_to(places, ["play"])[0][1]] if "play" in places else []


def columns(runtimes, sizes, sets):
    """Every run: [{runtime, sets, label}], the builds first, then the sizes, then each --set's values"""
    values = [[OUTPUT + "=" + s for s in sizes]] if sizes else []
    for text in sets:
        key, _, all_values = text.partition("=")
        values.append([runset.check("%s=%s" % (key, v)) for v in re.split(r"(?<!\\),", all_values)])
    out = []
    for runtime in runtimes:
        for chosen in itertools.product(*values):
            words = [os.path.basename(runtime)] if len(runtimes) > 1 else []
            words += [e.partition(":")[2].replace("output_res=", "") for e, v in zip(chosen, values) if len(v) > 1]
            out.append({"runtime": runtime, "sets": list(chosen), "label": ", ".join(words) or os.path.basename(runtime)})
    return out


def shot_size(sets):
    """The switches that take a run's pictures as large as the output size its settings name (else 1280x720)"""
    size = next((e.partition("=")[2] for e in reversed(sets) if e.startswith(OUTPUT + "=")), "")
    return dict(zip(("RX_VK_SHOT_W", "RX_VK_SHOT_H"), size.split("x"))) if SIZE.match(size) else {}


# ---- a run ----

def launch(runtime, folder, desc, *, sets=(), env=None, headless=True, profile=None, save=None, ready="present", longest=LONGEST):
    import longshot_bridge
    env = dict(gametests.COMMON_ENV, **env or {})
    if sets:
        env["LONGSHOT_SET"] = runset.joined("", sets)
    if profile:
        env["LONGSHOT_PROFILE"] = profile
    # (a user folder of the run's own; its temp/, where a shot is staged: a build from before 2026-12-28 made it only for some games)
    os.makedirs(os.path.join(folder + "-data", "longshot", "temp"))
    with gametests.without_switches():
        return longshot_bridge.start_session(runtime, run=folder, repo_save=save, env=env, ready=ready, headless=headless,
                                             data=folder + "-data", timeout=1800, wrapper=gametests.queue_wrapper(desc, "look"),
                                             longest=longest, follow=True)


def stop(session):
    import longshot_bridge
    try:
        return session.stop(timeout=30, terminate=True)
    except longshot_bridge.Failed as e:
        say("could not stop it: %s" % e, err=True)
        return session.info()


def go(walk, session, game, place):
    """From the place before it to `place`"""
    if place.get("scene"):   # (as `dev.py ab` goes to it)
        from tours import drive

        from . import ab
        g = drive.Game(session.connect(30), walk.folder, "", live="%s-live.txt" % session.folder)
        scene = ab.scene_of(game, place["scene"])
        dest = ab.destination(scene, game.tour().actions()) if scene["to"] else None
        try:
            end = walk.clock() + IN_PLAY   # (its state is known a while after the first `in_play`)
            while not ((st := g.status())["map"] and st["fresh"] and st["event"] is False and st["loading"] is False):
                if walk.clock() > end:
                    raise Lost("not in play %d s after its start" % IN_PLAY)
                walk.sleep(1)
            if scene["age"] and st["age"] != scene["age"]:
                drive.switch_age(g, scene["age"])
            if dest:
                drive.teleport(g, dest[0], dest[1], scene["age"])
            if scene["hour"] is not None:
                g.cheat(game.tour().TIME_ACTION + scene["hour"])
        except drive.Failed as e:
            raise Lost(str(e)) from e
        walk.sleep(5)
    for step in place.get("steps", ()):
        walk.step(step)


def first_start(game, runtime, folder, headless, fresh):
    """The profile each run gets a copy of, for a game with a first start of its own; None for another"""
    first = game.tools.get("first_start")
    if not first:
        return None
    kept = os.path.join(common.dev_path("look"), game.id)
    if os.path.isdir(kept) and not fresh:
        return kept
    say("the first start, once: %s" % first["about"])
    profile = os.path.join(folder, "first-profile")
    session = launch(runtime, os.path.join(folder, "first-start"), "look: %s, its first start" % game.id, headless=headless, profile=profile)
    try:
        walk = walk_of(session, folder)
        for step in first["steps"]:
            walk.step(step)
    finally:
        stop(session)
    shutil.rmtree(kept, ignore_errors=True)
    os.makedirs(os.path.dirname(kept), exist_ok=True)
    shutil.copytree(profile, kept)
    return kept


def visit(session, game, places, way, names, extra, pictures, prefix):
    """The places of one start in a row, those of `names` pictured: {place: its picture}. Lost with what stopped it, once
    pictured too"""
    walk = walk_of(session, os.path.dirname(prefix))
    import longshot_bridge
    on = None
    try:
        for on in way:
            go(walk, session, game, places[on])
            if on in names:
                pictures[on] = walk.picture(prefix + on)
        if extra:
            on = "after --steps"
            for step in extra:
                walk.step(step)
            pictures[on] = walk.picture(prefix + "steps")
    except (Lost, longshot_bridge.Failed) as e:
        try:
            pictures[on] = walk.picture(prefix + "stopped")
        except longshot_bridge.Failed:
            pass
        raise Lost("%s: %s" % (on, e), on) from e


def watch(session, extra, every, seconds, pictures, prefix):
    """A picture every `every` seconds, whatever the game does: {"5 s": its picture}. Lost when it ended by itself"""
    import longshot_bridge
    walk = walk_of(session, os.path.dirname(prefix))
    begun, frames, steps = time.monotonic(), None, list(extra)
    while (at := time.monotonic() - begun) <= seconds:
        try:
            frames = session.request("status", timeout=20).get("frame")
            if frames:
                pictures["%d s" % at] = walk.picture("%s%03ds" % (prefix, at))
            if steps:
                walk.step(steps.pop(0))
                continue
        except (Lost, longshot_bridge.Failed) as e:
            if session.info()["state"] != "running":
                raise Lost("the game ended after %d s, %s" % (at, "at frame %s" % frames if frames else "before its first picture")) from e
            say("at %d s: %s" % (at, e), err=True)
        time.sleep(max(0.0, begun + at + every - time.monotonic()))
    if session.info()["state"] != "running":   # (since the last picture)
        raise Lost("the game ended within %d s, %s" % (seconds, "at frame %s" % frames if frames else "before its first picture"))
    if not pictures:
        raise Lost("no picture in %d s: the log says how far it came" % seconds)


def started_by(info):
    """The builder that started the run, and the package it took the game for, by the line it writes at the log's start"""
    try:
        with open(info["log"], encoding="utf-8", errors="replace") as f:
            package = next((line.split(PACKAGE, 1)[1].strip() for line in itertools.islice(f, 200) if line.startswith(PACKAGE)), "not said")
    except (OSError, KeyError):
        package = "not known"
    return "started by %s, as the package: %s" % (info.get("builder") or "itself", package)


# (the first call of a function the host does not have: builder/rt/a64_rt.c's line, and host/nvn_native.c's)
LACKS = re.compile(r"unimplemented import (\S+)|nvn: (\w+) is not implemented")


def lacks(log):
    """The console's functions the run called that Longshot lacks, by its log's lines: names, each once"""
    try:
        with open(log, encoding="utf-8", errors="replace") as f:
            found = (LACKS.search(line) for line in f)
            return list(dict.fromkeys(m[1] or m[2] for m in found if m))
    except OSError:
        return []


def sheet(runs, path):
    """The runs' pictures, a column each and a row a place"""
    image = pillow()
    from PIL import ImageDraw
    rows = list(dict.fromkeys(name for r in runs for name in r["pictures"]))
    if not rows:
        return None
    w, h = PICTURE
    across = 1 if len(runs) > 1 else 3   # (one run: its pictures in threes)
    cells = [(r, name) for name in rows for r in runs] if len(runs) > 1 else [(runs[0], name) for name in rows]
    wide = len(runs) if len(runs) > 1 else min(across, len(cells))
    out = image.new("RGB", (wide * w, -(-len(cells) // wide) * (h + 20)), "#202020")
    draw = ImageDraw.Draw(out)
    for i, (r, name) in enumerate(cells):
        x, y = i % wide * w, i // wide * (h + 20)
        shown = name + (" (not reached)" if name == r.get("missed") else "")
        draw.text((x + 6, y + 4), shown if len(runs) == 1 else "%s: %s" % (shown, r["label"]), fill="#ffffff")
        if name in r["pictures"]:
            with image.open(r["pictures"][name]) as im:
                im = im.convert("RGB")
                im.thumbnail((w, h))
                out.paste(im, (x + (w - im.width) // 2, y + 20 + (h - im.height) // 2))
    out.save(path, quality=88)
    return path


def run_column(r, plan, game, places, k):
    """One column's runs; fills r["pictures"] and r["fails"]. The session left up when it is the last with --keep"""
    prefix = os.path.join(plan["folder"], "run%d-" % k if len(plan["runs"]) > 1 else "")
    starts = [(None, None)] if plan["watch"] else plan["starts"]
    session = None
    for n, (save, way) in enumerate(starts):
        folder = os.path.join(plan["folder"], "game%d%s" % (k, "-%d" % n if n else ""))
        profile, sets, env = None, list(r["sets"]), {**shot_size(r["sets"]), **plan["env"]}
        if save:
            # (a scene's start is in play at once, a way of steps begins at the title)
            if any(places[p].get("scene") for p in way):   # (the hour is the Debug tab's, its line a live input file's)
                sets = ([game.tools["skip_title"]] if "skip_title" in game.tools else []) + sets + [DEBUG]
                env["HOS_INPUT_LIVE"] = folder + "-live.txt"
                open(env["HOS_INPUT_LIVE"], "w").close()
        elif plan["profile"]:
            profile = folder + "-profile"
            shutil.copytree(plan["profile"], profile)
        session = launch(r["runtime"], folder, plan["desc"] + ": " + r["label"], sets=sets, env=env, headless=plan["headless"],
                         profile=profile, save=plan["save"] if save else None, ready="bridge" if plan["watch"] else "present", longest=plan["longest"])
        try:
            if not n:
                say("%s: %s" % (r["label"], started_by(session.info())))
            if plan["watch"]:
                watch(session, plan["extra"], plan["every"], plan["seconds"], r["pictures"], prefix)
            else:
                visit(session, game, places, way, plan["names"], plan["extra"] if n == len(starts) - 1 else [], r["pictures"], prefix)
        except Lost as e:
            r["fails"].append(str(e))
            r["missed"] = e.place
        except BaseException:   # (anything else, a Ctrl-C too: the game never stays up unsaid)
            stop(session)
            raise
        if not (plan["keep"] and k == len(plan["runs"]) - 1 and n == len(starts) - 1):
            stop(session)
        r["fails"] += ["its log: " + line for line in smoke.bad_lines(session.info()["log"])]
        r["lacks"] += [line for line in lacks(session.info().get("log") or "") if line not in r["lacks"]]
    r["session"] = session


def run(plan, game, places):
    import longshot_bridge
    os.makedirs(plan["folder"])
    failed = False
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))   # (as Ctrl-C: the game is stopped on the way out)
    try:
        plan["profile"] = None if plan["watch"] and not plan["extra"] else first_start(game, plan["runs"][0]["runtime"], plan["folder"],
                                                                                        plan["headless"], plan["fresh"])
    except (Lost, longshot_bridge.Failed) as e:
        say("FAIL: its first start: %s" % e, err=True)
        return 1
    for k, r in enumerate(plan["runs"]):
        r.update(pictures={}, fails=[], lacks=[])
        say("%s (queued, shared)" % r["label"])
        try:
            run_column(r, plan, game, places, k)
        except longshot_bridge.Failed as e:
            r["fails"].append("the game did not start: %s" % e)
        for f in r["fails"]:
            say("FAIL: %s: %s" % (r["label"], f), err=True)
        failed |= bool(r["fails"])
        if r["lacks"]:
            print("  the console's functions it called that Longshot lacks:")
        for line in r["lacks"]:
            print("  " + line)
    left = os.path.join(plan["folder"], "until.png")
    if os.path.exists(left):
        os.remove(left)
    made = sheet(plan["runs"], os.path.join(plan["folder"], "sheet.jpg"))
    say("%d pictures%s" % (sum(len(r["pictures"]) for r in plan["runs"]), ": " + made if made else ", so no sheet (%s)" % plan["folder"]))
    last = plan["runs"][-1].get("session")
    if plan["keep"] and last and last.info()["state"] == "running":
        last.unfollow()   # (the last thing done: until here it ends with this process)
        say("the game is up, for %d minutes from its start at most: python -I scripts/longshot_ctl.py --run %s press A | shot | stop" % (plan["longest"] / 60, last.folder))
    return 1 if failed else 0


def cmd_look(a):
    runtimes = [os.path.abspath(r) for r in a.runtime or [build.default_runtime()]]
    game = games.of_folder(runtimes[0])
    places = places_of(game)
    if a.places:
        for name, p in places.items():
            print("%-20s %s" % (name, p.get("about", "")))
        return 0
    if any("=" not in e for e in a.env):
        say("--env NAME=VALUE", err=True)
        return 2
    names = a.place or game.tools.get("look", [])
    watching = a.watch or not names
    sizes = [s for text in a.size for s in text.split(",")]
    try:
        for s in sizes:
            if not SIZE.match(s):
                raise ValueError("--size %s: WIDTHxHEIGHT" % s)
        extra = [s.strip() for text in a.steps for s in text.split(";") if s.strip()]
        for step in extra + [s for p in places.values() for s in p.get("steps", ())] + game.tools.get("first_start", {}).get("steps", []):
            parse(step)
        starts = [] if watching else routes_to(places, names)
        runs = columns(runtimes, sizes, a.set)
    except ValueError as e:
        say(str(e), err=True)
        return 2
    folder = os.path.join(common.dev_path("runs"), "look", time.strftime("%Y%m%d-%H%M%S-") + game.id)
    plan = {"folder": os.path.abspath(folder), "watch": watching, "starts": starts, "names": names, "runs": runs, "extra": extra, "every": a.every,
            "longest": a.longest,
            "seconds": a.seconds, "headless": not a.window, "keep": a.keep, "fresh": a.fresh, "save": game.save(a.save) if a.save or "save" in game.tools else None,
            "env": dict(e.split("=", 1) for e in a.env),
            "desc": a.desc or "look at %s%s" % (game.id, ", a picture every %g s" % a.every if watching else "")}
    if a.dry_run:
        print("\n".join("%s: %s" % kv for kv in plan.items()))
        return 0
    pillow()
    for r in runtimes:
        if not os.path.isfile(gametests.longshot_exe(r)):
            say("no game at %s: make one with `dev.py rt`, or name one with --runtime" % r, err=True)
            return 2
    return run(plan, game, places)


def add_commands(sub):
    """`dev.py look`"""
    p = sub.add_parser("look", help="a game brought to its title, menu and play and pictured, or watched; builds and settings side by side",
                       description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter, allow_abbrev=False)
    p.add_argument("place", nargs="*", metavar="PLACE", help="the places to picture (default: the package's `look`)")
    p.add_argument("--runtime", metavar="DIR", action="append", help="a game folder; again for another build beside it")
    p.add_argument("--size", metavar="WxH[,WxH...]", action="append", default=[], help="the output resolution, a run each")
    p.add_argument("--set", metavar="MOD:KEY=VALUE[,VALUE...]", action="append", default=[], help="a setting, a run a value")
    p.add_argument("--save", metavar="NAME", help="another of the package's saves (games/<id>/saves/)")
    p.add_argument("--env", metavar="NAME=VALUE", action="append", default=[], help="a switch of the runs' (no other of this shell's is)")
    p.add_argument("--steps", metavar="\"STEP; ...\"", action="append", default=[], help="played after the last place, then pictured")
    p.add_argument("--watch", action="store_true", help="a picture at an interval, whatever the game shows")
    p.add_argument("--every", type=float, default=5, help="--watch's interval in seconds (default %(default)s)")
    p.add_argument("--seconds", type=float, default=60, help="how long --watch watches (default %(default)s)")
    p.add_argument("--places", action="store_true", help="list the game's places")
    p.add_argument("--longest", type=float, default=LONGEST, metavar="SECONDS",
                   help="a run's game is ended this long after its start, whatever happened (default %(default)s)")
    p.add_argument("--fresh", action="store_true", help="play the game's first start again")
    p.add_argument("--keep", action="store_true", help="leave the last run's game up")
    p.add_argument("--window", action="store_true", help="a window to watch (default: none)")
    p.add_argument("--desc", help="the queue job's description")
    p.add_argument("--dry-run", action="store_true", help="print the plan, run nothing")
    p.set_defaults(func=cmd_look)
