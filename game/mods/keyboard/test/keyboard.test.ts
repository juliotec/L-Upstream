// The software keyboard's tests, on the fake game (Longshot.exe mod test game/mods/keyboard; cargo test -p modtool runs them
// too): a question the test asks as a game does (game.keyboard), typed by a real keyboard, a controller and the mouse.

type Game = any;
type Assert = any;

const NAME = { header: "Your name", sub: "Up to ten", guide: "Name", least: 1, most: 10 };
const ESCAPE = 0x1B;
const ENTER = 0x0D;

/** The frames until nothing is left to draw. */
async function drawn(game: Game) {
  for (let i = 0, quiet = 0; i < 60 && quiet < 2; i++) {
    const c = game.ui.commits;
    await game.frames(1);
    quiet = game.ui.commits === c && !game.ui.pending ? quiet + 1 : 0;
  }
}
async function ask(game: Game, question: object) {
  await game.start();
  game.keyboard.ask(question);
  await drawn(game);
}
const windows = (game: Game) => game.ui.tree().filter((r: any) => r.surface === "window");
const text = (game: Game) => game.ui.text(windows(game)[0].node);
const press = async (game: Game, focusKey: string) => {
  game.ui.activate(game.ui.find({ focusKey }));
  await drawn(game);
};
const typed = async (game: Game, s: string) => {
  game.ui.type(s);
  await drawn(game);
};
const key = async (game: Game, vk: number) => {
  game.ui.key(vk);
  await drawn(game);
};

export default {
  async "it opens with the game's words, and closes with the answer"(game: Game, t: Assert) {
    await game.start();
    t.equal(windows(game).length, 0);
    await ask(game, { ...NAME, ok: "Go", initial: "Bea" });
    t.match(text(game), /Your name.*Up to ten.*3 \/ 10.*Go/s);
    await press(game, "ok");
    t.deepEqual(game.keyboard.answer(), { text: "Bea", taken: true });
    await drawn(game);
    t.equal(windows(game).length, 0);
  },

  async "the keys on the screen and a real keyboard type into the same field"(game: Game, t: Assert) {
    await ask(game, NAME);
    await press(game, "key:@capitals");
    await press(game, "key:b");
    await press(game, "key:e");
    await typed(game, "ar");
    await press(game, "key:@delete");
    await press(game, "key:@space");
    await typed(game, "2");
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer(), { text: "Bea 2", taken: true });
  },

  async "a text too short or with a refused character has no OK"(game: Game, t: Assert) {
    await ask(game, { ...NAME, noSpace: true, least: 2 });
    t.match(text(game), /Shortest length: 2/);
    await key(game, ENTER);
    t.equal(game.keyboard.answer(), null);
    await typed(game, "a b");
    t.match(text(game), /A space can't be used here/);
    t.ok(game.ui.find({ focusKey: "ok" }).props.disabled);
  },

  async "one character to go says nothing, and the dark layer covers the picture"(game: Game, t: Assert) {
    await ask(game, NAME);
    t.doesNotMatch(text(game), /length/);
    const picture = game.ui.layout(game.ui.findAll({ kind: "Window" })[0]!);
    const dark = game.ui.layout(game.ui.findAll({ kind: "Box" })[0]!);   // (the window's first)
    t.deepEqual([dark.x, dark.y, dark.width, dark.height], [picture.x, picture.y, picture.width, picture.height]);
  },

  async "the most is kept, whichever keys type"(game: Game, t: Assert) {
    await ask(game, { ...NAME, most: 2 });
    for (const k of ["a", "b", "c"])
      await press(game, `key:${k}`);
    t.match(text(game), /2 \/ 2/);
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer(), { text: "ab", taken: true });
  },

  async "Escape and the button cancel, and a new question starts anew"(game: Game, t: Assert) {
    await ask(game, NAME);
    await typed(game, "x");
    await key(game, ESCAPE);
    t.deepEqual(game.keyboard.answer(), { text: null, taken: true });
    game.keyboard.ask(NAME);
    await drawn(game);
    t.match(text(game), /0 \/ 10/);
    await press(game, "cancel");
    t.deepEqual(game.keyboard.answer(), { text: null, taken: true });
  },

  async "the game's own check is shown, and typing goes on from the text"(game: Game, t: Assert) {
    await ask(game, NAME);
    await typed(game, "Bad");
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer({ bad: "Not that one" }), { text: "Bad", taken: false });
    await drawn(game);
    t.match(text(game), /Not that one/);
    await press(game, "back");
    await typed(game, "ge");
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer({ sure: "Is that right?" }), { text: "Badge", taken: false });
    await drawn(game);
    await press(game, "yes");
    t.deepEqual(game.keyboard.answer(), { text: "Badge", taken: true });
  },

  async "Steam's keyboard types into the field, and a button brings the keys back"(game: Game, t: Assert) {
    await ask(game, { ...NAME, steam: true });
    t.equal(game.ui.findAll({ focusKey: "key:q" }).length, 0);
    await typed(game, "Bea");
    await press(game, "keys");
    await press(game, "key:q");
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer(), { text: "Beaq", taken: true });
  },

  async "a password is dots, and its letters are the answer"(game: Game, t: Assert) {
    await ask(game, { ...NAME, password: true, initial: "ab" });
    t.equal(game.ui.find({ focusKey: "text" }).props.password, true);
    await typed(game, "c");
    await press(game, "key:d");
    t.equal(game.ui.find({ focusKey: "text" }).value, "••••");
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer(), { text: "abcd", taken: true });
  },

  async "a text far too long is cut to what a field holds, and can be made shorter"(game: Game, t: Assert) {
    await ask(game, { ...NAME, most: 4 });
    await typed(game, "x".repeat(5000));
    t.match(text(game), /12 \/ 4/);
    t.ok(game.ui.find({ focusKey: "ok" }).props.disabled);
    for (let i = 0; i < 8; i++)
      await press(game, "key:@delete");
    await key(game, ENTER);
    t.deepEqual(game.keyboard.answer(), { text: "xxxx", taken: true });
  },

  async "a question for digits has digits alone"(game: Game, t: Assert) {
    await ask(game, { header: "Code", digits: true, most: 4, least: 4 });
    t.equal(game.ui.findAll({ focusKey: "key:q" }).length, 0);
    for (const k of ["1", "0", "2", "4"])
      await press(game, `key:${k}`);
    await press(game, "ok");
    t.deepEqual(game.keyboard.answer(), { text: "1024", taken: true });
  },
};
