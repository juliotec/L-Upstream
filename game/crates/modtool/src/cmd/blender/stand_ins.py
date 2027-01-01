"""The stand-ins of the game's own objects in Blender (4.2 or later), and the author's catalog (`mod catalog`) shown in
their place while they work.

A stand-in is an object with the custom property `actor`, or a material with `game_texture`. The object is a plain box
of the size of the game's model with its name on it: all that a `.blend` holds of it, and all that a PC without a
catalog shows. (An empty with `actor` is one too.) With a catalog the game's model is shown in the box and its picture
on the material: objects, meshes, materials and pictures marked `longshot_catalog`, as the catalog's files are, and as
runtime data, which Blender writes in no file it saves.

`mod catalog --open` shows it, in one tab with a map's settings (open.py); another tool imports it and calls `start`. Python
because Blender's scripts can be nothing else; what can be decided without Blender is in Rust."""

import contextlib
import hashlib
import json
import os
import re
import time

import bpy

MARK = "longshot_catalog"
TAG = "longshot_stand_in"
BOX = "longshot_box"
# (what a box held when it was made)
MADE = "longshot_box_made"
SAID = set()
# (what is another with no edit by the author)
UNSAID = {
    "select": "what was last selected",
    "attributes": "told with their values; what is selected is among them",
    "preview": "Blender draws it by itself",
    "tag": "for any tool's own use: Blender promises nothing of its value",
    "library": "the file it is linked from", "library_weak_reference": "the file it was brought from",
    "original": "another of the same while Blender works on it", "rna_type": "what it is, the same for all",
}
DRAWN = "longshot_stand_in_drawn"
KEPT = ("objects", "collections", "meshes", "armatures", "actions", "materials", "images")
CORNERS = [(x, y, z) for x in (0, 1) for y in (0, 1) for z in (0, 1)]
FACES = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
# (`hidden`: the author asked for the boxes alone; a file nothing is shown in yet is not that)
CATALOG = {"folder": "", "of": None, "files": ({}, {}), "hidden": False, "note": ()}


# ---- the catalog

def catalog():
    """What `mod catalog` says is there (`catalog/shown.rs`): each actor's model, a file and the box it is in, and each
    texture's file. Kept until it says something else (a name is searched as it is typed)."""
    path = os.path.join(CATALOG["folder"], "blender.json")
    try:
        was = os.stat(path)
        of = CATALOG["folder"], was.st_mtime_ns, was.st_size
        if CATALOG["of"] != of:
            with open(path, encoding="utf-8") as f:
                said = json.load(f)
            CATALOG["files"], CATALOG["of"] = (said["actors"], said["textures"]), of
    except (OSError, ValueError, LookupError, TypeError):
        CATALOG["files"], CATALOG["of"] = ({}, {}), None
    return CATALOG["files"]


# ---- the stand-ins

def named(block, key):
    """What a block of the author's stands for. One linked from another file can't be written, and stays as it is."""
    name = block.get(key)
    return name if isinstance(name, str) and MARK not in block.keys() and not block.library else None


def actor_of(ob):
    return named(ob, "actor")


def tag(kind, name):
    """What a stand-in says it stands for, found in a saved file without Blender (`mod catalog --for`)."""
    return f"{TAG}:{kind}:{name}"


def box_of(actor):
    return next((m for m in bpy.data.meshes if m.get(BOX) == actor and not built_on(m)), None)


def built_on(mesh):
    """Whether a box is not known to be just as it was made: it is the author's then, and never made again."""
    holds = held(mesh)
    return holds is None or mesh.get(MADE) != holds


def may_change(ob):
    """Whether an object's box may be replaced or made again. One that is the author's is said, once."""
    if not built_on(ob.data):
        return True
    if ob.name not in SAID:
        print(f"{ob.name}: its box was changed by hand, and stays as it is")
    SAID.add(ob.name)
    return False


