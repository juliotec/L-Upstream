The emoji font (game/crates/ui's `Fonts`, tried after the body fonts and the host's): Noto Color Emoji (Google; the
Android, Chrome and Play Store emoji), under the SIL Open Font License 1.1 (OFL.txt). Unmodified and not renamed;
game/crates/ui/src/text.rs compiles the file in with include_bytes. Its letters are emoji code points alone: a letter
any other font has stays that font's, and a letter none has falls to this. Its glyphs are CBDT/CBLC bitmap strikes
(a 109 ppem strike of 32-bit PNGs); game/crates/ui/src/atlas.rs reads them with skrifa's bitmap strikes and rasterises
them onto the atlas's RGBA8 colour pages, drawn as IMAGE quads.

- noto-color-emoji/: Noto Emoji v2.057 (Unicode 18.0), from https://github.com/googlefonts/noto-emoji at commit
  3f09871afd5de7289104b2feb6192f5c196af32a, 2D/fonts/NotoColorEmoji.ttf and its 2D/fonts/LICENSE (kept as OFL.txt).

sha256 of the files:
15671215ab769fdc7162a045d56fd7d7e477c51b04e6b3c761d914d8fdd6cc44  NotoColorEmoji.ttf
6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2  OFL.txt

tree-sha256: a0b3817f97edee019ffe5d27df4410ea3400444e361a71804f1a0877fba5eaa7
