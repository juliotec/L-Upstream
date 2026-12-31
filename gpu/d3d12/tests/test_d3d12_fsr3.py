"""AMD FSR 3.1 on the Direct3D 12 back end (gpu/d3d12/d3d_fsr3.cpp, docs/d3d12.md section 9): its passes take AMD's shaders, in
SPIR-V, with their views in register order, which the translator gives each class of descriptor by its binding. A view out of
place is a wrong picture and no error. Checked against the SPIR-V in gpu/vk/shaders, no compiler and no GPU:

  - each pass's constant buffers, textures and images as many as d3d_fsr3.cpp asks for, and its two samplers kept;
  - the textures, then the images, then the constant buffers in the order of their bindings, as the pass gives them;
  - each image's format what the shader declares (an image of another format is stored wrong);
  - the order of the passes and what each is given, Vulkan's (gpu/vk/vk_fsr3.cpp).

    python -I -B gpu/d3d12/tests/test_d3d12_fsr3.py
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[3]
SOURCE = ROOT / "gpu" / "d3d12" / "d3d_fsr3.cpp"
VULKAN = ROOT / "gpu" / "vk" / "vk_fsr3.cpp"
SHADERS = ROOT / "gpu" / "vk" / "shaders"

# SPIR-V's ImageFormat values the passes declare (0: none, any format)
FORMATS = {1: "R32G32B32A32_FLOAT", 2: "R16G16B16A16_FLOAT", 3: "R32_FLOAT", 4: "R8G8B8A8_UNORM", 7: "R16G16_FLOAT",
           9: "R16_FLOAT", 15: "R8_UNORM", 33: "R32_UINT"}
# our names for Vulkan's (the pairs by their index)
NAMES = {"farthest_depth_mip1": "farthest_mip1", "dilated_motion_vectors": "dilated_motion", "previous_nearest_depth": "nearest_depth",
         "dilated_reactive_masks": "dilated_masks", "lanczos_lut": "lut", "default_reactive": "no_reactive",
         "internal_upscaled": "upscaled"}


def descriptors(header):
    """{binding: (kind, image format)} of a compiled shader's header: kind T texture, I image, U constant buffer, S sampler"""
    text = re.sub(r"//[^\n]*", "", header.read_text(encoding="utf-8"))
    words = [int(w, 0) for w in re.findall(r"0x[0-9a-fA-F]+|\b\d+", text[text.index("{"):])]
    words = words[words.index(0x07230203):]
    types, variables, bindings = {}, {}, {}
    i = 5
    while i < len(words) and words[i] >> 16:
        n, op = words[i] >> 16, words[i] & 0xFFFF
        a = words[i + 1:i + n]
        if op == 71 and a[1] == 33:
            bindings[a[0]] = a[2]
        elif op == 59:
            variables[a[1]] = (a[0], a[2])
        elif op == 32:
            types[a[0]] = a[2]
        elif op == 25:
            types[a[0]] = ("I" if a[6] == 2 else "T", a[7])
        elif op == 26:
            types[a[0]] = ("S", 0)
        i += n
    out = {}
    for variable, binding in bindings.items():
        pointer, storage = variables[variable]
        out[binding] = ("U", 0) if storage == 2 else types[types[pointer]]
    return out


def split(args):
    """A braced list's items at its own level"""
    items, depth, item = [], 0, ""
    for c in args:
        if c == "," and not depth:
            items.append(item.strip())
            item = ""
            continue
        depth += c in "{(["
        depth -= c in "})]"
        item += c
    return items + [item.strip()]


def ours(source):
    """[(pass, textures, images, constants)] of each run(...) in fsr3_execute"""
    body = source[source.index("bool fsr3_execute("):]
    found = []
    for m in re.finditer(r"run\(s\.p\.(\w+),", body):
        at, depth, lists, start = m.end(), 0, [], 0
        while len(lists) < 3:
            if body[at] == "{":
                depth += 1
                if depth == 1:
                    start = at + 1
            elif body[at] == "}":
                depth -= 1
                if not depth:
                    lists.append(split(re.sub(r"\s+", " ", body[start:at])))
            at += 1
        found.append((m.group(1), *lists))
    return found


