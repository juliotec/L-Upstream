# Developer docs

How to set up, build, test and ship a change to Longshot, the rules it meets, and how each part works. Player
documentation is in [../user](../user) and is published on the website. Start with [CONTRIBUTING.md](../../CONTRIBUTING.md);
agents also read [AGENTS.md](../../AGENTS.md).

| Page | Read it to |
|---|---|
| [Setup](setup.md) | take a PC from nothing to a built game: tools, the Tooling repository and plugin, the compiler, your dump |
| [Developing](developing.md) | build quickly, test against a base, use the job queue, run checks and the game, measure, profile, debug, and take a change from claim to merge |
| [Porting a game](porting-a-game.md) | take another Switch 2 game from its dump to a supported one: build it with no package, fix what the shared layers lack, add its package, make the options work, check it |
| [Standards](standards.md) | know what a change must meet: switches, code rules, fixes and checks, measured gains, pull requests |

## Reference

How each part is implemented.

| Page | Covers |
|---|---|
| [Architecture](reference/architecture.md) | the builder, host and renderer, from dump to game folder, the caches, the frame pipeline, memory, device policy, and the rules |
| [The build](reference/build.md) | running `longshot-builder`: its commands and options, build switches, the compiler memory gate, the guest profile, build times, errors by code |
| [The builder](reference/builder.md) | how `longshot-builder` works: its crates, the lift and its mid IR, units, gen/, the compile, the stores, the runtime, its checks |
| [Shader preparation](reference/shader-preparation.md) | what a build's `--prepare-shaders` run does, its journal, the supervisor that starts it again past a shader the driver dies or hangs in |
| [Builder events](reference/build-events.md) | what `longshot-builder --output json` tells a launcher: the events, the error codes, the exit status |
| [Ray tracing](reference/ray-tracing.md) | the scene as acceleration structures, ambient occlusion and sun shadows, global illumination, reflections, and their switches |
| [Switches](reference/switches.md) | how the game reads switches, the options file, and the switches developers use |
| [Profiling](reference/profiling.md) | the profiling mode, frame trace, Tracy's zones, draw and performance statistics, the readers |
| [Control bridge](reference/control-bridge.md) | driving a running game from tools and tests: the protocol, `Longshot.exe mod`'s commands and `longshot_ctl.py` |
| [Pipeline state lists](reference/pipeline-states.md) | the shipped pipeline lists and the pipeline tour |
| [A game's own shader programs](reference/game-shaders.md) | the programs a package gives the renderer a role for, and what each role does |
| [A game's own rendering](reference/game-renderer.md) | drawing something of its own for one game: when a package's code is called, what it may use, an example |
| [Releases](reference/releases.md) | versions, channels, the release workflow, making a release, signing, `tools.lock` |
| [CI](reference/ci.md) | what Forgejo Actions runs, when, and on which runners |
| [The C–Rust line](reference/ffi.md) | `game/game.h` and host-sys's `ffi.rs`, each generated from the other side (`cargo run -p ffi-gen`) |

Features: [crash window](reference/crash-window.md) · [fullscreen monitor](reference/fullscreen.md) ·
[HDR](reference/hdr.md) · [headset](reference/headset.md) and [the fake headset](reference/fake-headset.md) ·
[input](reference/input.md) · [mods](reference/mods.md) · [mods' network engine](reference/net-engine.md) ·
[the Insert menu's settings](reference/settings-declarations.md) ·
[NFC tags](reference/nfc.md) · [the Debug progress pages](reference/debug-progress.md) · [the process sandbox](reference/sandbox.md) ·
[profiles](reference/profiles.md) · [mod packs](reference/mod-packs.md) ·
[saves](reference/saves.md) · [the title screen's list](reference/title-menu.md) · [the title screen's look](reference/title-look.md) · [upscalers and frame generation](reference/upscalers.md) ·
[UI's draw list](reference/ui-draw-list.md) (the mods' UI in Rust: the renderer contract)

The game's code as Longshot changes it: [hook sites](reference/hooks.md), [its screen effects](reference/post-effects.md), [reverse engineering](reference/reverse-engineering.md) (finding them) and the [parity gates](reference/parity-gates.md)
that check a refactor of it against `main`.
