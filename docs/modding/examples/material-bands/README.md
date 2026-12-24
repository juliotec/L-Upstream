# Material Bands

This script mod puts [blue bands](../../gfx.md#replacing-a-material) on a rupee's existing mesh.
It uses the player's own pickups. The example ships the fragment shader and the draw selectors.

Use a Longshot build with both material calls. From this folder, run `Longshot.exe mod run` or
`longshot-builder mod run` on Linux. Grant `gfx.shader` and `gfx.material`. Disable other mods
that claim the same pickups before starting.

Find an ordinary green or blue rupee, for example by the stream in Kokiri Forest. Keep it in view
and change **Mods → Material Bands → Material**. You can compare the same pickup without respawning it.

| Choice | Expected result |
|---|---|
| Original | The game shades every pickup. The mod holds no hooks. |
| Preload only | The same picture. The renderer can prepare the shader for the ordinary rupee program in the background. |
| Exact program | Blue bands on the matching opaque pickup. Its background shows through the bands. Other programs keep their usual shading. |
| Wildcard | The same bands on matching geometry across programs, including compatible blended draws. |
| Wrong hash | The wildcard now misses by one digit. The original colour, depth and occlusion should return. |

The [script](src/main.ts) releases the previous selector before registering the next one.
**Preload only → Exact program** keeps the preload alive. **Original** releases both handles.
An uncached variant can need its first draw before the bands appear. Look for
`vk: material: bound shader` with `96 indices` in `longshot_log.txt` to confirm a binding.
The renderer limits repeated messages, so check live changes by eye too.

## Checking the renderer

Repeat on Windows with NVIDIA Vulkan and on Linux with RADV. Record the GPU, driver and build.

1. Use a fresh cache for a cold run and repeat with the cache warm. Compare **Original**,
   **Preload only** and **Exact program** at the same spot. Check again with global illumination
   and reflections switched on and off.
2. Trigger two groups of drops, for example by breaking pots or cutting grass. Switch between
   **Wildcard**, **Wrong hash** and **Original** twice while earlier drops are still visible.
   Check both groups as they fade. A binding with `blended=1` identifies a blended draw.
   The sample outputs alpha one, so a source-alpha fade can look opaque while matched.
3. At a waterline, check that a pickup in front of water stays in front and solid scenery still
   hides it. With **Wrong hash**, watch for a missing pickup or a hole in the scene where the
   depth prepass should have drawn it.

`Longshot.exe mod check --types` checks the script with TypeScript 7 installed.
`Longshot.exe mod shaders` validates [the shader](effects/bands.material.glsl).
`Longshot.exe mod test` exercises selector ownership and repeated switching in the fake game.
The visual and driver checks above require gameplay.
