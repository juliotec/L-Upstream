"""`dev.py smoke`: does this runtime still start and play? One game run through the PC's job queue (shared mode),
headless, from a repository save, with the title skipped: it waits until the game is in play, lets it run, takes a
picture, opens the Insert menu, takes another and quits. It says PASS or FAIL with why, and keeps what it saw. The check every change
the game runs gets before its pull request, in one command instead of a script of your own.

    dev.py smoke [--runtime DIR] [--save NAME] [--frames N] [--window] [--headset [--view third] [--fake NAME=VALUE]] [--dry-run]

What it checks (each a FAIL when it does not hold):
  - the game starts and its bridge answers;
  - it reaches play from the save within --timeout seconds (the control bridge's `wait in_play`);
  - it presents --frames frames in play (900, 15 s at 60 fps) and is still in play then, not stalled;
  - Insert opens the menu (the status's overlays.menu_open), and the menu system mod hosts its page;
  - its log has no FATAL line, no unhandled exception and no system mod that did not start.
A game whose package names no save (games/<id>/tools/play.toml) runs from its start: the same checks but play's, over its first
--frames frames.
With --headset (Linux) the run has the VR Headset row on and the fake OpenXR runtime as its headset (dev.py fake-headset,
docs/dev/reference/fake-headset.md), and it also checks, once in play, that:
  - the game reached the runtime, its session got to FOCUSED and frames were ended, and the runtime refused no call;
  - the controllers were bound and the presses the runtime made (the right controller's A and trigger, the left stick
    up) reached the game as its pad: the run's input recording has them on controller No.1;
  - the menu opens by the left controller's Menu button held, in place of Insert, with no debug switch set;
  - a dump of each eye, taken after the frames, was written and is right: the screen in it, the room round it black, the
    game's picture on it (not black, not one flat colour), and both eyes the same screen.
The headset's checks print as a report, a line each: ok, or FAIL with what was expected and what was seen.
With --headset, --fake NAME=VALUE also asks the fake runtime for one of its own switches, by the name
docs/dev/reference/fake-headset.md lists, in any case and with its FAKE_XR_ prefix optional; repeat --fake for more than
one. --fake FOV_FIXED=warn reports a FOV that cannot change and counts every view cut at another one; --fake FOV_FIXED=1
refuses such a view instead, so it is Third person (--view third) where either one means anything. The runtime reads them
once, at its instance, and a name or a value it does not know fails the run with its own line in fake_xr.txt; --dry-run
cannot foresee that, since it never asks the runtime. The run keeps FAKE_XR_LOG, _DUMP, _INPUT and _DUMP_S for itself (the
report reads the first dump the runtime writes, so a timed dump would be judged as the in-play picture) and makes its own
presses, so --fake PRESS is refused too; a shell's own FAKE_XR_* still stays out of the run.
The run's folder is the development folder's runs/smoke/<time>-<runtime>/: status.json and status-menu.json (the bridge's
replies), game.png, menu.png, the game's log; with --headset also fake_xr.txt (the runtime's log), dump1-left.ppm and
dump1-right.ppm (what each eye saw: game frames, they stay on your PC) and input.jsonl. Exit status: 0 PASS, 1 FAIL, 2 the
game did not start (or no runtime), or the command was refused before anything ran: a --fake that is not one, or without
--headset.
"""
import argparse
import json
import os
import re
import shutil
import time

from . import build, common, fakeheadset, games, gametests, runset

WHO = "dev.py smoke"
# (a run's log lines that fail it whatever the bridge said: the host's FATAL, an unhandled exception, a system mod
# that did not start, game/crates/api/src/loader)
BAD_LINE = re.compile(r"\bFATAL:|unhandled exception|script runtime: (?:the built-in mod )?\S+ did not start")
FAKE = "FAKE_XR_"
# (the switches of this run's own: the fake runtime's log, its dumps, the presses the run feeds it; DUMP_S because the
# report judges the first dump the runtime writes as the in-play picture, and PRESS because the presses the run makes
# are what its own check waits for: presses from the environment would answer it whatever the input file does)
FAKE_KEEP = ("LOG", "DUMP", "INPUT", "DUMP_S", "PRESS")
# (matched on the name as typed, before the case is raised: letters, digits and _ alone, so a name that only becomes one
# under case folding, or carries a dot, is refused rather than guessed at)
FAKE_NAME = re.compile(r"[A-Za-z0-9_]+\Z")


