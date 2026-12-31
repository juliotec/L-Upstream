# Button prompts (`system/prompts`)

A system mod, always on: the button prompts' textures and layouts changed where the game keeps them while it runs
(#2434).

The host builds the prompts' files at the start (`host/prompts.c`: the face, the controls, the files served from
`cache/prompts/`) and chooses the runs a change writes. This mod owns what reaches the game's memory:

- [`prompt-files`](../../../../game/crates/prompt-files/README.md), every game's: what the builder keeps of the game's files
  (`prompts/<file>.base`), the patch of a file as it streams out of the RomFS (the files served), and a change's runs written
  over a file in the game's memory.
- `live.rs`: the textures' memory pool, known by bytes no run writes (a mod's own copy: by the header before its
  data), from the host's events as the game makes and finalizes its NVN memory pools (`game_prompts_pool`,
  `game_prompts_pool_gone`, from `host/nvn_native.c`); the layouts where the host found them; a change's runs written
  there, the game's own bytes put back first.
- `over.rs`: a mod's own copy of either file: what of it is still the game's, and where (below).

## A mod's own textures or layouts

A mod may bring its own `UI/Layout2Archive/Common.Product.100.Nin_Ounce_NVN2` files (new item icons, a menu page). The
prompts change only what such a mod left as the game has it, and nothing the mod drew or laid out:

- **The textures** (`.bntx.zs`) are served as the mod has them. Each of the prompts' textures is found by its name in the
  mod's file, wherever the mod's tool put it, and is drawn on in the game's memory once the game loaded it, when its
  format and size are the game's and every byte the prompts write there is the game's. Each ocarina note and each letter
  beside Talk is judged alone; the controls page's textures together. A change of the controller or the controls follows
  as usual.
- **The layouts** (`.blarc.zs`) are served from a copy (`cache/prompts/Common.mod.blarc.zs`) with the prompts' changes in
  every layout the mod left as the game's, found by name wherever the mod's archive has it. The shapes round a note the
  mod drew itself stay too. The copy is made once for a mod's file and the controls: a later start knows the file by its
  hash and unpacks nothing (`Common.mod.blarc.key`; what was found in the file is in `Common.mod.blarc.base`).
- **The font** (`.bfotf.zs`) a mod brings is the mod's: the texts' icons are its own, and the ocarina hint keeps the
  game's spacing.

The log says once per file which of the prompts' pictures and layouts were left as the mod has them. With no such mod
none of it runs.

Where no System page was prepared at the start (it keeps the prompts until a restart), as with such a mod, one that
replaces the font or the language file, or a start with the keyboard's prompts, the prompts change at once, also while
a song sheet shows. An open sheet keeps the layouts it was opened with, so there each note's shadow, flash and ripple
are always drawn from the note's own picture, not in the Switch button's shape.

The swap is GPU data with no guest code point, so it is no site: the host's memory-pool HLE tells the mod.

The texts' icons (the font, the text boxes' codes) are the core's engine callbacks on `text.boxDraw`,
`text.boxLayout` and `font.glyphRender` (`games/oot/crates/game-core/src/prompts.rs`).

## Settings

None of its own. The Button prompts row is the Controls mod's (`button_prompts`); the host reads it.

## API and permissions

A Rust system mod with no site and no permission: the host's events reach it through `game.h`
(`longshot-game/src/sysmods.rs`).

## Testing

```sh
cargo test -p sysmod-prompts
Longshot.exe mod check games/oot/mods/prompts
```
