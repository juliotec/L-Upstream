// The software keyboard (system/keyboard): the window a game's question for a text opens (longshot/keyboard-host), with the
// game's header, sub text and guide, a field and keys. The field is typed into with a real keyboard the whole time, while
// the controller or the mouse presses the keys on the screen; Enter is OK and Escape cancels. The game may check the text:
// what it says of it takes the keys' place until the player goes on. While Steam's keyboard is up, its keys type instead.

import { Box, Text, Window, mount, styles, useState } from "longshot/ui";
import type { Mounted, UiNode } from "longshot/ui";
import { Button, ScreenKeyboard, TextInput, keyLayouts } from "longshot/ui/kit";
import * as host from "longshot/keyboard-host";
import type { KeyboardHostState } from "longshot/keyboard-host";
import { t } from "longshot/i18n";
import { DIGITS, mostBytes, problemText } from "./view.ts";

const look = styles({
  // (the dark layer covers the whole picture: none of a window's own padding round it)
  window: { padding: 0 },
  screen: { size: { width: "100%", height: "100%" }, flexDirection: "column", justifyContent: "flexEnd", alignItems: "center",
    background: "#00000099" },
  // (Steam's keyboard covers the picture's lower half: the window stands over it)
  top: { justifyContent: "flexStart", padding: { top: 48 } },
  panel: { flexDirection: "column", gap: "$space.3", padding: "$space.5", size: { width: 1040 }, background: "$surface",
    borderRadius: "$radius", margin: { bottom: 48 } },
  header: { fontSize: "$text.title", fontWeight: 700, color: "$ink", textAlign: "center" },
  sub: { fontSize: "$text.body", color: "$muted", textAlign: "center" },
  line: { flexDirection: "row", justifyContent: "spaceBetween", gap: "$space.3", minSize: { height: 28 } },
  problem: { fontSize: "$text.small", color: "$muted" },
  buttons: { flexDirection: "row", justifyContent: "flexEnd", gap: "$space.3" },
  button: { minSize: { width: 200 } },
  said: { fontSize: "$text.body", color: "$ink", textAlign: "center", margin: { top: 24, bottom: 24 } },
});

/** What the game said of the text, and the way on. */
function Said({ said }: { said: NonNullable<KeyboardHostState["said"]> }): UiNode {
  return (
    <>
      <Text style={look.said}>{said.text || t("This text can't be used here")}</Text>
      <Box style={look.buttons}>
        <Button style={look.button} focusKey="back" autoFocus onPress={() => host.goOn(false)}>{t("Back")}</Button>
        {said.question ? (
          <Button style={look.button} variant="primary" focusKey="yes" onPress={() => host.goOn(true)}>{t("OK")}</Button>
        ) : null}
      </Box>
    </>
  );
}

function Keyboard({ state }: { state: KeyboardHostState }): UiNode {
  const ask = state.asked!;
  const [text, setText] = useState(ask.initial);
  const problem = host.problem(text);
  const title = ask.header || t("Type a text");
  return (
    <Window title={title} fullscreen titleBar={false} style={look.window} onClose={() => host.cancel()}>
      <Box style={[look.screen, state.steam && look.top]}>
        <Box style={look.panel}>
          <Text style={look.header}>{title}</Text>
          {ask.sub ? <Text style={look.sub}>{ask.sub}</Text> : null}
          {state.said ? <Said said={state.said} /> : (
            <>
              <TextInput takesTyping label={title} focusKey="text" value={text} placeholder={ask.guide}
                multiline={ask.lines} password={ask.password} maxLength={mostBytes(ask)} onChange={setText} onSubmit={(typed) => host.accept(typed)} />
              <Box style={look.line}>
                <Text style={look.problem}>{problemText(problem, ask)}</Text>
                <Text style={look.problem}>{`${text.length} / ${ask.most}`}</Text>
              </Box>
              {state.steam ? null : (
                <ScreenKeyboard layouts={ask.digits ? DIGITS : keyLayouts(t("Space"), true)} capitals={!ask.digits} autoFocus
                  focusKey="key" spaceLabel={t("Space")} deleteLabel={t("Delete")}
                  onKey={(c) => setText((was) => host.problem(was + c) === "long" ? was : was + c)}
                  onDelete={() => setText((was) => [...was].slice(0, -1).join(""))} />
              )}
              <Box style={look.buttons}>
                {state.steam ? <Button focusKey="keys" onPress={host.ownKeys}>{t("On-screen keyboard")}</Button> : null}
                <Button style={look.button} focusKey="cancel" onPress={() => host.cancel()}>{t("Cancel")}</Button>
                <Button style={look.button} variant="primary" focusKey="ok" disabled={problem !== ""}
                  onPress={() => host.accept(text)}>{ask.ok || t("OK")}</Button>
              </Box>
            </>
          )}
        </Box>
      </Box>
    </Window>
  );
}

let shown: Mounted | null = null;
let id = 0;
function show(): void {
  const state = host.state();
  if (!state.asked || state.asked.id !== id) {
    shown?.unmount();
    shown = null;
    id = 0;
  }
  if (!state.asked)
    return;
  id = state.asked.id;
  if (shown)
    shown.update(<Keyboard state={state} />);
  else
    shown = mount(<Keyboard state={state} />, { open: true, focus: true });
}
host.changed.on(show);
show();
