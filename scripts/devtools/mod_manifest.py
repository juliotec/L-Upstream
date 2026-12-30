"""A mod folder's manifest, as the game reads it: mod.toml (the Rust crate mod-manifest, game/crates/mod-manifest).

The scripts and the checks read every manifest through here."""

import os
import tomllib

NAME = "mod.toml"


def path(folder):
    """The manifest file of `folder`, None when it has none."""
    p = os.path.join(folder, NAME)
    return p if os.path.isfile(p) else None


def system_dirs(root):
    """The folders of the checkout's system mods: every game's (game/mods), then each game package's own
    (games/<id>/mods), as mod-manifest's system_dirs lists them."""
    games = os.path.join(root, "games")
    own = [os.path.join(games, g, "mods") for g in sorted(os.listdir(games))] if os.path.isdir(games) else []
    return [d for d in [os.path.join(root, "game", "mods")] + own if os.path.isdir(d)]


def system_folders(root):
    """Every system mod's folder of the checkout, by name."""
    found = [f for d in system_dirs(root) for f in folders(d)]
    return sorted(found, key=os.path.basename)


def has(folder):
    """Whether `folder` holds a manifest file."""
    return path(folder) is not None


def flat_options(setting):
    """A choice's `options` given as tables ({label, hint, value, needs, hidden}) as the lists the game's checks read
    (game/crates/api/src/manifest/setting.rs options_of_tables): its labels in value order, with `hints`,
    `choiceNeeds`, `notPickable`, `shownOrder`, `first` beside them, and `default` as the place of the option whose
    value it is. A list of bare labels is returned as it is."""
    options = setting.get("options")
    if not isinstance(options, list) or not any(isinstance(o, dict) for o in options):
        return setting
    tables = [o if isinstance(o, dict) else {"label": o} for o in options]
    values = [t.get("value", i) for i, t in enumerate(tables)]
    order = sorted(range(len(tables)), key=lambda i: values[i])
    kept = [tables[i] for i in order]
    out = dict(setting)
    out["options"] = [t["label"] for t in kept]
    if any("hint" in t for t in kept):
        out["hints"] = [t.get("hint", "") for t in kept]
    if any("needs" in t for t in kept):
        out["choiceNeeds"] = [t.get("needs", "") for t in kept]
    if any(t.get("hidden") for t in kept):
        out["notPickable"] = [i for i, t in enumerate(kept) if t.get("hidden")]
    if order != list(range(len(order))):
        place = {d: at for at, d in enumerate(order)}
        out["shownOrder"] = [place[d] for d in range(len(order))]
    if values[order[0]] != 0:
        out["first"] = values[order[0]]
    if "value" in tables[0] and isinstance(setting.get("default"), int):
        out["default"] = sorted(values).index(setting["default"])
    return out


def loads(text):
    """The value of a manifest's text."""
    if text.startswith("﻿"):
        text = text[1:]
    d = tomllib.loads(text)
    if isinstance(d.get("settings"), list):
        d["settings"] = [flat_options(s) for s in d["settings"]]
    return d


def read(folder):
    """The value of `folder`'s manifest; FileNotFoundError when it has none."""
    p = path(folder)
    if p is None:
        raise FileNotFoundError("%s: no mod.toml" % folder)
    with open(p, encoding="utf-8") as f:
        return loads(f.read())


def folders(root):
    """The folders directly in `root` holding a manifest, sorted by name."""
    if not os.path.isdir(root):
        return []
    return [os.path.join(root, n) for n in sorted(os.listdir(root)) if has(os.path.join(root, n))]
