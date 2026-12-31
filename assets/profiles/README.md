# Play profiles

Profiles the build compiles with, committed so every build of a checkout uses the same ones: the release's builders,
a player's own build (with DLSS or FSR 4 too), and a developer's. No game code or data: it holds names of Longshot's own
functions, a hash of each one's shape and how often its branches ran. How often a game's own functions ran, its guest
profile, is in that game's package (`games/<id>/guest.profile.xz`).

## longshot_vk.profdata.xz: the renderer's

The Vulkan back end's play profile (`RX_VK_PGO`; docs/dev/developing.md, "Record the renderer's play profile"),
compressed with xz. longshot-builder unpacks it into the work folder (`longshot_vk.shipped.profdata`) and builds the
renderer's own files with it, unless `RX_VK_PGO` says otherwise (builder/crates/build-compile/src/vk_profile.rs). A
compiler that can't read it builds the renderer without it.

One profile serves every OS and GPU. It is made of one recording a PC, each a file of its own in
`assets/profile_recordings/` (`SHA256SUMS` beside them says of which; no release carries them), and of nothing else: a new
recording takes the place of its PC's old one, whose counts are gone with it (`merge-profile <dir> --publish <name>`;
`--remake` after one was deleted). Functions that never ran are left out (`--sparse`): with a count of 0 they would be
compiled as code that never runs, on GPUs that do run them too.

The OS matters, as counts are found by a function's mangled name and many differ: a 64-bit integer is `y` on Windows and
`m` on Linux, and the C++ library's types have other names. Of ten minutes of play on Windows, a profile recorded on Linux
alone had counts for 45 % by weight; 27 % more it had under the Linux name. A profile of its own for a kind of GPU was
measured on an RTX 4070 SUPER, a Steam Deck and an RX 580: no clear gain over a shared one with that GPU's recording in it.

It ages rather than breaks: a function changed since the recording is compiled as
if there were no profile, the rest keep theirs. Record it again before a release, and when the renderer has changed much.

Recorded (8,834 functions have counts; compiler: LLVM 23.1.5's clang on each, llvm-mingw's on Windows):

- **linux-rtx3090**: 2026-12-22, main 90d2936b, NVIDIA GeForce RTX 3090 (driver 620.70.06, native mesh shaders), CachyOS,
  Ryzen 9 7900X, headless, 1280x720, uncapped, three sessions, the counters cleared once warm in the first scene of each.
  Two over eight scenes of `dev.py ab` (market, hyrule-field, kakariko, kokiri-forest; deku-tree, lake-hylia, lost-woods,
  hyrule-field-adult), about 2 minutes a scene: the game's own upscaler, DLSS, DLAA, and DLSS with ray tracing on Medium.
  One over market, hyrule-field, lost-woods and hyrule-field-adult: FSR 3.1, no upscaler, GSR 2, and FSR 3.1 with ray
  tracing on Medium.
- **windows-rtx4070-super**: 2026-12-16, NVIDIA GeForce RTX 4070 SUPER (driver 621.24), Windows 11, Ryzen 9 9900X, Threaded
  rendering on, child Link, two recordings played by hand: main 2c0f02e6, 10 minutes at 3440x1440 with DLAA, DLSS and no
  upscaler, ray tracing with all its effects, some and none, in the Market, Hyrule Field, Kakariko, Kokiri Forest, the
  Deku Tree, Zora's Domain and Lake Hylia; main 73d9745b, 9.4 minutes at 2560x1440 with the same upscalers, no ray
  tracing, the same places but Lake Hylia, and Death Mountain Trail, for what had changed between the two (`draw`,
  `build_descriptors`, `replay`).
- **windows-rtx3080**: 2026-12-22, main 2c147526 with the renderer changes merged after it, up to c584be81, NVIDIA GeForce
  RTX 3080 10 GB (driver 621.47, native mesh shaders), Windows 11, Ryzen 9 3900X, in a window, 2560x1440, uncapped, V-Sync
  off, Threaded rendering at Auto, played by a script: Link running and the camera turning, two games, the counters cleared
  once warm in the first scene of each. As a child in the Market, Hyrule Field, Kakariko, Kokiri Forest, the Deku Tree,
  Zora's River and the Lost Woods; as an adult in Hyrule Field, Kakariko, Lake Hylia, Goron City, the Fire Temple and the
  Water Temple. In each scene 25 s of each: the game's own upscaler, DLSS, DLAA, FSR 3.1, GSR 2, no upscaler, MAKO, DLSS
  with Dynamic resolution, DLSS with ray tracing on Medium, and FSR 3.1 with its frame generation at 2x.
