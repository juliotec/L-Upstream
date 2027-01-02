# A game's own shader programs

The renderer translates and draws every program of a game the same way. For a few it does more: it takes a program's place
(the game's own upscaler), finds a surface's motion that no vertex says (flowing water), or works around one driver's fault.
Such a program is known by its key alone, so the two halves are kept apart:

- **the renderer has the mechanism**, under a *role* (`gpu/vk/game_shaders.h`, `LS_SHADER_ROLES`), and names no program;
- **the game's package names its programs**, in `games/<id>/shaders.txt`. A game with no such file has no program with a role:
  nothing is taken over, and nothing is asked at a draw but one bit.

A line of the file is a role, a key and the role's values in their order; `#` begins a comment, which says what the program is and
how it was found:

```text
<role> <key, 16 lower-case hex digits> [<value>=<number>[:<number>]]...
```

The builder hands the lines to the game at every start, its shader preparation too, in `LONGSHOT_GAME_SHADERS`
(`build_core::game_env`); the log then says `vk: the game's package names <n> shader programs`, and names a line it did not
take. A program's roles are looked up once, at its first draw (`program_roles`), so a draw asks one bit. A role that changes how
a program is translated is part of the program cache's stamp: such a line changed, the programs are translated again.
`gpu/vk/tests/program/game_shaders.cpp` reads every package's file, and `tests/repo/tests/program_keys.rs` refuses a key in the
renderer's own code.

## The roles

The key is the program's, as the log prints it (`program <key>`), or where the table says so the code's of one of its stages
(`vk: a draw without a program`, `RX_VK_SKIP_PROG`'s line and `RX_VK_DRAW_STATS` list them, `<stage>:<key>`): many programs can
share a stage.

### The game's own passes

| Role | The program | What the renderer does |
|---|---|---|
| `upscaler` | The network that upscales the 3D to the picture at any resolution but those below | Knows it as the scene's upscale: DLSS, FSR and XeSS take its place. Runs it where a GPU's other networks are left out, or stands a fast upscale in for it where the matrix multiplies run in software (`game_upscale_policy.h`) |
| `upscaler-full` | The network at 100 %, whose output is its input's size. Or the last draw of the game's anti-aliasing, in a game that has no upscale there and writes the picture by that draw. Or the one draw that puts the 3D into the picture at every size, in a game that [draws a smaller 3D into the same targets](upscalers.md#a-game-that-draws-a-smaller-3d-into-the-same-targets) | As `upscaler`, without the stand-in. An engine takes the draw's place too, from its first texture into its target, while that is the picture's size |
| `upscaler-share` | The network at one fixed Render resolution. `at`: that resolution in twelfths (8 is 67 %) | Stretches the picture itself where the network is left out (`fixed_share_upscale`), and says so beside the row |
| `upscale-output` | The network whose dispatch a stand-in replaces, where the pass binds other images it can be mistaken for. `slot`: the pass's image binding it writes | Names where the stand-in's linear stretch goes. Without it the largest image bound in the pass is used, which is wrong where the game binds a larger unrelated image in the same pass. A pass so named is stood in for at 100 % too, where its input is its output's size (so is, with no line, one that carries on what the game's own DLSS made in the frame) |
| `linear-input` | An `upscaler` or `upscaler-full` whose input is linear light. The others' is its square root, which they square back | Takes the square root before an engine gets it |
| `aa-edges` | The dispatch that finds the edges for the game's own anti-aliasing | As `aa-weights`, so no edge of an earlier frame is blended |
| `aa-weights` | The dispatch, or the draw into a target the game has cleared, that makes the blend weights of the game's own anti-aliasing | Leaves it out (a dispatch's image cleared) while the Anti-aliasing row is Off or DLSS draws the upscale (`game_aa_left_out`) |
| `ssao` | A compute dispatch of the game's screen-space ambient occlusion (generate or blur) writing an R8 image | Leaves it out (output cleared to `1.0`) while the Ambient occlusion row is Off and ray-traced AO does not own the image (`ssao_left_out`) |
| `final-pass` | The fragment code of the picture's last pass, with the exposure at `0x38` of its constant buffer 3 | Logs that exposure (`RX_VK_EXPOSURE_LOG`) |

### Surfaces that move by a rule of their own

An upscaler and frame generation need each pixel's motion, which these surfaces' vertices do not say.
Characters are not listed here: their programs change with the place, and the renderer knows them by their vertex inputs
([upscalers](upscalers.md)).

| Role | The program | What the renderer does |
|---|---|---|
| `motion-capture` | One whose vertices move by a rule of their own (hair in the wind) | Captures its draws' corners and draws their move into the motion image (`vk_temporal.h`, the motion capture) |
| `mesh-capture` | The same for a mesh program | The same, by a patched copy of its stages (`mesh_capture_spirv.h`; its payload has to be read first: that file says why) |
| `flow-water` | Water whose ripples and foam follow a flow map. `map`, `foam`: the bindings of the flow map and of the foam mask. The others: the binding and the word (`9:81`) of the time, of each layer's strength and of the value its rate is made of, and of the foam's scale | As `motion-capture`, with the ripples' own slide on top (`vk_draw.cpp`, `FlowWaterValue` has the formula) |
| `uv-scroll` | A surface whose texture scrolls along V in two layers. `time`, `speed-a`, `speed-b`: the binding and the word of the clock and of each layer's speed | As `motion-capture`, with the scroll on top |

### Ray tracing

| Role | The program | What the renderer does |
|---|---|---|
| `light-mask` | The draw that completes the scene's light mask; a game may have one for each kind of place. `light`: the bounced light's strength; `rays`: how far a bounce looks, in metres | Tunes the ray-traced light for the place (`vk_rt_gi.cpp`). One not listed takes the defaults and is logged |
| `falling-leaves` | Particles that cast no shadow in the game | Captures them for the sun's rays |
| `terrain-layer` | The vertex code of a layer of the terrain. `height`: what it adds to the height, in metres | Traces the layer where it is drawn |
| `gem` | A surface that multiplies its texture by a tint and adds a sphere map (`c5[32..34]`, `c5[106]`) | Gives its reflection that colour and light (`material_tint`, `tinted_sheen`) |

### Text

| Role | The program | What the renderer does |
|---|---|---|
| `letters` | One that draws letters from a texture that keeps them as pictures of their coverage. `coverage`: the channel it is in, 0 to 3; `border`: 1 when that channel holds each letter with its border, the border in its lower half and the letter in its upper one, else 0 | Gives a letter drawn larger than it is kept an edge one pixel wide ([letters](#letters)) |

### Programs a driver gets wrong

| Role | The program | What the renderer does |
|---|---|---|
| `unoptimized` | One AMD's Windows driver never finishes building | Builds it there without the driver's optimizer |
| `inline-loads` | Vertex code NVIDIA's compiler gives a wrong load | Inlines its global loads there |
| `mesh-no-cull` | A task shader whose culling hides models in view on Metal | Draws all its meshlets there (`RX_VK_MESH_NOCULL` elsewhere) |
| `new-pass` | One whose draw hangs a Quadro M2000M inside a pass that is open | Ends the pass before it there |
| `skip-without-view` | One that renders into a view the device may not make | Leaves its draws out when they have no target |
| `fog-temporal` | Volumetric fog light-injection compute program whose `c0[3]` holds the frame counter | Enables opt-in temporal reprojection and depth-sentinel skipping (`RX_VK_FOG_TEMPORAL`) |

### The package's own

| Role | The program | What the renderer does |
|---|---|---|
| `own` | One the package's own rendering is about. Written `own:<tag>`, the tag and the values' names the package's to choose | Calls the package's code at its dispatches or draws ([a game's own rendering](game-renderer.md)) |

## Letters

A game that keeps its letters as coverage pictures drew them for one screen: enlarged for a larger one, a plain linear sample
makes every edge as many pixels wide as the letter is enlarged by. A program of the role `letters` gives them an edge one pixel
wide again (`gpu/vk/eden/shader_recompiler/ir_opt/letters_pass.h`), by the enlargement at each pixel, so any output size, Render
resolution and Aspect ratio is right, and so is a text that grows as it moves. The strokes keep their thickness, colours and fades
stay the game's, and at 1:1 and below the picture is the game's own. `RX_VK_LETTERS=0` turns it off, to compare.

The program is not enough: an interface's program draws pictures as well. The package says which texture holds letters **and nothing
else**, with `host_sys::textures::letters` at a hook site where the game writes into it; a
texture nobody named is drawn as before. The key is the program's own, not a stage's. The texture may be a 2D one or an array of
them, sampled plainly (no bias, offset or level given by the program).

How to find it: dump a frame with text (`RX_VK_DUMP_ARGS=1`, and `RX_VK_DUMP_SAMPLED` for the pictures a program samples). The
program that draws the letters samples one texture with many small letters in it; its translation (`RX_VK_IR=<key>`) says which
channel is read and what is done with it. A program that compares the value with a half and draws something else below it has the
border there: `border=1`. Then find where the game makes or fills that texture, for the hook site.

A game that makes its letters from outlines at the size it draws them, or keeps distances in place of coverage, needs none of this.

## Add a role

Only for something the renderer has to know and cannot tell from the draw itself, and that another game could have: what only one
game draws is its package's [own rendering](game-renderer.md). First look for that: a rule that goes by what a
program does (its targets' formats, what it samples) finds every game's.

1. Its row in `LS_SHADER_ROLES` (`gpu/vk/game_shaders.h`): the values it needs and no more, and whether the translation depends on it.
2. What the renderer does, asking `program_roles(p)` where draws pass and `game_shaders::table()` elsewhere. A game that names no
   program must cost nothing and miss nothing.
3. Its row in a table above, and the program's line in the package.

## What is still one game's

Parts of ray tracing read the scene's constant buffers at fixed words, without naming a program. In a game without them their
tests never match.