def fake_env(items, keep=FAKE_KEEP):
    """--fake NAME=VALUE as the fake runtime's own environment: {FAKE_XR_NAME: VALUE}. NAME is a switch of
    docs/dev/reference/fake-headset.md, in any case, its FAKE_XR_ prefix optional and only once; the value is one line and
    not empty, since an empty value would leave the runtime's own default and read as the plain run. The runtime reads
    them once, at its instance, and a name or a value it does not know fails the run with its own line, which --dry-run
    cannot foresee. keep: the switches this run owns. {} when nothing was asked; ValueError with why an item is not one"""
    out = {}
    for item in items or ():
        name, sep, value = item.partition("=")
        if not sep or not FAKE_NAME.match(name):
            raise ValueError("--fake %s: NAME=VALUE, the fake runtime's switch (letters, digits and _) and its value" % item)
        up = name.upper()
        if up.startswith(FAKE):
            up = up[len(FAKE):]
        if not up or up.startswith(FAKE):
            raise ValueError("--fake %s: the switch's name once over, without the FAKE_XR_ in front" % item)
        if up in keep:
            raise ValueError("--fake %s: the run owns FAKE_XR_%s (its log, its dumps, its presses)" % (item, up))
        if not value or "\n" in value or "\r" in value:
            raise ValueError("--fake %s: one line, and not empty: FAKE_XR_%s= leaves the runtime's default in place"
                             % (item, up))
        out[FAKE + up] = value
    return out


def say(text, err=False):
    common.say(WHO, text, err)


def plan_of(a, fake=None):
    """The run's plan; fake: the fake headset's folder (a.headset: dev.py fake-headset's build)"""
    runtime = os.path.abspath(a.runtime or build.default_runtime())
    game = games.of_folder(runtime)
    save = game.save(a.save) if a.save is not None or "save" in game.tools else None
    skip_title = game.tools.get("skip_title", "")
    # (absolute: the game resolves the paths the run hands it, its input file and dumps, from its own folder)
    folder = os.path.abspath(os.path.join(common.dev_path("runs"), "smoke", time.strftime("%Y%m%d-%H%M%S-") + os.path.basename(runtime)))
    headset = bool(getattr(a, "headset", False))
    third = headset and getattr(a, "view", "screen") == "third"
    desc = a.desc or "smoke%s: %s, %s" % (" with the fake headset" + (" in Third person" if third else "") if headset else "",
                                               os.path.basename(runtime), "save " + save if save else "from its start")
    env = dict(gametests.COMMON_ENV)
    if skip_title:
        env["LONGSHOT_SET"] = skip_title
    if not headset:   # (with it on the menu is ticked by itself, as a player's run has it)
        env.update(RX_VK_SHOT_MENU="1")
    else:
        env.update(fakeheadset.env_of(fake or os.path.join(fakeheadset.folder(), "<build>")))
        sets = [fakeheadset.HEADSET_ON] + ([fakeheadset.THIRD_PERSON] if third else [])
        env.update(LONGSHOT_SET=runset.joined(skip_title, sets), FAKE_XR_LOG=os.path.join(folder, "fake_xr.txt"),
                   FAKE_XR_DUMP=folder, FAKE_XR_INPUT=os.path.join(folder, "fake_xr_input.txt"),
                   HOS_INPUT_RECORD=os.path.join(folder, "input.jsonl"))
        asked = fake_env(getattr(a, "fake", None))
        env.update(asked)
        if asked and not a.desc:   # (the switches in the job's name: a comparison's runs tell apart in the queue)
            desc += " (" + " ".join("%s=%s" % (k[len(FAKE):], v) for k, v in sorted(asked.items())) + ")"
    return {"runtime": runtime, "game": game, "folder": folder, "save": save, "frames": a.frames, "timeout": a.timeout,
            "headless": not a.window, "desc": desc, "env": env, "headset": headset, "third": third}


STARTS = 1800   # (seconds the game gets to its first frame: a first start prepares the shaders)


def longest(plan):
    """The seconds after which the run's game is ended whatever became of this tool: more than all its waits together"""
    from . import look
    return STARTS + plan["timeout"] + plan["frames"] / 10 + look.LONGEST   # (the last: the way to play, the pictures, the menu)


def bad_lines(log):
    """The log's lines that fail a run (BAD_LINE), at most five"""
    try:
        with open(log, encoding="utf-8", errors="replace") as f:
            return [line.strip() for line in f if BAD_LINE.search(line)][:5]
    except OSError:
        return []


