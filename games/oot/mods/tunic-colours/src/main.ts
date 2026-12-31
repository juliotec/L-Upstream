import { ArgumentError, ContextError } from "longshot";
import type { BaseColourBand, ProgramHook } from "longshot";
import gfx from "longshot/gfx";
import { caller, running } from "longshot/mods";
import settings, { changed } from "longshot/settings";
import { every } from "longshot/time";

const presets = ["", "#dc1634", "#1685ff", "#ffcb28", "#a248ff", "#ffffff"];
const CUSTOM = presets.length;   // (the choice after the presets)

// Each piece is a part of ootrr's cosmetics table (randomizer/cosmetics/src/colors.rs): the bands of colours that are the
// part, each on the renderer's programs that draw it in this game build (README.md has the keys). A
// band keeps the rest of a program's material as it was: the green cloth turns, the brown leather beside it does not.
// brightness is the part's own mean linear luma, so the part's shading stays around the colour picked. A program takes up
// to four hooks, its layers, each its own band and colour, in the order they were made (a later one over an earlier where
// their bands meet): several parts of one material each take their own colour. A piece with menu: false has no row in the
// menu (mods colour it); a layer that follows another piece shows that piece's colour while its own piece has none.
const CLOTH = { chromaFloor: 3, chromaFull: 12 };
const PLAIN = { chromaFloor: 10, chromaFull: 40 };
const GREEN: BaseColourBand = { hue: 100, width: 45, ...CLOTH, brightness: 0.07 };
/** The programs: young Kokiri tunic (cap, sleeves and hem, then the vest), adult Kokiri (shirt and skirt, hood), its hood's embroidery
 *  and trim; adult Goron and Zora tunics (torso, then hood, sleeves and skirt); the Master Sword (its hilt; its scabbard,
 *  whose program draws the Kokiri Sword's hilt too); the Mirror Shield (frame, mirror) */
// Water selects separate programs, and a camera below the surface a third set (each drawn twice a frame). Keep the wet
// versions after their dry counterparts in each group, and the under-surface ones after the wet.
const KOKIRI = [
  "afa7580f0337ef76", "d8f431bdd24e3ad1", "9de2ac4b06d9df49", "ee32fad0d42b389a", "bfe9ea44070bf69c", "20938063602b8ab2", // young
  "9acf3344aba5ab44", "d1638b4ffa46d928", "5da55ad4976889bd", // young, the vest
  "7cfc5944a7f3d422", "57bc2c53da5bb0f1", "abe968b1e89c8b8b", "0795f9fb56f8bf50", "1b166a62425ebee6", "81933083cd115614", "c5b317dad469914f", // adult
];
const KOKIRI_TRIM = ["05d2df85e6a68ff8", "51e2f29237d97abb", "5a08c5ce2c988a38"];
const GORON = ["4fd48a5fa703090d", "93dd9516b32ede4c", "c71216a1110be7e6", "79ea44250e7c63bc", "0fa8bb08cfefb18b", "1781907d44d02a1a"];
const ZORA = ["714474b2813f5664", "4b2dfaae8a08b2bf", "990ee0dc36adcab5", "e33c0e6f5f875390", "3c633fccc1f90a84", "f23276d7931635d0"];
const WHOLE: BaseColourBand = { chromaFloor: -1, chromaFull: 0, brightness: 0.15 };   // (every pixel of the program)
const MASKS = ["cc6dea46ab9f8aa3", "e87fd70e2e947b3c", "f930bbda98ea43f4"];   // (the scabbard's program again, dry and wet: six masks are draws of it;
//  under the surface the masks have their own program)
const KEATON = ["d4923546e0b7de9b", "f9cf808ac75a7876", "74f6c103ed3f6253"];   // (Keaton's own program, dry, wet and under the surface: the Bunny Hood's face too)
// (the Master Sword's guard and pommel, dry then wet; the scabbard's program, which draws the grip's wrap too, dry then wet:
//  in water each pair has the same draws and vertices, its draw stats on land and in Lake Hylia)
const GUARD = ["81c9d8625f9fe88f", "707644475a9da0f2"];
const WRAP = "cc6dea46ab9f8aa3";
const SCABBARD = [WRAP, "e87fd70e2e947b3c", "f930bbda98ea43f4"];   // (dry, wet, under the surface)
/** draws: the part's own draws of the programs, where they draw other models too: the index count of each of its model's levels of
 *  detail, near to far (`Longshot.exe mod shapes --model <name>.<name>` lists them). Left out: every draw no other part names */
