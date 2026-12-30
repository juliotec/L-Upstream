# The title screen

`game.titleMenu` (permission `ui.titlemenu`, "Can replace the title screen's Continue, choose which of your saves it
loads and add an entry of its own to the title screen's list") lets a mod:

- take over the title screen's **Continue**, to show a save list of its own and load the save the player picks there;
- add **an entry of its own** to the title's list, under Continue or New Game and Options, with the presses it gets.

Any mod can use them, for any title-screen choice. Every function is in [the reference](reference.md#gametitlemenu).

- [Continue, taken over](#continue-taken-over)
- [An entry of your own](#an-entry-of-your-own)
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

## Testing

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
