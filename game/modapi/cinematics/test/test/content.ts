// longshot/cinematics/content with what its types leave out: the readers' own results, for the tests of them.

import * as module from "longshot/cinematics/content";

type Data = { readonly [field: string]: unknown };
type Point = readonly [number, number, number];
export type Place = {
  id: string;
  map: string;
  at: Point;
  turn: number;
  area?: { x: readonly [number, number]; z: readonly [number, number] };
};
type Read = {
  // (what a reader gives, looked into field by field)
  parsed(file: string, text: string): any;
  readScene(file: string, value: Data): any;
  readCinematic(file: string, value: unknown): any;
  readPlace(where: string, value: Data): Place;
  seenOf(id: string): string;
  namesPlace(map: string): boolean;
  placeAt(
    places: readonly Place[],
    map: string | undefined,
    link: { x: number; z: number } | undefined,
  ): Place | undefined;
  placedPoint(place: Place, point: Point): Point;
  placedScene(scene: unknown, place: Place): any;
  placesApart(given: readonly { where: string; place: Place }[], say: (why: string) => void): Place[];
  endFlag(scene: { id: string }, k: number): string;
  endReads(scene: unknown, k: number): string;
  endPatches(scenes: readonly unknown[]): { target: string; flow: Data[] }[];
};
export const content = module as unknown as Read;
