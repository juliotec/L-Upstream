import type { ProgramHook } from "longshot";
import gfx from "longshot/gfx";
import log from "longshot/log";
import settings, { changed } from "longshot/settings";

const program = "a5ab9e9efb5f0553";
const shader = "effects/bands.material.glsl";
let preload: ProgramHook | undefined;
let replacement: ProgramHook | undefined;

function apply() {
  const mode = settings.get("mode");
  // Release the previous selector first, even when only the hash changes.
  replacement?.release();
  replacement = undefined;

  if (mode === 1 || mode === 2) {
    preload ??= gfx.programs.preloadMaterial(program, { shader });
  } else {
    preload?.release();
    preload = undefined;
  }
  if (mode < 2) {
    log.info(preload ? "Preload only" : "Original");
    return;
  }

  // A wildcard also sees the fade program. The last choice changes one hex digit.
  const wildcard = mode !== 2;
  replacement = gfx.programs.replaceMaterial(wildcard ? "*" : program, {
    shader,
    indices: 96,
    stride: 24,
    indexHash: mode === 4 ? "4e3527114946839b" : "4e3527114946839a",
    blend: wildcard,
    params: [0.12, 0.42, 0.85, 0.6],
  });
  log.info(mode === 4 ? "Wrong hash" : wildcard ? "Wildcard" : "Exact program");
}

apply();
changed.on(apply);
