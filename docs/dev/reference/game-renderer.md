# A game's own rendering

A game's package can bring rendering of its own: a compute shader in place of one of the game's, a pass before or after
it, buffers that last from frame to frame. It is a folder, `games/<id>/renderer/`, and nothing else in the tree names it:

| File | What it is |
|---|---|
| `src/lib.rs` | When it runs and over what, in Rust: a module of [`game-renderers`](../../../game/crates/game-renderers), its `RENDERER` naming the rest |
| `shaders/` | Its shaders, GLSL: each `.comp`, `.vert` and `.frag` compiled by the build (Vulkan 1.3); `.glsl` files are what they include |

It is for what the game itself draws or computes. A look over the finished picture is a mod's
[screen effect](../../modding/gfx.md), and a program that needs only another treatment by the renderer has a
[role](game-shaders.md).

## An example

A game sets its exposure by the picture's average brightness, so that a bright sky darkens everything. This package gives
it the median. The game's program is named in the package's `shaders.txt`, `own:` before a word of your choice, with the
numbers the code wants beside it (here where the program's constants hold two addresses):

```
own:exposure 1234567890abcdef counts=0x10 result=0x18
```

`src/lib.rs`:

```rust
//! The example of docs/dev/reference/game-renderer.md: a game that takes its exposure from the picture's average
//! brightness gets it from the median, which a bright sky does not move.

use game_renderer::{Buffer, By, GameRenderer, Package, Program, Shader, Work, spirv};

/// The histogram's 256 counts, and the one number the game's program makes of them.
static MEDIAN: Shader = Shader::compute(c"example_median", spirv!("example/median.comp"), 2, 2);

/// What the renderer calls: this package names one program and brings one shader.
pub static RENDERER: Package = Package::new(&["exposure"], &[&MEDIAN], &Exposure);

struct Exposure;

impl GameRenderer for Exposure {
    /// The game's dispatch, with everything it reads finished: the median's in its place.
    fn before(&self, work: &mut Work<'_>, program: &Program<'_>) -> bool {
        if !MEDIAN.ready() {
            return true; // (it cannot run here: the game's own does)
        }
        // (its line in shaders.txt says where its constants have the two addresses)
        let [counts_at, result_at] = [0, 1].map(|i| work.address(0, program.values[i] as u32));
        let (Some(counts), Some(result)) = (Buffer::game(counts_at, 1024, false), Buffer::game(result_at, 4, true))
        else {
            return true; // (the game's own runs)
        };
        let begins = [counts, result].map(|b| (b.skip() / 4) as u32);
        work.compute(&MEDIAN, &[counts, result], &begins, [1, 1, 1]);
        work.barrier(By::Compute, By::Any); // (what the game does next waits for it)
        false // (the game's is left out)
    }
}
```

`shaders/median.comp`:

```glsl
#version 460
// The brightness half the picture is under, 0 to 1, of its histogram of 256 steps
layout(local_size_x = 1) in;
layout(std430, binding = 0) readonly buffer Counts { uint counts[]; };
layout(std430, binding = 1) writeonly buffer Result { float result[]; };
layout(push_constant) uniform Begins { uint counts_begin, result_begin; };

void main() {
    uint all = 0u;
    for (uint i = 0u; i < 256u; i++) all += counts[counts_begin + i];
    uint step = 0u;
    for (uint under = counts[counts_begin]; under * 2u < all && step < 255u;) under += counts[counts_begin + ++step];
    result[result_begin] = float(step) / 255.0;
}
```

It is in the tree as [`game-renderers/example`](../../../game/crates/game-renderers/example), and its test
([`tests/example.rs`](../../../game/crates/game-renderers/tests/example.rs)) is a start for one of yours: the crate's
`fake` stands in for the renderer and notes what a package asks for, so its code is tested with no GPU and no game.

## The moments

[`GameRenderer`](../../../game/crates/game-renderer/src/lib.rs)'s functions, each empty unless the package writes it.

| Moment | When |
|---|---|
| `start` | Once, the device made. `false`: it cannot run here, and nothing else is called |
| `settings` | After the start, and each time a setting moved: `setting(c"<key>")` reads one |
| `submitted` | The game submits work, on its thread: 16 bytes for the dispatches in it, which run later (`Program::state`). For what moves with the game, as `player()` |
| `found` | A dispatch of a program of yours, before anything is made for it. `false` leaves it out at once |
| `before` | The same, everything bound and what came before it ended. `false`: yours stands in for it |
| `after` | Right after it |
| `drawn` | A program of yours drew into the scene's depth, while an upscaler or frame generation takes the motion image. To note what `motion` is to draw |
| `motion` | The motion image has the camera's motion in it: draw yours over it (`Shader::motion`, `Work::draw_motion`) |

They are called from the threads that record the game's work, more than one at a time: what a package keeps is behind a
`Mutex`. A program no line names costs nothing more than it did, and a game with no `renderer/` nothing at all.

## What it may use

- **What the program was given**: `Work::constant` and `Work::address` read its constant buffers, `read_game` the game's
  memory, as they are for this very dispatch.
- **Buffers**: `Buffer::game` is a piece of the game's memory, which begins up to `skip()` bytes early because a binding
  must be aligned; `Own::new` is a buffer of the package's own on the GPU, freed when it is dropped (the renderer waits for
  the GPU). `Buffer::NONE` is read as zeros.
