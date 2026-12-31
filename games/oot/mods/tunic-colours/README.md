# Tunic colours (`system/tunic-colours`)

A system mod.

Changes the colour of parts of Link's clothing and hair before the game lights them, so shadows, time of day and fog
stay right. Each piece has a preset (Original, Crimson, Azure, Gold, Violet, White) or Custom with a `#rrggbb` colour.
Original clears the piece's colour and keeps its hooks; a program whose parts are all at Original is drawn with the game's
own shader. The first change of a piece may pause the game for a moment while the renderer builds its shader; a change
after that is no new shader.

A piece is a part of ootrr's (the randomizer's) cosmetics table (`randomizer/cosmetics/src/colors.rs`): a band of
colours (a hue, a chroma, a brightness) on the renderer's programs that draw it, so only the part turns: the Kokiri
tunic's green cloth and not its brown leather. The pieces, in `src/main.ts`:

- **Kokiri tunic**: the green cloth, young (cap, sleeves, vest and skirt) and adult
  (shirt, skirt, hood). The Kokiri hood's trim takes its colour until a mod gives the trim one.
- **Goron tunic**, **Zora tunic**: the adult's cloth (torso, then hood, sleeves and skirt). Their gold trim is the
  mod-only `hat_trim`'s.
- **Leather**: belts, the strap and pouch, bracers and boots, young and adult.
- **Hair**: young and adult (one program).
- Mod-only parts (no menu row): `hat_trim`, the swords, shields, bow, arrow, Hookshot, Megaton Hammer, the Iron and
  Hover Boots, the Lens of Truth and the eight masks (`keaton_mask`, `skull_mask`, `spooky_mask`, `bunny_hood`,
  `goron_mask`, `zora_mask`, `gerudo_mask`, `mask_of_truth`)
  (`parts()`). On land, `master_sword` colours the Master Sword's grip wrap, guard and pommel together.

Program keys are the renderer's for this game build; a piece whose program is not drawn does nothing. Water draws with
programs of its own, so each piece names the dry and the wet. Pieces that share a program (a tunic's cloth and its trim,
a shield's field and crest, the scabbard and the hammer) are layers of it, up to four; a part whose colour the game
draws as one model of several in a program names that model's draws, by the index count of each of its levels of detail
(`Longshot.exe mod shapes --model Item_Hammer.Item_Hammer` lists them). So does every
item of the scabbard's program, and a colour on one leaves the others the game's.

## Program keys

Of this game build (`src/main.ts` has every one, those with the camera under the water's surface too).

| Part | Dry | In water |
|---|---|---|
| Young: cap / sleeves and hem / vest | `afa7580f0337ef76` / `d8f431bdd24e3ad1` / `9acf3344aba5ab44` | `9de2ac4b06d9df49` / `ee32fad0d42b389a` / `d1638b4ffa46d928` |
| Young: belt, boots, head band | `23677364611b9855` | `c2327ff49d17586a` |
| Adult, Kokiri tunic: shirt and skirt / hood / hood trim | `7cfc5944a7f3d422` / `57bc2c53da5bb0f1` / `05d2df85e6a68ff8` | `abe968b1e89c8b8b` / `0795f9fb56f8bf50` / `51e2f29237d97abb` |
| Adult: strap and pouch / bracers and boots | `c4ed0952c0deaac0` / `895803344c2ec122` | `5e42c279d42f11f3` / `62c56a2c0e8072f6` |
| Adult, Goron tunic: torso / hood, sleeves, skirt | `4fd48a5fa703090d` / `93dd9516b32ede4c` | `c71216a1110be7e6` / `79ea44250e7c63bc` |
| Its strap and pouch / bracers and boots | `9b7252bbe3d926a4` / `edebf3150322ed4c` | `924f6c51887888ec` / `83255a6ee1757141` |
| Adult, Zora tunic: torso / hood, sleeves, skirt hem | `714474b2813f5664` / `4b2dfaae8a08b2bf` | `990ee0dc36adcab5` / `e33c0e6f5f875390` |
| Hair, young and adult | `22412f4b555c8582` | `d4474e51baeb2570` |
| Hookshot and Longshot: body and hook / chain | `32a3e20eafeda9c6` / `586b962cf5ebd165` | `6d2b794be5897b58` / `88c45f91c97d1e21` |
| Master Sword's guard and pommel (3540 indices near) | `81c9d8625f9fe88f` | `707644475a9da0f2` |
| Deku Shield | `bb065c63d1414662` | `fd3b951dd9b825cb` |
| Scabbard, Kokiri Sword's hilt; the wrap, hammer, bow grip and six masks by their index counts | `cc6dea46ab9f8aa3` | `e87fd70e2e947b3c` |

Known and not coloured: young undershirt trim `256920bd98682900`, skin `0842c9c7a2ea271a`, face `6ef52a0afe08a594`, sword
sheath and strap `e55c305c407517fd`; adult forearms and trousers `b514244366ce4b59`. Not found yet: the Zora tunic's
leather, the Biggoron Sword, the gauntlets.

The code of the Zora hood's two programs does not tell their red, green and blue apart, so the log calls their order a guess.

To find a part's program: `RX_VK_DRAW_STATS` lists the programs a scene draws, and `RX_VK_SKIP_FILE` (read again
while the game runs) leaves one out; its part shows white.

## Settings and keys

Under Gameplay, Tunic colours, kept in `longshot_options.ini` (`"store": "options"`), not part of a preset:

- `kokiri_tunic_colour`, `goron_tunic_colour`, `zora_tunic_colour`, `leather_colour`, `hair_colour` (choice, Original)
  and each with `_hex` (text, `#ff8000`, shown with Custom).

## API and permissions

- `longshot/gfx`' `programs.baseColour(program, colour, band)` and the handle's `setTint` and `clearTint`, under
  **`gfx.constants`**. Only a system mod may call them: other mods call this one's `setColour`.
- `longshot/settings`: its own settings.

## Sites and hooks

One base-colour program hook per program key of a piece, made at its first colour and then kept: cleared while the piece
is at Original.

## Testing

```sh
Longshot.exe mod test games/oot/mods/tunic-colours
```

## Why it is built in

The colours are a setting of the game, on in every profile, and the program keys belong to a mod, not the renderer.
