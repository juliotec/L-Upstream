// The types of "longshot/cinematics" and "longshot/cinematics/content", written by hand: the modules are TypeScript
// Longshot ships (modapi/cinematics/index.ts and content.ts) over the API's other modules, not schema functions. The API's
// longshot.d.ts includes this file. The guide is docs/modding/cinematics.md.

declare module "longshot/cinematics" {
  import type { Value, Vec3 } from "longshot";
  import type { SceneData } from "longshot/cinematics/content";

  /** A scene to add or play: the path of its file in the mod (`data/scenes/bell/scene.json`), or its data, for a scene
   *  the mod makes in code. `folder` is where the files it names are (its cinematic, its pictures, its sounds);
   *  `cinematic`, given, is its cinematic's own data. */
  export type SceneGiven = string | { readonly scene: SceneData; readonly cinematic?: Value; readonly folder?: string };

  /** How a scene finds what is the mod's. All of it may be left out. */
  export interface SceneOptions {
    /** The actor a name of the mod's means now, by its key, asked each time a scene needs it (each shot): `null` when
     *  it is not there. A name it does not know (`undefined`) is one of the game's characters, by its actor's name. */
    readonly actor?: (name: string) => string | null | undefined;
    /** The mod's own flags, the ones a scene writes with a ":" (`:BellRung`), when it keeps them itself. Left out, the
     *  module keeps them with the playthrough, in the mod's `save` store. No scene plays while `ready` says false. */
    readonly flags?: {
      readonly ready?: () => boolean;
      /** 0 for one never set. */
      readonly get: (id: string) => number;
      readonly set: (id: string, value: number) => void;
    };
    /** Places the mod lays in the game's maps, which a scene's `map` may name by their `id`. A function is asked each
     *  time, so a place may come late: a scene of one not there yet waits. */
    readonly places?: readonly ScenePlace[] | (() => readonly ScenePlace[]);
    /** The glTF file of a name a cinematic gives a prop; left out, the prop's own file. */
    readonly mesh?: (item: string) => string | null | undefined;
    /** What a cinematic's `look` events ask of something the mod draws. */
    readonly look?: (item: string, want: { hidden?: boolean; effects?: number; over?: number }) => void;
    /** Whether a scene is left out: its flags are set as at its end, and nothing of it is shown. */
    readonly skip?: (id: string) => boolean;
  }

  /** A part of a game map that is a place of the mod's own: where it lies, and the floor that is it. */
  export interface ScenePlace {
    /** Lowercase words joined by "-" (`old-mill`). */
    readonly id: string;
    /** The game map it lies in. */
    readonly map: string;
    /** Where its origin is in that map (metres); left out, the map's own. */
    readonly at?: readonly [number, number, number];
    /** How it is turned: degrees about y. */
    readonly turn?: number;
    /** What of the map is the place, in the map's metres; left out, the whole map. Give `y` for a room above or below other
     *  ground: left out, any height. It decides where a scene may start: one that plays goes on wherever Link is put. */
    readonly area?: {
      readonly x: readonly [number, number];
      readonly y?: readonly [number, number];
      readonly z: readonly [number, number];
    };
  }

  /** A scene added: it plays as its `starts` says until it is removed. */
  export interface AddedScene {
    readonly id: string;
    /** Takes it away: one playing ends there, unseen. */
    remove(): void;
    [Symbol.dispose](): void;
  }
  export interface AddedScenes {
    /** The scenes added, in the order of their folders' names. */
    readonly ids: readonly string[];
    remove(): void;
    [Symbol.dispose](): void;
  }

  export interface ScenePlayOptions extends SceneOptions {
    /** Where the enemy is, for a scene with `"origin": "enemy"` (degrees about y, 0 facing +z). */
    readonly at?: { readonly at: Vec3; readonly face?: number };
  }

  /** `finished`: played to its end. `skipped`: the player skipped it, and its flags are set as at its end. `stopped`: the
   *  mod stopped it, or Link was not where it plays, or a map load or another save took him away, or the player took back
   *  a permission it needs. */
  export type SceneEnd = "finished" | "skipped" | "stopped";

