"""A description of Longshot's (start.rs) built in Blender: its objects with their meshes, empties and lights, their
materials, their custom properties, and its texts. What they are for, and every size and place, is the description's.

Nothing that is in the file is changed. What is built goes in a collection of its own; when that collection or one of the
objects is there already, nothing is built. A material or a text that is there is the author's, and is used as it is.

`mod blender new` runs this file itself, in an empty scene; another tool imports it and calls `build` in the open file.
Python because Blender's scripts can be nothing else; what can be decided without Blender is in Rust."""

import json
import math
import sys
import traceback

import bpy


def material(said):
    there = bpy.data.materials.get(said["name"])
    if there:
        return there
    m = bpy.data.materials.new(said["name"])
    if m.node_tree is None:
        m.use_nodes = True
    color = [*said["color"], 1.0]
    m.diffuse_color, m.roughness = color, said["roughness"]
    for node in m.node_tree.nodes:
        if node.type == "BSDF_PRINCIPLED":
            node.inputs["Base Color"].default_value = color
            node.inputs["Roughness"].default_value = said["roughness"]
    for key, value in said["props"].items():
        m[key] = value
    return m


def mesh(name, said, materials):
    it = bpy.data.meshes.new(name)
    it.from_pydata(said["points"], [], said["faces"])
    for m in said["materials"]:
        it.materials.append(materials[m])
    it.polygons.foreach_set("material_index", said["slots"])
    it.uv_layers.new(name="UVMap").data.foreach_set("uv", [v for uv in said["uv"] for v in uv])
    it.update()
    return it


def light(name, said):
    it = bpy.data.lights.new(name, said["kind"])
    it.energy, it.color, it.shadow_soft_size = said["watts"], said["color"], said["radius"]
    return it


def thing(said, materials):
    name, data = said["name"], None
    if "mesh" in said:
        data = mesh(name, said["mesh"], materials)
    elif "light" in said:
        data = light(name, said["light"])
    ob = bpy.data.objects.new(name, data)
    if data is None:
        ob.empty_display_type, ob.empty_display_size = said["empty"]["shown"], said["empty"]["size"]
    ob.location, ob.scale = said["at"], said["scale"]
    ob.rotation_euler = [math.radians(v) for v in said["turn"]]
    ob.show_name = said["label"]
    for key, value in said["props"].items():
        ob[key] = value
    return ob


def build(said):
    """`said` built in the open scene: the objects made; or none, and the names it has that are there already. Nothing of
    `bpy.ops` is called, so that a menu, a handler or a timer can."""
    scene, blocks = bpy.context.scene, bpy.data
    there = [o["name"] for o in said["objects"] if o["name"] in blocks.objects]
    if said["collection"] in blocks.collections:
        there.append(said["collection"])
    if there:
        return [], there
    for key, value in said["scene"].items():
        if key not in scene.keys():
            scene[key] = value
    materials = {m["name"]: material(m) for m in said["materials"]}
    whole, parts, made = blocks.collections.new(said["collection"]), {}, []
    scene.collection.children.link(whole)
    for o in said["objects"]:
        name = o["in"]
        if name not in parts:
            parts[name] = blocks.collections.new(name)
            whole.children.link(parts[name])
        made.append(thing(o, materials))
        parts[name].objects.link(made[-1])
    for text in said["texts"]:
        if text["name"] not in blocks.texts:
            blocks.texts.new(text["name"]).write(text["text"])
    return made, []


def forget_folders():
    """No folder of this PC's in the file: a File Browser of the window's layout notes the last one it showed.
    (The field is saved at its whole length: filled first, or the end of the old path stays behind an empty one.)"""
    for screen in bpy.data.screens:
        for space in (s for area in screen.areas for s in area.spaces if s.type == "FILE_BROWSER"):
            if space.params is not None:
                space.params.directory = b"-" * space.params.bl_rna.properties["directory"].length_max
                space.params.directory = b""


def main():
    with open(sys.argv[-1], encoding="utf-8") as f:
        ask = json.load(f)
    said = {"blender": list(bpy.app.version), "version": bpy.app.version_string}
    try:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        build(ask["start"])
        forget_folders()
        bpy.ops.wm.save_as_mainfile(filepath=ask["save"], check_existing=False)
    except Exception:  # (a fault of this script's, or a Blender too old for it: all of it, for a report)
        said["fault"] = traceback.format_exc()
    with open(ask["result"], "w", encoding="utf-8") as f:
        json.dump(said, f)


if __name__ == "__main__":
    main()
