"""The open file's scene as plain data, for Longshot's tools (scene.rs reads it): what there is, and nothing of what it
means. It writes scene.json, and beside it meshes.bin (the numbers of the meshes) and the pictures, and answers with the
JSON's name. The places are Blender's (Z up), the numbers as Blender has them.

Python because Blender's scripts can be nothing else; what can be decided without Blender is in Rust."""

import array
import json
import math
import os
import sys
import traceback

import bpy

ASK = json.load(open(sys.argv[-1], encoding="utf-8"))
HERE = os.path.dirname(ASK["result"])
SHAPED = ("MESH", "CURVE", "SURFACE", "FONT", "META")
HELD = ("objects", "collections", "meshes", "armatures", "actions", "materials", "images")


def plain(v):
    """A property's value as JSON has one: None for what it has none for (a data-block, a number that is not finite)."""
    v = v.to_dict() if hasattr(v, "to_dict") else v.to_list() if hasattr(v, "to_list") else v
    if isinstance(v, dict):
        return {str(k): plain(w) for k, w in v.items()}
    if isinstance(v, (list, tuple)):
        return [plain(w) for w in v]
    if isinstance(v, float):
        return v if math.isfinite(v) else None
    return v if isinstance(v, (str, int, bool)) else None


def props(block):
    """A data-block's custom properties."""
    return {k: plain(block[k]) for k in block.keys() if not isinstance(block[k], bpy.types.ID)}


def rows(matrix):
    return [list(r) for r in matrix]


# ---- materials

def picture(image, number):
    """An image: its file, and a PNG of it beside the JSON (but for a PNG in the folder `keep`, which serves as is)."""
    kept = image.source == "FILE" and not image.packed_file
    path = os.path.realpath(bpy.path.abspath(image.filepath)) if kept else None
    out = {"name": image.name, "path": path, "copy": None, "unread": None}
    keep = os.path.join(os.path.realpath(ASK["keep"]), "")
    if path and path.startswith(keep) and path.lower().endswith(".png") and os.path.isfile(path):
        return out
    copy, name = image.copy(), f"picture-{number}.png"
    try:
        copy.file_format = "PNG"
        copy.save(filepath=os.path.join(HERE, name))
        out["copy"] = name
    except RuntimeError as e:
        out["unread"] = str(e)
    finally:
        bpy.data.images.remove(copy)
    return out


def source(socket, images):
    """What a node's input is given: the node (its type, its image) or None; and what a normal map is given itself."""
    node = socket.links[0].from_node if socket.is_linked else None
    if node is None:
        return None
    image = getattr(node, "image", None)
    if image is not None and image.name_full not in images:
        images[image.name_full] = picture(image, len(images))
    through = source(node.inputs["Color"], images) if node.type == "NORMAL_MAP" else None
    return {"node": node.type, "image": image.name_full if image else None, "through": through}


def material(m, images):
    nodes = m.node_tree.nodes if m.node_tree else []
    bsdf = next((n for n in nodes if n.type == "BSDF_PRINCIPLED"), None)
    inputs = {}
    for name in ("Base Color", "Normal", "Roughness") if bsdf else ():
        value = bsdf.inputs[name].default_value
        inputs[name] = {"value": list(value) if hasattr(value, "__len__") else value,
                        "from": source(bsdf.inputs[name], images)}
    return {"props": props(m), "color": list(m.diffuse_color), "roughness": m.roughness, "principled": inputs or None}


# ---- meshes

