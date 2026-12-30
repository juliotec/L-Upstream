# The game's own screen effects

`gfx.setPost(options)` ([the guide](../../modding/gfx.md#the-games-own-screen-effects)) softens the game's vignette, its
depth blur, its edge blur and the dark that closes in on defeat, or turns them off. This page is what was read of the
game for it (build e0f3ccfa), and how Longshot's half works.

## How the game draws them

**Three of them in one draw.** The depth of field draw (f_8027f550, on the worker threads, once a view) draws the depth
blur, the edge blur and the vignette. It has two kinds, by a number of its object's (+0x7c0), and the game only uses
kind 0 ([below](#what-the-game-never-turns-on)).

- **Kind 0** (f_80280270) draws from a block of 0x588 bytes of settings, one a buffered frame, which every view shares.
  The draw loads the block's pointer once (`x15`) and keeps it in its own record on the stack (`x2`, +0x10), from which
  it loads it again after each call it makes. The block holds what each effect is drawn with
  (`game_core::layout::postfx` names what is used here), and, from +0x4d8, the 12 programs that go with those values.
  They were picked by f_8034c860 when the values were last changed: it reads the block and writes the 12 pointers,
  nothing else. A value changed without it would be drawn with programs made for another.
  - The vignette: on (+0x78), its colour (+0x3a0) and how it is laid over the picture (+0x380): mixed by its alpha,
    added, multiplied or screened. When it is black and mixed, the game merges it into the last blur pass.
  - The edge blur: on (+0x98) and its strength (+0x360), held to 0..1 by the draw.
  - The depth blur: its strength (+0x238) in halvings of the picture, and a switch each for what is near (+0x18) and
    what is far (+0x38). The draw first makes softened pictures, halving after halving, then blends them into the view
    by that strength: at 0 no blur is drawn. The other strength (+0x258) is a halving that two steps of the making
    read: one that +0x580 turns on, and one for what is near (+0x18 and +0x58 both on, at 0x80281fa8). The blend never
    reads it.
  - The edge blur is made of the depth blur's halved pictures, as soft as its strength says: at a depth strength of 0
    the game draws no edge blur either.
  - Four floats of scratch (+0x550) that the draw writes and reads again itself.

**The defeat's filter** is part of the last draw of the picture (f_80697370): whether it is on and how strong are read
from its object and stored for the shader. Off, the shader leaves the filter out. It is the dark that closes in around
Link until only a circle is lit: a start and an end radius, and a strength that the game brings from 0 to 1 in 2.5
seconds. The Game Over screen then shows a still of the picture, blurred: a factor changed there is not seen until the
next defeat.

**Where the game uses them** (seen in runs): the vignette, the edge blur and a near blur in cutscenes only. In ordinary
play, on every map tried, just the far blur is on, at a strength of 0.75 from about 1,000 m to 3,000 m.

### What the game never turns on

The same draw can do two more things. `gfx.setPost` leaves both alone, as nothing in the game's files asks for them:

- **Kind 1, a camera's lens** (f_83515de0; its settings are named `mFNumber`, `mAperture`, `mFocalDistance` ...). The
  four `agl/DepthOfFieldParam` files have `Doftype` 0. f_80351da0 makes the kind 1 while a camera's setting asks for it,
  and the one command that does (`ExecuteCameraSetCoCDof`) stands once, in `PostProcessingActor`'s logic, for its event
  `EventSetCoCDoFForTimeline`: none of the 915 event flows has it. They use `EventSetDoFForTimeline`,
  `EventSetDoFForFlowchart` and `EventSetAdvancedDoFForFlowchart`, whose blur is kind 0's.
- **A shimmer like hot air's** (`indirect_enable`, +0x118, drawn with the far blur from a picture at +0x548):
  `IndirectEnable` is off in the same four files, no pack or logic file names it, and no picture was there in any run.

The player's *Depth of field* Off (`dof.enable`, [the detail mod](../../../games/oot/mods/detail/sites.toml)) returns at the
start of f_8027f550, so it takes the edge blur and the vignette with it, and a mod's numbers for the three are not
looked at. The defeat's filter is another draw's: a mod's number still counts there.

## What Longshot does

The factors of every mod's handles are multiplied by the API (`api::services::post`) and handed to `game_core::postfx`.
Only 0 is 0: a product over it is at least 0.001, so a fade's last steps do not turn into the picture of 0. The game's
own data is never written.

| Site | Where | What it does |
|---|---|---|
| `postfx.settings` | f_80280270, just after `x15` is loaded | the block copied, the copy softened, its programs picked by the game's own function, and `x15` and the record's pointer set to the copy |
| `postfx.defeat` | f_80697370, once both are loaded | the strength multiplied; at 0 the filter off |

- **The copy** is made at each draw from the game's block, so a draw always starts at the game's own numbers and nothing
  adds up. It goes to one of 32 places in guest memory, taken once for the run: the place is the draw's, known by its
  record's address, which is on its thread's stack while it runs. Another draw takes it only after 120 presents without
  use. If all 32 were in use the view would keep the game's own effects, and the log would say so once.
- **The order** matters: the pointers are set only after the programs were picked. If the call was refused, the draw goes
  on with the game's block.
- **How the numbers move**: a vignette goes to the colour that leaves the picture as it is (alpha 0; white where it is
  multiplied; black where it is screened). The edge blur's strength is held to 0..1 first, as the game does, then
  multiplied. The depth blur's `v` is a power of two, so half of it is not `v / 2`: `log2(1 + k (2^v - 1))`.
- **A depth blur of 0 beside an edge blur**: the strength stays, for the edge blur, and the near and far switches go
  off. The other strength (+0x258) stays too: it only goes into the softened pictures (with near off, not even by the
  near step), and with near and far off the blend takes those for the edges alone. Between 0 and 1 the edge blur softens
  with the depth blur, since the blend has one strength for the two and no cap on either: a fade of the depth blur to 0
  ends with the edge blur jumping back to whole, which the guide says.

## The cost

With no mod asking, `postfx.settings` and `postfx.defeat` have no handler: a test of the site's flag, once a view.

What an effect at 0 saves is small (RTX 5080, a 1280x720 scene, `RX_VK_PASS_TIMING=1`, King Dodongo's entrance, 600
presents a time): with the vignette and both blurs at 0 the frame has about 6 passes fewer, and the passes take 0.84 ms
instead of 0.87. In ordinary play (Hyrule Field) nothing was saved: the same passes run with the depth blur at 0.

## What was not done

- **Writing the game's block and putting it back**: every view shares it and the game keeps it from frame to frame, so
  a change could outlive its mod.
- **A rule at each place a value is read** (about 40): none reaches the programs picked beforehand, so an effect at 0
  would still cost its GPU time.
- **Patched shaders**: tied to each version's programs, and an effect at 0 would be drawn all the same.
- **More than 1**: the edge blur is held to 1 by the game, and a deeper blur reads halvings the game may not have made.
