// Cutscene: two scenes of the mod's own, written as files, and one of them played from code. Built on
// longshot/cinematics (docs/modding/cinematics.md).
//
// data/scenes/lookout: shots, the first time Link enters Kokiri Forest. data/scenes/lantern: a cinematic (a moving
// camera, a lantern, a chime) around the first withered Deku Baba to fall, its body hidden. Both files say themselves
// what starts them, so adding the folder is all there is to do; the key of the setting plays the lantern again in front
// of Link.

import { scenes } from "longshot/cinematics";
import { action } from "longshot/input";
import * as log from "longshot/log";
import * as player from "longshot/player";

const added = await scenes.addFolder("data/scenes");
log.info(`scenes: ${added.ids.join(", ")}`);

action("again").pressed.on(async () => {
  const link = player.actor();
  if (!link?.position)
    return;
  // (four metres in front of him, turned to face him, so the camera is between the two: yaw is in degrees, 0 facing +z)
  const yaw = link.rotation?.yaw ?? 0, turn = (yaw * Math.PI) / 180;
  const { x, y, z } = link.position;
  const at = { x: x + 4 * Math.sin(turn), y, z: z + 4 * Math.cos(turn) };
  const run = await scenes.play("data/scenes/lantern/scene.json", { at: { at, face: yaw + 180 } });
  // (by then the camera, the controller and everything else is the player's again)
  const { end } = await run.done;
  log.info(`the lantern again: ${end}`);
});