def held(mesh):
    """All a mesh holds, in short, by Blender's own lists of what there is in one: a seam, a setting or a layer is in it
    with no word of it here, and so is what a later Blender adds. None when something of it can't be read."""
    try:
        told = [*settings(mesh), [plain(m.name) if m is not None else "" for m in mesh.materials],
                sorted(k for k in mesh.keys() if k not in (BOX, MADE))]
        for part in (mesh.vertices, mesh.edges, mesh.polygons, mesh.loops):
            told.append([settings(e) for e in part])
        for a in sorted(mesh.attributes, key=lambda a: a.name):
            if not a.name.startswith(".select_"):  # (the same)
                told.append((a.name, a.domain, a.data_type, [settings(e) for e in a.data]))
    except Exception as e:
        print(f"{mesh.name}: not read whole: {e}")
        return None
    return hashlib.sha256(repr(told).encode()).hexdigest()


def settings(part):
    """Every setting of a part of a file with its value, and how many there are of what else is in it."""
    told = []
    for p in part.bl_rna.properties:
        # (what nobody can set now is Blender's own reckoning: a normal, the texture space while it is automatic)
        fixed = p.type not in ("COLLECTION", "POINTER") and part.is_property_readonly(p.identifier)
        if fixed or p.identifier in UNSAID:
            continue
        value = getattr(part, p.identifier)
        if p.type == "COLLECTION":
            # (the vertex groups of a point with their weights; the parts of a mesh are told one by one)
            value = [settings(e) for e in value] if p.identifier == "groups" else len(value)
        elif p.type == "POINTER":
            value = value is not None
        told.append((p.identifier, plain(value)))
    return told


def plain(value):
    """A value to compare. A name without the number a copy from another file gets ("Stand-in.001")."""
    if isinstance(value, str):
        return re.sub(r"\.\d+$", "", value)
    if isinstance(value, (set, frozenset)):
        return sorted(value)
    return [plain(v) for v in value] if hasattr(value, "__len__") and not isinstance(value, bytes) else value


def fit(ob):
    """An actor's own box for one that has another's: its `actor` was changed since."""
    actor = actor_of(ob)
    if not actor or ob.type != "MESH" or ob.mode != "OBJECT":
        return
    if ob.data.get(BOX, actor) != actor and may_change(ob):
        ob.data = box_of(actor) or box(actor)


def lines(name, count):
    """`name` in at most `count` lines of about one length, parted at its `_`."""
    parts = name.replace("_", "_ ").split()
    out = [""]
    for p in parts:
        if out[-1] and len(out) < count and len(out[-1]) + len(p) / 2 > len(name) / count:
            out.append("")
        out[-1] += p
    return out


def letters(name, low, high):
    """The name as large as it fits on the box's front, or on its top where it is larger: its corners and faces."""
    size = [h - l for l, h in zip(low, high)]
    curve = bpy.data.curves.new("name", "FONT")
    curve.align_x, curve.align_y, curve.resolution_u = "CENTER", "CENTER", 2
    ob, best = bpy.data.objects.new("name", curve), None
    try:
        for up in (2, 1):
            for count in range(1, 5):
                curve.body = "\n".join(lines(name, count))
                mesh = ob.to_mesh()
                points = [tuple(v.co) for v in mesh.vertices]
                wide, tall = (high - low for low, high in list(zip(*ends(points)))[:2]) if points else (0, 0)
                scale = min(size[0] / wide, size[up] / tall) * 0.9 if wide and tall else 0
                # (the front, unless the top has far more room: a sword that lies)
                if best is None or scale > best[0] * (2 if up != best[1] else 1):
                    middle = [sum(e) / 2 for e in list(zip(*ends(points)))[:2]] if wide else None
                    best = scale, up, middle, points, [tuple(f.vertices) for f in mesh.polygons]
                ob.to_mesh_clear()
    finally:
        font = curve.font
        bpy.data.curves.remove(curve)
        if font and not font.users:
            bpy.data.fonts.remove(font)
    scale, up, middle, points, faces = best
    if not scale:
        return [], []
    # (just off the face, for the two not to be drawn in one another)
    off, out = max(size) * 0.002, []
    for p in points:
        x = (low[0] + high[0]) / 2 + (p[0] - middle[0]) * scale
        y = (low[up] + high[up]) / 2 + (p[1] - middle[1]) * scale
        out.append((x, low[1] - off, y) if up == 2 else (x, y, high[2] + off))
    return out, faces


