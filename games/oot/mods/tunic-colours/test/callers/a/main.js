// A mod that sets Link's colours, for system/tunic-colours' tests: it does what the test says in the event "do":
// { to, part, colour }, and logs the answer.
import log from "longshot/log";
import { event, self } from "longshot/mods";
import { setColour } from "mod:system/tunic-colours";

event("test/driver:do").on(async (d) => {
  if (d.to !== self) return;
  try {
    log.info("answer " + JSON.stringify(await setColour(d.part, d.colour)));
  } catch (e) {
    log.info("error " + e.name);
  }
});
