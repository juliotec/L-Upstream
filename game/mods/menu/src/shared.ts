// What the menu's parts share: their styles, a change's settling, the view's actions, and a row's value texts.

import { styles } from "longshot/ui";
import * as host from "longshot/settings-host";
import type { SettingsHostDecl } from "longshot/settings-host";
import { lang, t } from "longshot/i18n";
import log from "longshot/log";
import { running } from "longshot/mods";
import { LINK_MODS, inThisGame, laidOut } from "./view.ts";
import type { Asking, Power, View } from "./view.ts";
import type { ModsPlace } from "./mods.ts";

export const st = styles({
  /** (as tall as the room left, and no taller: what scrolls inside it scrolls) */
  fill: { flexGrow: 1, flexDirection: "column", size: { width: "100%" }, minSize: { height: 0 } },
  /** A binding's label beside its inputs: its whole text first (up to half the row), the inputs the rest. */
  bindLabel: { flexGrow: 1, flexShrink: 0, maxSize: { width: "50%" } },
  /** A binding's Choice or Keybind: gives way to its label. */
  bindInput: { flexShrink: 1, minSize: { width: 0 } },
  /** A binding's own page's line of two slots, each its Press / Hold box and its Keybind, halves of the room. */
  bindSlots: { flexGrow: 1, gap: "$space.2", minSize: { width: 0 } },
  bindSlot: { flexGrow: 1, flexBasis: 0, gap: "$space.2", alignItems: "center", minSize: { width: 0 } },
  bindCell: { flexGrow: 1, flexShrink: 1, minSize: { width: 0 }, overflow: "clip" },
  /** A binding's slot's Press / Hold box: one width, its word in the middle; Hold in the green. */
  holdBox: {
    flexShrink: 0, alignSelf: "stretch", minSize: { width: 0, height: 0 }, justifyContent: "center", alignItems: "center",
    padding: { left: "$space.2", right: "$space.2", top: 0, bottom: 0 },
  },
  /** A row without rules: an unseen box where the others have theirs, so its cells start where theirs do. */
  holdSpacer: { flexShrink: 0, opacity: 0 },
  holdWords: { alignItems: "center", justifyContent: "center", gap: 0 },
  holdUnseen: { size: { height: 0 }, opacity: 0, overflow: "clip" },
  holdOff: { color: "$muted", fontWeight: "bold", textWrapMode: "noWrap" },
  holdOn: { color: "$good", fontWeight: "bold", textWrapMode: "noWrap" },
  fogSlider: { flexGrow: 1, flexShrink: 1, minSize: { width: 0 } },
  fogValue: { minSize: { width: 112 }, flexShrink: 0, color: "$ink" },
  /** Controller sync: compact full-width slider over a small full-width label so long phrases never clip. */
  syncStack: { alignSelf: "stretch", minSize: { width: 0 }, padding: { top: "$space.1", bottom: "$space.1" } },
  syncSlider: { minSize: { height: 36 } },
  syncValue: { color: "$ink", fontSize: "$text.small", textAlign: "end", padding: { left: 0, right: 24 },
    textWrapMode: "noWrap" },
  /** A line of a page's own (a meter), from where the rows' labels start. */
  line: { padding: { left: 14, right: 14 } },
  muted: { color: "$muted" },
  danger: { color: "$danger" },
  meter: { size: { width: 540, height: 12 } },
});

let trLocale = "";
const trCache = new Map<string, string>();

/** The tabs, pages and rows this game has not: another game's own (its package's `[own]`, games/README.md). */
export function absent(): ReadonlySet<string> {
  return absentPages ??= new Set(host.state().absent);
}
let absentPages: ReadonlySet<string> | undefined;

/** A page's declarations laid out with the menu's tabs and pages, in the menu's language (kept by the store with them,
 *  once a generation: one function for every reader of a page, so they share it). */
export const lay = (decls: SettingsHostDecl[], page: string): SettingsHostDecl[] => {
  const cur = lang();
  if (cur !== trLocale) {
    trCache.clear();
    trLocale = cur;
  }
  return inThisGame(laidOut(decls, (english) => {
    let s = trCache.get(english);
    if (s === undefined) {
      s = t(english);
      trCache.set(english, s);
    }
    return s;
  }, page), absent());
};

/** A change refused: said once a kind in the log (the row then shows the game's answer). */
const told = new Set<string>();
export function settle(what: string, p: Promise<boolean>) {
  p.catch((e: unknown) => {
    if (!told.has(what)) {
      told.add(what);
      log.warn(`${what}: ${e instanceof Error ? e.message : String(e)}`);
    }
  });
}

/** What the player does to the view: a tab or page shown, Back, a question asked or answered. */
export type Go = (a: Act) => void;
export type Act = { kind: "tab"; tab: number } | { kind: "open"; id: string; label: string } | { kind: "back" }
  | { kind: "ask"; asking: Asking } | { kind: "answered" }
  | { kind: "power"; power: Power | null }
  | { kind: "search"; query: string; submitted?: boolean }
  /** A search's result: its tab and page, the control to focus there; the Mods tab's: what system/mods-tab is told. */
  | { kind: "goto"; tab: number; page: View["page"]; target: string; mods?: ModsPlace };

/** The texts of a row's values: its own choices (the text of `lo` onwards, by value: a value left out of the list,
 *  one not pickable, keeps the others' texts in place), else the game's. */
export function textsOf(d: SettingsHostDecl, values: readonly number[]): string[] {
  const own = (v: number) => d.choices[v - d.lo];
  const theirs = values.some((v) => own(v) === undefined) ? host.texts(d.key, values) : [];
  return values.map((v, i) => own(v) ?? theirs[i] ?? String(v));
}

/** A choice's text with its value's note after it (`50% (1920x1080)`: the row's `notes`, by value from `lo`). */
export function withNote(d: SettingsHostDecl, s: { readonly notes?: readonly string[] }, v: number, text: string): string {
  const note = s.notes?.[v - d.lo] ?? "";
  return note === "" ? text : `${text} (${note})`;
}

export const set = (d: SettingsHostDecl, v: number) => settle(d.key, host.set(d.key, v));

// ---- the mods some links show with (layout.ts `withMod`) ----

const upNow = () => LINK_MODS.map((id) => (running(id) ? "1" : "0")).join("");
/** Whether each of LINK_MODS runs, a character each ("1" runs), as last looked at. */
let modsUp = upNow();
const modsHeard = new Set<() => void>();

/** LINK_MODS looked at again (each frame the menu is open: a mod switched off in the Mods tab, or stopped by its
 *  faults, takes its links with it); the pages that show them are told when one changed. */
export function checkMods(): void {
  const now = upNow();
  if (now === modsUp)
    return;
  modsUp = now;
  for (const f of modsHeard)
    f();
}

/** For useSyncExternalStore: told when one of LINK_MODS starts or stops; `modsNow` the state, a character a mod. */
export const modsSubscribe = (f: () => void) => {
  modsHeard.add(f);
  return () => {
    modsHeard.delete(f);
  };
};
export const modsNow = () => modsUp;

/** Whether mod `id` runs, as last looked at (one no link shows with: true). */
export function modRuns(id: string): boolean {
  const i = LINK_MODS.indexOf(id);
  return i < 0 || modsUp[i] === "1";
}