def paint(name, color):
    m = bpy.data.materials.get(name)
    if m is None:
        m = bpy.data.materials.new(name)
        m.diffuse_color = color
        if m.node_tree is None:
            m.use_nodes = True
        m.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = color
    return m


def box(actor, size=None, mesh=None):
    """The box of an actor's stand-ins (`mesh`: a copy of it), its name on it: a metre of side when the catalog has not
    its model."""
    size = size or catalog()[0].get(actor, {}).get("box") or [-0.5, -0.5, 0, 0.5, 0.5, 1]
    low, high = size[:3], size[3:]
    mesh = mesh or box_of(actor)
    if mesh is None:
        mesh = bpy.data.meshes.new(actor)
        mesh[BOX] = actor
        mesh.materials.append(paint("Stand-in", (0.55, 0.55, 0.6, 1)))
        mesh.materials.append(paint("Stand-in name", (0.02, 0.02, 0.03, 1)))
    name, faces = letters(actor, low, high)
    corners = [[(low, high)[c[k]][k] for k in range(3)] for c in CORNERS]
    mesh.clear_geometry()
    mesh.from_pydata(corners + name, [], FACES + [tuple(8 + v for v in f) for f in faces])
    for i, f in enumerate(mesh.polygons):
        f.material_index = int(i >= len(FACES))
    mesh.update()
    mesh[MADE] = held(mesh) or ""
    return mesh


def add(actor, at):
    """A stand-in for `actor` at `at`, selected, of its model's size when the catalog has it."""
    ob = bpy.data.objects.new(actor, box_of(actor) or box(actor))
    ob["actor"], ob.show_name, ob.location = actor, True, at
    bpy.context.collection.objects.link(ob)
    for o in bpy.context.selected_objects:
        o.select_set(False)
    ob.select_set(True)
    bpy.context.view_layer.objects.active = ob
    if not CATALOG["hidden"]:
        # (its model alone, not those of a whole map again)
        with aside():
            fill([ob], catalog()[0])
    return ob


# ---- the game's models and pictures in their place

def shown():
    return any(MARK in c.keys() for c in bpy.data.collections)


def ends(points):
    return [[f(p[k] for p in points) for k in range(3)] for f in (min, max)]


def load(model, actor):
    """A model of the catalog as a collection of its own. Of one that fails half-way nothing stays: what is not marked
    yet would be saved in the author's file."""
    before = {k: set(getattr(bpy.data, k)) for k in KEPT}
    try:
        return bring(model, actor, before)
    except Exception:
        bpy.data.batch_remove([d for k in KEPT for d in set(getattr(bpy.data, k)) - before[k]])
        raise


def bring(model, actor, before):
    """All of a model marked, with the two corners of the box it is in."""
    bpy.ops.import_scene.gltf(filepath=os.path.join(CATALOG["folder"], model["file"]))
    # (the importer's own collection: the shape it draws a skeleton's bones as, no part of the model)
    own = set(bpy.data.collections) - before["collections"]
    bpy.data.batch_remove([*(o for c in own for o in c.objects), *own])
    group = bpy.data.collections.new(f"{MARK}:{actor}")
    for k in KEPT:
        for d in set(getattr(bpy.data, k)) - before[k]:
            d[MARK], d.is_runtime_data = actor, True
            if MARK not in d.name:
                d.name = f"{MARK}:{d.name}"
            if k == "objects":
                # (its bones would be drawn over the whole scene; the mesh stands as they have it all the same)
                d.hide_viewport = d.type == "ARMATURE"
                for c in list(d.users_collection):
                    c.objects.unlink(d)
                group.objects.link(d)
    group[MARK], group.is_runtime_data = actor, True
    if model.get("box"):
        group["ends"] = model["box"]
    return group