def mesh_of(ob, out):
    """An object's mesh as it is seen (its modifiers applied), in its own axes: where its numbers are in meshes.bin."""
    mesh = ob.to_mesh()
    if mesh is None:
        return None
    try:
        mesh.calc_loop_triangles()
        uv = mesh.uv_layers.active
        counts = {"at": out.tell(), "vertices": len(mesh.vertices), "corners": len(mesh.loops),
                  "triangles": len(mesh.loop_triangles), "uv": uv is not None}

        def put(kind, each, values, name):
            a = array.array(kind, bytes(4 * each * len(values)))
            values.foreach_get(name, a)
            if sys.byteorder == "big":
                a.byteswap()
            a.tofile(out)
        put("f", 3, mesh.vertices, "co")
        put("f", 3, mesh.corner_normals, "vector")
        if uv:
            put("f", 2, uv.data, "uv")
        put("i", 3, mesh.loop_triangles, "vertices")
        put("i", 3, mesh.loop_triangles, "loops")
        put("i", 1, mesh.loop_triangles, "material_index")
        return counts
    finally:
        ob.to_mesh_clear()


# ---- what is in the scene

def lamp(data):
    return {"kind": data.type, "energy": data.energy, "exposure": getattr(data, "exposure", 0),
            "color": list(data.color),
            "kelvin": data.temperature if getattr(data, "use_temperature", False) else 0,
            "radius": getattr(data, "shadow_soft_size", None)}


def things(graph, meshes, used, out):
    """What is shown: each object, and each instance of one (of a collection, or scattered by particles or nodes)."""
    found, known = [], {}
    for inst in graph.object_instances:
        ob = inst.object
        original, parent = ob.original, inst.parent.original if inst.is_instance and inst.parent else None
        # (a text or a curve comes a second time, as an instance of its own surface)
        if not (inst.show_self or inst.is_instance) or (parent == original and original.type != "MESH"):
            continue
        matrix = inst.matrix_world.copy()
        at, turn, scale = matrix.decompose()
        shaped, mesh, slots = ob.type in SHAPED, None, []
        if shaped:
            key = (original.as_pointer(), ob.data.as_pointer() if ob.data else 0)
            if key not in known:
                counts = mesh_of(ob, out)
                known[key] = None if counts is None else len(meshes)
                meshes += [counts] if counts else []
            mesh, slots = known[key], [s.material.original if s.material else None for s in ob.material_slots]
            for m in slots:
                if m:
                    used.setdefault(m.name, m)
        found.append({
            "name": original.name, "type": ob.type, "props": props(original),
            "matrix": rows(matrix), "normals": rows(matrix.to_3x3().inverted_safe().transposed()),
            "at": list(at), "turn": rows(turn.to_matrix()), "scale": list(scale),
            "bounds": [list(ob.bound_box[0]), list(ob.bound_box[6])] if shaped else None,
            "size": original.empty_display_size if ob.type == "EMPTY" else None,
            "mesh": mesh, "slots": [m.name if m else None for m in slots],
            "lamp": lamp(ob.data) if ob.type == "LIGHT" else None,
            "instance": None if not inst.is_instance else "particles" if inst.particle_system
                        else "collection" if parent and parent.instance_type == "COLLECTION" else "nodes",
        })
    return found


def scene():
    it, meshes, used, images = bpy.context.scene, [], {}, {}
    with open(os.path.join(HERE, "meshes.bin"), "wb") as out:
        found = things(bpy.context.evaluated_depsgraph_get(), meshes, used, out)
    units = it.unit_settings
    return {
        "scene": {"name": it.name, "props": props(it), "unit": units.scale_length if units.system != "NONE" else None},
        "things": found, "meshes": meshes,
        "materials": {name: material(m, images) for name, m in used.items()}, "images": images,
        "blocks": [{"kind": k, "name": d.name, "keys": list(d.keys())} for k in HELD for d in getattr(bpy.data, k)],
    }


def main():
    said = {"blender": list(bpy.app.version), "version": bpy.app.version_string}
    try:
        with open(os.path.join(HERE, "scene.json"), "w", encoding="utf-8") as f:
            json.dump(scene(), f, allow_nan=False)
        said["scene"] = "scene.json"
    except Exception:  # (a fault of this script's, or a Blender too old for it: all of it, for a report)
        said["fault"] = traceback.format_exc()
    with open(ASK["result"], "w", encoding="utf-8") as f:
        json.dump(said, f)


main()
