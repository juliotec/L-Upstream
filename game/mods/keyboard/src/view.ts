// What the keyboard says under its field, from the game's question (longshot/keyboard-host). Pure, for the tests.

import type { KeyboardHostAsk } from "longshot/keyboard-host";
import { t } from "longshot/i18n";

/** Why the text can't be the answer yet (`problem()`), "" when it can, or when it only needs
 *  a first character. A length after a colon, as no language then needs a plural. */
export function problemText(problem: string, ask: KeyboardHostAsk): string {
  if (problem === "")
    return "";
  if (problem === "short")
    return ask.least > 1 ? t("Shortest length: {n}", { n: ask.least }) : "";
  if (problem === "long")
    return t("Longest length: {n}", { n: ask.most });
  return problem === " " ? t("A space can't be used here") : t("{c} can't be used here", { c: problem });
}

/** The bytes the field holds at most: 3 for each of the game's UTF-16 units, and no more than a field takes (4096). What
 *  is over the game's own length is still said (`problemText`). */
export const mostBytes = (ask: KeyboardHostAsk): number => Math.min(4096, Math.max(1, ask.most) * 3);

/** The keys of a question for digits alone. */
export const DIGITS = [["123", "456", "789", "0"]];