@contextlib.contextmanager
def aside():
    """In object mode, the only one a file is imported in, and the author's selection as it was after."""
    view = bpy.context.view_layer
    # (the list has empty places right after a file was opened)
    chosen, active = {o for o in view.objects if o is not None and o.select_get()}, view.objects.active
    mode = active.mode if active else "OBJECT"
    if mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")
    try:
        yield
    finally:
        for o in view.objects:
            if o is not None:
                o.select_set(o in chosen)
        view.objects.active = active
        if mode != "OBJECT":
            bpy.ops.object.mode_set(mode=mode)


def whole(steps):
    """What a work done in steps gives at its end, done at once."""
    while True:
        try:
            next(steps)
        except StopIteration as end:
            return end.value


def fill(stand_ins, models):
    return whole(filling(stand_ins, models))


def filling(stand_ins, models):
    """The game's models in these stand-ins: how many, and the actors the catalog has none of. A step is a model: which
    one it is, and of how many."""
    top = next((c for c in bpy.context.scene.collection.children if c.get(MARK) == 1), None)
    if top is None:
        top = bpy.data.collections.new(MARK)
        top[MARK], top.is_runtime_data = 1, True
        bpy.context.scene.collection.children.link(top)
    groups = {c[MARK]: c for c in bpy.data.collections if isinstance(c.get(MARK), str)}
    missing, count = set(), 0
    of, loaded = len({actor_of(o) for o in stand_ins} - set(groups)), 0
    for ob in stand_ins:
        actor = actor_of(ob)
        fit(ob)
        if actor not in groups:
            loaded += 1
            yield loaded, of
            groups[actor] = None
            try:
                # (no box: nothing of it is drawn in the game, a fade or a shadow's board)
                known = actor in models and models[actor].get("box", True)
                groups[actor] = load(models[actor], actor) if known else None
            except Exception as e:  # (whatever is wrong with it, it costs itself alone)
                print(f"{actor}: its model does not read: {e}")
        group = groups[actor]
        if group is None or "ends" not in group.keys():
            missing.add(actor)
            continue
        real = bpy.data.objects.new(f"{MARK}:{ob.name}", None)
        real[MARK], real.is_runtime_data = actor, True
        real.instance_type, real.instance_collection = "COLLECTION", group
        real.empty_display_size = 0.01
        real.parent, real.hide_select = ob, True
        top.objects.link(real)
        count += 1
        size = list(group["ends"])
        if ob.type == "MESH":
            # (an actor may have several boxes: one made single-user, or pasted from another file, is a copy)
            if not ob.data.library and ob.data.get(BOX) == actor:
                points = [v.co for v in ob.data.vertices[:8]]
                was = sum(ends(points), []) if points else size
                if any(abs(a - b) > 1e-4 for a, b in zip(was, size)) and may_change(ob):
                    box(actor, size, ob.data)
            cover(ob)
    return count, missing


def cover(ob):
    """A mesh that stands in drawn as its bounds alone, or it is drawn over the model."""
    if DRAWN not in ob.keys():
        ob[DRAWN] = f"{ob.display_type} {int(ob.hide_render)}"
    ob.display_type, ob.hide_render = "BOUNDS", True


def show():
    return whole(showing())


