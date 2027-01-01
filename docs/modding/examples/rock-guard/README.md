# Rock Guard

Asks the game to halve whatever an Octorok hits Link with, the rocks it spits or itself; the mod's log says what hit him
and who threw it.

What it shows:

- a damage rule's `where.source` ([Rules](../../rules.md#who-dealt-a-hit-wheresource)): `owner` names who threw
  or shot what hit (the Octorok, for its rock), `type` what hit (a projectile that is an actor of its own, or the
  attacker; in the runs recorded, an Octorok's rock that hurt Link named the Octorok);
- `actors.damaged`'s `sourceType` and `ownerType` (and their keys), filtered to Link's hits with `{ type: "Player" }`.

Its tests ([test/guard.test.ts](test/guard.test.ts)) deal hits with the fake game's `damage({ source, owner })`. Run them
from the root of a Longshot checkout:

```sh
Longshot.exe mod test docs/modding/examples/rock-guard
```

Which actor a hit names in the game, and who the game says threw it, is read from the game's own links at each hit. Runs
on Windows logged both for hits that dealt damage; a rule with `source`, this mod's, is
not confirmed by a game run yet
([docs/dev/reference/actors.md](../../../../docs/dev/reference/actors.md#who-dealt-a-hit)).