def plain(item):
    """An item's image, without what says how it is bound"""
    item = re.sub(r"^\{(.*), \d\}$", r"\1", item)
    item = re.sub(r"^(?:Out)\{(.*), DXGI_\w+\}$", r"\1", item)
    return {"luma": "luma[p]", "f.output": "output"}.get(item, item.replace("s.", ""))


def vulkans(source):
    """Each run(...)'s list in vk_fsr3.cpp, in our names (which variant of a pass it runs is chosen in the call: each takes the same)"""
    body = source[source.index("bool upscale(VkCommandBuffer cmd, const Inputs& in) {"):]
    found = []
    for m in re.finditer(r"\brun\(([\w.!&?: ]+),\s*\{", body):
        at, depth = m.end(), 1
        while depth:
            depth += body[at] == "{"
            depth -= body[at] == "}"
            at += 1
        items = []
        for item in split(re.sub(r"\s+", " ", body[m.end():at - 1])):
            item = re.sub(r"^in\.\w+ \? Resource\{[\w.]+\} : ", "", item)
            item = re.sub(r"^tex\(g\.(.*)\)$", r"\1", item)
            item = re.sub(r"^mip\(\d\)$", "spd_mips", item)
            item = {"current_luma": "luma[p]", "exposure": "frame_info", "cb_fsr": "cb", "cb_spd": "cs"}.get(item, item)
            name = re.match(r"\w+", item).group(0)
            items.append(NAMES.get(name, name) + item[len(name):])
        found.append(items)
    return found


def main():
    source = SOURCE.read_text(encoding="utf-8")
    problems = []
    formats = dict(re.findall(r"make\(s, s\.(\w+)(?:\[i\])?, DXGI_FORMAT_(\w+),", source))
    formats["output"] = "R16G16B16A16_FLOAT"
    passes = {m[0]: (m[1], *map(int, m[2:])) for m in
              re.findall(r"PASS\(s\.p\.(\w+), \"\w+\", (\w+), (\d+), (\d+), (\d+)\);", source)}
    runs = ours(source)
    if len(passes) != 7 or len(runs) != 7:
        problems.append("%d passes made and %d recorded, not 7" % (len(passes), len(runs)))
    for name, textures, images, constants in runs:
        spv, *asked = passes[name]
        got = descriptors(SHADERS / (spv.lower().replace("_spv", "_spv.h")))
        order = {kind: [b for b in sorted(got) if got[b][0] == kind] for kind in "TIUS"}
        given = [len(textures), len(images), len(constants)]
        if asked != given or given != [len(order[k]) for k in "TIU"]:
            problems.append("%s: asks for %s, gives %s, the shader has %s" % (name, asked, given, [len(order[k]) for k in "TIU"]))
            continue
        if order["S"] != [1000, 1001]:
            problems.append("%s: its samplers are %s, not the two at 1000 and 1001" % (name, order["S"]))
        if order["T"] + order["I"] + order["U"] != list(range(sum(given))):
            problems.append("%s: its textures, images and constants are not bound in that order" % name)
        for item, binding in zip(images, order["I"]):
            image = re.match(r"\w+", plain(item)).group(0)
            declared = FORMATS.get(got[binding][1])
            if got[binding][1] and formats[image] != declared:
                problems.append("%s: %s is %s, the shader stores %s" % (name, image, formats[image], declared))
    theirs = vulkans(VULKAN.read_text(encoding="utf-8"))
    mine = [[plain(i) for i in textures + images + constants] for _, textures, images, constants in runs]
    if len(theirs) != len(mine):
        problems.append("Vulkan records %d passes, this back end %d" % (len(theirs), len(mine)))
    for (name, *_), a, b in zip(runs, mine, theirs):
        if a != b:
            problems.append("%s: given %s\n  where Vulkan gives %s" % (name, a, b))
    for p in problems:
        print("FAIL: " + p)
    if not problems:
        print("ok: FSR 3.1's seven passes take what their shaders bind, in that order and in those formats, as on Vulkan")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