type Layer = { programs: string[]; band: BaseColourBand; draws?: number[]; follows?: string };
const PIECES: Record<string, { layers: Layer[]; menu?: false }> = {
  kokiri_tunic: { layers: [{ programs: KOKIRI, band: GREEN }] },
  goron_tunic: { layers: [{ programs: GORON, band: { hue: 354, width: 20, ...CLOTH, brightness: 0.06 } }] },
  zora_tunic: { layers: [{ programs: ZORA, band: { hue: 222, width: 25, ...CLOTH, brightness: 0.05 } }] },
  // (the hood's trim and embroidery: the Kokiri hood's own program, the tunic's colour until the trim has one; the Goron
  //  and Zora tunics' gold, on their tunics' programs)
  hat_trim: {
    layers: [
      { programs: KOKIRI_TRIM, band: GREEN, follows: "kokiri_tunic" },
      { programs: GORON, band: { hue: 38, width: 12, ...CLOTH, brightness: 0.12 } },
      { programs: ZORA, band: { hue: 45, width: 15, ...CLOTH, brightness: 0.12 } },
    ],
    menu: false,
  },
  // (young: belt, boots, head band; adult: strap and pouch, bracers and boots, the Goron tunic's too)
  leather: {
    layers: [{
      programs: ["23677364611b9855", "c2327ff49d17586a", "c4ed0952c0deaac0", "895803344c2ec122", "9b7252bbe3d926a4", "edebf3150322ed4c",
        "5e42c279d42f11f3", "62c56a2c0e8072f6", "924f6c51887888ec", "83255a6ee1757141", "a598e8f9a8b72fff", "6651aa9c01c51b9b",
        "3732f8aa1361352f", "93a9552ad42f2d27", "f73e52ce90e3fb5e"],
      band: { hue: 25, width: 12, ...CLOTH, brightness: 0.06 },
    }],
  },
  hair: { layers: [{ programs: ["22412f4b555c8582", "d4474e51baeb2570", "2f6dbaa99f56d97a"], band: { ...PLAIN, brightness: 0.45 } }] },
  // The wrap has its own draws (5286 indices near, dry and wet) on the scabbard's program. The guard and pommel have a separate
  // draw. Keep the scabbard's blue band off it even when the hilt colour is cleared.
  master_sheath: { layers: [{ programs: SCABBARD, band: { hue: 225, width: 30, ...PLAIN, brightness: 0.05 }, draws: [7866, 3930, 1962] }], menu: false },
  master_sword: {
    layers: [
      { programs: SCABBARD, band: { chromaFloor: -2, chromaFull: -1, brightness: 0.25 }, draws: [5286, 1896, 1221] },
      { programs: GUARD, band: { hue: 245, width: 35, ...CLOTH, brightness: 0.06 }, draws: [3540, 2142, 930] },
    ],
    menu: false,
  },
  kokiri_sword: { layers: [{ programs: SCABBARD, band: { hue: 25, width: 12, ...CLOTH, brightness: 0.06 }, draws: [8415, 4203, 2103] }], menu: false },
  // (the Deku Shield's red spiral, young and adult: dry, then in water, whichever side of the surface the camera is)
  deku_shield: { layers: [{ programs: ["bb065c63d1414662", "fd3b951dd9b825cb"], band: { hue: 2, width: 14, ...PLAIN, brightness: 0.06 } }], menu: false },
  // (the Hylian Shield's blue field, then its red bird)
  hylian_shield: { layers: [{ programs: ["47e9a235a5464f19", "36f03f0611b61605"], band: { hue: 231, width: 35, ...PLAIN, brightness: 0.04 } }], menu: false },
  hylian_crest: { layers: [{ programs: ["47e9a235a5464f19", "36f03f0611b61605"], band: { hue: 0, width: 8, ...PLAIN, brightness: 0.06 } }], menu: false },
  // (the Mirror Shield: its red frame, and its mirror, a pale rainbow, every pixel of its own program)
  mirror_shield: {
    layers: [
      { programs: ["61e01870385d8518", "ad99a0291079a5e6"], band: { hue: 2, width: 14, ...PLAIN, brightness: 0.05 } },
      { programs: ["4f5d773665bfb339", "13253b61180715cb"], band: { chromaFloor: -1, chromaFull: 0, brightness: 0.3 } },
    ],
    menu: false,
  },
  // (items held in the hand, each program all of one part: every pixel of it. The bow's grip and wraps and the Megaton
  //  Hammer are models of the scabbard's program, dry and wet, each its own draws (Layer.draws), so their layers are their own)
  bow: { layers: [{ programs: ["41e1f38ffffa7571"], band: { chromaFloor: -1, chromaFull: 0, brightness: 0.15 } }], menu: false },
  bow_grip: {
    layers: [{ programs: SCABBARD, band: { chromaFloor: -1, chromaFull: 0, brightness: 0.12 }, draws: [8784, 2499] }],
    menu: false,
  },
  hammer: {
    layers: [{ programs: SCABBARD, band: { chromaFloor: -1, chromaFull: 0, brightness: 0.2 }, draws: [28953, 14472, 7233] }],
    menu: false,
  },
  arrow: { layers: [{ programs: ["12392491ba850e1f"], band: { chromaFloor: -1, chromaFull: 0, brightness: 0.15 } }], menu: false },
  // (its body and hook, its chain, dry then wet)
  hookshot: {
    layers: [{ programs: ["32a3e20eafeda9c6", "586b962cf5ebd165", "6d2b794be5897b58", "88c45f91c97d1e21"], band: { chromaFloor: -1, chromaFull: 0, brightness: 0.15 } }],
    menu: false,
  },
  // (the boots and the Lens, each program all of one part. The masks below are models of the scabbard's program, each
  //  its own draws, except Keaton's and the Bunny Hood's, which are the draws of their own programs)
  // (the Iron Boots, dry then wet: in water each has its own program, the same draw and vertices)
  iron_boots: {
    layers: [{ programs: ["6559312396cab535", "f90a0ff1470dad91", "c6c4d7ac7e856f75", "69c235750430a1be"], band: WHOLE }],
    menu: false,
  },
  hover_boots: { layers: [{ programs: ["b31575ef14156c75", "1e608fe9f6298925", "dc7832450d511444"], band: WHOLE }], menu: false },
  lens_of_truth: { layers: [{ programs: ["e35e45e1fc7b9974", "b2e893ff6135eba6", "8d2f3cd8ccf397dd"], band: WHOLE }], menu: false },
  keaton_mask: { layers: [{ programs: KEATON, band: WHOLE, draws: [9282, 4638, 2316] }], menu: false },
  skull_mask: { layers: [{ programs: MASKS, band: WHOLE, draws: [9204, 4602, 2298] }], menu: false },
  spooky_mask: { layers: [{ programs: MASKS, band: WHOLE, draws: [7458, 3726, 1860] }], menu: false },
  bunny_hood: {
    layers: [
      { programs: ["03556ab9c6b008bc", "0b4800f199930523"], band: WHOLE },
      { programs: KEATON, band: WHOLE, draws: [2646, 2160, 1872, 1704, 1554, 1338, 936, 549, 54] },
    ],
    menu: false,
  },
  goron_mask: { layers: [{ programs: MASKS, band: WHOLE, draws: [6786, 3390, 1692] }], menu: false },
  zora_mask: { layers: [{ programs: MASKS, band: WHOLE, draws: [9528, 4764, 2382] }], menu: false },
  gerudo_mask: { layers: [{ programs: MASKS, band: WHOLE, draws: [10482, 5238, 2616] }], menu: false },
  mask_of_truth: { layers: [{ programs: MASKS, band: WHOLE, draws: [9246, 4620, 2310] }], menu: false },
};

