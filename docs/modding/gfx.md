# Screen effects

> **Preview.** The renderer draws them, and it is tested without the game (the template's check, the game side's list,
> the renderer's taking of it, the fake game); not yet seen in a game run. What a run must confirm is at the end of this
> page.

A mod can run **its own GLSL fragment shader over the picture**: a colour grade, a sepia print for photos, a vignette, a
CRT look, an underwater tint. The renderer draws it as one full-screen pass at the point the mod names, before or after
the upscaler, and always before the game's HUD. The shader sees the picture and its own params, nothing else, and
nothing reads its output back into a script. This is `longshot/gfx` (the Modding API spec's 10.3), with the permission
`gfx.shader`. Shapes and the mod's own glTF models drawn inside the scene (lines, boxes, billboards, `model`) are its
world layer: [World drawing](world.md).

```js
import gfx from "longshot/gfx";

using tone = gfx.effect({
  shader: "effects/tone.glsl",          // in the mod's folder: the game compiles it
  at: "afterUpscale",                   // or "beforeUpscale", "beforeHud"
  params: { amount: 0.6, tint: [1.07, 0.74, 0.43] },
});
tone.set({ amount: 0.8 });              // some params, by name, from the next frame
tone.setEnabled(false);                 // off: it costs nothing then
tone.info();                            // { at, enabled, state, reason, gpuMs }
```

The example mod [sepia-photo](examples/sepia-photo) is all of this in thirty lines, with its tests.

## The template

A shader is an ordinary GLSL 4.50 fragment shader with this interface, and only this:

```glsl
#version 450
layout(set = 0, binding = 0) uniform sampler2D scene;   // the picture: linear colour, 0 to 1 (past 1 with native HDR)
layout(location = 0) in vec2 uv;                        // 0 to 1 across the picture, 0 at its top left
layout(location = 0) out vec4 color;                    // what the pixel becomes (its alpha is not kept)
layout(push_constant) uniform Params {                  // the params, by name: float, vec2, vec3, vec4; 128 bytes in all
    float amount;
    vec3 tint;
} params;

void main() {
    vec3 c = texture(scene, uv).rgb;
    float y = dot(c, vec3(0.2126, 0.7152, 0.0722));
    color = vec4(mix(c, y * params.tint, params.amount), 1.0);
}
```

- **`scene`** is the picture at the effect's point, in **linear colour** at both points: the renderer squares the upscale's
  input (which the game keeps square-root encoded) before your shader and encodes it again after. Sample it with
  `texture` (a linear filter, edges clamped) or `texelFetch`; `textureSize(scene, 0)` is the picture's size in pixels.
  `gl_FragCoord` is there too.
- **`params`** is optional: a `push_constant` block of `float`, `vec2`, `vec3` and `vec4` members, at most 16 of them and
  128 bytes laid out as GLSL lays them (a `vec3` starts on 16 bytes). A mod sets them by the members' names: a number for
  a `float`, a list of 2 to 4 numbers for a vector. Those never set are 0.
- **Nothing else**: no other sampler (the [scene's depth](#the-scenes-depth) at binding 1 for an effect that asks for it;
  an [output effect](#output-effects)'s pass may have up to four), no uniform or storage buffer, no storage image, no specialization constant, no
  `discard`, no atomics, no barriers, no second output. Whatever you write to `color` is the pixel (the picture keeps no
  alpha: B10G11R11, or RGBA16F with native HDR).
- **Loops are counted**: each is a `for` loop over a whole-number counter with constant bounds, as
  `for (int i = 0; i < 16; i++)` (`<`, `<=`, `>`, `>=` or `!=`; `++`, `--`, `+=` or `-=` a constant), whose counter the
  body leaves alone (`break` and `continue` are fine). At most 1,024 turns a loop, and 1,024 in all through loops inside
  each other, a function's loops counted where it is called. `while`, `do`, a float counter or a bound read from a param
  is refused. No recursion (the compiler refuses it already).
- One `main`, as many functions of your own as you like, and every built-in function of GLSL.std.450 but `modf` and
  `frexp` with an `out` parameter (their struct-returning forms are fine).

The check is on the compiled SPIR-V (`gpu/vk/fx_spirv.h`), in the host when you call `gfx.effect()` (an `ArgumentError`
says what broke the template, in words) and again in the renderer before any driver sees it.

## Compiling

**The game compiles your shaders.** Ship the `.glsl` alone: when the mod makes the effect, the game compiles the file
with the shader compiler it has inside (shaderc, glslang inside: nothing to install, on any PC), as a fragment shader
for Vulkan 1.0, and keeps the result in its shader cache folder (`mod-effects/`), by the source and the compiler. Only
the first start after a `.glsl` changes, or after an update brings another compiler, pays for the compile. The template
check runs on what it compiled, every time. A shader that doesn't compile is the mod's error, with its file and line
(`effects/tone.glsl:3: error: ...`), in the log and the Mods tab: that effect is off, and the game and the mod go on.
A mod's package carries no `.spv` (`mod pack` leaves them out), and one beside the `.glsl` is not read.

`Longshot.exe mod shaders [folder]` ([shaders](tools.md#screen-effects-glslang)) compiles every `.glsl` in the folder with the same
compiler, so you see an error, or the template's reason for refusing a shader, before you start the game. It writes
the `.glsl.spv` beside each, for a look at the SPIR-V; `--check` compiles without writing.

Longshot's own mods (the CRT filter, Colour vision) are the exception: their effects are compiled when Longshot is
built (the `gen-shaders` crate), and the system mods' trust hash covers them ([system mods](system-mods.md)).

## Where it runs

| `at` | The picture | Size | Notes |
|---|---|---|---|
| `afterUpscale` (default) | The upscaled scene | Output | After DLSS, FSR, XeSS, the game's own network or Off, before the HUD. Frame generation's made frames carry it |
| `beforeHud` | The same | Output | The last moment before the game's HUD. In this game the HUD is drawn right after the upscale, so this is `afterUpscale`'s moment, after the `afterUpscale` effects |
| `beforeUpscale` | The 3D scene, before any upscaler takes it | Render size | What the upscaler then sharpens and keeps from frame to frame: a grade here is upscaled, a grain or a scanline is smeared by a temporal upscaler, so those go after |

- Effects of one point run in the mods' load order, then the order they were made in; `beforeUpscale` ones first.
- They run only where the game draws its 3D scene through the gameplay upscale: not over menus, movies or loading
  screens (`info().state` is `waiting` there).
- **`beforeUpscale` at every Render resolution.** With the game's own tone map the game keeps the scene as RGB9E5 bits
  in its image, and its upscale reads them so (seen in runs with the game's own upscaler at Auto, 100%, 75%, 67% and 50%,
  DLSS and FSR 3.1 at 67%, and Off at 75%): the renderer reads those bits for your shader and packs them again after it,
  so you see the same linear colour, and an effect that returns what it samples leaves the picture as it was. Your
  shader's picture there is in full floats (RGBA32F). Where the renderer cannot keep them so, or cannot write that input
  back (a GPU that lacks the formats), it does not draw on that input, since half floats would lose its darkest values:
  `info()` says `unsupported` with the reason.
- **Where `beforeUpscale` is not reached at all**: on a GPU whose upscale network does not translate (the renderer's
  own stand-in then draws the upscale), and with Native HDR's PsychoV35 scene and the game's own upscaler. The effect
  is never offered the picture there, so `info()` says `waiting`, with no reason, as on a menu; it runs when the path
  changes. `afterUpscale` has no such limit.

## The scene's depth

> **Preview.** Tested without the game (the game side's checks, the list the renderer takes, the depth's math); not yet
> seen in a game run.

An effect at `beforeUpscale` can also read the **depth of the 3D scene**: fog, a depth of field, an outline, a tilt-shift
for photos. It asks with `inputs: ["depth"]`:

```js
using fog = gfx.effect({ shader: "effects/fog.glsl", at: "beforeUpscale", inputs: ["depth"],
                         params: { start: 20, density: 0.02 } });
```

Its shader then has the depth at binding 1, and a param the renderer fills each frame, `depthModel`, to turn it into a
distance. This is the template with them, and the helper to copy:

```glsl
#version 450
layout(set = 0, binding = 0) uniform sampler2D scene;
layout(set = 0, binding = 1) uniform sampler2D depth;   // the scene's depth, 0 to 1 as the GPU stores it (nearest)
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;
layout(push_constant) uniform Params {
    vec4 depthModel;   // filled by the renderer: never set it
    float start;
    float density;
} params;

// The distance from the camera along its view, in metres (the game's units); 1e30 for the sky and the far plane
float linearDepth(vec2 uv) {
    float d = texture(depth, uv * params.depthModel.zw).r;
    float den = d - params.depthModel.x;
    float v = params.depthModel.y / den;
    return (abs(den) < 1e-7 || !(v > 0.0)) ? 1e30 : v;
}

void main() {
    vec3 c = texture(scene, uv).rgb;
    float f = 1.0 - exp(-max(linearDepth(uv) - params.start, 0.0) * params.density);
    color = vec4(mix(c, vec3(0.6, 0.65, 0.7), f), 1.0);
}
```

- **`depth`** is the depth the upscalers take, at the **render size**, as the picture at `beforeUpscale` is: the two
  match pixel for pixel, and both move by the same sub-pixel offset each frame (the upscaler's jitter), so an edge found
  in the depth is the picture's edge. Its values are the GPU's own (near 0 or near 1 for the near plane, as the game
  draws), not a distance: use `linearDepth`.
- **`depthModel`** (`vec4`, optional) is how that depth goes back to a distance `v` along the view: the depth is
  `x + y / v`, so `v = y / (d - x)`; `z` and `w` are the share of the depth image the scene fills, across and down (the
  depth image may be larger than the picture: sample it at `uv * depthModel.zw`). It does not change with the jitter. A
  mod cannot set it (`set` refuses it), and an effect that did not ask for the depth cannot have it.
- **Before the upscale only.** `inputs: ["depth"]` at `afterUpscale` or `beforeHud` is an `ArgumentError`: after the
  upscale the picture is the output's size and still, the depth the render size's and jittered, and they would not
  match at the edges. A look that needs the depth goes before the upscale, where the upscaler then smooths it as it
  smooths the scene.
- **Frame generation's made frames** (DLSS Frame Generation, FSR 3.1 frame interpolation) are made from the real frames
  after the upscale: they carry what the effect drew on those, and the effect does not run on them.
- **When there is no depth to give**: a frame whose scene the renderer does not recognise (not the gameplay camera's,
  or a camera that is not a plain perspective one), or a path where the depth cannot be sampled, the effect is not drawn
  that frame and `info()` says `unsupported` with the reason; it runs again when the depth is back. The depth is the
  one the upscalers take: the scene camera found this frame, or the frame before when the game's present came between
  its batches, of the picture's size; a frame whose camera was not found but whose picture has that size may so get
  the frame before's depth. Where `beforeUpscale`
  itself is not reached ([where it runs](#where-it-runs)), neither is the depth.
- It costs little more than the effect: the renderer samples the depth it already keeps for the upscalers (no copy),
  made readable first as the upscalers make it (a layout change of the depth, which they then need no more), and keeps
  the frame's camera for it only while such an effect is on. Nothing is done while none is.

A game without this (an older Longshot) refuses the `inputs` option with an `ArgumentError`, which a mod can catch to
make its effect without the depth.

## Output effects

`gfx.outputEffect` runs a **chain of passes over the finished picture at present**: after the game's HUD, frame
generation's made frames and the window's scaling, before Longshot's own overlays (the Insert menu, the mods' windows).
It is the place for a look of the whole screen: a CRT, a colour correction, a frame around the picture.

```js
import gfx from "longshot/gfx";

using crt = gfx.outputEffect({
  passes: [
    // (an image of the mod's size: 240 lines, at most half the output's height, as wide as its aspect makes them)
    { shader: "effects/raster.glsl", size: { lines: 240, maxScale: 0.5 }, format: "rgba8" },
    // (the last pass draws the output: binding 0 the raster, nearest with black outside; binding 1 the picture)
    { shader: "effects/tube.glsl", inputs: [{ filter: "nearest", edge: "black" }, { from: "picture" }],
      params: { mask: 0.5 } },
  ],
  hdr: false,      // the default: the SDR picture only (see below)
  order: 0,        // -100 to 100: lower first among the output effects, then the mods' load order
  when: "always",  // or "world", "noWorld": only in frames that drew the game's 3D world, or did not
});
crt.set({ mask: 0.3 });    // by name, in every pass that has it
crt.info();                // { at: "output", ... }
```

- **Each pass is a shader of the template**, with up to **four inputs** at bindings 0 to 3 (`sampler2D`, set 0, one
  each): `inputs[i]` says what binding `i` samples, `{ from, filter, edge }`: `from` is `"previous"` (the pass
  before's image, the picture for the first: the default), `"picture"` (the picture the effect is given) or the index
  of an earlier pass; `filter` `"linear"` (the default) or `"nearest"`; `edge` `"clamp"` (the edge's pixel, the default)
  or `"black"` (opaque black outside). A shader that samples a binding its pass's `inputs` do not give is refused.
- **A pass draws its own image**, `size` `{ scale }` (a share of the output's on each side, at most 4) or `{ lines,
  maxScale? }` (that many lines, at most `maxScale` of the output's height, rounded down; as wide as the output's aspect
  makes them, rounded), `format` `"rgba16f"` (the default), `"rgba8"` or `"rgba32f"` (full floats, twice the memory:
  for a chain that hands small differences of large nits from one pass to the next). Left out, the output's size. The **last pass
  draws the output itself**: it takes neither.
- **The renderer fills some params itself**, each frame, when the shader's block has them by these names:
  `SourceSize`, `OutputSize` and `FinalViewportSize` (`vec4`: width, height, 1/width, 1/height of the pass's first
  input, of its own image and of the output: the names libretro's shaders use), `hdr` (`float`: 1 while the pass sees
  nits), `paperWhite` and `peakNits` (`float`: the Insert menu's HDR paper white and peak, 80 in SDR), and
  `worldDrawn` (`float`: 1 when the frame drew the game's 3D world, 0 in a pause, the map, a loading screen or a movie;
  the last 3 presents count, so a frame the world skips is not a menu). A mod does not set them (`set` refuses them);
  one of the wrong size is refused.
- **`when`** draws the effect only in some frames, by that same fact: `"always"` (the default), `"world"` or
  `"noWorld"` (a frame around the pause menu, sides for the map). In the others it costs nothing and `info().state` is
  `waiting`.
- **What the picture is.** On the SDR picture each pass sees it **as the display shows it**: sRGB-encoded, 0 to 1 (the
  values a CRT or a libretro shader expects; decode to light yourself where you mix light). With `hdr: true`, **while
  the game presents HDR** (the Insert menu's HDR on), the passes see **linear light in nits, Rec. 2020 primaries**
  (SDR white at `paperWhite`), after Longshot's SDR-to-HDR expansion or the game's own HDR decoded, and their output is
  encoded to HDR10 after them. Those nits are half floats; `nitsFormat: "rgba32f"` asks for full floats (the picture it
  is given and its last pass's image), allocated only while it runs, where an effect computes small differences of
  large values (Colour vision's dark channels of saturated colours lost up to 190 PQ codes in half floats). A small or
  integrated GPU (the renderer's low-VRAM rule) keeps them in half floats, and the log says so once. The effects in
  nits share one format: while an effect that asks for full floats is on and in the nits stage (whatever its `when`
  says of the frame), every effect with `hdr` there is drawn in them too, except on a small or integrated GPU, or when
  the driver refused one of those effects its full-float pipeline (the log says so). The log's line for each output
  effect made names the formats it was made for, not those of a frame: `HDR nits in rgba32f`, `HDR nits in rgba16f
  (rgba32f asked: a small or integrated GPU)`, `HDR nits in rgba16f (rgba32f asked: its pipeline was not made)`, `HDR
  nits in rgba16f, or rgba32f beside one that asks`, `HDR nits in rgba16f`, or `SDR only`; and `the HDR nits stage
  draws in rgba32f` (or `rgba16f`) when the format the stage draws in changes. Without `hdr`, the effect runs on the SDR picture before the expansion when the game's
  SDR picture is expanded, and **not at all while the game presents its own HDR** (Native HDR): `info().state` is
  `unsupported` and `reason` says so.
- **A live before/after**: `effect.setSplit(0.5)` shows the picture as it was given to the effect left of half the
  width and with the effect right of it, on the frame itself; `setSplit(null)` (the default) shows the effect over
  all of it. It costs nothing more than the effect. `longshot/ui`'s `Compare` is the divider for it: give it no
  pictures, only its value, and move the split as it moves:
  `<Compare value={split} onChange={(v) => crt.setSplit(v)} />` over the game ([ui.md](ui.md#a-live-before-and-after)).
- An output effect counts as one of the mod's 8 effects; its passes (1 to 8) are measured and capped together, and its
  page in the Mods tab lists it with its switch, as `effect`'s.

The example mod [scanlines](examples/scanlines) is two passes, an image of the mod's size, both kinds of input and
`hdr`, with its tests. Longshot's own CRT filter and Colour vision are output effects of their system mods, through this same
API: `game/mods/crt` (a raster of the mod's size, then one of four libretro filters, the SDR picture only) and
`game/mods/colour-vision` (one pass, in nits in HDR).

### A colour filter

The example mod [colour-filter](examples/colour-filter) is a colour filter of the whole screen with no new API: one
output pass, `effects/grade.glsl`, with a grade (exposure in stops, contrast around mid grey, saturation, a tint from a
`color` setting), a look (sepia or black and white) and a vignette. It works in light, so the same shader runs on the
SDR picture and in HDR (`hdr: true`). Each knob is a setting of its `mod.toml`, sent to the pass with `set()` as it
changes, and a before/after setting moves `setSplit`. Copy it for a look of your own: change the shader's last lines,
keep the decode to light and the encode back.

## Screenshots

`gfx.screenshot({ name? })` (permission `gfx.capture`, medium: the files have no quota) saves the next frame shown as a PNG at the picture's own
size: the game's output after the output effects (the player's ReShade preset and every mod's effects included),
without Longshot's overlays (the Insert menu, the mods' UI, the FPS counter). It goes to the player's
`screenshots/<mod>/` folder beside the mods' storage (the id's two parts as two folders: `some/photo/`), as `<name>.png`; a name is 1
to 64 of `A-Z a-z 0-9 _ -`, and left out it is the time asked, UTC (`20261130-142501-123`). A name already there is
written over. The Promise settles with the file's path once it is written whole (through a file of its own and a
rename, so no one reads half a picture), or null when it is not: no renderer draws, the disk refused it, or no frame
was shown for 600 frames. A mod that stops lets its Promises go (the renderer may still write the file). A mod has at most 4 waiting (LimitError). An HDR picture is written as the screen gets it, not
tone-mapped. Nothing of the picture is handed to the script: only the path. A photo larger than the screen is taken in
tiles ([camera](camera.md#tiled-photos)). In the fake game no file is written: the Promise settles with the path the
game would have written.

## The renderer's state

`gfx.renderer()` (no permission) answers what the renderer does now: `{ tier, hdr, nativeHdr, menuOpen }`. `tier` is
the memory and quality tier the Quality preset or Auto picked (1 Minimum to 5 Ultra, null before it is known): a mod
that draws something costly can choose its size by it. `hdr` says the picture goes out as HDR10, `nativeHdr` that it is
the game's own HDR picture (an output effect without `hdr` is bypassed then, so a mod can say so beside its setting), and
`menuOpen` that the Insert menu is open. It is read when called; a mod that follows it reads it in its `frame` listener.
In the fake game, `game.gfx.setRenderer({ tier, hdr, nativeHdr, menuOpen })` sets what it answers.

## Cost, and the budget

Each effect is one full-screen triangle at its point's size, plus, once a point has any effect on, two copies of the
picture (into the effects' own image and back). Its GPU time is measured each frame with timestamps and shown by
`info().gpuMs`; **an effect over 2 ms a frame (averaged over 8 frames, or 16 ms in one frame) is stopped for the
session** (`state: "stopped"`, `reason` saying so, and the log). Making a new effect starts it again. With no effect on,
the renderer does nothing extra. A GPU without timestamps runs effects unmeasured (`gpuMs` null).

Limits: 8 effects a mod at once (`LimitError`), 64 of all mods, 256 KB of SPIR-V a shader.

**The compile is not your script's time.** A shader's first compile (tens of ms: 50 to 75 on a fast PC) happens inside
`gfx.effect()` (and `gfx.outputEffect()`, `gfx.programs.afterDraw()`), which returns the effect ready to draw from the
next frame, or throws its `ArgumentError`, as always. That compile counts in none of your budgets (50 ms a callback,
50 ms a frame), as a TypeScript compile counts in none: the call is not interrupted, and it is never a
fault. What your script does around it still counts. The game's frame waits for it all the same, once, so make your
effects at your start or behind a setting, not in the middle of play; a compiled shader is cached, and making the
effect again later costs next to nothing.

## The player's switch

A mod's page in the Mods tab lists its effects under **Screen effects**, each with its state (running, waiting, stopped,
not drawn here) and a switch of the player's. Its help gives the effect's GPU time a frame, and the mod's line gives its
effects' GPU time beside its script's. Switched off there, the effect is not drawn until the player switches it on again
or the game closes (the switch is not saved), and `info().state` says `waiting`: a mod should not make its effect again
to get round it.

## The permission

`gfx.shader` is **medium**: *Can run its own graphics effects on your GPU*. It is not higher because a shader can only
change the picture: it reads the picture and its own params, writes the picture, and no script ever sees its output, so
it cannot copy your screen anywhere. What it adds is exposure to the GPU driver's shader compiler, checked first against
the template (as a browser checks WebGL's shaders), and GPU time, which the renderer measures and caps for
screen effects. [Material replacements](#replacing-a-material) require an additional permission and run on
individual draws outside that budget.

## Program hooks

`gfx.programs` (permission per call, below) reaches the game's own graphics programs, each named by its **program key**: the 16 hex digits the
renderer's log and dumps give a program (`"1a7482c0ec9991ea"`). The renderer knows a program by that key alone, and
nothing of what it draws; knowing which key is the grass, a shadow map or a tone map is the mod's. Each kind of hook is
its own permission, lives until it is released (`ProgramHook.release()`) or the mod stops, and applies from the next
frame. A mod has at most 256 hooks.

To recolour a part of a model, its texture is often the simpler handle: `gfx.textures.recolour` changes a texture of the
game's for every draw that samples it, whatever program draws it ([recolouring the game's textures](textures.md#recolouring-the-games-textures)).

| Call | Permission | What it does |
|---|---|---|
| `watch(program)`, `seen(program, presents)` | `gfx.seen` (low) | whether a watched program was drawn or dispatched in the last `presents` presents (1 to 600) |
| [`preloadMaterial(program, { shader })`](#preloading-a-material) | `gfx.material` (medium) and `gfx.shader` | prepare a material ahead of use while leaving every draw unchanged |
| [`replaceMaterial(program, options)`](#replacing-a-material) | `gfx.material` (medium) and `gfx.shader` | run the mod's fragment shader on matching indexed draws, keeping the game's mesh and vertex transform |
| `afterDraw(program, { shader, params? })` | `gfx.afterdraw` (medium), and `gfx.shader` | an effect (as `gfx.effect`'s, the same template) run on the program's first colour target after each of its draws; an `Effect`, at `afterDraw` |
| `blendHistory(program, { weight, radius?, channels? })` | `gfx.afterdraw` (medium) | the program's first colour target, when RGBA8, blended with its own last result after each of its draws: `weight` of the last (above 0, at most 0.95), bounded by the pixel's (2r+1)² neighbourhood with `radius` (1 to 4), in `channels` (some of `"rgba"`; the others kept as drawn) |
| `overridePipeline({ program \| target, depthBias, replace? })` | `gfx.pipeline` (low) | a depth bias on a program's draws, or on every draw into targets of a shape (`{ colors, depth, square, minSide, maxSide }`), added to the game's or in its place |
| `baseColour(program, colour, band?)` | `gfx.constants` (Longshot's own system mods only; another mod: [Colouring Link](#colouring-link)) | a lit program's base colour tinted `colour` (`#rrggbb`) before lighting, in the pixels of `band` (a hue, a chroma and a lightness range: below); `ProgramHook.setTint` changes it. Up to four hooks on a program (and draw) are its layers, below. A program the renderer cannot tint keeps its original shading |
| `scaleConstant(program, { buffer, word, factor, reciprocal? })` | `gfx.constants` (medium: the GPU's work it scales is not capped) | one float word of the program's uniform buffer `c<buffer>` (3 to 18) multiplied by `factor` (divided with `reciprocal`) where it is positive, in the copy the GPU reads; `ProgramHook.setFactor` changes it |
| `patchCurve({ find, weights, curve })` | `gfx.curve` (low) | a curve of the mod's in place of a tone map fit, in every fragment program of the fit's shape whose code holds each of `find` (matched by content, not by key; below) |

```ts
import gfx from "longshot/gfx";
// (the program and the word are the mod's to know: here, a made-up compute program's radius, 4 times as far)
const radius = gfx.programs.scaleConstant("0123456789abcdef", { buffer: 3, word: 75, factor: 4 });
radius.setFactor(2);
```

**Base colour** (for Longshot's own system mods) tints one part of a material where the game's lighting meets it, so its shading, shadows, fog and time
of day stay the game's own. A pixel is in the part as far as it is in `band` (each edge fades): its hue near `hue`
(degrees on the sRGB colour hexagon: 0 red, 120 green, 240 blue) within `width` (default 45, fading out by one and a
half times that), its chroma (0 to 255) above `chromaFloor` (default 3) and fully from `chromaFull` (default 12), its
lightness (0 to 1) between `lightLow` and `lightHigh` (left out, both are open: a `lightLow` of 0 or below, or a `lightHigh` of 1
or above, is no edge, so no pixel fades there). Left out, `hue` takes every hue, but the chroma ramp still applies (a grey
pixel, chroma under 3, is not in the part): `chromaFloor: -2, chromaFull: -1` takes greys too. The call refuses a band with
`width` outside 1 to 180 (with no `hue`, `width` is not read), `brightness` outside above 0 to 1, `chromaFull` not above `chromaFloor` or `lightHigh` not above `lightLow`. A pixel in the part takes
`colour` at its own brightness against the part's: `brightness` is the part's mean (linear luma, default 0.1), so a
pixel that bright takes `colour` as it is and a darker one a darker shade. The selection is ootrr's part table's (its
cosmetics recolour the files once; here it runs live). Up to four hooks on one program (and draw) are its layers, each part of the
material its own band and colour, applied in the order they were made, whatever hook slot each took. Each layer in turn moves
the pixel's base colour toward its colour by the pixel's weight in its band (a band's weight is read on the game's own colour,
not on what an earlier layer made of it), so where two bands meet the later layer takes its share of what the earlier left, not
all of it; a layer cleared with `clearTint()` is skipped. A fifth hook is left out and logged. The renderer builds the program's variant in the background and a draw waits for it on first use (below);
a new colour after that is no new shader, a new band or another layer is. `setTint` with no band resets the band and its `draw` to the defaults. `clearTint()` shows the game's own colour for
the hook's part with no new shader, keeping the hook; `setTint` gives it a colour again. With all of a draw's layers cleared the
game's own shader draws it. The light traced by the Ray tracing rows (its bounces and reflections) keeps the game's own colours. Every draw of the program is
affected, including other models that share it, unless `band.draw` names one: a whole number, the indices (or vertices)
of the program's draws the hook is for. A model has a count for each of its levels of detail, near to far: a hook for each
(`Longshot.exe mod shapes` lists them). A draw of that count takes only the layers of the hooks that name it, and the
program's other draws only the hooks that name none, so each model of a program has four layers of its own (the Megaton Hammer and the bow's
grip are draws of the program of Link's scabbard). The counts are in the log, once each, for a program with a base
colour hook. The log adds `(tinted)` or `(original)` after `vk: base colour <program>: a draw of <n> indices`
to show which shader the first draw selected. `vk: base colour <program>: patched` ends with `a guess` when the program's
code does not tell its red, green and blue apart: it is tinted all the same, so check that colour in the game. The first time a band is set on a
program, the renderer builds its tint shader and pipelines on a worker, and the game's colours show until they are there. After that a
direct draw waits only for a pipeline state this PC has not drawn the program with before, which can briefly pause the game.
An indirect or mesh draw's count is unknown, so it takes the hooks that name no draw. On macOS only, a draw whose descriptors are
in pieces (a memory layout the renderer splits there, and nowhere else) is drawn in the game's colours, and the log says so. A program's
variants are never freed: at most eight band shapes a program are made in a session, and past them the game's colour
shows, so a band changed live (not just its colour) should settle on few shapes.
The fake game's `game.gfx.baseColours` lists the published hooks as `{ owner, program, tint, draw }`
(`tint`: the renderer's twelve numbers, its red -1 while cleared; `draw`: 0 for every other draw).

```ts
// The Kokiri tunic's green cloth red, its trim and leather as they were; then blue, then the game's own.
const hook = gfx.programs.baseColour(key, "#dc1634", { hue: 100, width: 45, brightness: 0.07 });
hook.setTint("#1685ff", { hue: 100, width: 45, brightness: 0.07 });
hook.release();
```

A **curve patch** finds the programs that tone map with a fit: each channel of the scene times an exposure (a uniform
buffer word) through a fit whose first multiply-add is `x * find[0] + find[1]`, the channels told apart by the
luminance weight each meets first (`weights`, red, green, blue), and the colour written to the first target under a
peak of the same buffer. The renderer replaces that colour with the curve's: a list of operations (`["fma", a, b, c]`,
`["imm", 0.5]` ..., at most 4096), each operand a value: 0 to 4 the scene's red, green and blue before the exposure, the
exposure and the peak (at least 1), operation `i` value `5 + i`, its last three the colour. A program not of the shape
is left as it is, and the log says why. The hdr system mod's PsychoV35 is one (`game/mods/hdr`, its Rust builds the
list with `api::services::curve::CurveBuilder`). Choose `find` constants that occur as aligned 32-bit immediate
words in the fragment shader. The log reports when a curve reaches 100,000 shader checks without a candidate
within the current generation of the hook list.

An `afterDraw` effect is drawn only on a target that is one plain 2D image in B10G11R11 or RGBA16F the renderer can
store into. On other targets, `info()` explains why the renderer skipped it.

`preloadMaterial`, `replaceMaterial` and `baseColour` are script calls (`baseColour` a system mod's alone). A system mod (Rust) can use
the other program hooks through `ModApi::gfx()`. Try [Material Bands](examples/material-bands) to switch
an existing pickup between its original shader and the bands below, or test a preload on its own.

### Preloading a material

If a player can turn a material on later, call `gfx.programs.preloadMaterial` once as the mod starts.
It accepts a nonzero 16-digit hexadecimal program key and a mod-local `*.material.glsl` path. It leaves
the current shading in place and reserves no draws. If the replacement is always enabled, just call
[`replaceMaterial`](#replacing-a-material). It requests the same preparation automatically for exact keys.

This example uses the shader from the next section. List both functions in `requires` if you depend
on both, and grant the mod `gfx.material` and `gfx.shader`.

```ts
import gfx from "longshot/gfx";

const program = "0123456789abcdef";
const shader = "effects/bands.material.glsl";
const pending = gfx.programs.preloadMaterial(program, { shader });

// Call once when the player enables the material. Keep the returned hook to turn it off.
function enableBands() {
  const active = gfx.programs.replaceMaterial(program, {
    shader, indices: 36, stride: 32, params: [0.12, 0.42, 0.85, 0.6],
  });
  pending.release();
  return active;
}
```

The game compiles and validates the shader at registration. The renderer prepares compatible variants
asynchronously using cached game programs and draw state. The handle controls the request. It does not
signal that the pipeline is ready. A cold cache can still require a first draw. A wildcard lacks a
specific program to prepare, so only `replaceMaterial` accepts `"*"`.

You can keep a preload across several switches. Its lifetime is independent of every replacement.
Releasing the last request stops further retries when the renderer receives the update. A replacement
for the same key and shader can continue using the work. Identical requests share preparation, though
each handle counts towards the separate preload limit of 16 per mod and 64 overall. Stopping the mod
releases its handles.

### Replacing a material

`gfx.programs.replaceMaterial` runs your fragment shader on the game's own mesh. You supply the whole surface
colour, including alpha. The original fragment shader, textures and lighting do not run underneath it. The game
still positions the vertices and draws its shadow passes. Add both permissions to `mod.toml`, and list the call
in `requires` if the mod depends on it.

The renderer applies the replacement only if it has drawn the world's lighting composite in the current
or previous frame. For example, when you close the Equipment menu, the game's own material can appear
for one frame before your replacement returns. You can leave the same handle active through the transition.

```toml
permissions = ["gfx.material", "gfx.shader"]
requires = ["gfx.programs.replaceMaterial"]
```

This example gives a surface translucent blue bands fixed to its local Y axis. The program key, index count
and vertex stride are illustrative. Substitute values from the draw you want to change.

```ts
import gfx from "longshot/gfx";

const bands = gfx.programs.replaceMaterial("0123456789abcdef", {
  shader: "effects/bands.material.glsl",
  indices: 36,
  stride: 32,
  params: [0.12, 0.42, 0.85, 0.6],  // p0.rgb colour, p0.a maximum coverage
});
// Call bands.release() to restore the game's material, even on existing objects.
```

Save this source as `effects/bands.material.glsl`. The suffix selects the material template in
`Longshot.exe mod shaders [folder]`. Ship the source in your mod. The game compiles it on registration and
caches the result as for [screen effects](#compiling).

```glsl
#version 460
layout(set = 1, binding = 0) uniform sampler2D scene;
layout(set = 1, binding = 1, std140) uniform Material {
    vec4 p0, p1, p2, p3, p4, p5, p6, p7;
    vec4 tint, axisX, axisY, axisZ, camera;
} m;
layout(location = 8) in vec4 localPosition;
layout(location = 0) out vec4 colour;

void main() {
    vec2 uv = gl_FragCoord.xy / vec2(textureSize(scene, 0));
    vec3 behind = texture(scene, uv).rgb;
    float band = 0.75 + 0.25 * sin(12.0 * localPosition.y);
    colour = vec4(mix(behind, m.p0.rgb, band * clamp(m.p0.a, 0.0, 1.0)), 1.0);
}
```

#### Choosing the draw

- Use a **nonzero 16-digit hexadecimal program key** and the exact `indices` count (3 to 65,535).
  One program can shade several meshes. Narrow the match with `stride`, the first vertex stream's byte stride
  (1 to 2,048), and optionally `indexHash`, a nonzero 16-digit hex FNV-1a 64-bit hash of the submitted
  16-bit index bytes in order. A hash requires a stride. It identifies the index list, so meshes that share
  that list and stride can still match.
- Use `"*"` in place of the key only with **both** `stride` and `indexHash`. An exact key and count take
  precedence over a wildcard of that count, even if the exact hook's further checks fail.
- `blend: true` admits blended draws as well as opaque ones. It keeps the draw's blend state. The default
  excludes blended draws. Check which program the game uses during fades. If a fade uses source alpha,
  your shader must supply that alpha. An output alpha of one makes a source-alpha fade opaque.
- Provide `indexHash` for materials that need to see the background through a mesh in the camera depth
  prepass. Without a verified hash the renderer leaves the game's prepass write intact. A stock fade
  on the same verified geometry can restore a deferred depth write even if it uses a different program.
  The renderer keeps a separate depth image for ambient occlusion and water where it recognizes the
  game's depth passes. If the device lacks push descriptors or those passes do not match, refraction
  still works but ambient occlusion may be lighter and water may pick up the edge of a nearby mesh.
  The game's cast shadows stay active.
- Each (program, index count) pair has one owner across all mods, including one wildcard per count.
  A duplicate raises `ArgumentError`. Up to 16 materials per mod and 64 across all mods count towards
  the program hook limits. Release the returned `ProgramHook` before registering new parameters for the same pair.
  Stopping the mod releases its hooks.

#### Material inputs

The shader may read `gl_FragCoord` and the interpolated local position from the original vertex input at location 0,
passed to the fragment shader at location 8. Write one `vec4` at location 0. The only sampler is the scene
copy at set 1 binding 0, with linear filtering and clamped edges. It uses the scene target's own encoding.
The [loop and instruction restrictions](#the-template) still apply. There are no push constants, game samplers,
depth texture, storage writes or `discard`.

If you declare the block at set 1 binding 1, keep all **13 consecutive `vec4` members** in this order, even
when some are unused. Names are yours. An array does not fit the template.

| Members | Source |
|---|---|
| `p0` to `p7` | `params`, up to 32 finite floats in order, padded with zeroes |
| `tint` | Optional `buffer` (fragment `c3` to `c18`) and `word` (0 to 16,381, byte offset divided by four). Supply both to read three consecutive floats into RGB, with `w = 1`. Omit both for four zeroes. The renderer passes the values through unchanged. |
| `axisX`, `axisY`, `axisZ` | With `rigidView: true`, the rigid mesh's local axes in view space, normalised in `xyz` with scale in `w`. Check for a positive scale before use. |
| `camera` | With a valid rigid view, the horizontal and vertical half-angle tangents in `xy` and projection offsets in `zw`. The axes and camera are zero if the transform is unavailable or the option is off. |

#### When the material runs

The Vulkan path supports direct, single-instance indexed triangle lists with a compatible vertex and fragment
program, one single-sample scene target (B10G11R11 or supported RGBA16F) of at least 320 × 180 and D32 float
depth. The Mac path, shadow maps, and shaders that write storage, images or global memory keep their
usual shading. A requested tint needs three finite, readable words within both the declared and bound
buffer ranges. Missing data, an unavailable scene image or a failed descriptor allocation keeps the
original draw in place. A full descriptor pool is retried once with a fresh pool.

Register early. For explicit keys the renderer tries to prepare the shader and pipeline from cached programs
and draw state. Wildcards need a real draw to identify the program. While a pipeline is still building the
game can show its original material. A `vk: material: bound shader` log entry confirms an actual binding.
A driver fault during material preparation or pipeline creation is tracked separately from the original
program, including after a restart.

Preloads and draws share a session budget of 256 distinct material variants across all mods. A variant
combines a game program, its source variant and the compiled material. A slider change can reuse one.
Changing shader source can consume a new entry. Failed entries count too. At capacity, existing entries
remain available and new variants keep the game material. Restarting the game clears this budget.

To sample the lit world, the renderer can postpone a compatible draw within one recording. The vertex
shader must use direct streams and uniform banks only. The renderer copies the required vertex, index
and uniform data at the original draw, with a 1 MiB copy limit per draw and up to 128 draws waiting.
Unbounded vertex streams, 8-bit indices and draws requiring a provoking-vertex rewrite stay native
on this path. An attachment clear or overwrite, a recording split or a handoff drains the queue.

**Ray-traced reflections.** The renderer can capture the lit scene for reflections before it draws
a replacement material. An object can appear correctly above water while its replacement colour
is missing from the reflection. The depth pass that keeps water from distorting the object preserves
its silhouette, but does not add its colour to the reflection.

Materials on the same target share a full-resolution scene copy taken before its first replacement.
The renderer keeps two independent copies so opaque and fading draws can use different targets.
Clearing a target invalidates its copy. Each capture interrupts a render pass and omits later draws.
Additional targets, conflicting views and unsupported passes can fall back to the game material.
This hook has no screen-effect timer or automatic GPU time cutoff. Keep the shader inexpensive and
check it with many matching objects in view.

### Colouring Link

A mod that only wants Link's clothes or hair another colour does not use program keys: it calls the system mod
`system/tunic-colours` ([system mods as libraries](system-mods.md#system-mods-as-libraries)), which keeps the renderer's
programs and each part's band.

```ts
import { parts, setColour } from "mod:system/tunic-colours";   // dependencies = ["system/tunic-colours"]
await parts();                              // ["kokiri_tunic", "goron_tunic", ..., "mirror_shield"]
await setColour("kokiri_tunic", "#dc1634"); // { shown: true }
await setColour("kokiri_tunic", null);      // the game's colour again
```

One colour a part a mod; of several mods the latest call shows, and a mod that stops loses its colours. The player's own
pick in the menu (Gameplay → Tunic colours) always wins; `shown` says only that no other pick outranks this call's colour (the player's menu pick, or a later call of another mod); it does not say the part is drawn, or that the renderer could tint its program. The caller
needs no `gfx` permission. The parts: the Kokiri, Goron and Zora tunics, the hoods' trim (the Kokiri hood's takes the
tunic's colour until it has its own), the leather, the hair, the Master Sword's hilt and scabbard, the Kokiri
Sword's hilt, the Deku Shield, the Hylian Shield's field and crest, the Mirror Shield, the Bow (its limbs, its grip and wraps), its arrow, the Hookshot, the Megaton Hammer,
the Iron and Hover Boots, the Lens of Truth and the eight masks (Keaton, Skull, Spooky, Bunny Hood, Goron, Zora, Gerudo
and Truth); the parts with no menu row are for mods only. Several parts of one material (a tunic's cloth and its trim) are layers of one program, up to four: the
first colour of a part may rebuild that program's shader. Examples: [tunic-cycle](examples/tunic-cycle/), one part from a key, and
[link-colours](examples/link-colours/), every part from its settings.

## A coat

`gfx.coat()` (permission `gfx.coat`, low) lays a coat over whatever faces the sky: snow, for one, or ash or sand by its
colour. It is drawn inside the game's own materials, so the sun, the shadows and the lamps light it as they light the
ground, and it lies on what the game draws, roofs, treetops and ledges as well as flat ground.

```ts
import gfx from "longshot/gfx";
const snow = gfx.coat({ amount: 1, color: "#c2ccd3", fade: 3 });   // (it comes in over 3 s)
snow.set({ amount: 0.4 });   // (over 1 s: each amount has its own `fade`)
snow.set({ color: "#ffffff" });   // (at once, and a fade on its way goes on)
snow.release();              // (it fades out over 1 s, its shelters kept till it is gone)
```

| Option | Default | What it is |
|---|---|---|
| `amount` | 1 | how much lies, 0 to 1. At 0 it costs nothing |
| `color` | white | `#rrggbb`. White burns out in the sun: snow is nearer `#c2ccd3` |
| `fade` | 1 | seconds this change of the amount takes from where it is now, 0 to 60 |
| `shelters` | none | places it stays out of, at most 512: `{ x, z, halfX, halfZ, yaw?, top }`, a turned rectangle on the map, bare up to the height `top` |

- **Where it does not lie:** on what moves on bones (Link, people, animals), on water, and under a roof, an arch or a
  cave's ceiling. The game finds what is over the 128 m around the camera by its own collision, the nearest first,
  over the first seconds on a map; past that nothing is known to be over anything. What it learns fades in. Name the
  rooms you know in `shelters`: they are bare from the first frame. A `shelters` list belongs to a map, so give the new
  one as the map changes (`fade: 0` behind the load).
- **It comes in once its programs are ready.** The first coat of a session builds a copy of each of the game's lit
  programs as it is met, in the background; a surface is the game's own until its copy is ready, then takes the coat
  over half a second. Changing the amount, the colour or the shelters builds nothing.
- **One a mod.** A second `gfx.coat()` is a LimitError. Of several mods' coats, the last one made lies.
- On a GPU that cannot draw it the picture is the game's own (the log says so once). `has("gfx.coat")` says whether the
  game has it at all.

In the fake game `game.gfx.coat` is the coat as the renderer was last given it, `{ amount, color }`: the amount as faded
so far, the colour linear.

## The game's own screen effects

`gfx.setPost(options)` (permission `gfx.post`, low: *Can soften or turn off the game's own screen effects*) turns the
game's own vignette, blurs and the defeat's darkness down or off:

| Option | The game's effect |
|---|---|
| `vignette` | the darkened corners and edges |
| `depthBlur` | the blur of what is out of focus, far or near, in play and in cutscenes |
| `edgeBlur` | the blur toward the picture's edges |
| `defeatFilter` | the dark that closes in around Link when he is defeated, until only a circle is lit |

Each is how much of the effect is left, from 0 (none) to 1 (the game's own). Leave one out and it is the game's own.

```ts
import gfx from "longshot/gfx";
// (no vignette, half the blur)
const post = gfx.setPost({ vignette: 0, depthBlur: 0.5 });
// (the blur as the game has it; the vignette stays off)
post.set({ depthBlur: 1 });
// (all of it the game's own again)
post.release();
```

- **From the next frame.** The call returns a `PostEffects`, which holds until it is released (`release()`, or a
  `using` block's end) or the mod stops. To fade an effect, call `set()` each frame. Keep one handle and change it:
  a mod has at most 8.
- **All handles multiply.** Two at 0.5, one mod's or two mods', leave a quarter of the effect, and one at 0 is enough
  to turn it off. No load order matters, and no mod can turn up what another turned down.
- **The player's setting comes first.** With *Depth of field* Off in the Insert menu, the game draws no depth blur, no
  edge blur and no vignette, whatever a mod asks.
- **Most of it is in cutscenes.** That is where the game uses the vignette, the edge blur and a strong depth blur. In
  ordinary play its depth blur only starts about a kilometre away. Set `defeatFilter` before Link is defeated: the
  Game Over screen shows a still picture taken with it.
- **Don't expect speed.** With the vignette and both blurs at 0, a cutscene that has them saves a few hundredths of a
  millisecond of GPU time (on an RTX 5080). Ordinary play saves nothing, and an effect at 0.5 costs what the game's own
  does.
- **The two blurs share their softness.** Where a cutscene uses both, a `depthBlur` between 0 and 1 also weakens the
  edge blur, down to almost none near 0. `depthBlur: 0` leaves the edge blur whole. So a `depthBlur` faded to 0 there
  ends with the edge blur jumping back: set it to 0 at once, or fade `edgeBlur` to 0 with it.
- **What stays.** Fades to black, a map's colours and the bloom are other effects.
- **Not above 1.** To make an effect stronger, draw your own with [`gfx.effect`](#the-template).

A number outside 0 to 1, or a name this version does not have, is an `ArgumentError`, and then nothing changes.
`has("gfx.setPost")` says whether this build has it. For [tiled photos](camera.md#tiled-photos), turn both
blurs and the vignette off while the tiles are taken: they are worked out for each tile, and the seams would show.

## The game's particle effects

`gfx.particles` (permission `gfx.particles`, low: *Can hide or change the game's own particle effects*) replaces or
hides the game's own particle effects (sparks, dust, smoke, magic, a sword's swing) by the names the game's effect
links give them:

| Call | What it does |
|---|---|
| `replace(from, to)` | plays the effect `to` wherever the game plays `from` |
| `hide(name)` | plays nothing wherever the game plays `name` |

Each returns a `ParticleRule`, which stands until it is released (`release()`, or a `using` block's end) or the mod
stops. A name may hold `*`, any run of characters: `"Enm_*_Die_Smoke"` takes every enemy's death smoke that is named
that way. A name is 1 to 63 printable ASCII characters with no spaces, a pattern at most 8 `*` and not only `*`; `to` is a
name, with no `*`. A mod holds at most 256 rules, the mods 1,024 together.

```ts
import gfx from "longshot/gfx";
// (every hit's spark played as a sword's, and the enemies' death smoke gone)
const spark = gfx.particles.replace("RctHit_*", "Wpn_Sword_Spark");
gfx.particles.hide("Enm_*_Die_Smoke");
// (the sparks as the game has them again)
spark.release();
```

- **From the next play.** The rules are asked each time the game plays an effect, and a rule holds from the frame
  after the call: an effect already playing (a loop, a trail) goes on until it ends.
- **An endless effect stays.** The game leaves a short effect (a hit's spark, a puff of smoke) to end by itself. Played
  in its place, one that never ends (a flame that burns on) stays where it was made, one more at each play, also after
  the rule is released, until Link leaves the area. For a short effect, choose a `to` that ends by itself.
- **Which wins.** Every mod's rules stand together. Where two rules take a name, the later mod in the load order wins,
  and of one mod's, the rule made later.
- **What `to` can be.** The effect `to` shows only where the game has it loaded: the effects every map loads (a
  hit's sparks, a sword's swing, an enemy's smoke) everywhere, an area's or an enemy's own only where they are.
  Where it is not loaded, the game's own effect plays instead. The rule's `unplayed()` counts those plays since the
  rule was made, and the mod's log says so once a map (once more if every rule with that `to` is released and a new
  one made): `gfx.particles: "Fire_Big" is not loaded here (...)`. A name that begins with `@Blank`, the game's own
  for no effect, is refused: `hide` is the call for that. A test run in the game can assert
  `rule.unplayed() === 0` after the effect played (the fake game loads no effects: always 0).
- **An effect from elsewhere.** To play an enemy's or an area's effect everywhere, add its file to the list of the
  effects the game keeps loaded, with a [typed patch](files.md#typed-patches-changing-keys-not-whole-files) in your
  mod's `patches` folder (no permission; read when the game starts). The name is the file's in the romfs's `Effect/`
  folder, without what follows its first `.`:

  ```json
  { "target": "Effect/EffectFileInfo.Product.110.Nin_Ounce_NVN2.byml.zs",
    "ops": [{ "op": "add", "path": "StaticEsetb/-", "value": "Enemy_Octorok" }] }
  ```

  Each file added stays in memory for the whole session: add only the ones you play.
- **What a hide leaves.** A hidden effect is the game's own "no effect" (an empty name to its links): whatever played it goes
  on as with an effect that has none, and a sound the game plays beside it still plays.
- **What it does not see.** Effects the game makes another way than through its effect links (a model's own glow, a
  light) are not taken, nor is a name that begins with `@Blank`, the links' own for no effect.

The names are the game's: the effect link files (`ELink2/elink2.*.belnk` in the romfs) hold them. `has("gfx.particles")` says whether this build has it.

### The game's effect limit

The game can play 512 of these effects at once. While that many play, every new one is left out, the game's own too,
until others end (nothing crashes, and nothing is logged). The game itself stays far below it; a mod that plays many
long effects, or an endless one in a short one's place, can reach it. One call raises it, in your mod's
[content module](content.md) (the game reads its limits once, as it starts):

```ts
// src/content.ts (mod.toml: content = "src/content.ts")
import { has } from "longshot";
import content from "longshot/content";

if (has("content.particleLimit")) content.particleLimit(1024);
```

- `count` is 512 to 1,024, and it needs the permission **`content.patch`** (low). There is no file to write, and it holds
  for the whole session.
- An effect is made of one or more emitters, whose memory has a size of its own that the call leaves alone: many effects
  of many emitters can fill it first, and new ones are left out then too.
- Of several mods' calls the highest holds: a call never lowers the game's limit, or another mod's.
- Raising it costs memory for the whole session. Each effect that does play costs its CPU and GPU time as ever, so ask
  for what your mod needs.
- `has("content.particleLimit")` says whether this build has it. Ask it first, as above: on a build without it the call
  throws, and a content module that throws leaves all of its mod's content out.

## Testing in the fake game

`gfx.effect()` in the fake game checks what the host checks at the call (the options, the path, the `.glsl` compiled
as the game compiles it, the params by name and size); the template's other rules are the game's alone. A test reads
`game.gfx.effects` (each effect's `shader`, `at`, `params` by name as lists, `enabled`, in the order the renderer runs
them) and plays the renderer with `game.gfx.report(effect, { state, reason, gpuMs })`, which `info()` then returns
(`game.gfx.info(effect.id)` reads it as the mod's handle would). An output effect's (`at: "output"`) also has `passes` (each `{ shader, size,
format, inputs, params, fills }`, `fills` the params the renderer would fill), `hdr`, `nitsFormat`, `order`, `when` and
`split`.

`game.gfx.constants` lists the constant hooks (`scaleConstant`) as the renderer was last given them, each `{ owner,
program, buffer, word, factor, reciprocal }`: a test sets a setting, waits a frame and reads the factors there.

`game.particleName(name)` is the effect the game would play for `name` now, by the particle rules of the last frame (with
every effect loaded): a rule's `to`, `""` where one hides it, else `name`.

`game.gfx.post` is how much of each of the game's own screen effects is left (`gfx.setPost`), every mod's handles
together: `{ vignette, depthBlur, edgeBlur, defeatFilter }`. The fake game draws no picture and has no *Depth of field*
row, so the player's Off is not in it.

`gfx.setReShadeSplit(split)` draws the same before/after line over the player's ReShade preset (the Insert menu's
ReShade row): without the preset left of the line, with it right of it; `null` removes it, as the mod's stop does. It
costs nothing more than the preset (only the right part is copied back) and shows nothing while no preset is on.

## For contributors

The game side's half is `api::services::gfx` (`game/crates/api/src/services/gfx.rs`: the list, its checks), published
to the renderer by `longshot-game::post` (`game_post_passes`, `game_post_report`) and checked against the template by
`longshot-game::spirv`; the renderer takes the shader passes with `gpu/vk/fx_list.h`, checks them again with the template
`gpu/vk/fx_spirv.h` and draws them in `gpu/vk/vk_effects.cpp`; the renderer's rules are
[architecture: screen effects](../dev/reference/architecture.md#screen-effects). Checked by
`api::services::gfx`'s tests and `gpu/vk/tests/fx/`. `RX_VK_FX=0` draws no mod's effect, for an A/B.

The program hooks: `api::services::gfx_programs` (their checks), published by `longshot-game::programs`
(`game_program_hooks`, `game_programs_seen`; the history blend LsVkHost version 73), taken by `gpu/vk/program_hooks.h` (game-free; `tests/program_hooks_test.cpp`
through `gpu/vk/tests/program/hooks.cpp`) and applied by `gpu/vk/vk_program_hooks.cpp` and `vk_draw.cpp`; the renderer's
rules are [architecture: program hooks](../dev/reference/architecture.md#program-hooks).

The particle rules: `games/oot/src/particles.rs` (their checks and order), published by `game_core::particles` for the
site `particles.name`, an inline table rule where the game's effect links read an effect's name; what was read of the
game and how the site answers: [particles](../dev/reference/particles.md).

The game's own screen effects: `api::services::post` (the handles and their product), handed to `game_core::postfx` for
the `postfx.*` sites; what was read of the game and how each site answers: [post effects](../dev/reference/post-effects.md).

### What a game run must confirm

None of the screen effects' part has been seen in a game run yet. One run on each upscaler path (the game's own network, Off, DLSS, FSR 3.1, FSR 4, XeSS;
a 75% and a 50% Render resolution), with [sepia-photo](examples/sepia-photo) and a second effect at
`beforeUpscale`:

1. **The pass order**: `beforeUpscale`'s grade is upscaled (sharp, no shimmer), `afterUpscale`'s sits on the upscaled
   picture, and both stay under the HUD (hearts and buttons in their own colours).
2. **The HUD's place**: nothing drawn after the upscale and before the HUD is lost or doubled; with FSR 3.1 frame
   interpolation, made frames carry the effect and the HUD stays still.
3. **The cost on each upscaler**: `info().gpuMs` and the frame time with and without the effect, at 1080p and 4K output,
   and that the copies add well under a millisecond; with no effect, a frame time inside the 2% band against `main`.
4. **`beforeUpscale` on the RGB9E5 scene** (the game's own tone map, every share): drawn, with no `not drawn` line in
   the log, and an effect that returns its input changes nothing in the picture; with the RGBA16F scene (Native HDR with
   PsychoV35), both points on the RGBA16F picture.
5. **The scene's depth**: an effect with `inputs: ["depth"]` that shows `linearDepth` as grey bands every 10 m. The bands
   sit on the scene's surfaces (walls, the ground) on every upscaler, a band 10 m from Link where an object 10 m away is
   (move the camera), the sky white, no doubled edge; the log has no `is not drawn now` line for it in play, and has one
   on a loading screen or a movie. With DLSS Frame Generation on, the made frames show the bands too.
6. **The Mods tab**: the mod's page lists the effect with its state and GPU time; its switch turns it off and on at once,
   and `info().state` follows.
