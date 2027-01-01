# The game's objects in Blender

Build a place out of the game's own objects, see the real ones as you work, and still have a file you can share. This
guide puts a pot of the game and one of its wood textures in a Blender file, then sends the file to a friend. You write
no code.

The file you make never holds anything of the game. It keeps a plain box with a name where each object goes, and your
PC shows the real model in the box, out of your own copy of the game. Those models are in a folder on your PC called the
**catalog**.

It is about working in Blender. To walk in the game through what you build, begin with
[a map of your own](first-campaign.md#3-a-map-of-your-own): it makes you a file with a ground and a place to arrive, in the
mod's `maps/` folder. Steps 2 to 7 are the same for that file, with `maps/den.blend` in place of `cave.blend`.

**Steps:** [1. Make a mod](#1-make-a-mod) · [2. Find an object](#2-find-an-object) · [3. Take it](#3-take-it) ·
[4. Open your file](#4-open-your-file) · [5. Add the object](#5-add-the-object) ·
[6. A texture of the game](#6-a-texture-of-the-game-on-your-own-mesh) · [7. Save](#7-save) ·
[8. Send it to a friend](#8-send-it-to-a-friend) · [9. What never to share](#9-what-never-to-share)

## What you need

- **Longshot, with your game built by it.** Every command below is the program you start Longshot with:
  `Longshot.exe` on Windows, `./Longshot` from its folder on Linux. The Longshot Launcher installs it for you:
  [finding `Longshot.exe`](getting-started.md#finding-longshotexe) says where.
- **[Blender](https://www.blender.org/download/)** 4.2 or later. You need to know how to move around in it and how to
  add a cube. It is all you install: no Python, no add-on.
- **A terminal.** On Windows, open the folder you want to work in, type `cmd` in its address bar and press Enter.

Each command is given for Windows, then for Linux. If the terminal says it doesn't know `Longshot.exe`, type its full
path instead, between quotes: `"C:\path\to\Longshot.exe" mod init my-first-map`.

## 1. Make a mod

```sh
Longshot.exe mod init my-first-map
cd my-first-map
```

Linux: `./Longshot mod init my-first-map`, then `cd my-first-map`. From there the program is one folder up, or wherever
you keep it: `../Longshot`.

You should see `made local/my-first-map in my-first-map:` and a list of files. The next two steps only work in a mod's
folder. Anywhere else they say `no mod.toml: the folder is not a mod's`.

## 2. Find an object

```sh
Longshot.exe mod catalog --kinds model --find "obj pot"
```

Linux: `../Longshot mod catalog --kinds model --find "obj pot"`

You should see a list of the game's models with both words in their name, one a line:

```text
model:Obj_Pot_A.Obj_Pot_A_01  (Obj_Pot_A_01, Pot)
```

The first part is the model. The names in brackets are the objects that wear it: you will need one in step 5.

- **Put several words between quotes.** Without them, the second word is taken for a folder.
- **The names are the game's own.** A chest is a `TBox`, so `--find chest` finds something else. Try a shorter word, or
  leave `--kinds model` out to search everything: textures, sounds, movements, effects.

## 3. Take it

Give `--take` the model's name from the list:

```sh
Longshot.exe mod catalog --take "model:Obj_Pot_A.Obj_Pot_A_01"
```

Linux: `../Longshot mod catalog --take "model:Obj_Pot_A.Obj_Pot_A_01"`

You should see:

```text
3 to write, about 1 MB
wrote 3 (1 MB), 0 there already (made of your own game: never commit or ship it)
```

That is the pot and its two pictures. They are not in your mod: the catalog is in the builder's own cache, in
`catalog/local.my-first-map`. `Longshot.exe mod where` says where that cache is, on its `cache` line. You never need to
open the folder.

## 4. Open your file

1. Start Blender, delete the cube, and save the empty file as `cave.blend` in the `my-first-map` folder. Close Blender.
2. Open the file with the catalog:

```sh
Longshot.exe mod catalog --open cave.blend
```

Linux: `../Longshot mod catalog --open cave.blend`

You should see `it names nothing of the game's to take`, as the file is still empty, and Blender opens. If Blender is
not found, give its path: `--blender "C:\path\to\blender.exe"`. The terminal takes no other command until you close
Blender.

3. With the mouse over the 3D view, press **Z** and choose **Material Preview**. Blender opens in its grey view, which
   shows no colours.
4. Press **N**. A sidebar opens, with a **Longshot** tab on its edge. Click it. **The game's objects** is the part used
   here; **Map** is for [a map of your own](first-campaign.md#3-a-map-of-your-own).

Always open the file this way: opened from Blender itself, it has no Longshot tab and shows the boxes alone.

## 5. Add the object

1. In the Longshot tab, click **Add an object of the game**.
2. Click in **Actor**, type `pot`, and choose `Obj_Pot_A_01` in the list. Click **OK**.

You should see the pot at the 3D cursor, with its name. It may be white for a moment, while Blender prepares its colours.

Move it with **G** and turn it with **R**, like anything in Blender. Copy it with **Shift+D** for a second pot.

The list only has what you took. You can type another object's full name all the same: you get a box of one metre. Save,
close Blender, and run step 4's command again: it takes the model from your game, and the box becomes the object.

## 6. A texture of the game on your own mesh

The terminal of step 4 waits for Blender to be closed. Leave it and Blender open, and open a second terminal in the same
`my-first-map` folder.

There, find a texture and take it, as you did for the pot. `_Alb` at the end of a name is the colour picture:

```sh
Longshot.exe mod catalog --kinds texture --find "wood kakariko alb"
Longshot.exe mod catalog --take "texture:CmnTex_Wood_Kakariko_Box_A_Alb"
```

Linux: the same two lines with `../Longshot`.

Then, in Blender:

1. Add a cube (**Shift+A**, Mesh, Cube) and give it a new material in the **Material** tab.
2. At the bottom of that tab, open **Custom Properties** and click **New**.
3. Click the gear beside the new property. Set its type to **String** and its name to `game_texture`, and click **OK**.
4. Type `CmnTex_Wood_Kakariko_Box_A_Alb` as its value.
5. In the Longshot tab, click **Hide the game's models**, then **Show the game's models**.

You should see the wood on your cube. Leave the material's **Base Color** alone: the picture is only shown where nothing
is linked to it.

## 7. Save

**Hide the game's models** shows the file as it is for everybody else: a box for each pot, with its name on it, and your
cube without the wood. **Show the game's models** brings them back.

Save with **Ctrl+S**. The models can stay on the screen: the file only gets the boxes, their names, and what you made
yourself. If the tab says **Not saved, the game's own:**, you used a piece of a game's model in something of yours. Put
a piece of your own in its place.

## 8. Send it to a friend

Send `cave.blend`, and nothing else. Your friend needs Longshot with their own game built, and Blender. They need no mod:
they put the file in any folder, open a terminal there and run:

```sh
Longshot.exe mod catalog --open cave.blend
```

Linux: `./Longshot mod catalog --open cave.blend`

They should see how much is taken from **their** game, and Blender opens with the pots and the wood in place. To take the
models without opening Blender, they use `--for` in place of `--open`.

Somebody without the game can open the file in Blender as any other. They see the boxes.

## 9. What never to share

**The catalog.** Its models and pictures are your game's. Don't send them, put them on a website, or add them to a git
repository. That also goes for a picture or a model you copied out of it, and for a file you imported one into by hand.
Use the Longshot tab and `game_texture`, and there is nothing to think about.

Before you share a mod's folder, let Longshot look through it:

```sh
Longshot.exe mod check
```

Linux: `../Longshot mod check`

You should see `no problems`. A file of the game's is named with the words `made from your own game`: delete it. The check
knows these files by a mark, which is lost when a picture is saved in another format, so it doesn't replace your own care.

## Where to go next

- [A map of your own](first-campaign.md#3-a-map-of-your-own): a place in the game, made from a Blender file with one command.
- [Everything the catalog does](tools.md#catalog): whole maps of the game to look at, movements, sounds and effects.
- [Content](content.md): your own objects and the game's, placed in the game's maps by a mod.
- [Your first mod](getting-started.md): a mod with a script, tested and shared.
