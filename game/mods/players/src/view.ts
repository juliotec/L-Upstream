// What the Players page says, from the state the game gives (longshot/players-host). Pure, for the tests.

import type { PlayersHostPad, PlayersHostState } from "longshot/players-host";
import { t } from "longshot/i18n";

/** The players of the game, from 1. */
export const playersOf = (s: PlayersHostState): number[] => Array.from({ length: s.most }, (_, i) => i + 1);

/** A controller's name, the second of the same name "(2)": two alike are told apart. */
export function padName(pads: readonly PlayersHostPad[], pad: PlayersHostPad): string {
  const alike = pads.filter((p) => p.name === pad.name);
  const at = alike.indexOf(pad);
  return at > 0 ? `${pad.name} (${at + 1})` : pad.name;
}

/** What a player plays with. */
export function withWhat(s: PlayersHostState, player: number): string {
  const pads = s.pads.filter((p) => p.player === player).map((p) => padName(s.pads, p));
  return [...pads, ...(player === 1 ? [t("keyboard and mouse")] : [])].join(", ") || t("no controller");
}

/** What the game waits for, while it asks. */
export function askedText(s: PlayersHostState): string {
  const { min, max } = s.asked!;
  const how = min === max ? t("The game asks for {n} players.", { n: min })
    : t("The game asks for {min} to {max} players.", { min, max });
  return `${how} ${t("Turn on or connect a controller for each: they join by themselves.")}`;
}
