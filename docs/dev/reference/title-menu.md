# The title screen's list: a mod's own entry

`game.titleMenu`'s additions to Continue taken over (`replaceButton`): one mod's row of its own in the title screen's
list (Continue or New Game, Options). Mod-facing docs:
[the title screen](../../modding/title-menu.md). Code:
[`game-core/src/title_menu/entry.rs`](../../../games/oot/crates/game-core/src/title_menu/entry.rs) (the game side, from the
menu screens' update hook) and
[`api/src/services/title_menu/entry.rs`](../../../game/crates/api/src/services/title_menu/entry.rs) (whose the row is,
its presses). What it reads of the game is rows of [the site table](../../../games/oot/sites.toml)
([named locations](hooks.md#named-locations)): the text box's class `ui.textBoxVtable` and the list's fields
(`ui.buttonName`, `ui.buttonPart`, `ui.partTextBoxes`, `ui.textBoxSize`, `ui.textBoxText`, `ui.textBoxBytes`,
`{ field = <offset> }` entries read as `layout::menus::TitleList`), found on build e0f3ccfa. The title screen's class
(`layout::menus::TITLE_SCREEN_VTABLE`), a pane's flags and its y (`layout::map::PANE_FLAGS`, `layout::menus::PANE_Y`)
are the core's own. Continue taken over is
[`game-core/src/title_menu.rs`](../../../games/oot/crates/game-core/src/title_menu.rs)
([the title screen: how the game side does it](../../modding/title-menu.md#how-the-game-side-does-it)).

## The list

The title list is a menu screen (its class `TITLE_SCREEN_VTABLE`) with four button slots, `Pa_Button_00` to `03`. The
game fills them in order and hides the rest:

| Save on disk | 00 | 01 | 02 | 03 |
|---|---|---|---|---|
| Yes | Continue | New Game | Options | hidden |
| No | New Game | Options | hidden | hidden |

Slot 03 is never used by the game. Each slot's layout pane (looked up by the button's pane name in the screen's
layout) has a flags word whose bit 0 shows it, and a y in the layout's units; the game's rows are 120 apart, downwards,
and the game centres the list again as rows come and go.

The row is shown in the first hidden slot after the game's last row: its shown bit set and its y one step under that
row, each update (before the screen's own, so no frame lays it out hidden). The game's focus then reaches it with up and
down like any other row; a button's state byte reads 3 while it has the focus.

The slot is chosen again for each list: after a new game's save the title comes back with Continue, so Options is in
slot 02, where the row was, and the new list may be at the old one's address. The slot counts as the row's only while
its text boxes still hold the row's label; slot 03, never the game's, also while it is shown.

## The label

A row's part layout holds four text boxes (the label's layers), each keeping a pointer to UTF-8 text and its byte count.
The entry's text is written into one of two buffers from the system region (the other may still be drawn), the four
boxes pointed at it, and each box marked to be laid out and drawn again (`prompts::mark_box`). The layout then counts
the glyphs itself.

**Never write a box's glyph counts** (+0xa8): the layout sizes its arrays from the text, and a count written there
overflows them. Writing them crashed the game with an indirect call through a broken pointer; leaving them alone,
labels of any length show.

## Input

While the row has the focus, its buttons go to the mod and not to the game: A, left and right, and with the capture on
B, up and down too. They join the input service's set of buttons taken from the game (`InputService::title_take`,
folded into `consumed()`), so the two never publish over each other; the input service publishes the set each frame,
since a publish lapses after 250 ms. The left stick pushed a way counts as that way's button, and the axis whose ways
are the entry's is at rest in what the game reads (`InputService::title_axes`), over a filter's draft too: sideways
while the row has the focus, up and down with the capture. A button held as the focus comes is no press. What is kept
from the game stays so until it is let go, also when the mod ended the capture or removed the entry on that press: the
game would take a button still held for a press of its own.

Two steps of the acquire phase do it: `title_entry_take`, just before the input's step, sets what is kept and notes the
presses; `title_entry_step`, after the input's events (orders 45 and 46), tells them to the row's mod.

## On another build

A build with no entry for one of those rows has no entry: `longshot.has("game.titleMenu.setEntry")` (and the entry's
other names) is false there, the log says once which rows it lacks, and the rest of the title runs as the game's. A
port gives each row its `builds.<id>` entry, the fields read again in that build.
