"""The pipeline tour through this game (scripts/pipeline_tour.py): the Debug tab's action numbers as the source has them
(games/oot/crates/game-core's debug.rs and travel.rs, the cheats mod's manifest and debug.json), the stops each part visits, the
presses made there, and the route played (play).

A new save: the title, New Game, the opening, then control of Link. Then every item, and each debug Teleport destination as child
and as adult: the teleport, its loading, the camera all around. The sword, the shield and an item from the pause menu are used
once an age (ITEMS_ONCE) and at the few stops with passes of their own an item's draws could meet (ITEMS_PASSES: water, the Lens
of Truth, heat haze), not at every stop: a pipeline is a program and its fixed draw state, and a scene's light and fog are inputs
to the same pipelines. The Debug tab's inventory is the one thing the bridge does not do: it goes through the live input file
(HOS_INPUT_LIVE, "!cheat <action>"), its lines spaced in wall time as well (the game reads that file every 30 ms). The opening is
skipped by the game itself (system/skip-title:skip_opening) in every part but the one that watches it."""
import json
import os
import re

from devtools import mod_manifest
from tours import ROOT, drive
from tours.drive import Failed, map_change, switch_age, teleport
from tours.memory import MemoryStop

def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8") as f:
        return f.read()


def manifest_of(root_read, folder):
    """The manifest of the mod `folder` (from the root), its mod.toml, through `root_read`"""
    try:
        text = root_read("%s/%s" % (folder, mod_manifest.NAME))
    except OSError:
        raise SystemExit("pipeline_tour: %s has no mod.toml" % folder) from None
    return mod_manifest.loads(text)


def define(text, name):
    m = re.search(r"#define\s+%s\s+(\d+)" % name, text)
    if not m:
        raise SystemExit("pipeline_tour: %s not found" % name)
    return int(m.group(1))


def const(text, name):
    """A Rust `pub const NAME: i32 = N;` (or usize)"""
    m = re.search(r"pub const %s: (?:i32|usize) = (\d+);" % name, text)
    if not m:
        raise SystemExit("pipeline_tour: %s not found" % name)
    return int(m.group(1))


def destinations(travel):
    """The Debug tab's destinations, each its text, as games/oot/crates/game-core's travel.rs DESTINATIONS has them"""
    table = travel.split("pub const DESTINATIONS: &[Destination] = &[", 1)[1].split("\n];", 1)[0]
    starts = [m.start() for m in re.finditer(r"^    (?:both\(|Destination \{)", table, re.M)]
    return [table[a:b] for a, b in zip(starts, starts[1:] + [len(table)])]


def bancs(travel):
    """Each destination's maps, child and adult (None: none)"""
    out = []
    for entry in destinations(travel):
        if entry.lstrip().startswith("both("):
            maps = re.findall(r'at\(\s*"([^"]+)"', entry)
            out.append((maps[0], maps[1]))
        else:
            ages = []
            for age in ("child", "adult"):
                m = re.search(r'%s:\s*(?:None|Some\(at\(\s*"([^"]+)")' % age, entry)
                ages.append(m.group(1) if m else None)
            out.append(tuple(ages))
    return out


