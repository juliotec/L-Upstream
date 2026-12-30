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
| `upscaler-full` | The network at 100 %, whose output is its input's size | As `upscaler`, without the stand-in |
| `upscaler-share` | The network at one fixed Render resolution. `at`: that resolution in twelfths (8 is 67 %) | Stretches the picture itself where the network is left out (`fixed_share_upscale`), and says so beside the row |
| `aa-edges` | The dispatch that finds the edges for the game's own anti-aliasing | As `aa-weights`, so no edge of an earlier frame is blended |
| `aa-weights` | The dispatch that makes the blend weights of the game's own anti-aliasing | Leaves it out, its image cleared, while the Anti-aliasing row is Off or DLSS draws the upscale (`game_aa_left_out`) |
| `final-pass` | The fragment code of the picture's last pass, with the exposure at `0x38` of its constant buffer 3 | Logs that exposure (`RX_VK_EXPOSURE_LOG`) |

### Surfaces that move by a rule of their own

An upscaler and frame generation need each pixel's motion, which these surfaces' vertices do not say.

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

### Simulated grass

| Role | The program | What the renderer does |
|---|---|---|
| `turf-list` | The compute code that lists the blades in reach. `header`: where constant buffer 0 has the list's address; `cap`: the blades it holds | Leaves it out while the Longshot renderer makes the list |
| `turf-pools` | The compute code that sorts the list into the pools the mesh programs draw. `cap`: the blades a pool holds | Moves the pools to larger buffers of its own (`sim_turf_pool_pass.h`) |
| `turf-blade` | The mesh program that draws a pool's blades of one triangle in the depth pre-pass | Draws the blades' own motion for an upscaler (`dlss_turf.h`) |
| `turf-ribbon` | The one that draws its blades of four | The same |

They name one game's grass, but its *shape* is still the renderer's code: [below](#what-is-still-one-games).

### Programs a driver gets wrong

| Role | The program | What the renderer does |
|---|---|---|
| `unoptimized` | One AMD's Windows driver never finishes building | Builds it there without the driver's optimizer |
| `inline-loads` | Vertex code NVIDIA's compiler gives a wrong load | Inlines its global loads there |
| `mesh-no-cull` | A task shader whose culling hides models in view on Metal | Draws all its meshlets there (`RX_VK_MESH_NOCULL` elsewhere) |
| `new-pass` | One whose draw hangs a Quadro M2000M inside a pass that is open | Ends the pass before it there |
| `skip-without-view` | One that renders into a view the device may not make | Leaves its draws out when they have no target |

## Add a role

Only for something the renderer has to know and cannot tell from the draw itself. First look for that: a rule that goes by what a
program does (its targets' formats, what it samples) finds every game's.

1. Its row in `LS_SHADER_ROLES` (`gpu/vk/game_shaders.h`): the values it needs and no more, and whether the translation depends on it.
2. What the renderer does, asking `program_roles(p)` where draws pass and `game_shaders::table()` elsewhere. A game that names no
   program must cost nothing and miss nothing.
3. Its row in a table above, and the program's line in the package.

## What is still one game's

Some code is written around one game's data without naming a program, so another game has no use for it: the simulated grass, and
parts of ray tracing that read the scene's constant buffers at fixed words. In a game without them their tests never match.

The grass could move out as a whole. It is about 20 files: the record and list layouts (`sim_turf_pool_pass.h`, `dlss_turf.h`,
`shaders/dlss_turf*.glsl`, `host_shaders/turf_population.comp`), the pass that makes the blades (`sim_turf_*.h` and its half in
`vk_draw.cpp`), the pools' private descriptors in the shader recompiler (`shader_info.h`, `spirv_emit_context.cpp`), the motion
(`turf_motion` in `vk_temporal.cpp`) and the settings (`settings/sim_turf.*`). A package can hold no renderer code today, so it
takes, in this order:

1. a way to build a package's C++ and shaders into the renderer (`build-compile`'s and `gen-shaders`' lists read from the package);
2. calls the grass can hang on, which do nothing with no package there: a dispatch about to be recorded (take it over or leave it),
   a storage descriptor bound to another buffer, a recording begun and finished, a pass over a program's IR before its SPIR-V, and
   a draw into the motion image;
3. the menu's rows, which are the package's already (`[own]` in its `game.toml`), read by that code and not by the renderer.
