# The title screen

`game.titleMenu` (permission `ui.titlemenu`, "Can change the title screen's logo, video and music, replace its
Continue, choose which of your saves it loads and add an entry of its own to the title screen's list") lets a mod:

- take over the title screen's **Continue**, to show a save list of its own and load the save the player picks there;
- add **an entry of its own** to the title's list, under Continue or New Game and Options, with the presses it gets;
- show **its own logo, video and music** in place of the game's.

**A campaign needs no code for its logo, video and music**: it names the files in its `mod.toml`
([a title screen of its own](campaigns.md#a-title-screen-of-its-own)), and this page says what each file must be. The
calls below are for any other mod, and for changing them while the game runs.

Any mod can use them. Ask `longshot.has("game.titleMenu.setLogo")`, and the same for `setVideo` and `setMusic`, for
the running game's support for each. Every function is in [the reference](reference.md#titlemenu).

- [Continue, taken over](#continue-taken-over)
- [An entry of your own](#an-entry-of-your-own)
- [Your logo](#your-logo)
- [Your video](#your-video)
- [Music](#music)
- [Testing](#testing)
- [How the game side does it](#how-the-game-side-does-it)

## Continue, taken over

```tsx
import { titleMenu } from "longshot/game";
import { saves } from "longshot/storage";
import { Text, Window, mount } from "longshot/ui";
import { Button } from "longshot/ui/kit";

const button = titleMenu.replaceButton("continueGame");

button.pressed.on(() => {
  // [{ slot: 0, savedAt: 1767225600, playTime: 37800 }, ...]; past slot 12 the game cannot load yet (below)
  const files = saves.slots().filter((f) => f.slot <= 12);
  const menu = mount(
    <Window title="Choose a file" width={600}>
      {files.length === 0 ? <Text>No file this menu can load.</Text> : null}
      {files.map((f) => (
        <Button key={f.slot} onPress={() => { menu.unmount(); button.load(f.slot); }}>
          {`File ${f.slot + 1}`}
        </Button>
      ))}
    </Window>,
    { open: true, focus: true },
  );
});
```

It needs the permissions `ui.titlemenu`, for `saves.slots()` `state.read`, and for the window `ui.window`. With
`"jsxImportSource": "longshot/ui"` in the mod's `tsconfig.json`, as [Mods' UI](ui.md) has it.

- **Released, the button is the game's again**, as it is when the player takes the permission back: Continue opens the
  game's own save list.
- **With no save there is no Continue**: the title's first button is New Game, which stays the game's.
- **One mod at a time** has the button: a second `replaceButton` throws `LimitError`.
- **Your menu.** Pressing the button does nothing in the game: the title stays under whatever the mod shows. A
  [`Window`](ui.md#windows-and-the-games-input) mounted with `focus: true` takes the controller while it is open.
- **`load(slot)` works after a press**, from the menu that press opened, until the player chooses another button or
  leaves the title. Otherwise it throws `ContextError`. A slot with no save the game can load is left, with a line in
  the log.
- **`saves.slots()`** lists the Normal Quest's slots that hold a save, in the saves the game plays with, numbered as
  the game counts them (0 to 49 with the Save slots mod). Past the first six a slot's number is not its folder's: slot 6
  is the folder `slot_12`. Master Quest saves are not listed yet.
  Each gives when it was saved (`savedAt`) and the seconds played on it (`playTime`, the game's own count:
  `game.flags.get("PlayReport_PlaySecond")` is the loaded save's, live). `playTime` is null for a save it cannot
  read, and absent in an older Longshot: test it with `== null`, or name `storage.saves.slots.playTime` in the manifest's `requires` to load only where it is.
- **Only slots 0 to 12 load for now**: the game has room for 13 saves' pictures and treats the rest as unloadable, in
  its own list too ([#3509](https://git.magicbean.dev/MagicBeanDev/Longshot/issues/3509)). `load` leaves a slot past
  them, with a line in the log.
- `longshot.has("game.titleMenu.replaceButton")` is false in a game build whose hook sites for it are not placed.

Copying, erasing and starting a new game from a mod's menu are not here yet.

## An entry of your own

`setEntry(label)` shows an entry with that text under the game's buttons (1 to 60 characters, no control characters:
`ArgumentError` otherwise); calling it again changes the text in place. While the entry has the focus, A, left and right
come to your mod as `entryPressed`, not to the game. With `setCapture(true)` (a choice being made on the entry) B, up
and down come too, so the focus stays on it until your mod ends the choice; the focus moving away (`entryFocusChanged`)
turns the capture off. The left stick pushed a way is that way's press, and the game doesn't read it. A press that ends
the choice or removes the entry (B to cancel) stays yours until the button is let go. A button already held as the focus
comes is no press until it is let go and pressed again. A press comes after the input's own events: an
[action](input.md) on the same button hears it first. The entry shows only while the title's list does: not while the
title is skipped, nor on the file list. `entry()` says its text, whether it shows and has the focus, and the capture.

The list has one place for a mod's entry: the first mod to set one has it until it calls `removeEntry` or stops, and
meanwhile another mod's `setEntry` answers `false`. Continue is held on its own (above): one mod may have Continue while
another has the entry.

```ts
import { titleMenu } from "longshot/game";

const modes = ["Normal", "Hard", "Hero"];
let shown = 0;
let choosing = false;
const show = () => titleMenu.setEntry(choosing ? `< ${modes[shown]} >` : modes[shown]);
titleMenu.entryPressed.on(({ button }) => {
  if (button === "a") {
    choosing = !choosing;
    titleMenu.setCapture(choosing);
  } else if (choosing && (button === "left" || button === "right")) {
    shown = (shown + (button === "left" ? modes.length - 1 : 1)) % modes.length;
  }
  show();
});
titleMenu.entryFocusChanged.on(({ focused }) => { if (!focused) { choosing = false; show(); } });
show();
```

`longshot.has("game.titleMenu.setEntry")` is false in a game build whose menu screens' hook is not placed, or whose
text boxes Longshot doesn't know yet.

## One mod at a time: the look

The logo, the video and the music are one mod's at a time: the first to set any of them holds them until it has put
them all back (`resetLogo`, `resetVideo`, `resetMusic`) or stops. Meanwhile another mod's `setLogo`, `setVideo` and
`setMusic` answer `false`, so two mods never fight over them, and when their holder stops everything goes back to the
game's own. Continue is held on its own (above): one mod may have Continue while another has the look.

A campaign that gives a title screen in its `mod.toml` ([`[campaign.titleScreen]`](campaigns.md#a-title-screen-of-its-own))
holds them for the whole of every run that plays it, from before any mod's code runs. Its own code can change them or put
them back; its files show again when that code stops or loses `ui.titlemenu`.

## Your logo

`setLogo("art/logo.png")` shows a PNG of your mod's folder in place of the game's logo, in every
language; `resetLogo()` puts the game's back. The image keeps its proportions: it is centred on the logo's place and
padded, never stretched, so make it about the game's logo's shape (1.3 times as wide as high) and at most 4096 pixels a
side. The game's gold glow, shimmer and smoke around its logo are left out while yours shows: draw a glow of your own
into the image. An image whose data is damaged leaves the game's logo whole; the log says so. In a language whose logo,
or a part of it, a texture pack replaces, the pack's logo stays; the log names those languages as the game starts.

A mod can change the logo 100 times until the game is closed (setting the image that already shows is no change; a mod
that sets it as it starts uses one each time you reload it). After that `setLogo` throws `LimitError`, the log says so,
and the logo set last stays; `resetLogo` always works.

```ts
if (!titleMenu.setLogo("art/logo.png"))
  log.info("the title screen is another mod's, or its logo cannot be swapped in this start");
```

The logo can be swapped only when the game found its textures as it started: it does when a mod of yours that lists
`ui.titlemenu` loads, or waits only for the player to allow it, or when the campaign played gives a logo in its
`mod.toml`. A mod turned on later waits for the next start
(`setLogo` answers `false` until then). Your image is decoded on the player's PC; nothing of the game's logo is in your mod.

## Your video

`setVideo("title/title.webm")` plays a video of your mod's folder in place of the title's, from the next time the title
starts playing it: set before the title shows (in your mod's start, or at its first title frame), it is the title's
from the start. `resetVideo()` puts the game's back, again from the title's next start. The game decodes it as it does
its own movies, so make it what they are:

| | |
|---|---|
| Container | WebM (`.webm`) |
| Video | AV1, 8-bit 4:2:0, 1920x1080, 60 frames a second (constant) |
| Sound | none (the title's music is its own: [Music](#music)) |

`setVideo` checks the file's start and throws `ArgumentError` for another kind (an MP4, a Matroska `.mkv`, VP9, more than
8 bits a colour, a picture over 1920x1080 or not 16:9, a file that leaves out its codec, colours or size). From an MP4,
with FFmpeg:

```sh
ffmpeg -i title.mp4 -an -vf "setpts=N/(60*TB)" -r 60 -pix_fmt yuv420p -c:v libsvtav1 -preset 6 -crf 30 -g 321 title.webm
```

(`setpts` makes a 59.94 fps video 60 without a dropped or doubled frame, 0.1 % faster; with no sound track nothing
drifts. `-crf` is the quality: lower is better and bigger.) The game's own title video is about 99 s; a longer one plays
whole.

## Music

`setMusic("title/title.ogg")` plays an Ogg Vorbis or WAV file in place of the title's music, made the game's own
stream on the player's PC (on a thread of its own, about a second and a half for a few minutes of music, then kept in
the game folder's `modcache/title-screen/`, so the next start makes nothing; four more, the ones used last, stay there).
Until it is made, the game's music plays.
`true` means it was asked for: a damaged file is found out after the call, the log says why, and the game's music plays.
Asking again for the same file changes nothing. The title's stream doesn't loop, so your music is played once.

The title's music in this game is a 6-channel stream of Opus: Longshot encodes your music with the game's own Opus
encoder, your left and right on its channels of pan 0 and 1 (left and right), the others silent. Each channel is put
at the same place in the file as the game's own channel, at the constant bitrate that fills the room between them (the
title's: 64.4 kb/s a channel, the game's own): the title's prefetch (below) keeps the game's channel table, and the
game reads each channel on from the place that table names, in whichever file is served. The title plays its first
second from a prefetch in its event's sound archive, which is silence and which a mod's file does not replace, so your
music starts after that second. The stream keeps the game's length, the title movie's (98.6 s): a longer file is cut
there with a half-second fade, a shorter one ends in silence. In a game whose title stream is 1 or 2 channels of
DSP-ADPCM, it is made as [`longshot/content`'s `sound`](content.md#sounds-the-games-music-replaced) makes one.

## Testing

The fake game's title screen is `game.titleMenu`: `logo` is the image your mod set (`{ width, height, bytes }`, null for
the game's own), `video` your video's file name and `music` the music asked for (null for the game's). The fake game's
logo can always be swapped, and its music always asked for: it plays neither the video nor the music.

```ts
"the title screen is ours": async (game, assert) => {
  await game.start();
  assert.equal(game.titleMenu.video, "title.webm");
},
```

The fake game's title screen is `game.titleMenu`: `list(up, focused)` puts the title's list up and the focus on your
entry or off it, and `label` is your entry's text. Continue's `replaceButton` has no fake title yet: test your menu's
own steps apart from it.

```ts
"the entry shows the mode": async (game, assert) => {
  await game.start();
  game.toTitle();
  game.titleMenu.list(true, true);
  await game.frames(2);
  assert.equal(game.titleMenu.label, "Normal");
},
```

## How the game side does it

`games/oot/crates/game-core/src/title_menu.rs`. The title waits for a button, then a selector on the button's name goes on:

- On a press, the name is changed to one the selector does not know, so the title waits again.
- For a load, the slot is picked as the save list's card picks it, the loaded title graph's Continue case is pointed at
  the saved-game load (`content::ainb::title::continue_route`), and the wait is answered with Continue. The case is put
  back the next time that graph waits.

The entry is `title_menu/entry.rs`: for Longshot's developers, [the title screen's list](../dev/reference/title-menu.md)
has how it is made.

The logo is `api::textures`, the video and the music `api::title_media`: for Longshot's developers,
[the title screen's look](../dev/reference/title-look.md) has how each is made.