def verdict(started, play, menu, bad, *, frames, shots, from_save=True, by="Insert"):
    """The run's failures from what it saw: started (in play, or of a game with no save, its first frame), play and menu
    (the status replies after the frames and after what opens the menu (by), or None), bad (bad_lines), frames and shots
    (the frame wait's and the pictures' replies were ok). [] is a PASS"""
    fails = []
    if not started:
        fails.append("it did not reach play from %s" % ("the save" if from_save else "its start"))
    elif not frames:
        fails.append("it did not present the frames in time")
    elif not play or play.get("stalled") or (from_save and play.get("state") != "play"):
        fails.append("it was not %s after the frames (state %s%s)" % (
            "playing" if from_save else "running", (play or {}).get("state"), ", stalled" if (play or {}).get("stalled") else ""))
    overlays = (menu or {}).get("overlays") or {}
    if started and not shots:
        fails.append("the pictures were not taken")
    if started and not overlays.get("menu_open"):
        fails.append("%s did not open the menu" % by)
    elif started and overlays.get("hosted") != "system/menu":
        fails.append("the menu opened without its page (hosted: %s)" % overlays.get("hosted"))
    fails += ["its log: " + line for line in bad]
    return fails


def run(plan):
    """The run, through the queue; returns the exit status"""
    import longshot_bridge
    os.makedirs(plan["folder"])
    say("queued (shared); %s" % plan["desc"])
    from . import look
    walk = [] if plan["save"] else look.way_to_play(plan["game"])   # (a game with no save plays from its start, if its package says how)
    try:
        profile = look.first_start(plan["game"], plan["runtime"], plan["folder"], plan["headless"], False) if walk else None
        if profile:
            plan["env"]["LONGSHOT_PROFILE"] = shutil.copytree(profile, os.path.join(plan["folder"], "profile"))
    except (look.Lost, longshot_bridge.Failed) as e:
        say("FAIL: its first start: %s" % e, err=True)
        return 1
    with gametests.without_switches() as left_out:
        if left_out:
            say("left out of the run (set in this shell): %s" % ", ".join(left_out), err=True)
        try:
            session = longshot_bridge.start_session(
                plan["runtime"], run=os.path.join(plan["folder"], "game"), repo_save=plan["save"], env=plan["env"],
                ready="present", headless=plan["headless"], timeout=STARTS,
                wrapper=gametests.queue_wrapper(plan["desc"], "smoke"), longest=longest(plan), follow=True)
        except longshot_bridge.Failed as e:
            say("FAIL: the game did not start: %s" % e, err=True)
            return 2
    say(look.started_by(session.info()))
    started, frames, shots, play, menu = False, False, False, None, None
    try:
        def ask(cmd, timeout=None, **args):
            try:
                return session.request(cmd, timeout=timeout, **args)
            except longshot_bridge.Failed as e:
                say("%s: %s" % (cmd, e), err=True)
                return None

        def picture(name):
            path = os.path.join(plan["folder"], name)
            return ask("shot", path=path) is not None and os.path.isfile(path)
        # (a game with no save: ready="present" above, its first frame, is its start)
        started = not plan["save"] or ask("wait", timeout=plan["timeout"], event="in_play") is not None
        try:
            for place in walk:
                look.go(look.walk_of(session, plan["folder"]), session, plan["game"], place)
        except (look.Lost, longshot_bridge.Failed) as e:
            say(str(e), err=True)
            started = False
        if started and plan["headset"]:   # (the fake's presses, from now: its input file, read at its next frame)
            fake_input(plan, fakeheadset.INPUT)
            ask("wait", timeout=30, event="present", frames=180)
        if started:
            frames = ask("wait", timeout=plan["frames"] / 10, event="present", frames=plan["frames"]) is not None
            if plan["headset"]:   # (a dump of each eye, in play: past the fade into it)
                fake_input(plan, fakeheadset.DUMP)
                ask("wait", timeout=30, event="present", frames=30)
            play = ask("status")
            shots = picture("game.png")
            if plan["headset"]:   # (as in the headset: a controller's Menu button held)
                fake_input(plan, fakeheadset.MENU)
            else:
                ask("menu_key", key="insert")
            ask("wait", timeout=30, event="present", frames=180 if plan["headset"] else 60)
            menu = ask("status")
            shots = picture("menu.png") and shots
        for name, reply in (("status.json", play), ("status-menu.json", menu)):
            if reply is not None:
                with open(os.path.join(plan["folder"], name), "w", encoding="utf-8") as f:
                    json.dump(reply, f, indent=1)
    finally:
        try:
            info = session.stop(timeout=30, terminate=True)
        except longshot_bridge.Failed as e:
            say("could not stop it: %s" % e, err=True)
            info = session.info()
    log = info.get("log")
    if log and os.path.isfile(log):
        shutil.copyfile(log, os.path.join(plan["folder"], "longshot_log.txt"))
    fails = verdict(started, play, menu, bad_lines(log) if log else [], frames=frames, shots=shots,
                    from_save=bool(plan["save"]), by="the held Menu button" if plan["headset"] else "Insert")
    if plan["headset"] and started:   # (the headset's checks, a line each, and where the pictures are)
        failed = 0
        for ok, what, detail in headset_report(plan["folder"], plan.get("third", False)):
            say("ok: %s" % what if ok else "FAIL: %s: %s" % (what, detail), err=not ok)
            failed += not ok
        say("the pictures: %s (dump1-left.ppm, dump1-right.ppm: game frames, they stay on this PC)" % plan["folder"])
        if failed:
            fails.append("%d of the headset's checks above" % failed)
    for f in fails:
        say("FAIL: " + f, err=True)
    if not fails:
        say("PASS: %s, %d frames, the menu opened%s (%s)" % (
            "in play from " + plan["save"] if plan["save"] else "in play from its start" if walk else "running from its start", plan["frames"],
            "; the headset's session, frames, presses and dumps" if plan["headset"] else "",
            plan["folder"]))
    return 1 if fails else 0


