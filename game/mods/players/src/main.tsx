// The Players page (Controls, in a game several can play on one screen), a system mod (system/players): which controller
// plays for whom. Drawn with longshot/ui in the menu's slot "players", from the game's state
// (longshot/players-host), read again when the game says it changed. When the game asks for more controllers than there
// are, it opens the menu, and the menu this page (this mod's event `asked`): the page says what is missing, and the game
// goes on by itself once enough have joined, or as the page's button says, or without them when the menu is closed. A
// player's line opens that player's controls, pages of the menu's own (this mod's event `controls`).

import { Text, mount, styles, useSyncExternalStore } from "longshot/ui";
import type { UiNode } from "longshot/ui";
import { Button, Checkbox, Choice, Column, Field, Link, Note, Section } from "longshot/ui/kit";
import * as host from "longshot/players-host";
import { event } from "longshot/mods";
import { t } from "longshot/i18n";
import { askedText, padName, playersOf, withWhat } from "./view.ts";

const look = styles({
  pressed: { color: "$accent" },
  // (a player with several controllers: their names are cut short, not the player)
  plays: { color: "$muted", flexShrink: 64, minSize: { width: 0 } },
});

let now = host.state();
const heard = new Set<() => void>();
const asked = event<object>("asked");
const controls = event<{ player: number }>("controls");
host.changed.on(() => {
  const was = now;
  now = host.state();
  for (const f of heard)
    f();
  if (now.asked && !was.asked)
    asked.emit({});
});
const subscribe = (f: () => void) => {
  heard.add(f);
  return () => {
    heard.delete(f);
  };
};

function PlayersPage(): UiNode {
  const s = useSyncExternalStore(subscribe, () => now);
  const players = playersOf(s);
  const whose = [t("Nobody"), ...players.map((n) => t("Player {n}", { n }))];
  return (
    <Column>
      {s.asked ? <Note>{askedText(s)}</Note> : null}
      {s.asked && s.there >= s.asked.min ? (
        <Button variant="primary" focusKey="go_on" onPress={() => host.settle(true)}>
          {t("Go on with {n} players", { n: s.there })}
        </Button>
      ) : null}
      <Checkbox label={t("A controller for each player")} focusKey="divided" value={s.divided} disabled={s.asked !== null}
        help={t("Off: every controller plays as player 1. A game that asks for several players turns it on by itself.")}
        onChange={(on) => host.divide(on)} />
      <Section title={t("Players")}>
        {players.map((n) => (
          <Link key={n} label={t("Player {n}", { n })} focusKey={`player:${n}`}
            help={n === 1 ? t("This player's controls: the Bindings page.")
              : t("This player's controls: the same as player 1's, or their own bindings, sticks and vibration.")}
            onPress={() => controls.emit({ player: n })}>
            <Text style={look.plays} maxLines={1}>{withWhat(s, n)}</Text>
          </Link>
        ))}
      </Section>
      {s.divided ? (
        <Section title={t("Controllers")}>
          {s.pads.length === 0 ? <Note tone="muted">{t("No controller is connected.")}</Note> : null}
          {s.pads.map((pad, i) => (
            <Field key={pad.id} label={padName(s.pads, pad)} style={pad.id === s.last ? look.pressed : undefined}>
              <Choice label={padName(s.pads, pad)} focusKey={`pad:${i}`} options={whose} value={pad.player}
                help={t("The player this controller plays for. The controller whose button was pressed last is in colour.")}
                onChange={(player) => host.give(pad.id, player)} />
            </Field>
          ))}
        </Section>
      ) : null}
    </Column>
  );
}

mount(<PlayersPage />, { surface: "slot", mod: "system/menu", name: "players" });
