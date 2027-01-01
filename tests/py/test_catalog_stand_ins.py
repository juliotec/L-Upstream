# The stand-ins' script for Blender (game/crates/modtool/src/cmd/blender/stand_ins.py), with a stand-in for Blender:
# what it leaves of the author's file, and what it keeps out of it. Which file is whose is catalog/shown.rs's, tested
# there.
from tests.py.support import ROOT, load
import contextlib
import json
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock


def script():
    """The script, with just enough of Blender's module for it to load."""
    bpy = types.ModuleType("bpy")
    bpy.app = types.SimpleNamespace(handlers=types.SimpleNamespace(persistent=lambda f: f))
    bpy.types = types.SimpleNamespace(Operator=object, Panel=object)
    bpy.props = types.SimpleNamespace(StringProperty=lambda **_: None)
    with mock.patch.dict(sys.modules, {"bpy": bpy}):
        return load(ROOT / "game/crates/modtool/src/cmd/blender/stand_ins.py", "stand_ins")


class Block(dict):
    """A block of a Blender file: its custom properties are its keys, the rest are attributes."""
    library = parent = None
    is_runtime_data = False
    children = ()

    def __init__(self, keys=(), **attributes):
        super().__init__(keys)
        self.__dict__.update(attributes)

    __hash__ = object.__hash__
    __eq__ = object.__eq__


class Linked(Block):
    """One of another file, linked: Blender refuses every write to it."""

    def __init__(self, keys=(), **attributes):
        super().__init__(keys, **attributes)
        self.__dict__["library"] = "other.blend"

    def refuse(self, *_):
        raise AttributeError("writing to a linked block is not allowed")

    __setattr__ = __setitem__ = __delitem__ = refuse


class Blocks(list):
    def new(self, name, *_):
        self.append(Block(name=name, objects=Blocks(), children=Blocks()))
        return self[-1]

    def __contains__(self, name):
        return any(b is name or b.name == name for b in self)

    link, unlink = list.append, list.remove


