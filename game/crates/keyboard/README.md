# keyboard

The console's software keyboard (`nn::swkbd`), as a game uses it: it asks for a text, waits, may check what was typed with a function of its own, and gets the text or a cancel. This crate is the state between the two sides, with no game and no drawing.

## Main parts

- `Desk`: the host asks and waits (`ask`, `taken`), the panel answers (`accept`, `cancel`, `go_on`).
- `Ask`: what the game wants typed: its lengths, the characters it refuses, its texts.
- `config`: the console's config and messages, read and written as the game lays them out.