- **windows-rtx5080**: 2026-12-30, main 59a929918, NVIDIA GeForce RTX 5080 (driver 617.42, native mesh shaders), Windows 11,
  Ryzen 9 7950X, headless, 1280x720, uncapped, V-Sync off, played by a script: Link running and the camera turning, one game,
  the counters cleared once warm in the first scene. As a child in the Market, Hyrule Field, Kakariko, Kokiri Forest, the
  Deku Tree and the Lost Woods; as an adult in Hyrule Field, Lake Hylia, the Fire Temple and Zora's Domain. In each scene
  12 s of each: the game's own upscaler, DLSS, DLAA, FSR 3.1, GSR 2, MAKO and no upscaler; in the Market, Kokiri Forest,
  Hyrule Field (adult) and Zora's Domain also 12 s of ray tracing on Medium.
- **steam-deck**: 2026-12-22, main 90d2936b, Steam Deck (LCD), Van Gogh APU, Mesa RADV 26.2.0-devel (no VRAM mirrors, mesh
  shaders as compute), SteamOS: the game's benchmark (the Market, Hyrule Field, Zora's Domain) at the Deck's own settings,
  3 passes, the counters cleared when pass 2 started.
- **linux-rx580**: 2026-12-22, main 90d2936b, AMD Radeon RX 580 8 GB (RADV POLARIS10, Mesa 26.2.6, no mesh shaders: the
  compute fallback), CachyOS, i7-9700K, headless, 1920x1080, uncapped, three sessions as the RTX 3090's: the same eight
  scenes with the game's own upscaler (about 1 minute a scene), then market, hyrule-field, lost-woods and
  hyrule-field-adult with FSR 3.1, no upscaler and GSR 2.

- Measured on the RTX 3090 PC against the profile before it (recordings of 2026-12-16 and 12-17), the same game program and
  only the renderer differing (main 90d2936b, headless, 1280x720, resolution 67 %, uncapped, three alternating pairs of
  60 s): in the Market fps 156.7 to 152.1, 134.5 to 163.2 and 153.1 to 168.4, within the runs' spread; in Hyrule Field
  216.8 to 219.3, 217.6 to 218.3 and 214.8 to 218.0 (median +0.7 %), its 1 % lows within the runs' spread.
- Measured on the RTX 3080 PC, with windows-rtx3080 in the profile against the same profile without it, only the renderer
  differing (in a window, 1280x720, resolution 67 %, uncapped, two alternating pairs of 60 s): in the Market fps 85.8 to
  86.7 and 87.2 to 86.9, no difference; in Hyrule Field 113.7 to 114.3 and 112.9 to 114.0 (median +0.7 %).
- Measured on the RTX 5080 PC against the profile before it, only the renderer differing (main 59a929918, headless,
  1280x720, no upscaler, uncapped, five interleaved runs of 20 s a place, medians): with the game held to 8 threads, in the
  Market fps 142.3 to 148.2 and at Zora's River (not in the recording) 186.3 to 194.9; with all 32 threads, two runs, no
  difference.
- Not yet: AMD and Intel GPUs on Windows, RDNA cards, FSR 4, XeSS, DLSS frame generation.

## longshot_d3d12.profdata.xz: the Direct3D 12 back end's

The same for `longshot_d3d12.dll` (`RX_D3D12_PGO`; docs/dev/developing.md, "Record the Direct3D 12 back end's"): 1,319
functions have counts, merged by LLVM 23.1.5's llvm-profdata with `--sparse`. One recording: 2026-12-29, Intel Arc B580
(driver 101.9261), Windows 11, Core i5-13600K, the game's benchmark (the Market, Hyrule Field, Zora's Domain) with its 1080p
preset, one pass, the counters cleared as the Market's pass started.

- Measured with it and the CPU's own instructions (`-march=native`, which the back end was built without before) against
  neither, both in one step, on the PC and in the scenes it was recorded in (nine runs, the sides in turns; two of the five
  with it by a profile recorded an hour before): fps 84.5 to 85.2 with it, 80.4 to 84.0 without, means 85.0 and 82.9; the
  Market's 84.1 to 86.0 and 79.7 to 83.0; 1 % low 47.4 to 57.5 and 45.8 to 48.0, so better in most runs, not in each.
- Not yet: another GPU or place, an upscaler, frame generation, adult Link's areas
