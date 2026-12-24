# Made From Two

An example of [asset patches](../../files.md#a-file-made-from-several) that name what they are made from. It ships two new
files as patches alone:

- `Example/MossyStone.txt`, made from two game files, `Example/Stone.txt` and `Example/Moss.txt`;
- `Example/MossyWall.txt`, made from the first: the file another patch of the mod makes.

`requires` names the feature `content.patch.assetSources`, as `mod check` asks of a mod with such a patch: an older
Longshot does not read them. The two game files are made up, so the game makes neither file and its log says why; the
mod tool's tests give them to `mod asset` and make the patches again. With files of your own game they are made so, each
new file first written in `extracted-assets/`:

```sh
Longshot.exe mod asset diff Example/MossyStone.txt --from Example/Stone.txt --from Example/Moss.txt
Longshot.exe mod asset diff Example/MossyWall.txt --from mine:Example/MossyStone.txt
```

It has no script, so no `mod test`: `Longshot.exe mod check docs/modding/examples/made-from-two` reads each patch and
checks that the mod makes the files of its own they name; `Longshot.exe mod asset status` says whether each game file is
the one a patch names.