const HEX = /^#[0-9a-f]{6}$/i;

/** Each program's hooks, one for each draw a piece's layer names (0: it names none): on while the piece has a colour, else cleared
 *  (the game's own colour). Never released: a released one's replacement counts as a new shape, and shapes are capped */
type Held = { piece: Piece; draw: number; hook: ProgramHook; on: boolean };
const onProgram = new Map<string, Held[]>();

/** A piece: what shows is the player's pick when there is one (the menu's, not Original), else the colour the latest
 *  running mod set through setColour, else the game's own */
class Piece {
  /** The colour each calling mod set, and when (later is larger) */
  readonly mods = new Map<string, { colour: string; seq: number }>();
  /** The pieces with a layer that follows this one */
  readonly followers: Piece[] = [];
  /** The last colour the piece had that was whole (a half-typed one is none) */
  private last: string | null = null;
  constructor(readonly key: string, readonly layers: Layer[], readonly menu: boolean) {
    if (!menu) return;
    changed.on(key + "_colour", () => this.update());
    // (a colour typed is the colour wanted: it picks Custom, whose change then applies it. The Mods tab shows the hex
    //  row whatever the choice is, so a colour typed there with a preset picked would otherwise do nothing)
    changed.on(key + "_colour_hex", () => {
      const typed = HEX.test(String(settings.get(key + "_colour_hex")).trim());
      if (typed && Number(settings.get(key + "_colour")) !== CUSTOM) settings.set(key + "_colour", CUSTOM);
      else this.update();
    });
  }

  /** The player's colour: null for Original, undefined for a half-typed one (the colour stays as it was) */
  private players(): string | null | undefined {
    if (!this.menu) return null;
    const choice = Number(settings.get(this.key + "_colour"));
    if (!choice) return null;
    const colour = presets[choice] ?? String(settings.get(this.key + "_colour_hex")).trim();
    return HEX.test(colour) ? colour : undefined;
  }