def actions(root_read=read):
    """The action numbers and the lists they index: {age, item, bancs, teleports: [(name, adult_only)], dungeons,
    items: {pouch name: (index, kind)}}"""
    debug, travel = root_read("games/oot/crates/game-core/src/debug.rs"), root_read("games/oot/crates/game-core/src/travel.rs")
    manifest, data = manifest_of(root_read, "games/oot/mods/cheats"), json.loads(root_read("games/oot/mods/cheats/debug.json"))
    labels = next((s.get("options", []) for s in manifest.get("settings", []) if s.get("id") == "teleport_to"), [])
    ages = bancs(travel)
    # (the menu lists them in its own order, travel.rs MENU_ORDER; the lists here are by destination number)
    body = travel.split("pub const MENU_ORDER: [usize;", 1)[1].split("=", 1)[1].split("];", 1)[0]
    order = [int(w) if w.isdigit() else const(travel, w) for w in re.findall(r"\w+", body)]
    place = list(range(len(labels)))
    if sorted(order) == list(range(len(labels))):
        for menu_place, number in enumerate(order):
            place[number] = menu_place
        by_number = [None] * len(labels)
        for at, number in enumerate(order):
            by_number[number] = labels[at]
        labels = by_number
    if len(ages) != len(labels):
        raise SystemExit("pipeline_tour: %d teleport names in the cheats mod, %d destinations" % (len(labels), len(ages)))
    items = [(i[1], 1 if i[2] == "amount" else 0) for s in data["items"] for i in s["items"]]
    dungeons = next((s["first"] for s in data.get("teleportSections", []) if s.get("name") == "Dungeons"), len(labels))
    return {
        "teleport": const(debug, "TELEPORT_ACTION"),
        "age": const(debug, "AGE_ACTION"),
        "bancs": bancs(travel),
        "item": const(debug, "INVENTORY_ACTION"),
        "teleports": [(label, child is None) for label, (child, _adult) in zip(labels, ages)],
        "dungeons": dungeons,
        # (each destination number's place in the menu: `dungeons` is a place there, the first of the Dungeons heading)
        "menu_place": place,
        "items": {name: (i, int(kind)) for i, (name, kind) in enumerate(items)},
    }


QUEST_ITEMS = ("Item_Medal_", "Item_Stone_", "Item_Melody_")
# Stops left out: a scene starts there that waits for something the tour does not do, and the map can then not be left
LEFT_OUT = {("adult", "Sacred Forest Meadow"): "Sheik's lesson starts on arrival and waits for the ocarina to be played",
            # (what only these stops met, against everything else)
            ("child", "Lost Woods"): "20 pipelines no other stop met", ("adult", "Lost Woods"): "7",
            ("child", "Sacred Forest Meadow"): "4",
            # (pipeline_tour.py value over full and short runs: what each stop met that neither the players' lists in
            # pipeline_states/contrib nor any other kept stop has; under 10 is not worth the stop's 15-30 s)
            ("adult", "Kokiri Forest"): "4 pipelines no other stop or player's list has", ("child", "Graveyard"): "4",
            ("child", "Death Mountain Crater"): "4 (the gameover part still goes there)", ("adult", "Shadow Temple"): "2",
            ("adult", "Dodongo's Cavern"): "6", ("adult", "Gerudo Training Ground"): "7", ("adult", "Haunted Wasteland"): "7",
            ("child", "Ice Cavern"): "6", ("child", "Ganon's Castle"): "9", ("child", "Spirit Temple"): "4"}
# Game Over: the "gameover" part (its own run: hearts are not protected there) takes Link, a child, to the crater, whose heat
# empties his hearts; A now and then chooses Continue on the Game Over screen
GAME_OVER_AT = "Death Mountain Crater"
GAME_OVER_FRAMES = 60 * 75     # (the heat takes a child's three hearts in ~45 s; Try Again, back in the crater by ~60 s)
GAME_OVER_PRESS_FROM = 60 * 40
# Stops the game does not teleport out of (the request is sent, the map does not change), visited last in their part
LAST = {"Haunted Wasteland"}
# Overworld stops seen at night too (the Debug tab's clock: !cheat 100 + hour), then back to noon. Measured on a short run: Hyrule
# Field +4 pipelines at night, Kakariko +10, for ~10 s each: none by default (add names here for a run that wants them)
NIGHT_AT = set()
TIME_ACTION = 100
# Where Link uses the sword, the shield and an item picked from the pause menu (a different one at each such stop of the whole
# route: item_stops). A pipeline is a program and its fixed draw state (formats, blending, depth); a scene's light and fog are
# inputs to the same programs, so the sword, the shield and an item draw with the same pipelines wherever they are used. Once an
# age (the child's and the adult's models and items differ), at the first stop of the age's overworld:
ITEMS_ONCE = {"child": "Kokiri Forest", "adult": "Hyrule Field"}
# and at the stops with passes of their own, which an item's draws (its effect, a projectile, Link holding it) could combine
# with into pipelines met nowhere else. The rest only look around
ITEMS_PASSES = {
    "Zora's Domain": "water: its surface and what is drawn through it, at both ages (the adult's Lake Hylia dives instead)",
    "Water Temple": "water around and above Link, at both ages",
    "Shadow Temple": "the Lens of Truth's pass (the child's visit: the adult's is left out)",
    "Death Mountain Crater": "heat haze (the adult's visit: the child's is left out)",
    "Fire Temple": "heat haze, at both ages",
}


