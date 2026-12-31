# HDR

How a game's picture gets to an HDR10 display, for whoever adds a game or changes the present. What a player sets is in
[the user guide](../../user/graphics-and-controls.md); the rows are the `hdr` system mod's (`game/mods/hdr`).

## The HDR row

| Saved value | Row | The game is told | The picture |
|---|---|---|---|
| 0 | Off | an SDR display | SDR |
| 3 | Auto | an HDR10 display | the game's own HDR10 picture where it presents one, else its SDR picture expanded |
| 2 | Native | an HDR10 display | the same; which picture is HDR10 goes by the format alone (below) |
| 1 | Expanded | an SDR display | the SDR picture made HDR10: its white at the paper white, its highlights up to the peak |

The rows are in the order the menu lists them. The values never change: profiles, `value ==` rules and `hdr_row.h` go by them.

"Told" is the answer to `nn::vi::QueryDisplayHdrStatus` (`host/nn_vi.c`), and HDR10 is told only while the output is one.
`gpu/vk/hdr_row.h` holds the rules, with no Vulkan and no game in them; `gpu/vk/tests/present/hdr_row.cpp` is their check.

## Which picture is the game's own HDR

A game that asks about the display may still present SDR, so asking is no proof. Its format alone is none either: an SDR picture
can have 10 bits. With Auto a presented picture is taken for the game's HDR10 one when both hold: the game's last question was
answered with HDR10 (the host's notice `HOS_OPT_HDR_TOLD`), and the picture is `RGB10A2`. Until then it is expanded, so a game
without HDR never shows a wrong picture. With Native the format decides alone.

A game turns some frames after the row changes. Its PQ pictures that still come are shown as what they are: they count as HDR10
until one of another format comes. After Off the HDR10 output stays for them, at most 120 presents; after Expanded they count
as HDR10 for as long, then every picture is expanded. So Expanded also puts right, about two seconds later at 60 fps, a game
whose SDR picture has 10 bits and that Auto took for HDR.

The page says what is shown (`status.hdrShown` in the row's notes: `LsRendererStatus.hdr_shown`), and why a picture stays SDR
(`status.hdrSdrWhy`). The log has a line at each change (`vk: present: ...`).

## Paper white, peak and contrast

- **Expanded**: the present applies all three, at once.
- **The game's own**: the game is told the paper white and the peak (`QueryDisplayHdrPaperWhite`, `QueryDisplayHdrStatus`) and
  makes its picture for them. A game that asks each frame follows the rows at once. One that asks only at the start keeps its
  first answer until its package makes it ask again. Contrast is graded at the present, under the peak.
- The brightness a game hands over with a frame (`SetLayerNextHdr...LuminanceRangeMetadata`) is for a screen's own tone mapping
  and is not used.
- **Overlay brightness** (`hdr_overlay_brightness`, `gpu/vk/overlay_brightness.h`): what Longshot draws over the game (the Insert
  menu, the mods' panels, the FPS counter) has its white at this share of the paper white, with every value of the row but Off.
  The game's picture is not touched by it.

## Checking a game

`RX_VK_OFFSCREEN_HDR=1` makes a headless run present as to an HDR10 display, and the `RX_VK_SHOTS` series holds the PQ codes it
would get (the control bridge's `shot` does not: it is the picture before that step). With `RX_VK_SHOT_GO` every present across a
change of the row is written, which shows a frame that is wrong for a moment. Read numbers, not
the look: the HUD's white beside the paper white, the brightest pixel beside the peak, black at 0. Then change the row and its
page's rows while the game runs, and look at the log's `vk: present:` lines. How bright a real screen shows it needs that screen.
