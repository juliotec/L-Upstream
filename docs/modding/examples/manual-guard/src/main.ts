// Manual Guard: the target button locks on with the shield down and no weapon drawn for it, and a key of the mod's own
// (G: mod.toml's keybind setting) raises the guard while it is held.
//
// player.blockLockOnGuard() takes the guard the game gives Link at a lock-on away and hands the mod the switch for it.
// setGuard(true) is the game's own guard, so it shows only with the target button held too, as the game's does.

import { action } from "longshot/input";
import player from "longshot/player";

const block = player.blockLockOnGuard();   // (the guard down from now, until the mod stops)
const guard = action("guard");

guard.pressed.on(() => block.setGuard(true));
guard.released.on(() => block.setGuard(false));
