// Walk Check: press G and the ground around Link is walked by the game's own collision, and drawn over the scene: green where
// he can walk, yellow where something solid is in the way, red where the ground ends. A yellow mark with nothing drawn at it
// is a face of the collision your model has and its picture has not; a red one in the middle of a floor is a gap in its
// collision. Press G again to clear it. For whoever makes a map (docs/modding/content.md#collision).
//
// A body about as wide and as high as Link is swept from each place to the four beside it (world.cast), its feet above the
// steps he takes without stopping, then the ground under the place it came to is asked for (world.ray). Where something is
// in the way it is swept again at the height of the ground there, and as high as he climbs: a ramp and a ledge are walked.
// At most 64 casts are made a frame, so a patch of ground takes a second or two.

import { has } from "longshot";
import { mapLoading } from "longshot/game";
import gfx from "longshot/gfx";
import { action } from "longshot/input";
import log from "longshot/log";
import player from "longshot/player";
import { cast, ray } from "longshot/world";
import { check, clear, isShown } from "./walk.ts";

action("walk").pressed.on(() => {
  if (isShown())
    return clear();
  // (Link first: with none there is nothing to walk from, whatever the build can ask)
  if (!player.state()?.position)
    return;
  if (!has("world.cast"))
    return log.info("walk check: this build asks the game's collision nothing");
  void check({
    start: () => player.state()?.position,
    cast: (shape, from, to, options) => cast(shape, from, to, options),
    ray,
    line: (from, to, color) => gfx.world.line(from, to, { color, width: 2, occlude: "fade", maxDistance: 80 }),
  });
});
mapLoading.on(clear);
