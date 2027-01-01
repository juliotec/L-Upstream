# First Campaign

The campaign that [Your first campaign](../../first-campaign.md) starts from: copy this folder and make it yours.

- [data/people.json](data/people.json): who is in the story, where they stand and what they say. **This is the file to
  change.**
- [maps/](maps): a cave off Kokiri Forest. `cave.blend` is its Blender file; `cave.json` is the map, and all the game reads of
  it. `Longshot.exe mod map maps/cave.blend` writes it again, and leaves the two ends in the forest, written by hand.
- [mod.toml](mod.toml): the campaign's name, and `[campaign]`, which makes it a story of its own.
- [src/](src): what turns that file into people of the game, and says where a slip in it is. You need not touch it.

`Longshot.exe mod test` checks it over a fake game.