  export interface SceneRun {
    /** What it lasts, in seconds. */
    readonly length: number;
    /** Settled once everything is given back: the camera, the controller, Link's body, the characters'. */
    readonly done: Promise<{ readonly end: SceneEnd }>;
    stop(): void;
    [Symbol.dispose](): void;
  }

  export const scenes: {
    /** Adds a scene, which plays each time what starts it comes. Rejects with an ArgumentError on a fault in its file (it
     *  says where), and with a PermissionError naming what the scene needs and the mod does not hold. */
    add(scene: SceneGiven, options?: SceneOptions): Promise<AddedScene>;
    /** Adds every scene of a folder: each `<folder>/<id>/scene.json`. One with a fault is left out, said in the log. */
    addFolder(folder: string, options?: SceneOptions): Promise<AddedScenes>;
    /** Plays a scene now, or several as one: the camera is the mod's from the first to the last, and one skip ends them
     *  all. It waits its turn after the scene that plays, and while another mod holds the camera or the controller. */
    play(scene: SceneGiven | readonly SceneGiven[], options?: ScenePlayOptions): Promise<SceneRun>;
  };
  const cinematics: { readonly scenes: typeof scenes };
  export default cinematics;
}

declare module "longshot/cinematics/content" {
  type Point = readonly [number, number, number];

  /** What starts a scene: one of these. */
  export type SceneStarts =
    /** A flag set (or at `value` and up): the game's by its name, another mod's content flag (`owner/name:Rung`), or the
     *  mod's own (`:BellRung`). */
    | { readonly flag: string; readonly value?: number }
    /** Link in the scene's map. */
    | { readonly enter: true }
    /** An enemy's death, by its type or its actor file's name. `hide` hides its body as the scene starts. */
    | { readonly death: string; readonly hide?: boolean }
    /** A hit that takes an enemy's life down to that share of its most (0.5: half). */
    | { readonly life: string; readonly below: number }
    /** An item come to Link, by its actor's name (`Item_Bomb`), whatever gave it; not one he had and puts back. */
    | { readonly item: string }
    /** A place checked: a chest, a piece of heart (`KokiriForest/00a1b2c3d4e5f607`, as `items.checked` names it). */
    | { readonly check: string }
    /** A song played on the ocarina (`sunsSong`). */
    | { readonly song: string };

  export interface SceneShot {
    /** Seconds, 0.1 to 10. */
    readonly for: number;
    /** Where the camera is and what it looks at; left out, the shot before's. */
    readonly eye?: Point;
    readonly look?: Point;
    /** Moved there from the shot before's view over the shot; left out, a cut. */
    readonly glide?: boolean;
    /** A character and the animation state it plays (both, or neither), and where it walks over the shot. */
    readonly npc?: string;
    readonly play?: string;
    readonly to?: Point;
    /** Link's state, and where he is put. */
    readonly link?: { readonly play?: string; readonly at?: Point; readonly face?: number };
    /** One of the mod's own flags, set as the shot starts (`:BellRung`). */
    readonly sets?: string;
  }

  /** A scene's file (`scene/1`). */
  export interface SceneData {
    readonly format: string;
    readonly id: string;
    readonly map?: string;
    readonly starts?: SceneStarts;
    readonly while?: string;
    readonly near?: { readonly at: Point; readonly within: number };
    readonly once?: boolean;
    readonly seen?: string;
    readonly after?: number;
    readonly shots?: readonly SceneShot[];
    readonly cinematic?: string;
    readonly origin?: "enemy" | { readonly at: Point; readonly face?: number };
    readonly skips?: readonly string[];
    readonly ends?: readonly { readonly flow: string; readonly before: string; readonly while: string }[];
    readonly skippable?: boolean;
  }

  /** Declares what the scene in `file` ends early of the game's own cutscenes (its `ends`), from the mod's content
   *  module. A scene with no `ends` declares nothing. */
  export function declareEnds(file: string): void;

  /** A scene's data checked as the game reads it: throws with the file, the field and why. */
  export function readScene(file: string, value: unknown): { readonly id: string; readonly map?: string };
  /** A cinematic's data checked the same way. */
  export function readCinematic(file: string, value: unknown): { readonly length: number };
}
