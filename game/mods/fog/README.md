# Volumetric Fog (`system/fog`)

The settings of the Volumetric Fog page, on the Graphics tab.

- **Disable volumetric fog** (`fog_volumetric_off`) is any game's that has such fog. A package that can leave it out shows the page
  (`fog_settings` in its `[own]` pages) and reads the value from the game's settings snapshot.
- The preset and the Ground and Sky layers' values are one game's, listed as its own in
  [its package](../../../games/oot/game.toml). That game keeps the global and per-area profiles, and sends the active values
  to the Vulkan renderer through the snapshot.
