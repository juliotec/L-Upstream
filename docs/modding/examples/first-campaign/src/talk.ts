// A person's talk made one of the game's own: its Talk prompt, its message box, its two-way question. The game plays an
// event flow for it (docs/modding/files.md#event-flows). Each person gets a flow of their own, made on the player's PC
// from a villager's, and every line of the file is one event of it.

import { messages, patch } from "longshot/content";
import type { ContentPatchFlowOp } from "longshot/content";

import { type Line, type Person, type Text, asks } from "./people.ts";

/** The villager whose talk a person's is made from: nobody but the one Link talks to is in it. */
const BASE = "Npc_Hylia_001_Adult";
const BASE_ROW = `${BASE}_D_T`;
const SETTINGS = "RSDB/EventSetting.Product.111.rstbl.byml.zs";
const INFO = "RSDB/GameAnalyzedEventInfo.Product.111.rstbl.byml.zs";

/** What the game's own talks give with each line. */
const TALK = {
  IsWaitEnd: true, EndDialogOption: 0, IsAnimeDriven: false, IsPlayASAllSlot: false, ASName: "",
  ChoiceNumber: 0, ChoiceLabel1: 0, ChoiceLabel2: 0, ChoiceLabel3: 0, ChoiceLabel4: 0, ChoiceDefaultNo: 0,
  ChoiceCancelNo: 0, IsNotBecomeSpeaker: false, ChangeMstxtForActor: false, IsAnonymous: false,
  NotPlayLipSyncAnim: false, IsOverrideStyle: false, OverrideStyle: 0, IsNotOpenIfSkipedMostRecent: false,
  MaintainPerformanceState: 0,
} as const;

/** Makes everyone's talk. The answer gives a person's: what `actor({ talk })` takes. */
export function talks(people: readonly Person[]): (person: Person) => string {
  const labels: { [label: string]: Text } = {};
  let answers = 0;   // (the game numbers the answers of a message file: label 0001, 0002...)
  const name = (i: number): string => `Line${i}`;
  let lines = 0;

  // (the texts first: the file's name, which every line names, is known once it is declared)
  type Said = { readonly label: string; readonly first?: number; readonly then?: readonly (readonly Said[])[] };
  const read = (list: readonly Line[]): readonly Said[] =>
    list.map((line) => {
      const label = name(lines++);
      if (!asks(line)) {
        labels[label] = line;
        return { label };
      }
      labels[label] = line.ask;
      const first = answers + 1;
      for (const a of line.answers) labels[String(++answers).padStart(4, "0")] = a.answer;
      return { label, first, then: line.answers.map((a) => read(a.then)) };
    });
  const said = new Map(people.map((p) => [p.id, read(p.talk)]));
  const file = messages({ file: "EventFlowMsg/People.msbt", labels }).replace(/\.msbt$/, "");
  const word = file.slice("EventFlowMsg/".length, -"_People".length);   // (this mod's word, in every name it makes)

  const row = (p: Person): string => `${word}_Talk_${p.id}`;
  for (const p of people) {
    const ops: ContentPatchFlowOp[] = [];
    let made = 0;
    // (an event names only events made before it, so the last line is made first)
    const say = (list: readonly Said[]): string => {
      let next: string | undefined;
      for (const s of [...list].reverse()) {
        const id = `E${made++}`;
        let question = {};
        if (s.then && s.first !== undefined) {
          const cases = s.then.map(say);
          next = `${id}A`;
          ops.push({ op: "switch", id: next, actor: "GameSystemActor", query: "EventQueryTalkChoice2", cases });
          question = { ChoiceNumber: 2, ChoiceLabel1: s.first, ChoiceLabel2: s.first + 1 };
        }
        ops.push({
          op: "action", id, actor: "Npc_EventStarter", action: "EventTalk",
          params: { ...TALK, IsCloseDialog: next === undefined || s.then !== undefined, MessageId: `${file}:${s.label}`, ...question },
          ...(next === undefined ? {} : { next }),
        });
        next = id;
      }
      return next!;   // (a list has a line: people.ts)
    };
    const to = say(said.get(p.id)!);
    ops.push({ op: "entry", id: "Start", entry: "Talk", to });
    patch({ target: `Event/EventFlow/${row(p)}.bfevfl.zs`, from: `Event/EventFlow/${BASE}.bfevfl.zs`, flow: ops });
    patch({ target: SETTINGS, rows: [
      { op: "add", key: row(p), from: BASE_ROW, set: { FlowchartFileName: `Work/Event/EventFlow/${row(p)}.evfc` } }] });
    patch({ target: INFO, rows: [{ op: "add", key: row(p), from: BASE_ROW }] });
  }
  return row;
}