class StandIns(unittest.TestCase):
    def setUp(self):
        self.script = script()
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.script.CATALOG["folder"] = folder.name

    def write(self, name, text=""):
        path = self.folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def box(self, keys=(), corners=None, material="Stand-in", more=(), groups=(), **settings):
        """A box's mesh, as the script makes one or with something else about it: it lists what there is in it, as
        Blender does."""
        def part(**has):
            kinds = {"groups": "COLLECTION", "vertices": "COLLECTION", "shape_keys": "POINTER"}
            part = Block(**{"name": "", **has})
            part.__dict__["bl_rna"] = types.SimpleNamespace(properties=[types.SimpleNamespace(
                identifier=k, type=kinds.get(k, "FLOAT")) for k in has])
            part.__dict__["is_property_readonly"] = lambda k: k == "normal"
            return part
        corners = self.script.CORNERS if corners is None else corners
        layers = [Block(name=n, domain="EDGE", data_type="BOOLEAN", data=[part(value=True)])
                  for n in ("position", *more)]
        mesh = part(**{"name": "Pot", "mirrored": False, "shape_keys": None, "normal": len(more), **settings})
        mesh.__dict__.update(
            vertices=[part(co=c, groups=[part(weight=g) for g in groups], select=False) for c in corners],
            edges=[], loops=[], polygons=[part(corners=f) for f in self.script.FACES],
            materials=[Block(name=material)], attributes=layers)
        mesh.update({self.script.BOX: "Pot", **dict(keys)})
        return mesh

    def made(self, actor="Pot", **other):
        """The same, known to be as it was made."""
        box = self.box({self.script.BOX: actor}, **other)
        box[self.script.MADE] = self.script.held(box)
        return box

    def test_one_window_has_the_game_s_objects_and_a_map_s_settings_in_one_tab(self):
        shown = []
        bpy = types.ModuleType("bpy")
        events = ("save_pre", "save_post", "save_post_fail", "load_post", "undo_post", "redo_post")
        bpy.app = types.SimpleNamespace(handlers=types.SimpleNamespace(persistent=lambda f: f, **{e: [] for e in events}))
        bpy.types = types.SimpleNamespace(Operator=object, Panel=object, Scene=type("Scene", (), {}))
        bpy.props = types.SimpleNamespace(StringProperty=lambda **_: None, EnumProperty=lambda **p: p["name"])
        bpy.utils = types.SimpleNamespace(register_class=shown.append)
        with mock.patch.dict(sys.modules, {"bpy": bpy}), mock.patch.object(sys, "path", list(sys.path)):
            window = load(ROOT / "game/crates/modtool/src/cmd/blender/open.py", "window")
            sys.modules.pop("settings"), sys.modules.pop("stand_ins")
        sky = {"key": "sky", "shown": "Sky", "about": "", "values": [], "maps": True}
        with mock.patch.object(window.stand_ins, "after_load") as opened:
            window.start({"catalog": "there", "note": ["no game"],
                          "map": {"bases": [], "settings": [sky], "says": {}, "maps": ["Market"], "unknown": ""}})
        panels = [c for c in shown if hasattr(c, "bl_category")]
        self.assertEqual([(c.bl_label, c.bl_category) for c in panels], [("The game's objects", "Longshot"), ("Map", "Longshot")])
        self.assertEqual((bpy.types.Scene.longshot_sky, opened.call_count), ("Sky", 1))
        self.assertEqual((window.stand_ins.CATALOG["folder"], window.stand_ins.CATALOG["note"]), ("there", ["no game"]))
        self.assertTrue(all(getattr(bpy.app.handlers, e) for e in events), "the saves are watched")

    def test_what_the_catalog_says_is_read_again_only_when_it_changed(self):
        self.assertEqual(self.script.catalog(), ({}, {}), "no catalog")
        pot = {"file": "game/models/Pot.glb", "box": None}
        self.write("blender.json", json.dumps({"actors": {"Pot": pot}, "textures": {"Wood_Alb": "w.png"}}))
        with mock.patch.object(self.script.json, "load", wraps=json.load) as read:
            for typed in ("P", "Po", "pot"):
                self.assertEqual(self.script.names(None, None, typed), ["Pot"])
            self.assertEqual((self.script.catalog(), read.call_count), (({"Pot": pot}, {"Wood_Alb": "w.png"}), 1))
            self.write("blender.json", json.dumps({"actors": {}, "textures": {}}))
            self.assertEqual(self.script.names(None, None, "P"), [])
        for torn in ("{", "[]", "{}"):
            self.write("blender.json", torn)
            self.assertEqual(self.script.catalog(), ({}, {}), torn)

    def file(self, users=types.MappingProxyType({}), **blocks):
        """A Blender file of these blocks, and none of the rest. `users`: what uses a block, by its name."""
        kinds = {k: Blocks(blocks.get(k, ())) for k in self.script.KEPT}

        def batch_remove(gone):
            gone = list(gone)
            for all_of in kinds.values():
                all_of[:] = [d for d in all_of if not any(d is g for g in gone)]
        own = Blocks(o for o in kinds["objects"] if self.script.MARK not in o)
        scene = types.SimpleNamespace(collection=Block(children=Blocks(), objects=own), objects=kinds["objects"])
        self.script.bpy.data = types.SimpleNamespace(
            batch_remove=batch_remove, scenes=[scene],
            user_map=lambda subset: {d: set(users.get(d.name, ())) for d in subset}, **kinds)
        self.script.bpy.context = types.SimpleNamespace(scene=scene)
        return self.script.bpy.data

    def test_a_model_that_fails_half_way_leaves_nothing_in_the_file(self):
        mine = Block(name="Mine", type="MESH")
        stand_in = Block({"actor": "Pot"}, name="Pot", type="EMPTY")
        data = self.file(objects=[mine, stand_in], materials=[Block(name="Mine")])

        def gltf(filepath):
            for k in ("objects", "meshes", "materials", "images", "collections", "armatures", "actions"):
                getattr(data, k).append(Block(name=f"{k} of {filepath}"))
            raise RuntimeError("its second mesh does not read")
        self.script.bpy.ops = types.SimpleNamespace(import_scene=types.SimpleNamespace(gltf=gltf))
        with mock.patch("builtins.print"):
            self.assertEqual(self.script.fill([stand_in], {"Pot": {"file": "Pot.glb"}}), (0, {"Pot"}))
        names = [d.name for k in self.script.KEPT for d in getattr(data, k)]
        self.assertEqual(names, ["Mine", "Pot", self.script.MARK, "Mine"], "the author's, and our own empty folder")

    def test_the_author_s_selection_is_as_it_was_also_in_a_file_just_opened(self):
        chosen = []
        one, two = (Block(name=n, mode="OBJECT", select_get=lambda n=n: n == "One",
                          select_set=lambda on, n=n: chosen.append((n, on))) for n in ("One", "Two"))

        class Objects(list):
            active = one
        objects = Objects([None, one, two])
        self.script.bpy.context = types.SimpleNamespace(view_layer=types.SimpleNamespace(objects=objects))
        with self.script.aside():
            objects.active = two
        self.assertEqual((chosen, objects.active), ([("One", True), ("Two", False)], one))

    def test_the_bones_of_a_model_are_not_drawn(self):
        data = self.file()
        bones = Block(name="Pot", type="ARMATURE", users_collection=[])
        mesh = Block(name="Pot", type="MESH", users_collection=[])

        def gltf(filepath):
            data.objects += [bones, mesh]
        self.script.bpy.ops = types.SimpleNamespace(import_scene=types.SimpleNamespace(gltf=gltf))
        group = self.script.load({"file": "Pot.glb", "box": [0, 0, 0, 1, 1, 1]}, "Pot")
        self.assertCountEqual(group.objects, [bones, mesh], "the mesh follows them")
        self.assertEqual([bones.hide_viewport, mesh.hide_viewport], [True, False])

    def test_a_model_nothing_of_which_is_drawn_leaves_its_box(self):
        fade = Block({"actor": "Fade"}, name="Fade", type="MESH", display_type="TEXTURED", hide_render=False,
                     mode="OBJECT", data=Block())
        self.file(objects=[fade], collections=[Block({self.script.MARK: "Fade"}, name="Fade", objects=[])])
        self.assertEqual(self.script.fill([fade], {}), (0, {"Fade"}))
        self.script.bpy.data.collections.clear()
        with mock.patch.object(self.script, "load", side_effect=AssertionError("nothing to read")):
            self.assertEqual(self.script.fill([fade], {"Fade": {"file": "Fade.glb", "box": None}}), (0, {"Fade"}))
        self.assertEqual(fade.display_type, "TEXTURED")

    def test_what_is_linked_from_another_file_is_passed_over(self):
        linked = Linked({"actor": "Pot"}, name="Theirs", type="EMPTY")
        paint = Linked({"game_texture": "Wood_Alb"}, name="Theirs", node_tree=types.SimpleNamespace(nodes=[]))
        mine = Block({"actor": "Pot"}, name="Mine", type="EMPTY")
        self.file(objects=[linked, mine], materials=[paint])
        self.assertEqual([self.script.actor_of(o) for o in (linked, mine)], [None, "Pot"])
        self.script.hide()
        self.script.before_save()
        self.assertEqual(mine[self.script.TAG], "longshot_stand_in:actor:Pot")
        self.assertNotIn(self.script.TAG, linked)

    def test_what_the_author_made_of_the_game_s_is_not_saved_and_the_panel_says_so(self):
        theirs = Block({self.script.MARK: "Pot"}, name="Clay", node_tree=None, users=1, use_fake_user=False)
        self.file(users={"Clay": [Block(name="A mesh of the author's")]}, materials=[theirs])
        # (two parts of a model: one they put in their own scene, one that is in its model's folder alone)
        lid, pot = (Block({self.script.MARK: "Pot"}, name=n, users=1) for n in ("Lid", "Pot"))
        self.script.bpy.data.objects += [lid, pot]
        self.script.bpy.data.scenes[0].collection.objects.link(lid)
        with mock.patch("builtins.print") as said:
            self.script.before_save()
        self.assertTrue(theirs.is_runtime_data, "Blender writes it in no file")
        self.assertEqual(self.script.SAVED["left"], ["Clay (materials)", "Lid (objects)"])
        self.assertIn("Clay (materials)", said.call_args_list[0].args[0])

    def shown(self):
        """A box with its model shown, a material with its picture, and what was made for both."""
        mark = self.script.MARK
        stand_in = Block({"actor": "Pot"}, name="Pot", type="MESH", display_type="TEXTURED", hide_render=False,
                         mode="OBJECT", data=Block(vertices=[types.SimpleNamespace(co=c) for c in self.script.CORNERS]))
        color = types.SimpleNamespace(is_linked=False)
        nodes = Blocks([types.SimpleNamespace(name="Shader", type="BSDF_PRINCIPLED", inputs={"Base Color": color})])
        nodes.new = lambda _: nodes.append(types.SimpleNamespace(type="TEX", outputs={"Color": 0})) or nodes[-1]
        tree = types.SimpleNamespace(nodes=nodes, links=types.SimpleNamespace(new=lambda *_: None))
        wood = Block({"game_texture": "Wood_Alb"}, name="Wood", node_tree=tree)
        part = Block({mark: "Pot"}, name=f"{mark}:part", type="MESH")
        group = Block({mark: "Pot", "ends": [0, 0, 0, 2, 2, 2]}, name=f"{mark}:Pot", objects=Blocks([part]))
        data = self.file(objects=[stand_in, part], collections=[group], materials=[wood])
        # (Blender's own list: one of all the objects of the file, and one of each folder's)
        data.objects.new = lambda name, _: data.objects.append(Block(name=name)) or data.objects[-1]
        # (Blender's own: with `check_existing`, the image of that file there is, whoever's it is)
        data.images = Blocks([Block(name="Mine", filepath=str(self.folder / "textures/Wood_Alb.png"))])
        data.images.load = lambda path, check_existing: next(
            (i for i in data.images if check_existing and i.filepath == path),
            None) or data.images.append(Block(name=path, filepath=path)) or data.images[-1]
        self.write("textures/Wood_Alb.png")
        self.write("blender.json", json.dumps({"actors": {}, "textures": {"Wood_Alb": "textures/Wood_Alb.png"}}))
        with mock.patch.object(self.script, "box"):
            self.assertEqual(self.script.fill([stand_in], {}), (1, set()))
        self.assertEqual(self.script.pictures(self.script.catalog()[1]), (1, set()))
        return data, stand_in, nodes

    def test_a_save_reads_no_model_again_and_writes_nothing_of_the_game_s(self):
        data, stand_in, nodes = self.shown()
        data.objects.append(Block({self.script.MARK: "Pot"}, name="a copy"))
        before = [d for k in self.script.KEPT for d in getattr(data, k)]
        with mock.patch.object(self.script, "load", side_effect=AssertionError("read again")):
            self.script.before_save()
            self.assertEqual((stand_in.display_type, stand_in.hide_render), ("TEXTURED", False), "as they made it")
            self.assertEqual([n.name for n in nodes], ["Shader"])
            self.assertEqual([d.name for d in before if not d.is_runtime_data], ["Pot", "Wood", "Mine"],
                             "all a file holds, their own image of the same picture with it")
            self.assertEqual([d for k in self.script.KEPT for d in getattr(data, k)], before, "nothing taken out")
            self.script.after_save()
        self.assertEqual((stand_in.display_type, stand_in.hide_render), ("BOUNDS", True))
        self.assertEqual([n.name for n in nodes], ["Shader", self.script.MARK])

    def test_a_box_whose_actor_changed_is_the_other_actor_s(self):
        boxes = {a: self.made(a) for a in ("Pot", "Crab")}
        mine = Block(name="Mine")
        objects = [Block({"actor": a}, name="Pot", type="MESH", mode=mode, data=mesh) for a, mode, mesh in (
            ("Crab", "OBJECT", boxes["Pot"]), ("Pot", "OBJECT", boxes["Pot"]), ("Crab", "EDIT", boxes["Pot"]),
            ("Crab", "OBJECT", mine), ("Gull", "OBJECT", boxes["Pot"]))]
        was = Block({self.script.TAG: self.script.tag("actor", "Pot")}, name="Pot", type="MESH", data=boxes["Pot"])
        self.file(objects=[*objects, was], meshes=[*boxes.values(), mine])
        gull = Block({self.script.BOX: "Gull"}, name="Gull")
        with mock.patch.object(self.script, "box", return_value=gull) as box:
            self.script.before_save()
        self.assertEqual([o.data for o in objects], [boxes["Crab"], boxes["Pot"], boxes["Pot"], mine, gull],
                         "another's box alone, the one still used as it was, none while it is edited")
        box.assert_called_once_with("Gull")
        self.assertEqual([o[self.script.TAG] for o in objects],
                         [self.script.tag("actor", o["actor"]) for o in objects])
        self.assertNotIn(self.script.TAG, was, "one that stands for nothing now")
        self.assertFalse(any(self.script.TAG in m for m in boxes.values()), "the box itself asks for no model")

    def test_a_box_the_author_changed_is_theirs_and_never_made_again(self):
        box, made = self.box, {self.script.MADE: self.script.held(self.box())}
        as_made, pasted = box(made, more=[".select_vert"]), box(made, material="Stand-in.001", name="Pot.002")
        # (one corner moved inwards: the box's ends are what they were)
        inwards = [(0.5, 0.5, 0.5), *self.script.CORNERS[1:]]
        theirs = [box(made, inwards), box(made, [*self.script.CORNERS, (0.5, 0.5, 0.5)]), box(made, mirrored=True),
                  box(made, material="Wood"), box(made, more=[".uv_seam"]), box(made, name="Mine"),
                  box(made, shape_keys="some"), box(made, groups=[0.5]), box({**made, "note": "mine"}), box(made, []),
                  box(), box(made)]
        del theirs[-1].polygons[0].corners  # (what can't be read is not known to be ours)
        with mock.patch("builtins.print"):
            self.assertEqual([self.script.built_on(m) for m in (as_made, pasted, *theirs)],
                             [False, False, *[True] * len(theirs)])
        stand_ins = [Block({"actor": "Pot"}, name="Pot", type="MESH", mode="OBJECT", data=m, display_type="TEXTURED",
                           hide_render=False) for m in (*theirs, as_made)]
        self.file(objects=stand_ins, meshes=[*theirs, as_made], collections=Blocks(
            [Block({self.script.MARK: "Pot", "ends": [0, 0, 0, 2, 2, 2]}, name="Pot", objects=[])]))
        self.script.bpy.context = types.SimpleNamespace(
            scene=types.SimpleNamespace(collection=types.SimpleNamespace(children=Blocks())))
        with mock.patch.object(self.script, "box") as box, mock.patch("builtins.print") as said:
            self.script.fill(stand_ins, {})
            self.assertEqual(sum("by hand" in c.args[0] for c in said.call_args_list), 1, "said once for each name")
            self.assertEqual([c.args[2] for c in box.call_args_list], [as_made], "the model's size is another now")
            self.assertIs(self.script.box_of("Pot"), as_made, "the next one added has a box as it was made")
            for ob in stand_ins:
                ob["actor"] = "Crab"
                self.script.fit(ob)
        self.assertEqual([o.data for o in stand_ins], [*theirs, box.return_value])

    def test_what_the_author_put_among_what_is_shown_is_theirs_still(self):
        mark, home = self.script.MARK, Blocks([Block(name="Both")])
        mine, both, real = Block(name="Mine"), home[0], Block({mark: "Pot"}, name="Real")
        real.__dict__["parent"] = stand_in = Block({"actor": "Pot"}, name="Pot", type="EMPTY")
        hung = Block(name="Hung", matrix_world=types.SimpleNamespace(copy=lambda: "where it is"))
        hung.__dict__["parent"] = real
        folder = Block(name="Folder", objects=Blocks())
        top = Block({mark: 1}, name=mark, objects=Blocks([mine, both, real]), children=Blocks([folder]))
        data = self.file(objects=[stand_in, hung], collections=[top, Block(name="Home", objects=home)])
        data.objects += [mine, both, real]
        self.script.before_save()
        scene = data.scenes[0].collection
        self.assertEqual((list(top.objects), list(top.children), list(scene.children)), ([real], [], [folder]))
        self.assertEqual([o.name for o in scene.objects], ["Pot", "Hung", "Mine"], "one that has a folder stays there")
        self.assertEqual((hung.parent, hung.matrix_world), (stand_in, "where it is"))

    def test_what_an_undo_brings_back_is_kept_out_of_an_autosave_too(self):
        on = types.SimpleNamespace(**{k: [] for k in (
            "save_pre", "save_post", "save_post_fail", "load_post", "undo_post", "redo_post")})
        self.script.bpy.app = types.SimpleNamespace(handlers=on, background=True)
        self.script.bpy.utils = types.SimpleNamespace(register_class=lambda _: None)
        mine, pot = Block(name="Mine"), Block({self.script.MARK: "Pot"}, name="Pot")
        data = self.file()
        self.script.start(str(self.folder))
        data.meshes += [mine, pot]
        for after in (on.undo_post, on.redo_post):
            pot.is_runtime_data = False
            for handler in after:
                handler(None, None)
            self.assertEqual([mine.is_runtime_data, pot.is_runtime_data], [False, True])

    def test_the_first_object_of_a_file_shows_its_model_unless_the_author_hid_them(self):
        box, context = Block(name="Pot"), types.SimpleNamespace(
            collection=Block(objects=Blocks()), selected_objects=[],
            view_layer=types.SimpleNamespace(objects=types.SimpleNamespace(active=None)))
        data = self.file()
        data.objects.new = lambda name, mesh: Block(name=name, data=mesh, select_set=lambda _: None)
        self.script.bpy.context = context
        with mock.patch.multiple(self.script, box=lambda _: box, aside=contextlib.nullcontext, fill=mock.DEFAULT,
                                 hide=mock.DEFAULT, catalog=lambda: ({"Pot": "its model"}, {})) as done:
            self.assertFalse(self.script.shown(), "nothing is, in a new file")
            pot = self.script.add("Pot", (1, 2, 3))
            done["fill"].assert_called_once_with([pot], {"Pot": "its model"})
            self.script.LONGSHOT_OT_hide.execute(None, None)
            self.script.add("Pot", (1, 2, 3))
            self.assertEqual(done["fill"].call_count, 1, "the boxes alone were asked for")

    def test_the_models_come_one_by_one_and_can_be_stopped(self):
        stand_ins = [Block({"actor": a}, name=a, type="EMPTY") for a in ("Pot", "Crab", "Pot", "Gull")]
        self.file(objects=stand_ins)
        with mock.patch.object(self.script, "load", side_effect=OSError) as load, mock.patch("builtins.print"):
            steps = self.script.filling(stand_ins, {a: {"file": f"{a}.glb"} for a in ("Pot", "Crab", "Gull")})
            self.assertEqual([next(steps), next(steps)], [(1, 3), (2, 3)])
            steps.close()
            self.assertEqual(load.call_count, 1, "none after it was stopped")

    def test_a_name_is_parted_at_its_underscores_and_loses_nothing(self):
        for count in range(1, 5):
            for name in ("Obj_Fake_Signboard_A_01", "Pot", "Npc_Fake"):
                parted = self.script.lines(name, count)
                self.assertLessEqual(len(parted), count)
                self.assertEqual("".join(parted), name)
                self.assertTrue(all(p.endswith("_") for p in parted[:-1]), parted)

    def test_a_stand_in_says_what_it_stands_for_as_the_catalog_reads_it(self):
        self.assertEqual(self.script.tag("actor", "Obj_Fake_Pot"), "longshot_stand_in:actor:Obj_Fake_Pot")

    def test_whatever_stands_in_is_not_drawn_over_the_model_and_is_as_it_was_after(self):
        # (the box, a copy of it, and a mesh of the author's own that they hid from the render)
        meshes = [self.made(), self.made(), Block()]
        stand_ins = [Block({"actor": "Pot"}, name="Pot", type="MESH", mode="OBJECT", data=m, display_type=t,
                           hide_render=h)
                     for m, t, h in zip(meshes, ("TEXTURED", "TEXTURED", "WIRE"), (False, False, True))]
        group = Block({self.script.MARK: "Pot", "ends": [0, 0, 0, 2, 2, 2]}, name="Pot", objects=[])
        bpy = self.script.bpy
        bpy.data = types.SimpleNamespace(
            meshes=meshes, objects=Blocks(stand_ins), collections=Blocks([group]), materials=[], armatures=[],
            actions=[], images=[], batch_remove=lambda blocks: None)
        bpy.context = types.SimpleNamespace(
            scene=types.SimpleNamespace(collection=types.SimpleNamespace(children=Blocks())))
        with mock.patch.object(self.script, "box") as box:
            self.assertEqual(self.script.fill(stand_ins, {}), (3, set()))
            self.script.fill(stand_ins, {})
        self.assertEqual([c.args[2] for c in box.call_args_list], meshes[:2] * 2, "each box of its size")
        self.assertEqual([(o.display_type, o.hide_render) for o in stand_ins], [("BOUNDS", True)] * 3)
        stand_ins[1].display_type = "SOLID"
        self.script.hide()
        self.assertEqual([(o.display_type, o.hide_render) for o in stand_ins],
                         [("TEXTURED", False), ("SOLID", False), ("WIRE", True)], "what they chose meanwhile stays")
        self.assertTrue(all(list(o) == ["actor"] for o in stand_ins), "nothing left on them")


if __name__ == "__main__":
    unittest.main()
