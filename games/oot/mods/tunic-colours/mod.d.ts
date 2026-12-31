// The published declarations of system/tunic-colours 1.3.0, written by longshot-mod types (typescript 7.0.2) from its manifest's "exports".
// A call to another mod is asynchronous: each export returns a Promise (docs/modding/mods-together.md).
declare module "mod:system/tunic-colours" {
  /** Sets the calling mod's colour for a part of Link (parts(): the tunics' cloth, the hoods' trim, his leather, his hair,
   *  the swords' parts, the shields' parts), as "#rrggbb"; null puts the game's colour back. The Kokiri hood's trim takes
   *  the tunic's colour until it has its own. One colour a part a mod: a call replaces the last. The player's own pick in
   *  the menu always wins, and the game's colour shows again when the player picks Original and no mod has set one; of
   *  several mods, the latest call shows. A mod that stops loses its colours. The first colour of a part may take a moment
   *  (the renderer builds its shader once, and again when a part of the same material is coloured for the first time).
   *  `shown`: whether this call's colour is the one asked for the part now (no menu pick and no later mod's call outranks
   *  it); not whether the part is drawn, equipped, or its shader built or patched. */
  export function setColour(part: string, colour: string | null): Promise<Awaited<{ shown: boolean; }>>;
  /** The parts whose colour a mod may set: "kokiri_tunic", "goron_tunic", "zora_tunic", "hat_trim", "leather", "hair",
   *  "master_sheath", "master_sword", "kokiri_sword", "deku_shield", "hylian_shield", "hylian_crest",
   *  "mirror_shield", "bow", "bow_grip", "arrow", "hookshot", "hammer", "iron_boots", "hover_boots",
   *  "lens_of_truth", "keaton_mask", "skull_mask", "spooky_mask", "bunny_hood", "goron_mask", "zora_mask", "gerudo_mask" and
   *  "mask_of_truth" */
  export function parts(): Promise<Awaited<string[]>>;
}