def fake_input(plan, text):
    """The fake headset's input file replaced whole (it reads a new one at its next frame)"""
    path = plan["env"]["FAKE_XR_INPUT"]
    with open(path + ".new", "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(path + ".new", path)


def headset_report(folder, third=False):
    """A --headset run's own checks, from what it left in its folder (fakeheadset.report; third: --view third): (passed,
    what, expected and seen)"""
    def text(name):
        try:
            with open(os.path.join(folder, name), encoding="utf-8", errors="replace") as f:
                return f.read()
        except OSError:
            return ""
    return fakeheadset.report(text("fake_xr.txt"), text("longshot_log.txt"), text("input.jsonl").splitlines(), folder, third)


def cmd_smoke(a):
    try:
        fake_env(getattr(a, "fake", None))   # (said here, before a fake runtime is built for nothing)
    except ValueError as e:
        say(str(e), err=True)
        return 2
    if getattr(a, "fake", None) and not a.headset:
        say("--fake needs --headset: the fake runtime is what reads those switches", err=True)
        return 2
    fake = fakeheadset.build() if a.headset and not a.dry_run else None
    plan = plan_of(a, fake)
    if a.dry_run:
        print("\n".join("%s: %s" % kv for kv in sorted(plan.items())))
        return 0
    if not os.path.isfile(gametests.longshot_exe(plan["runtime"])):
        say("no runtime at %s: make one with `dev.py rt`, or name one with --runtime" % plan["runtime"], err=True)
        return 2
    return run(plan)


def add_commands(sub):
    """`dev.py smoke`"""
    p = sub.add_parser("smoke", help="does a runtime start and play? one headless run through the queue",
                       description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter, allow_abbrev=False)
    p.add_argument("--runtime", metavar="DIR", help="the runtime to run (default rt-<checkout>, else rt-base)")
    p.add_argument("--save", help="the repository save it starts from (default: the game's, its tools/play.toml)")
    p.add_argument("--frames", type=int, default=900, help="frames presented in play before the menu (default %(default)s)")
    p.add_argument("--timeout", type=int, default=300, help="seconds to reach play (default %(default)s)")
    p.add_argument("--desc", help="the queue job's description (default: the runtime and the save)")
    p.add_argument("--window", action="store_true", help="a window to watch (default: none, HOS_HEADLESS=1)")
    p.add_argument("--headset", action="store_true", help="the VR Headset row on, the fake OpenXR runtime its headset, "
                                                         "and its session, presses and dumps checked too (Linux)")
    p.add_argument("--view", choices=("screen", "third"), default="screen",
                   help="with --headset: its View, Screen in the room (default) or Third person, whose eyes are checked")
    p.add_argument("--fake", metavar="NAME=VALUE", action="append", default=[],
                   help="with --headset: a switch of the fake runtime itself, by the name dev.py fake-headset gives it "
                        "without FAKE_XR_ (FOV_FIXED=1: a headset whose FOV cannot change); repeatable. A shell's own "
                        "FAKE_XR_* stays out of the run (default: none)")
    p.add_argument("--dry-run", action="store_true", help="print the plan, run nothing")
    p.set_defaults(func=cmd_smoke)
