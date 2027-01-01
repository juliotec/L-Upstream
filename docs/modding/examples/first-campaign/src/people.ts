// What data/people.json may hold, checked as it is read: a slip in the file is said with its place in it, before the
// game makes anything of it.

/** A text: one for every language, or one a language (`{ "en": "...", "fr": "..." }`). */
export type Text = string | { readonly [language: string]: string };
/** A question, the last thing of a talk: each answer goes on with lines of its own. */
export type Question = {
  readonly ask: Text;
  readonly answers: readonly { readonly answer: Text; readonly then: readonly Line[] }[];
};
export type Line = Text | Question;
export type Person = {
  readonly id: string;
  readonly name: Text;
  /** The game's character whose body and moves it has. */
  readonly body: string;
  /** Where they stand. None: a map's file places them (`"actor": "Wick"` in maps/cave.json). */
  readonly map?: string;
  readonly age: "child" | "adult" | "both";
  readonly at?: readonly [number, number, number];
  /** Which way it looks, in degrees. */
  readonly face: number;
  readonly talk: readonly Line[];
};

const AGES = ["child", "adult", "both"] as const;
const FIELDS = ["id", "name", "body", "map", "age", "at", "face", "talk"];

const fail = (where: string, what: string): never => {
  throw new Error(`data/people.json: ${where}: ${what}`);
};
const isObject = (v: unknown): v is { readonly [key: string]: unknown } =>
  typeof v === "object" && v !== null && !Array.isArray(v);
const isQuestion = (v: unknown): v is { readonly ask: unknown; readonly answers?: unknown } => isObject(v) && "ask" in v;

/** Whether the line is a question. */
export const asks = (line: Line): line is Question => isQuestion(line);

const word = (v: unknown, where: string): string =>
  typeof v === "string" && v !== "" ? v : fail(where, "a name is missing");

function text(v: unknown, where: string): Text {
  if (typeof v === "string" && v !== "") return v;
  if (isObject(v) && Object.keys(v).length && Object.values(v).every((t) => typeof t === "string" && t !== ""))
    return v as Text;
  return fail(where, 'a text is "..." or { "en": "...", "fr": "..." }');
}

function lines(v: unknown, where: string): readonly Line[] {
  if (!Array.isArray(v) || !v.length) return fail(where, "a list of at least one line");
  return v.map((line: unknown, i): Line => {
    const here = `${where}, line ${i + 1}`;
    if (!isQuestion(line)) return text(line, here);
    if (i !== v.length - 1) fail(here, "a question is the last line of its list: what follows goes in its answers");
    const answers = line.answers;
    if (!Array.isArray(answers) || answers.length !== 2) return fail(here, "a question has two answers");
    return {
      ask: text(line.ask, here),
      answers: answers.map((a: unknown, n) => {
        const at = `${here}, answer ${n + 1}`;
        if (!isObject(a)) return fail(at, '{ "answer": "...", "then": [...] }');
        return { answer: text(a.answer, at), then: lines(a.then, at) };
      }),
    };
  });
}

/** The people of the file, each checked. */
export function people(data: unknown): readonly Person[] {
  const list = isObject(data) ? data.people : undefined;
  if (!Array.isArray(list)) return fail('"people"', "a list of people");
  const seen = new Set<string>();
  return list.map((p: unknown, i): Person => {
    if (!isObject(p)) return fail(`person ${i + 1}`, "not a person");
    const id = word(p.id, `person ${i + 1}, "id"`);
    if (!/^[A-Za-z][A-Za-z0-9]{0,15}$/.test(id)) fail(id, '"id" is a letter, then letters and digits, 16 at most');
    if (seen.has(id)) fail(id, "two people have this id");
    seen.add(id);
    const extra = Object.keys(p).find((k) => !FIELDS.includes(k));
    if (extra !== undefined) fail(id, `"${extra}" is not a field: ${FIELDS.join(", ")}`);
    const at = p.at;
    if ((p.map === undefined) !== (at === undefined))
      return fail(id, '"map" and "at" go together; without both, a map\'s file places them');
    if (at !== undefined && (!Array.isArray(at) || at.length !== 3 || !at.every((n) => typeof n === "number")))
      return fail(id, '"at" is three numbers: [x, y, z]');
    const age = AGES.find((a) => a === (p.age ?? "both")) ?? fail(id, `"age" is one of ${AGES.join(", ")}`);
    const face = p.face ?? 0;
    if (typeof face !== "number") return fail(id, '"face" is a number of degrees');
    return {
      id,
      name: text(p.name, `${id}, "name"`),
      body: word(p.body, `${id}, "body"`),
      ...(at === undefined ? {} : { map: word(p.map, `${id}, "map"`), at: [at[0], at[1], at[2]] as const }),
      age,
      face,
      talk: lines(p.talk, `${id}, "talk"`),
    };
  });
}
