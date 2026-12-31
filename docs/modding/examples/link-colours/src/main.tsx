// Link Colours: a colour of your own for each tunic, the hoods' trim, Link's leather and hair, the swords' parts, the
// shields' parts, the bow, arrow, Hookshot and hammer, the Iron and Hover Boots, the Lens of Truth and the eight masks,
// from this mod's settings (the Mods tab): a switch a part, and its colour. Switched on, the part takes the colour; off,
// the game's own colour shows again.
//
// The colouring is system/tunic-colours', the library every mod may call (docs/modding/gfx.md#colouring-link):
// setColour(part, "#rrggbb"), and null for the game's colour. It keeps the renderer's programs and each part's band of
// colours, so this mod has no program keys. The player's pick in the built-in menu (Insert >
// Gameplay > Tunic colours) wins over a mod's: leave those rows at Original. The Goron and Zora tunics are the adult's.
// TypeScript: the game compiles src/ as it loads it.

import log from "longshot/log";
import settings, { changed } from "longshot/settings";
import { mount } from "longshot/ui";
import { Button } from "longshot/ui/kit";
import { every, now } from "longshot/time";
import { setColour } from "mod:system/tunic-colours";

const PARTS = ["kokiri_tunic", "goron_tunic", "zora_tunic", "hat_trim", "leather", "hair", "master_sword",
  "master_sheath", "kokiri_sword", "deku_shield", "hylian_shield", "hylian_crest", "mirror_shield", "bow", "bow_grip", "arrow", "hookshot", "hammer",
  "iron_boots", "hover_boots", "lens_of_truth", "keaton_mask", "skull_mask", "spooky_mask", "bunny_hood", "goron_mask", "zora_mask", "gerudo_mask", "mask_of_truth"];

const randomColour = (): string => "#" + Math.floor(Math.random() * 0x1000000).toString(16).padStart(6, "0");

function randomize(): void {
  for (const part of PARTS) settings.set(part, randomColour());
}

mount(
  <Button focusKey="randomize" onPress={randomize} help="Replace every colour with a random hex value. Keep the switches as they are.">
    Randomize colours
  </Button>,
  { surface: "settings" },
);

async function apply(part: string): Promise<void> {
  if (cycling) return;   // (the cycle owns every part's colour while it runs)
  const colour = settings.get(part + "_on") ? String(settings.get(part)) : null;
  const { shown } = await setColour(part, colour);
  if (colour && !shown) log.info(`${part}: the built-in menu's Tunic colours row is set, and it wins over this mod`);
}

// Cycle colours: while the switch is on, every part fades from its colour to a random one over FADE seconds, each
// frame a step, then on to the next, whatever its own switch says. The colours go to the library only, never into the
// settings, so the player's picks come back when it stops.
const FADE = 2;   // (seconds a fade takes)
type Rgb = [number, number, number];
const randomRgb = (): Rgb => [Math.random() * 255, Math.random() * 255, Math.random() * 255];
const hex = (c: Rgb): string => "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");
let cycling: ReturnType<typeof every> | null = null;
function cycle(): void {
  cycling?.off();
  cycling = null;
  if (!settings.get("cycle")) {
    for (const part of PARTS) void apply(part);
    return;
  }
  const fades = new Map(PARTS.map((part) => [part, { from: randomRgb(), to: randomRgb() }]));
  let start = now();
  const step = () => {
    let t = (now() - start) / (FADE * 1000);
    if (t >= 1) {   // (the next fade starts where this one ended)
      for (const f of fades.values()) f.from = f.to, f.to = randomRgb();
      start = now(), t = 0;
    }
    const e = t * t * (3 - 2 * t);   // (smoothstep: no jolt where one fade meets the next)
    for (const [part, f] of fades)
      void setColour(part, hex([0, 1, 2].map((k) => f.from[k]! + (f.to[k]! - f.from[k]!) * e) as Rgb));
  };
  step();
  cycling = every(1 / 60, step);   // (at most once a frame)
}
changed.on("cycle", cycle);

for (const part of PARTS) {
  changed.on(part + "_on", () => apply(part));
  changed.on(part, () => apply(part));
  void apply(part);
}
if (settings.get("cycle")) cycle();