def uses_items(age, name):
    return ITEMS_ONCE.get(age) == name or name in ITEMS_PASSES


def item_stops(a):
    """The stops where Link uses the sword, the shield and an item, in the whole route's order: [(age, index)]. A stop's place
    here is its pause menu pick (pause_pick), the same whichever game of the tour visits it"""
    return [(age, i) for age, i in plan_stops(a, "all") if uses_items(age, a["teleports"][i][0])]


def items_unlock(a):
    """Every item Link can have (kind 0: unlocked once), the quantities filled (kind 1: +60): the Debug tab's actions"""
    out = []
    for name, (i, kind) in a["items"].items():
        if name.startswith("Armor_Child_Mask_") and name != "Armor_Child_Mask_Truth":
            continue   # (one mask slot: the last one added is the one kept)
        if name.startswith(QUEST_ITEMS):
            continue   # (the story's flags: medallions, stones and songs start scenes that wait for the player)
        out.append(a["item"] + i * 256 + (200 if kind == 0 else 64 + 60))
    return out


# ---- the runs ----
INI = {"text_speed": "3"}   # (text at once)
TOUR_PARTS = ("opening", "child-overworld", "dungeons", "adult-overworld")


def settings(part, skip_opening):
    """The mods' settings of a run: Game speed Per frame, the Debug tab's tools for the inventory through the live input, hearts
    protected but for the Game Over, the opening skipped by the game unless this run watches it"""
    return ["system/gameplay:game_speed=0", "system/cheats:debug_tools=1",
            "system/cheats:heart_protection=%d" % (part != "gameover"), "system/skip-title:skip_opening=%d" % skip_opening]


def watches_opening(part, parts, k):
    """The opening is watched whole once: by its own part, else by the first part's first game (k: which of the part's)"""
    return part == "opening" or ("opening" not in parts and part == parts[0] and k == 0)


# ---- the route ----
# Presses: <seconds>:<button>[+<button>][/<ms>] (docs/dev/developing.md, "Scripted input"), in game time: the bridge's
# sequence with "units": "hos" (docs/dev/reference/control-bridge.md).
# The buttons as the remake has them: B the sword (held: the spin attack), R the shield, ZL a target, A a roll, ZR the item on the
# item button; PLUS the pause menu, whose pages ZL and ZR turn (Collection, Equipment, Items, System) and B closes; on its Items
# page the stick moves the cursor and A puts the item on the item button.

def presses(items):
    return ",".join("%g:%s" % (t, b) for t, b in items)


LOOK = presses([(0, "RLEFT/1500"), (1.5, "RUP/400"), (1.9, "RRIGHT/700"), (2.6, "RDOWN/700"), (3.3, "RUP/300"),
                (0, "LUP/600"), (0.6, "LDOWN/600")])
LOOK_SPAN = 3.7
ACT = presses([(0, "B"), (0.35, "B"), (0.7, "B/900"), (1.7, "R/500"), (2.3, "ZL/300"), (3.2, "ZR/600"),
               (4, "ZR"), (4.6, "ZR/600")])   # (no A: next to someone it starts a conversation)
