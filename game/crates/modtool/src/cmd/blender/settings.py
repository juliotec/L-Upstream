"""The "Map" panel (3D view, N, the Longshot tab): what a map starts from, and what its author says otherwise, picked from
lists in place of custom properties written by hand.

Everything it shows comes from Longshot (map/panel.rs): the bases, the settings, the words each takes, what each base says
of each. It writes the scene's own custom properties, which `mod map` reads, and nothing else: a setting left to the base
has none. Without this panel the same properties are in Scene Properties > Custom Properties.

`mod catalog --open` shows it, in one tab with the game's objects (open.py). Python because Blender's scripts can
be nothing else; what can be decided without Blender is in Rust."""

import bpy

SAID = {"bases": [], "settings": [], "says": {}, "maps": [], "unknown": ""}
# (Blender keeps no text of a list made as it is shown: they are kept here)
LISTS = {}


def words(setting):
    """What can be picked for a setting beside the base's: a value, its name, its sentence."""
    named = [(v["value"], v["name"], v["about"]) for v in setting["values"]]
    return named + [(m, m, "") for m in SAID["maps"]] if setting["maps"] else named


def from_base(scene, setting):
    said = SAID["says"].get(scene.get("like"), {}).get(setting["key"], SAID["unknown"])
    return ("", said, "What the base says: nothing of this is written in your map")


def listed(scene, key):
    """The list of a property, each with the value it writes ("" for none)."""
    if key == "like":
        rows = [(b["name"], b["shown"], b["about"]) for b in SAID["bases"]] + [(m, m, "") for m in SAID["maps"]]
        if "like" not in scene:
            rows.insert(0, ("", "Not chosen", "The things here are of no map of their own until you pick one"))
    else:
        setting = next(s for s in SAID["settings"] if s["key"] == key)
        rows = [from_base(scene, setting), *words(setting)]
    now = text(scene.get(key))
    if now and now not in [r[0] for r in rows]:
        rows.append((now, now, "As it is written in the file"))
    return rows


def text(value):
    """A property as the lists name it: a switch may be written as 1, 0, true or false."""
    if isinstance(value, (bool, int, float)):
        return "true" if value else "false"
    return value if isinstance(value, str) else ""


def prop(key, label, about):
    def items(scene, _):
        rows = listed(scene, key) if scene else []
        LISTS[key] = [(value or "-", name, said, "NONE", i) for i, (value, name, said) in enumerate(rows)]
        return LISTS[key]

    def get(scene):
        now = text(scene.get(key))
        return next((i for i, r in enumerate(listed(scene, key)) if r[0] == now), 0)

    def put(scene, i):
        value = listed(scene, key)[i][0]
        if value:
            scene[key] = {"true": True, "false": False}.get(value, value)
        elif key in scene:
            del scene[key]

    return bpy.props.EnumProperty(name=label, description=about, items=items, get=get, set=put, options={"SKIP_SAVE"})


class LONGSHOT_PT_map(bpy.types.Panel):
    bl_idname, bl_label, bl_category = "LONGSHOT_PT_map", "Map", "Longshot"
    bl_space_type, bl_region_type = "VIEW_3D", "UI"

    def draw(self, context):
        scene, col = context.scene, self.layout.column()
        col.use_property_split, col.use_property_decorate = True, False
        col.prop(scene, "longshot_like")
        if "like" not in scene:
            return
        col.separator()
        for s in SAID["settings"]:
            # (what the base says is shown dimmed, what the author picked as it is)
            row = col.row()
            row.active = s["key"] in scene
            row.prop(scene, "longshot_" + s["key"])


def start(said):
    """The panel, with what Longshot says (map/panel.rs)."""
    SAID.update(said)
    bpy.types.Scene.longshot_like = prop("like", "Base", "What the map starts from: every setting below is over it")
    for s in SAID["settings"]:
        setattr(bpy.types.Scene, "longshot_" + s["key"], prop(s["key"], s["shown"], s["about"]))
    bpy.utils.register_class(LONGSHOT_PT_map)