def showing():
    """The game's own models in the stand-ins and its pictures on the materials: how many, and what the catalog has
    not."""
    hide()
    CATALOG["hidden"] = False
    models, textures = catalog()
    if not models and not textures:
        return 0, []
    with aside():
        count, missing = yield from filling([o for o in bpy.context.scene.objects if actor_of(o)], models)
    painted, lacking = pictures(textures)
    return count + painted, sorted(missing | lacking)


def pictures(textures):
    """The game's pictures on the materials that stand for one: how many, and those the catalog has not."""
    count, missing = 0, set()
    for m in bpy.data.materials:
        texture = named(m, "game_texture")
        if texture is None or not m.node_tree:
            continue
        bsdf = next((n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
        if bsdf is None or bsdf.inputs["Base Color"].is_linked:
            continue
        if texture not in textures:
            missing.add(texture)
            continue
        # (never the author's own image of that file: what is shown is not saved)
        image = next((i for i in bpy.data.images if i.get(MARK) == f"texture:{texture}"), None)
        try:
            image = image or bpy.data.images.load(
                os.path.join(CATALOG["folder"], textures[texture]), check_existing=False)
        except RuntimeError:
            missing.add(texture)
            continue
        image.name, image[MARK], image.is_runtime_data = f"{MARK}:{texture}", f"texture:{texture}", True
        node = m.node_tree.nodes.new("ShaderNodeTexImage")
        node.name, node.image = MARK, image
        m.node_tree.links.new(node.outputs["Color"], bsdf.inputs["Base Color"])
        count += 1
    return count, missing


def apart():
    """What the author put in a folder that `show` made, or hung on one of its models, among their own again: it would
    be gone with them."""
    top, all_of = bpy.context.scene.collection, list(bpy.data.collections)
    homes = [top, *(c for c in all_of if MARK not in c.keys())]
    for c in [c for c in all_of if MARK in c.keys()]:
        for kind in ("objects", "children"):
            for d in [d for d in getattr(c, kind) if MARK not in d.keys()]:
                getattr(c, kind).unlink(d)
                if not any(d.name in getattr(h, kind) for h in homes):
                    getattr(top, kind).link(d)
    for ob in [o for o in bpy.data.objects if o.parent and MARK not in o.keys() and not o.library]:
        if MARK in ob.parent.keys():
            where, ob.parent = ob.matrix_world.copy(), ob.parent.parent
            ob.matrix_world = where


def bare():
    """What `show` changed on the author's own as it was: the models and pictures stay, and nothing of theirs shows or
    names one."""
    apart()
    for m in (m for m in bpy.data.materials if not m.library):
        for n in [n for n in (m.node_tree.nodes if m.node_tree else []) if n.name.startswith(MARK)]:
            m.node_tree.nodes.remove(n)
    for ob in bpy.data.objects:
        if DRAWN in ob.keys() and not ob.library:
            # (what the author changed since stays)
            drawn, hidden = ob[DRAWN].split()
            if ob.display_type == "BOUNDS":
                ob.display_type = drawn
            if ob.hide_render:
                ob.hide_render = hidden == "1"
            del ob[DRAWN]


def hide():
    """Everything `show` made taken out. What the author made something of (the game's material on a mesh of theirs)
    stays, and is in no file they save."""
    bare()
    groups = [c for c in bpy.data.collections if MARK in c.keys()]
    bpy.data.batch_remove([*{o for c in groups for o in c.objects if MARK in o.keys()}, *groups])
    for kept in (bpy.data.meshes, bpy.data.armatures, bpy.data.actions, bpy.data.materials, bpy.data.images):
        bpy.data.batch_remove([d for d in kept if MARK in d.keys() and d.users - d.use_fake_user == 0])


def left():
    """What of the game's the author made something of: a part of a model in a collection of theirs, its material on a
    mesh of theirs."""
    marked = {d: k for k in KEPT for d in getattr(bpy.data, k) if MARK in d.keys() or MARK in d.name}
    # (an object by the folder it is in: Blender's list of users has the scene too, which forgets one only later)
    folders = [*bpy.data.collections, *(s.collection for s in bpy.data.scenes)]
    placed = {o for c in folders if c not in marked for o in c.objects}
    parts = [d for d, k in marked.items() if k not in ("objects", "collections")]
    users = bpy.data.user_map(subset=parts)
    return sorted(f"{d.name.removeprefix(MARK + ':')} ({k})" for d, k in marked.items()
                  if d in placed or any(u not in marked for u in users.get(d, ())))


# ---- the saves

SAVED = {"shown": False, "left": []}


@bpy.app.handlers.persistent
def keep_out(*_):
    """All that is marked made runtime data: a copy is not. Blender's autosave calls nothing before it writes, so this
    is called after an undo too (Blender 5.3 keeps it through one; no version promises it)."""
    for k in KEPT:
        for d in getattr(bpy.data, k):
            if (MARK in d.keys() or MARK in d.name) and not d.library and not d.is_runtime_data:
                d.is_runtime_data = True


@bpy.app.handlers.persistent
def before_save(*_):
    """Nothing is taken out, or every model would be read again after it: Blender leaves runtime data out itself."""
    SAVED["shown"] = shown()
    bare()
    keep_out()
    for ob in bpy.data.objects:
        fit(ob)
    for kind, key, all_of in (("actor", "actor", bpy.data.objects), ("texture", "game_texture", bpy.data.materials)):
        for d in (d for d in all_of if not d.library):
            if named(d, key) is not None:
                d[TAG] = tag(kind, d[key])
            elif TAG in d.keys():
                del d[TAG]
    SAVED["left"] = left()
    for name in SAVED["left"]:
        print(f"the game's own, and not saved: {name}. Put one of your own in its place")


@bpy.app.handlers.persistent
def after_save(*_):
    if not SAVED["shown"]:
        return
    for c in bpy.data.collections:
        for real in c.objects if c.get(MARK) == 1 else ():
            if real.parent and real.parent.type == "MESH" and not real.parent.library:
                cover(real.parent)
    pictures(catalog()[1])


@bpy.app.handlers.persistent
def after_load(*_):
    hide()
    CATALOG["hidden"] = False
    SAVED["left"] = left()
    if bpy.app.background or not any(catalog()):
        show()
    elif not any(map(actor_of, bpy.data.objects)) and not any(named(m, "game_texture") for m in bpy.data.materials):
        return  # (a new file: nothing to show, nothing to say)
    elif not bpy.app.timers.is_registered(begin):
        bpy.app.timers.register(begin, persistent=True)


def begin():
    """The models shown one after the other in the window, once the file is open."""
    with bpy.context.temp_override(window=bpy.context.window_manager.windows[0]):
        bpy.ops.longshot.show("INVOKE_DEFAULT")


# ---- the panel

TAKEN = "A new object's model is taken when you save, close Blender and open the file with mod catalog --open again"


def names(_, __, typed):
    """The actors of the catalog with what was typed in their name."""
    return [a for a in catalog()[0] if typed.lower() in a.lower()]


class LONGSHOT_OT_stand_in(bpy.types.Operator):
    bl_idname, bl_label, bl_options = "longshot.stand_in", "Add an object of the game", {"REGISTER", "UNDO"}
    bl_description = "An object of the game at the 3D cursor: in your file, a box of its size with its name"
    actor: bpy.props.StringProperty(name="Actor", search=names, search_options={"SUGGESTION"})

    @classmethod
    def poll(cls, context):
        return context.mode == "OBJECT"

    def invoke(self, context, _):
        return context.window_manager.invoke_props_dialog(self, width=400)

    def execute(self, context):
        if not self.actor.strip():
            self.report({"ERROR"}, "Choose one in the list, or type the whole name of an object of the game")
            return {"CANCELLED"}
        add(self.actor.strip(), context.scene.cursor.location)
        return {"FINISHED"}


class LONGSHOT_OT_show(bpy.types.Operator):
    bl_idname, bl_label = "longshot.show", "Show the game's models"
    bl_description = "Your own game's models and pictures in place of the boxes. They are never saved in your file"

    def execute(self, _):
        if not any(catalog()):
            self.report({"ERROR"}, f"Nothing of your game is taken yet. {TAKEN}")
            return {"CANCELLED"}
        return self.say(*show())

    def say(self, count, missing):
        few = ", ".join(missing[:5]) + (f" and {len(missing) - 5} more" if len(missing) > 5 else "")
        more = f", {len(missing)} not: {few}. {TAKEN}" if missing else ""
        self.report({"WARNING" if missing else "INFO"}, f"{count} shown{more}")
        return {"FINISHED"}

    def invoke(self, context, _):
        """A model after the other, for a large map to say how far it is, and to stop at Esc."""
        if not any(catalog()):
            return self.execute(context)
        self.steps = showing()
        self.timer = context.window_manager.event_timer_add(0.01, window=context.window)
        context.window_manager.modal_handler_add(self)
        return {"RUNNING_MODAL"}

    def modal(self, context, event):
        if event.type == "ESC":
            self.cancel(context)
            hide()
            CATALOG["hidden"] = True
            return {"CANCELLED"}
        if event.type == "TIMER":
            until = time.monotonic() + 0.3
            try:
                while time.monotonic() < until:
                    done, of = next(self.steps)
            except StopIteration as end:
                self.cancel(context)
                return self.say(*end.value)
            except Exception:
                self.cancel(context)
                raise
            context.workspace.status_text_set(f"The game's models: {done} of {of}. Esc: the boxes alone")
        return {"RUNNING_MODAL"}

    def cancel(self, context):
        self.steps.close()
        context.window_manager.event_timer_remove(self.timer)
        context.workspace.status_text_set(None)


class LONGSHOT_OT_hide(bpy.types.Operator):
    bl_idname, bl_label = "longshot.hide", "Hide the game's models"
    bl_description = "The boxes alone, as your file is for somebody without the game"

    def execute(self, _):
        hide()
        CATALOG["hidden"] = True
        return {"FINISHED"}


class LONGSHOT_PT_catalog(bpy.types.Panel):
    bl_idname, bl_label, bl_category = "LONGSHOT_PT_catalog", "The game's objects", "Longshot"
    bl_space_type, bl_region_type = "VIEW_3D", "UI"

    def draw(self, _):
        col = self.layout.column(align=True)
        col.operator("longshot.stand_in", icon="ADD")
        for line in CATALOG["note"]:
            col.label(text=line)
        col.operator("longshot.hide" if shown() else "longshot.show", icon="HIDE_ON" if shown() else "HIDE_OFF")
        if SAVED["left"]:
            col = self.layout.column(align=True)
            col.alert = True
            col.label(text="Not saved, the game's own:", icon="ERROR")
            for name in SAVED["left"][:5]:
                col.label(text=name)
            if len(SAVED["left"]) > 5:
                col.label(text=f"and {len(SAVED['left']) - 5} more")
            col.label(text="Put one of your own in its place")


def start(folder, note=()):
    """The panel, the saves and the files opened from now on, with the catalog in `folder`: shown at once if there. `note`:
    lines for the panel, why the boxes stay boxes."""
    CATALOG["folder"], CATALOG["note"] = folder, note
    for c in (LONGSHOT_OT_stand_in, LONGSHOT_OT_show, LONGSHOT_OT_hide, LONGSHOT_PT_catalog):
        bpy.utils.register_class(c)
    on = bpy.app.handlers
    on.save_pre.append(before_save)
    on.save_post.append(after_save)
    on.save_post_fail.append(after_save)
    on.load_post.append(after_load)
    on.undo_post.append(keep_out)
    on.redo_post.append(keep_out)
    after_load()
