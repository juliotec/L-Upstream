// Tunic Cycle: Link's Kokiri tunic turns through a few colours, two seconds each, from a key (F9, the keybind setting
// "cycle"); the key again gives the game's green back.
//
// The colours are system/tunic-colours', a library every mod may call (docs/modding/gfx.md#colouring-link): setColour(part,
// "#rrggbb") says what colour a part of Link should be, and null takes the mod's colour back. The library owns the
// renderer's shaders and the pieces' bands, so this mod has no program keys and holds no gfx permission. The player's own
// pick in the menu (Insert > Gameplay > Tunic colours) wins over a mod's; at Original, the mod's colour shows.
// TypeScript: the game compiles src/ as it loads it.

import { after } from "longshot/game";
import { action } from "longshot/input";
import log from "longshot/log";
import { setColour } from "mod:system/tunic-colours";

const COLOURS = ["#dc1634", "#1685ff", "#ffcb28", "#a248ff", "#ffffff"];
/** Seconds of play each colour shows. */
const HOLD = 2;

let step = 0;
let timer: { off(): void } | null = null;

async function next(): Promise<void> {
  const colour = COLOURS[step++ % COLOURS.length]!;
  timer = after(HOLD, next);
  await setColour("kokiri_tunic", colour);
}

async function stop(): Promise<void> {
  timer?.off();
  timer = null;
  step = 0;
  await setColour("kokiri_tunic", null);
}

action("cycle").pressed.on(async () => {
  if (timer) {
    await stop();
    log.info("tunic: the game's green");
  } else {
    await next();
    log.info("tunic: cycling");
  }
});