ACT_SPAN = 5.4


def pause_pick(k):
    """The pause menu's pages, then on the Items page the k-th item put on the item button (a cursor walk that differs from stop to
    stop), and closed. ZL three times first: from whatever page it opened on to the first, then ZR twice to Items"""
    seq, t = [(0, "PLUS")], 0.8
    for b in ("ZL", "ZL", "ZL", "ZR", "ZR"):
        seq.append((t, b))
        t += 0.45
    walk = ["LDOWN"] * (k % 5) + ["LRIGHT"] * ((k // 5) % 4)
    for b in walk:
        seq.append((t, b + "/120"))
        t += 0.25
    seq += [(t, "A"), (t + 0.4, "B"), (t + 0.9, "B")]
    return presses(seq), t + 1.3


PAUSE_TOUR = presses([(0, "PLUS"), (0.8, "ZR"), (1.5, "ZR"), (2.2, "ZR"), (2.9, "ZR"), (3.6, "ZL"), (4.3, "ZL"), (5, "ZL"),
                      (5.7, "ZL"), (6.4, "B"), (6.9, "B")])
PAUSE_SPAN = 7.4
PAUSE_PAGES = False   # (measured: 0 pipelines the item stops' own pause menu visits and the players' lists lack, for 8 s)

# Water: at these stops Link arrives swimming; A held dives (the scales are given). As adult the pause menu's Equipment page then
# puts on the iron boots and the Zora tunic (its cursor starts on the Echo Gem in a new game: up is the iron boots, right then down
# the tunics' row), the stop is reached again, and Link walks the lake's bottom; the boots come off after
DIVE_AT = {"Lake Hylia"}
DIVE = presses([(0, "A/4000")])
DIVE_SPAN = 4.5
UNDERWATER_GEAR = presses([(0, "PLUS"), (0.8, "ZL"), (1.2, "ZL"), (1.6, "ZL"), (2.0, "ZR"), (2.6, "UP"), (3.0, "A"), (3.5, "RIGHT"),
                           (3.9, "DOWN"), (4.3, "RIGHT"), (4.7, "RIGHT"), (5.1, "A"), (5.6, "B"), (6.1, "B")])
GEAR_SPAN = 6.6
BOOTS_OFF = presses([(0, "PLUS"), (0.8, "ZL"), (1.2, "ZL"), (1.6, "ZL"), (2.0, "ZR"), (2.6, "LEFT"), (3.0, "LEFT"), (3.4, "LEFT"),
                     (3.8, "A"), (4.3, "B"), (4.8, "B")])   # (from the Zora tunic: left three times is the iron boots again)
BOOTS_SPAN = 5.3


# A stop is left once no new pipeline came for SETTLE_QUIET frames (a frame a 60th of a second of game time, HOS_FPS_STEP=0:
# the faster the game, the less wall time), SETTLE_MAX frames at most. The look around and the items come before it, so its
# quiet frames are what a stop waits for nothing
SETTLE_QUIET = 60
SETTLE_MAX = 600

PARTS = ("all", "child", "adult", "opening", "child-overworld", "child-dungeons", "adult-overworld", "adult-dungeons", "dungeons",
         "gameover")


def check_part(part):
    if part not in PARTS:
        raise SystemExit("pipeline_tour: no part %r (%s)" % (part, ", ".join(PARTS)))


def dungeons_from(a):
    """The first dungeon's index in the teleport list (mods/cheats/debug.json teleportSections: "Dungeons")"""
    return a.get("dungeons", len(a["teleports"]))


def plan_stops(a, part="all", stops=None, first=None):
    """The destinations a part visits, in order: [(age, index)]. opening: none (the new game's opening alone, watched whole);
    child-overworld, dungeons (both ages) and adult-overworld split the route in three"""
    check_part(part)
    adult_only = {i for i, (_, only) in enumerate(a["teleports"]) if only}
    first_dungeon = dungeons_from(a)
    child = [("child", i) for i in range(len(a["teleports"])) if i not in adult_only]
    adult = [("adult", i) for i in range(len(a["teleports"]))]
    menu_at = a.get("menu_place") or list(range(len(a["teleports"])))
    over = lambda plan: [(age, i) for age, i in plan if menu_at[i] < first_dungeon]
    under = lambda plan: [(age, i) for age, i in plan if menu_at[i] >= first_dungeon]
    plan = {"all": child + adult, "child": child, "adult": adult, "opening": [], "child-overworld": over(child),
            "dungeons": under(child) + under(adult), "adult-overworld": over(adult), "child-dungeons": under(child),
            "adult-dungeons": under(adult), "gameover": []}[part]
    plan = [(age, i) for age, i in plan if (age, a["teleports"][i][0]) not in LEFT_OUT]
    # (a stop the game will not teleport out of goes last: the next map change after it is the next run's)
    ages = [age for age, _ in plan]
    plan = sorted(plan, key=lambda x: (ages.index(x[0]), a["teleports"][x[1]][0] in LAST))   # (last within its age)
    if first and part not in ("gameover", "opening"):   # (a run that starts again at a stop: "<name>" or "<name> (<age>)")
        labels = ["%s (%s)" % (a["teleports"][i][0], age) for age, i in plan]
        at = [k for k, (lab, (age, i)) in enumerate(zip(labels, plan)) if first in (lab, a["teleports"][i][0])]
        if not at:
            raise SystemExit("pipeline_tour: no stop %r in this part" % first)
        plan = plan[at[0]:]
    return plan[:stops] if stops is not None else plan


def route(a, part="all", stops=None, first=None):
    """The steps of a run: ("newgame",), ("items",), ("press", text, span, label), ("age",), ("visit", age, index, k),
    ("gameover", index). The pause menu's pages once, in the opening part or a whole run"""
    steps = [("newgame",), ("items",)]
    if PAUSE_PAGES and part in ("all", "child", "opening"):
        steps.append(("press", PAUSE_TOUR, PAUSE_SPAN, "pause menu pages"))
    age = "child"
    for k, (want, i) in enumerate(plan_stops(a, part, stops, first)):
        if want != age:
            steps += [("age",), ("items",)]   # (the adult's equipment is only given to the adult: a child's add is lost)
            age = want
        steps.append(("visit", want, i, k))
    if part == "gameover":   # (hearts not protected: the crater's heat takes them, the Game Over screen, Continue)
        steps.append(("gameover", [n for n, _ in a["teleports"]].index(GAME_OVER_AT)))
    return steps


def stop_labels(a, steps):
    """The stops of steps, as --first takes them: "<name> (<age>)" """
    return ["%s (%s)" % (a["teleports"][step[2]][0], step[1]) for step in steps if step[0] == "visit"]


def describe(a, step):
    """A step as --dry-run prints it"""
    if step[0] == "visit":
        picks = item_stops(a)
        item = ", sword, shield, item %d" % (picks.index(step[1:3]) + 1) if step[1:3] in picks else ""
        return "visit %s (%s): teleport %d%s" % (a["teleports"][step[2]][0], step[1], step[2], item)
    if step[0] == "items":
        return "items: %d Debug tab actions" % len(items_unlock(a))
    return " ".join(str(s) for s in step[:2])


def settles(args):
    """A stop's settle, in frames: (quiet, at most), args' settle_quiet and settle_max where they are given"""
    quiet, most = getattr(args, "settle_quiet", None), getattr(args, "settle_max", None)
    return SETTLE_QUIET if quiet is None else quiet, SETTLE_MAX if most is None else most


def play(g, a, steps, rows_out, count, args):
    """The route's steps on game g. count(label) adds a report row. args: settle_quiet and settle_max, a stop's settle
    (frames; None: SETTLE_QUIET and SETTLE_MAX)"""
    misses = 0
    dived = False
    quiet, most = settles(args)
    picks = item_stops(a)
    for at, step in enumerate(steps):
        g.at = at
        kind = step[0]
        if g.mem and not g.dry and kind == "visit" and at and stop_labels(a, steps[:at]):
            held = g.held()   # (between stops: a game past the soft limit ends here, a fresh one does the rest)
            if held is not None and held > g.mem["soft_mb"]:
                raise MemoryStop("the game holds %d MB after a stop, a fresh game from here on (over %d)" % (held, g.mem["soft_mb"]),
                                 soft=True)
        if kind == "newgame":
            phases = drive.new_game(g)
            if g.profile is not None and not g.dry:   # (control: the counters from here on are play's)
                g.profile.reset()
                g.note("vk profile: counters cleared")
            count("new game: title, opening, Link's house")
            rows_out[-1]["phases"] = phases
        elif kind == "items":
            for n in items_unlock(a):   # (one a live poll: the game keeps the last action a poll read, host/nn_hid.c)
                g.cheat(n)
            g.frames(30)
            count("every item")
        elif kind == "press":
            g.press(step[1], step[3])
            g.settle(30, 120)
            count(step[3])
        elif kind == "age":
            switch_age(g, "adult")
            count("age switched: adult")
        elif kind == "gameover":
            banc = a["bancs"][step[1]][0]
            teleport(g, step[1], banc, "child")
            count("%s (child), hearts not protected" % GAME_OVER_AT)
            end = g.frame + GAME_OVER_FRAMES
            while g.frame < end and not g.dry:   # (the heat; then A: Continue)
                g.frames(180)
                if g.frame > end - GAME_OVER_FRAMES + GAME_OVER_PRESS_FROM:
                    g.tap("A")
            count("Game Over")
        elif kind == "visit":
            _, age, i, k = step
            name = a["teleports"][i][0]
            banc = a["bancs"][i][0 if age == "child" else 1]
            try:
                where = teleport(g, i, banc, age)
            except Failed as e:   # (one stop missed, said in the report; three in a row end the run)
                misses += 1
                g.note("missed: %s" % e)
                count("%s (%s): MISSED" % (name, age))
                if misses >= 3:
                    raise Failed("three stops in a row missed: %s" % e)
                continue
            misses = 0
            g.note("arrived: %s" % where)
            g.mark("arrive")
            if name in DIVE_AT:
                g.press(DIVE, "dive")
            g.press(LOOK, "look")
            g.mark("look")
            if name in DIVE_AT and age == "adult" and not dived:
                dived = True
                count("%s (%s)" % (name, age))
                g.press(UNDERWATER_GEAR, "iron boots, Zora tunic")
                try:   # (arrived again, in the water: with the boots Link sinks to the bottom)
                    map_change(g, "teleport", lambda st: True, 60 * 60, reload=True, to=i)
                    g.frames(300)
                    g.press(LOOK, "look")
                    g.settle(quiet, most)
                    count("%s (%s) underwater" % (name, age))
                except Failed as e:
                    g.note("underwater missed: %s" % e)
                g.press(BOOTS_OFF, "boots off")
                continue
            if (age, i) in picks:   # (once an age, and where a pass of the stop's own could meet them: ITEMS_ONCE, ITEMS_PASSES)
                k = picks.index((age, i))
                pick, _ = pause_pick(k)
                g.press(pick, "item %d from the pause menu" % (k + 1))
                g.press(ACT, "sword, shield, item")
                g.mark("items")
            g.settle(quiet, most)   # (on once no new pipeline came for `quiet` frames, `most` at most)
            count("%s (%s)" % (name, age))
            if name in NIGHT_AT and i < dungeons_from(a):
                g.cheat(TIME_ACTION + 22)
                g.frames(60)
                g.press(LOOK, "look at night")
                g.settle(quiet, most)
                count("%s (%s) at night" % (name, age))
                g.cheat(TIME_ACTION + 12)
                g.frames(60)