- **Work**: `fill`, `write`, `compute`, `draw_motion`, in the order asked. Nothing waits for anything but where a `barrier`
  says so: put one between two passes of yours that share a buffer, and one `By::Any` before the game reads what you wrote.
- **Words back**: `read_back` copies up to 16 words, which `Read::done` gives some frames later. Never waited for.
- **To try things**: the words after `RX_VK_GAME_RENDERER=` are `options()`, and `0` turns the whole of it off.

There is no Vulkan here, and nothing of the game's side: a package depends on `game-renderer` alone. A setting is a
mod's row as any other, made the game's own by `[own]` in `game.toml` ([games/](../../../games/README.md)).

## Seeing it work

1. Find the program: [porting a game](../porting-a-game.md#name-its-shader-programs) says how to find its key.
2. `cargo test -p game-renderers` compiles the shaders and the code. Give it a test with the `fake`.
3. Start the game. The log has `vk: game renderer: the shader <name> is ready` at a shader's first use, or why it is not;
   a line of `shaders.txt` whose word the code does not have is named there too. `log` writes lines of your own.
4. Change a shader without a build: `glslang --target-env vulkan1.3 -V median.comp -o <folder>/example_median.spv` and
   start with `RX_VK_SHADER_DIR=<folder>`.
5. Compare with `RX_VK_GAME_RENDERER=0`, the same build without it.

## Lists with more room

Most packages need nothing of this part. It is for a pass that makes *more* of something than the game does, where the
game's own programs then draw it: they hold their counts to the size of the game's buffer. `game_renderer::lists` gives such
a list a bigger buffer.

A package says which lists there are, 256 at most (`List`: where the first record is, a record's size, the game's own room), and how each
program uses them (`Variant`: the program's tag, and for each list where its address is and how many stores fill a record).
The renderer checks a program against that, and translates it a second time with its records in a buffer of the renderer's
and its room read from that buffer. A program that does not look as it was said is left alone, and the log says why. Mesh
programs have no tag there: each that reads the list as described gets a variant, since a game draws one list with many.
A program that draws a list has another key as a variant, so name it in `shaders.txt` by its code's key, which stays.

- `lists::take(address, state)`: from here on the dispatches whose counts are in the list at that address run their
  variants, and get this state. `leave` ends it. A draw runs its variant while a variant filled the list it draws.
  A mesh program that has none reads the game's own list: before the first such draw, which is logged, and after each
  dispatch from then on (and the package's `after`), the records are copied there too, up to the game's room.
- `List::room(address)`: the renderer's buffer and how much it holds, for a pass that fills the list itself.
- `List::want(address, records)`: more room, from the next fill on. It never shrinks.

The numbers of a list are part of the players' shader caches: change one and those programs are translated again.
[`list_pass.h`](../../../gpu/vk/eden/shader_recompiler/ir_opt/list_pass.h) has what a program must look like.

The C side is [`gpu/vk/game_renderer.h`](../../../gpu/vk/game_renderer.h) (the table) and `gpu/vk/vk_game_renderer.cpp`,
and for the lists `game_lists.h` and `vk_game_lists.cpp`.
