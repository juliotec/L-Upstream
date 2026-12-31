// The Players page's tests, on the fake game (Longshot.exe mod test game/mods/players; cargo test -p modtool runs them
// too): the controllers the test opens (game.players.put, by the game's own rules), and what the page shows and does.

type Game = any;
type Assert = any;

const ONE = { id: 11, name: "Pro Controller" };
const TWO = { id: 22, name: "Pro Controller" };
const THREE = { id: 33, name: "DualSense" };

/** The frames until nothing is left to draw. */
async function drawn(game: Game) {
  for (let i = 0, quiet = 0; i < 60 && quiet < 2; i++) {
    const c = game.ui.commits;
    await game.frames(1);
    quiet = game.ui.commits === c && !game.ui.pending ? quiet + 1 : 0;
  }
}

async function page(game: Game, pads: object[], how?: object) {
  const answer = game.players.put(pads, how);
  await game.start();
  game.menu.open(true);
  await drawn(game);
  return answer;
}

const root = (game: Game) => {
  const slot = game.ui.tree().find((r: any) => r.surface === "slot");
  return { ...slot.node, mod: slot.mod };
};
const text = (game: Game) => game.ui.text(root(game));
const press = async (game: Game, focusKey: string) => {
  game.ui.activate(game.ui.find({ focusKey }, { within: root(game) }));
  await drawn(game);
};

export default {
  async "every controller is player 1's until they are divided"(game: Game, t: Assert) {
    await page(game, [ONE, TWO, THREE]);
    t.match(text(game), /Player 1.*Pro Controller, Pro Controller \(2\), DualSense, keyboard and mouse/s);
    t.match(text(game), /Player 2.*no controller.*Player 3.*no controller/s);
    await press(game, "divided");
    t.match(text(game), /Player 1.*Pro Controller, keyboard and mouse.*Player 2.*Pro Controller \(2\).*Player 3.*DualSense/s);
  },

  async "a player's line opens their controls, in the menu"(game: Game, t: Assert) {
    const heard: unknown[] = [];
    game.fakeMod("me/hears", {}).on("system/players:controls", (data: unknown) => heard.push(data));
    await page(game, [ONE, TWO]);
    await press(game, "player:2");
    await press(game, "player:1");
    t.deepEqual(heard, [{ player: 2 }, { player: 1 }]);
  },

  async "a question says how many players are missing, and the button goes on with who is there"(game: Game, t: Assert) {
    const answer = await page(game, [ONE], { ask: [2, 4] });
    t.equal(answer, null);
    t.match(text(game), /The game asks for 2 to 4 players/);
    t.equal(game.ui.findAll({ focusKey: "go_on" }, { within: root(game) }).length, 0);
    game.players.put([ONE, TWO]);
    await drawn(game);
    await press(game, "go_on");
    t.ok(!/The game asks/.test(text(game)));
  },
};