  /** The colour of the latest mod still running, or null; a stopped mod's colour goes */
  private modsColour(): string | null {
    let best: { colour: string; seq: number } | null = null;
    for (const [id, c] of this.mods) {
      if (!running(id)) this.mods.delete(id);
      else if (!best || c.seq > best.seq) best = c;
    }
    return best?.colour ?? null;
  }

  /** Whether mod's colour is the one on screen: no pick of the player's, and the latest set */
  shows(mod: string): boolean {
    const mine = this.mods.get(mod);
    return !!mine && this.players() === null && [...this.mods.values()].every((c) => c.seq <= mine.seq);
  }

  /** The piece's own colour: the player's, a mod's, or null; undefined while the player's is half-typed */
  colour(): string | null | undefined {
    const player = this.players();
    const colour = player !== null ? player : this.modsColour();
    if (colour !== undefined) this.last = colour;
    return colour;
  }

  /** The colour a layer that follows this piece shows: its own, or the last whole one while the player is typing a new one */
  settled(): string | null {
    const colour = this.colour();
    return colour === undefined ? this.last : colour;
  }

  update(): void {
    const own = this.colour();
    if (own === undefined) return;
    for (const layer of this.layers) {
      const colour = own ?? (layer.follows ? pieces.get(layer.follows)!.settled() : null);
      for (const program of layer.programs) this.apply(program, colour, layer);
    }
    for (const follower of this.followers) follower.update();
  }

  private apply(program: string, colour: string | null, { band, draws }: Layer): void {
    let hooks = onProgram.get(program);
    if (!hooks) onProgram.set(program, (hooks = []));
    for (const draw of draws ?? [0]) {
      const mine = hooks.find((h) => h.piece === this && h.draw === draw);
      const own = draw ? { ...band, draw } : band;
      if (colour !== null) {
        if (mine) mine.hook.setTint(colour, own), (mine.on = true);
        else hooks.push({ piece: this, draw, hook: gfx.programs.baseColour(program, colour, own), on: true });
      } else if (mine?.on) mine.hook.clearTint(), (mine.on = false);
    }
  }
}

const pieces = new Map<string, Piece>();
for (const [key, p] of Object.entries(PIECES)) pieces.set(key, new Piece(key, p.layers, p.menu ?? true));
for (const piece of pieces.values())
  for (const layer of piece.layers) if (layer.follows) pieces.get(layer.follows)!.followers.push(piece);
for (const piece of pieces.values()) piece.update();
// (a mod that stops no longer colours: its colour goes at the next look)
every(1, () => { for (const piece of pieces.values()) if ([...piece.mods.keys()].some((id) => !running(id))) piece.update(); });

let seq = 0;

/** The parts whose colour a mod may set: "kokiri_tunic", "goron_tunic", "zora_tunic", "hat_trim", "leather", "hair",
 * "master_sheath", "master_sword", "kokiri_sword", "deku_shield", "hylian_shield", "hylian_crest",
 * "mirror_shield", "bow", "bow_grip", "arrow", "hookshot", "hammer", "iron_boots", "hover_boots",
 * "lens_of_truth", "keaton_mask", "skull_mask", "spooky_mask", "bunny_hood", "goron_mask", "zora_mask", "gerudo_mask" and
 * "mask_of_truth" */
export function parts(): string[] {
  return [...pieces.keys()];
}

/**
 * Sets the calling mod's colour for a part of Link (parts(): the tunics' cloth, the hoods' trim, his leather, his hair,
 * the swords' parts, the shields' parts), as "#rrggbb"; null puts the game's colour back. The Kokiri hood's trim takes
 * the tunic's colour until it has its own. One colour a part a mod: a call replaces the last. The player's own pick in
 * the menu always wins, and the game's colour shows again when the player picks Original and no mod has set one; of
 * several mods, the latest call shows. A mod that stops loses its colours. The first colour of a part may take a moment
 * (the renderer builds its shader once, and again when a part of the same material is coloured for the first time).
 * `shown`: whether this call's colour is the one asked for the part now (no menu pick and no later mod's call outranks
 * it); not whether the part is drawn, equipped, or its shader built or patched.
 */
export function setColour(part: string, colour: string | null): { shown: boolean } {
  const mod = caller();
  if (mod === null) throw new ContextError("system/tunic-colours setColour: for other mods to call (it is keyed by the caller)");
  const piece = pieces.get(part);
  if (!piece) throw new ArgumentError(`part: one of ${parts().join(", ")}`);
  if (colour === null) piece.mods.delete(mod);
  else if (typeof colour === "string" && HEX.test(colour)) piece.mods.set(mod, { colour, seq: ++seq });
  else throw new ArgumentError("colour: #rrggbb, or null");
  piece.update();
  return { shown: colour !== null && piece.shows(mod) };
}
