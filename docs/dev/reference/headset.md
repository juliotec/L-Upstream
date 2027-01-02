# Headset

The **VR Headset** row (key `headset`) shows the game in an OpenXR headset: on a screen set in the room, or around the player
([Third person](#third-person)), at the headset's own rate, whatever the game's. The code is `gpu/vk/vk_headset.cpp` (the runtime, the session and its thread), `gpu/vk/vk_headset_picture.cpp`
(the game's picture, copied on the thread that presents) and `gpu/vk/headset_rules.h` (the decisions, checked without a
game by `gpu/vk/tests/headset/headset_rules.cpp`). `gpu/vk/vk_headset.h` is all the rest of the renderer calls.

## Off

With the row off the options file's `headset=` line is read once and nothing else is done: no OpenXR library is opened, no
extension is asked for, no thread is started, and every call is one test. The row is read at the start, before the Vulkan
instance is made, so a change takes a restart. A run with no window starts the headset too: turn the row off for timing.

## The start

1. Before the instance: the OpenXR loader is opened ([the loader](#the-loader)), then the active runtime, then its
   headset. The instance extensions it asks for are added.
2. Before the device: the GPU it drives must be the game's, and the device has every extension it asks for. With more than
   one GPU the player chooses the headset's in **GPU device**: the game does not move to it by itself.
3. `start`: the session on the replay's own device, on a queue of its own, then the thread.

A step that fails turns the headset off for the run, with one warn line that names it (`vk: headset: ...: off this run`).
On Linux, with the row on, the [sandbox](sandbox.md#a-headset) gives the active runtime's manifest, its library's folder
and, for Monado and WiVRn, its socket; another runtime spoken to through a socket or shared memory (SteamVR: not run
confined) may not be reached with it on, and then looks like no runtime. With the sandbox on, quit and start the game
after turning the row on: a restart from the Insert menu keeps the sandbox's rules of the run before. On Windows the
sandbox gives a headset nothing yet: leave it off (the default).

## The loader

A build whose builder carries the tool (every release's) puts Khronos' OpenXR loader, of the version of `third_party/openxr`'s headers, beside the game's executable:
tools.lock's `openxr` (`openxr_loader.dll`, Khronos' own x64 build; `libopenxr_loader.so.1`, built from OpenXR-SDK by
`builder/tools/linux-x64/openxr.sh`), which the compile copies from `LONGSHOT_OPENXR` ([the build](build.md#build-switches))
and the finish installs with its notices in `data/licenses/openxr/` (`third_party/openxr/PROVENANCE.md` says where each
comes from). A builder without the tool, a developer's own, puts none there, and takes out one an earlier build put there
(a player's own copy stays).

The game looks for it only when the row is on, in `headset_rules.h`'s `loader_places` order, and takes the first that
opens and gives `xrGetInstanceProcAddr` (`first_loader`: a library of that name without it is closed and the search goes
on):

- **Windows:** `openxr_loader.dll` by the system's search, which starts in the executable's folder (the one the build put
  there), then the game folder's.
- **Linux:** `libopenxr_loader.so.1` by the system's search first (a distribution's package, the loader the runtimes
  there are set up with: Monado, WiVRn, SteamVR's), then the game folder's, only when the system has none that works. The
  [sandbox](sandbox.md) maps a shared object beside the executable, so it opens confined too.

The log's `vk: headset: the OpenXR loader <file>` line names the file it took. The start's ask for the eye's size
([the picture](#the-picture), `host/headset_eye.c`) looks in the same places in the same order.

## The picture

`do_present` hands over the picture the game presents, before the window's own passes. It is copied into one of six images
with one blit in the frame's recording, at most as wide as an eye's recommended size, in square pixels. The headset's
thread takes the newest one the replay's timeline says is done, so it never waits for the game, and the game never waits
for it: with no image free, that frame's picture is left out.

With the row on and the [View](#third-person) **Third person**, the run's **Output resolution is the headset's eye size**, for that run
only (Screen in the room keeps the player's, 16:9 by default: a screen in the room is a screen). The settings' first read
(`game/crates/longshot-game/src/headset_size.rs`, from `settings_now.rs` `open`, before the start's snapshot) asks the
runtime once (`host/headset_eye.c`: the loader, an instance with no extension, the HMD system, its PRIMARY_STEREO views,
the instance destroyed; no session) and holds the larger of the two eyes' recommended sizes as `output_res` in the run's
layer, where `--set` and `LONGSHOT_SET` put theirs: the host, the renderer and the Insert menu start with it, the file
keeps the player's, and the row is locked for the run. The size is `wide_size::headset_output`'s: each side down to a
multiple of 8, as narrow as 3:4 (narrower keeps its width with fewer rows), past 5120 x 2160's pixels (the most a
picture takes by default) fewer with the shape kept. An output of a shape of its own draws that shape, so the picture
is the eye's size and shape, on the monitor's window too. The row's lock says the headset set it (`SET_BY_HEADSET`).
Not asked: the row off, the View Screen in the room (`game: the VR Headset row is on with the View Screen in the room:
the Output resolution as saved`), a run that sets `output_res` itself, the builder's shader
preparation. The View is the start's: a change takes the picture's shape at the next start.
The log has a `headset: asking ...` line, then `headset: the eye size WxH ...` or `headset: no eye size (why)`. No
loader, runtime or headset answering, or a size under 640 x 360: the Output resolution as the player has it. The
renderer's start makes its own instance after, as without it; a start that then gives up (`vk: headset: ...: off this
run`) leaves the run on the monitor at the eye's size.

The game's picture may also be narrower than 5:4, down to 3:4, an eye's shape, when the shape asked for is
(`HOS_ASPECT`, or the monitor's with the Aspect ratio following it); on a screen the narrowest is 5:4. The Insert menu's
Output resolution list shows each size's picture at that shape, and the renderer is told the picture the run made, the
game's own output too. The widescreen system mod's hidden HUD area (`hud_area_width`, `hud_area_height`) keeps the HUD's
sides and corners in the middle of the picture instead of out at its edges ([its README](../../../games/oot/mods/widescreen/README.md)).

What is drawn at the window is not in it: mod overlays, the Insert menu ([a panel of its own](#the-menus-panel)), the Window scaling filter and the mods'
output effects (Colour vision, the CRT filter: they run in the window's scaling pass, at its size; one warn line says so). With
the headset on there is no HDR surface (`hdr_sdr_headset`), no frame generation, and V-Sync Auto is Off.

## Third person

The **View** row (key `headset_view`, first on the menu's VR tab, which shows with VR Headset on): **Screen in the
room** (0, the default) is the screen above; **Third person** (1) puts the game around the player, the game's camera turned and moved by the head, each
eye cut from the one picture. Read live by the headset's thread (each frame) and the game's camera (each update): a change
shows at once. The picture's shape is the start's: the eye's in Third person ([the picture](#the-picture)). With the VR
Headset row off the View's line is left alone and nothing of it runs. `dev.py smoke --headset --view third` runs it with
[the fake headset](fake-headset.md): the eye's size at the start, the head on the camera, projection views ended, each eye's
dump the world over the whole eye.

**The head, numbered.** At each frame it runs, the headset's thread locates the head for when a picture drawn now will be
shown: the frame's display time plus a lead (`headset_rules.h lead_step`: after each new picture is first shown, a quarter
of the way to the gap between its display and the time its pose was located for; 0 to 100 ms). It numbers the pose and
keeps the last 64, with the lens both eyes fit in: each eye's FOV as a box in the head's tangent space (`eye_box`; an eye
turned from the head, a canted display, by its four corner rays turned into the head's frame), the widest side each way
of both (`enclosing`), times `kThirdMargin` (1.05: what a turn may show before its picture). `lsvk_headset_head` hands
the newest to the game (`host/rx_backend.c hos_headset_head`): a short lock and no OpenXR call, so a runtime that stalls
holds no game thread. While the session does not render (the headset taken off) the game has no pose: its camera is the
game's again.

**The game's camera** (`games/oot/crates/game-core/src/camera/head.rs`). At the end of `camera.view`'s chain
(`debug::free_view`, after a mod's override and the free camera, before the matrix is recorded for the mods), camera
zero's view takes the newest pose on top of whatever won: its eye, yaw and pitch kept, its roll left out, the head's turn
after them and its place, metre for metre, along the camera's level axes. At `camera.lens` camera zero (an event's
camera too) takes the lens both eyes fit in, whole (`exact_angle`: the half-height the taller of the lens's and its
half-width over the picture's shape, at most the game's 140 degrees, said once in a warn line): no mods' factor, no
override's angle or lens, not opened for a taller picture; the mods watching the camera are told the angle drawn. The
game builds its projection and culls with that angle, so what it culls holds both eyes' views and their margin. A camera
update that finds the head's own matrix in the view (the site run again before the game built it anew) keeps it, never
putting the head on top of itself. Not in a movie, at the title or the file select, nor while a map loads: the game's
camera is drawn as it is. Play, events and cutscenes, and the pause menu are drawn from the game's camera with the head on
it (the game's state's play, event and paused modes; an event in which Link does not update for 90 s reads as the title
there, and the head lets go). The log says when the head starts and stops driving and why
(`camera: third person: ...`), and every 10 s the camera's turn from the game's and the lens.

**Which picture has which head.** Each camera update of camera zero's view is kept, its pose (0: the game's own) and the
matrix written, in a ring of 8. At the fill that copies each view record for the GPU (`jitter.viewRows`, x28 the record,
its draw view the 3x4 at +0x00) a record whose draw view is bit for bit one of the ring's is camera zero's: its pose and
the projection's P00 and P11 (the lens drawn) go to the renderer (`lsvk_headset_drawn`). The game's present takes the
newest one (`stamp_now`; older than 250 ms, `headset_rules.h stamp_fresh`: none) into its job; `headset::present` keeps it
with the picture's copy, and the headset's thread finds its pose once as the picture comes, so a picture keeps its pose
however long it is shown (a stall). The game's 10 s line counts the fills that found the newest decision and those that
found an older one, and warns when none was found; the renderer's counts presents that took a pose a present before had
and poses no present took (each a picture posed a frame off).

**The eyes.** A picture with a pose that is still kept is shown as a projection layer of two views on its swapchain:
each view posed where that head was, at its eye's place; its rectangle the eye's box of the picture widened by the
margin and kept inside it, whole pixels outward; its FOV those pixels' (`eye_cut`). The runtime turns it to the head at
display. Both eyes see the same picture (no parallax), unless the Stereo 3D row draws [one for each eye](#a-picture-for-each-eye).
A present that hands over two layers (`Source::layers`) has them shown an eye each: the copies and the swapchain have a layer for each eye from the
first such picture on, and each view is posed where its picture was drawn from, the eye's place kept with the pose
(`HeadPose::eye_x`), not where the eye is by then. Shown on the screen in the room it is the left eye's. A runtime whose
FOV is fixed (`fovMutable` false) gets each eye's located FOV exactly, its rectangle to the nearest pixel; when its eyes
are also turned no rectangle of one picture is an eye's view: said once (`vk: headset: third person: the runtime fixes
each eye's FOV and the eyes are turned ...`), and the game stays on the screen in the room that run. A picture with no
pose (the game's own camera, a stale stamp, a pose no longer kept) is the screen in the room, put in front of the head
when the views end.

Every 10 s: `vk: headset: third person: 900 frames head-tracked, 0 on the screen; pictures shown 3.3 ms after their pose's
time (lead 33.5 ms), turned 0.04 degrees on average to their display (most 0.14), past an eye's view in 0 frames; presents
that took a pose again 0, poses no present took 0` (the fake headset's numbers). The first is what the lead missed by; a
frame past an eye's view shows black at that edge: the head turned past the margin before its picture was shown. A runtime
that fixes the FOV has no margin: any turn before display shows its edge. A recenter moves the room: the two or three
pictures in flight from before it are shown once from the old room, one jump.

The culling's apex is the drawn camera's: in mono it culls, draws and is each eye's view, which the runtime turns and
never shifts, so nothing at an eye's edge is culled that the picture holds. A picture for each eye is drawn from half the eye
distance beside that apex and culled from it all the same. `kThirdMargin` covers that from about half a metre ahead on: the lens
culled by is 1.05 times the widest outer tangent `t` of the eyes, so an eye `e` metres to the side sees past it at its outer edge
only nearer than `e / (0.05 t)`. For eyes 63 mm apart (`e` = 0.0315) that is 0.53 m for an outer edge at 50 degrees and 0.46 m at
54 (the camera's metres are the head's). A head turned past its picture's pose uses up some of the same margin.

**Steady while the head drives.** The game picks a model's level of detail by its depth along the view and the lens, and
fits the sun's nearest shadow map to the view each frame: with the head on its camera, every look would change levels
and crawl the shadow map. So while the head drives camera zero it asks for steady decisions
(`games/oot/crates/game-core/src/camera/steady.rs`; [the camera](camera.md#steady-decisions)): the Detail mod's Steady model
detail acts as on, and the Shadows mod's Steady sun shadows runs at every size (With Highest as Always; Off stays Off).
The player's rows are not written. The ask stands for a second after the last pose, so a short stall does not swap
levels back and forth, and lapses by itself where no camera update comes (the title, a load); leaving Third person in
play ends it at once. While it stands, the Detail mod's 30 s line ends with a check: of about one in 64 of camera zero's
model looks seen again, how many changed their steady size and how many their size by the game's own rule (its README
says what each counts).

### The rows no eye is shown

One picture, symmetric up and down, holds both eyes, so an eye that looks further down than up (a Quest 3's: 44 degrees
up, 55 down) leaves rows at its top that neither eye's cut reaches: 16 % of them there. They are not drawn
(`gpu/vk/unseen_rows.h`; `RX_VK_UNSEEN_ROWS=0` draws them):

- **How many.** At the fill (`lsvk_headset_drawn`) `headset_rules.h unseen_top` gives the share of the picture above
  both eyes' cuts for the lens drawn; less a guard of 1.45 % of the height (32 rows of 2208), which the filters over the
  scene read, it is what that frame's submissions leave out (`left_out_drawn`). An eye that looks as far up as down has
  none, and nothing changes.
- **The draws.** Each submission carries its own frame's share to its replay, one stopped at a wait too, and each draw's
  scissor starts below those rows (`vk_draw.cpp dynamic_state`). Only in targets of the picture's shape and more than
  half its height, the scene's and the picture's own; the glow's and the effects' smaller ones, the shadow maps, and the
  depth-only boxes the game counts the samples of (what is behind one would be missing as the head turns up to it) are
  whole. Dispatches and copies are not cut.
- **The glow** is made from the whole of the scene's light, so its targets (B10G11R11, R16G16B16A16) have those rows
  made black once a frame, before their first draw (`unseen_black`): without it the sky of an earlier view shone into
  the eyes' top rows. What is past the top then gives no glow, as past the picture's other edges.
- **The window** shows the rows drawn, at their own shape (`do_present`'s crop), and so do its shots. What it leaves out
  is what the picture's own submissions left out as they were replayed (`Submissions::picture`), not the pose's to say:
  a game that stalls between a submission and its present, or a session lost there, has a picture with no pose and those
  rows not drawn. The mods' labels over the picture stay on what they name (`Window::whole`), and the mods' d-pad icons
  on the game's own (`game_api::camera::placed`). The headset's copy takes the picture whole, and with no pose,
  for the screen in the room, what the window shows. The pause menu's picture has no pose of the head: the window shows
  all of it, so the mouse and the mods' pages there are placed as without a headset.
- **The HUD** has its top at the first row drawn: the game asks for the share with the head (`LsVkHeadsetHead.left_out`,
  `game_core::camera::head::left_out`), the next picture's, so it stands there from the first frame after a menu, and
  the widescreen mod's HUD area stops there (`HudArea::below`).

With VR Headset off or the View Screen in the room the share is 0: one test a draw.

### Move direction

The game moves Link by the view it draws: with the head on camera zero his stick's forward is where the head looks
(turn the head 90 degrees left, push forward, and he runs 90 degrees left of the game's camera), not where the game's
camera points. The **Move direction** row (key `headset_move`, shown with VR Headset on and View Third person)
says which way it is. **Camera** (0, the default) is the game camera's own forward, as on a screen: the head's
turn taken back. **Headset** (1) is where the player faces; **Controller** (2) where the left VR controller points (its
aim pose, in the same room as the head), wherever the head looks. Yaw only: the heading on the room's floor, pitch and
roll left out (looking down at Link's feet does not change it); within about 6 degrees of straight up or down there is
none and the last holds. Read live.

At each camera update of camera zero (`games/oot/crates/game-core/src/camera/move_dir.rs`, from `head.rs`'s `on_view`, with
the game's own matrix and the one drawn) the heading wanted is put on the game's camera as the head is (a turn about the
room's up alone), and the stick's turn is the angle round the world's up from the drawn view's forward to that one
(Camera's: to the game camera's own forward). It is handed to the host (`hos_headset_move`) with a time 250 ms on: each
update asks again (an update that finds the head's own matrix asks for the last turn again, if it still may be), and
where updates stop (a load, the title) the stick is as the game reads it by itself. Only with the head on camera zero
(Third person with a pose; not in a movie, at the title, the file select or a load), the game's state play (no event:
cutscenes and conversations, whose choices take the stick; not paused), no game menu up, and either the player camera following
Link (`camera.update`'s state 3 or 4: a ladder and Epona leave it in another) or Link aiming the bow, the slingshot, the
hookshot or the boomerang (`shot_line::aimed`), if it followed him just before he aimed: another camera draws then, and the
left stick still walks him by the view drawn. Controller needs the left controller there and aimed; without it the stick is
as the drawn view has it.

The host turns the stick at each of the player's reads (`host/nn_hid.c npad_states`, `host/headset_pad.h hs_move_turn`):
every source's left stick (a pad's, the VR controllers' as a pad, the keys', the control bridge's), after the free camera
and the flight took theirs, not with Insert or a game menu up (`own_menu`, as the game's own rules say). It comes after the mods'
controller (`hos_pad_hook`): the mods' reads, filters and transforms have the player's own stick, and a filter's draft is
turned as the player's is. A push the turn takes past an axis's range is shortened along its own way. A recording
records the turned stick; its playback is not turned again. None asked: one load.

Lines: on a change, `camera: move direction: Headset: the stick by the head` (or `Camera: ... by the game's camera`,
`Controller: ... by the left controller`, `Headset: the stick as the drawn view's: a menu is up`, `...: an event plays`,
`...: paused`, `...: the camera does not follow Link`, `Controller: ...: no left controller`, `off: the View is not Third
person`; a change at most once a second), and every 10 s while it turns `camera: move direction: Camera: the stick
turned -90.0 degrees from the drawn view's, 600 updates` (with the heading in the room for Headset and Controller).

The game's camera follows Link as it always does: running across its view swings it round behind him, and the head's
view with it, as the game's camera does when the stick is pushed sideways.

### Link's body while he aims

While Link aims, standing, walking or in the air, the game turns his body toward the forward of the view it draws, bends it
to his shot, has his head look there and frightens who stands there. In flat play that is the camera he aims with. In Third
person the view drawn has the head on it, so all of it followed the player's head while the shot still went where the game's
camera looks. Each of these has just loaded the view matrix's back row at its site:

| What | Where | Site |
|---|---|---|
| The turn of his body, round the world's up alone | f_830395d0, its twin f_830396a0, and f_830394d0 by the point f_830375b0 finds along the view | `player.aimTurn`, `aimTurnOther`, `aimTurnPoint`, `aimPoint` |
| The bend to a bow's or slingshot's shot: that same point, held to the view's slope | f_82e98d00 | `player.aimPoint`, `aimWaist` |
| The bend to the boomerang's throw: 10 m along the view | f_82e98d00, in two places | `player.aimThrow`, `aimThrowOther` |
| Where his head looks with an item ready: 20 m along the view | f_82e9a070 | `player.aimLook` |
| Who takes fright (AimTerror): 20 m along the view | f_830457a0, and f_804caa80 where that has no line | `player.aimTerrorLine`, `aimTerror` |

When the row is bit for bit one the head wrote, it is changed for the one the game's camera had at the same update
(`camera/aim_turn.rs`, `head.rs`'s `own_back`). Any other row stays as it is. His head's look is changed only while he aims
(`shot_line::aimed_by`): with an item ready and not aimed it is along the view drawn. With the headset off or another View each
site is one look at a flag. The hookshot's bend needs nothing: it is to the point the game's own aim check found.

f_83037db0 reads the same row and is left alone: it gives the way a sword's blow or its charge, a side step, a backflip, a
drawn weapon, a bottle's swing and JumpRide start toward, and none of them is an aim.

### The reticle

The game's own mark for an aimed weapon is flat, in the middle of a picture that turns with the head; the shot goes where
the game's aim camera looks. With the **Reticle** row on (key `headset_reticle`, the default; shown with VR Headset on and
View Third person) a mark stands in the world instead, where the shot would land. Shape, Size, Colour, Opacity and
Animation (`headset_reticle_shape`, `_size`, `_color`, `_opacity`, `_animation`) are its looks. All read live.

**Where it is** (`games/oot/crates/game-core/src/shot_mark.rs`, asked once a frame by the services), only while Link aims,
in play, with the head driving the camera:

- **Bow, slingshot, boomerang.** `shot_line.rs` reads the line the game aims along (the aim camera's, the weapon's range)
  and `rays.rs` asks the game's ray query about it in the physics step, with the filter of the game's own shot. The answer
  is there the next frame. What is kept of it is its distance along the line, put on the new frame's line: walking sideways
  the mark does not trail behind. An answer is drawn for four more frames at most while no newer one comes.
- **The first surface.** The boomerang's own aim passes walls (its point is 12 m away), and a shot from a place pressed
  against something starts again behind it; a mark there would be behind a wall, and the eyes would cross on it. So the mark
  is at the first surface a shot meets, and at the game's point when there is none.
- **Hookshot, Longshot.** With something in reach the game draws its own dot there and there is no mark. With nothing in
  reach the mark is at the far end the game's aim check holds, copied as the game has just updated it (the site
  `shots.hookshotAim`, attached only while he aims one).

**The game's aim check, its launch and its aim functions are never called.** Asked at another time than the game's own, they
read parts a weapon may not have, from addresses near zero: zeros on Linux, a crash on Windows. Every read of what the game
may give back is a copy that cannot fault, and one that is empty (the camera gone, the weapon put away, a load) gives no
mark, never a guess; the tests of `shot_mark.rs` hold both.

**How it is drawn** (`game/crates/api/src/services/reticle.rs`): billboards in the mods' [world layer](architecture.md#the-world-layer),
so both eyes get it at its own depth in Stereo 3D. It is as large to the eye at any distance and no nearer than 1 m. Where the
scene is nearer than a third of its distance (Link and his bow before a mark more than about 10 m away, 12 m when he is grown),
it is drawn at a third of its opacity, pixel by pixel, and so is the count beside it; never hidden
(`LSVK_WORLD_OCCLUDE_FADE_WELL`, the engine's own: no mod's shape has it). The ground a shot lands on stays farther than that
at the mark's lower edge, level or falling by up to 45 degrees, at every Size and range (the sums are in
`gpu/vk/tests/world/world_layer.cpp`). A wall close beside the line may dim the mark's side. Its picture is composed once for
each shape and size; the colour, the opacity and the animation are the draw's own.

**The game's flat mark** (UIPointerScreen) is left undrawn meanwhile, between two shots too, by the widescreen mod's hook of
the HUD's screens, and the ammunition count beside it is drawn beside the reticle. The fishing rod's stays. So does every
one with the Reticle row off, in the Screen in the room, in a build without what the reticle needs, or where the renderer
does not draw the world layer: not at all, or not on the picture it has (`gpu/vk/world_shown.h`; it is back within ten
presents and stays until nothing has been aimed for two seconds: the next aim tries the layer again). It is back, too, when
he has aimed for 30 frames with no answer; the hookshot's check says nothing while the hook flies, which does not count.
A mod that hides the game's HUD (`hideGameHud`) hides the reticle and its count with it; the player's own Toggle HUD hides
neither, as it leaves the game's flat mark up. In a mini-game that lends Link his shots (a shooting gallery) the count is
of those, as the game's own is.

With no headset, or another View, a frame costs one look at the settings.

## A picture for each eye

The **Stereo 3D** row (key `headset_stereo`, off by default, on the VR tab while the View is Third person) draws Third person for each
eye, from the eye's own place. The pictures' layers and the upscaler are chosen as the run starts, so a change applies after a
restart; a run that starts with the View on Screen in the room has one picture for both until the next start. It needs Threaded
rendering, whose recorder thread draws the right eye; without it, or with no headset's session, the log says why and there is one
picture for both. `gpu/vk/vk_stereo.h` says which pictures and which cameras of a frame belong to the eyes; the right eye's pass is
the left's run again by the recorder with other views and buffer places ([a pass run again](threads.md#a-pass-run-again)). Off, each
place below is one test that says no.

- **The pictures.** An image the game draws an eye's view into gets a second layer, the right eye's. `stereo_rules.h`'s `eye_image`
  tells them by shape: the picture's and the 3D's size, their halves and the bloom's, never a shadow map, a cube or an array. The
  renderer goes on seeing one image of one layer: each view it makes is the left eye's, and the right's is made and destroyed with it
  (`vk_stereo.cpp`). What the game's memory writes into such an image goes into both layers.
- **The cameras.** A draw into the eyes' pictures alone reads a copy of each uniform buffer that holds the camera, moved half the eye
  distance to its side (`stereo_uniforms.h`, the places in `stereo_rules.h`). The scene's own block is known by the matrices in it that
  must agree; another buffer is moved only where its numbers are that camera's. One that does not match, or that the GPU writes, is
  read as the game made it. The game's memory is never changed.
- **For the recorder:** the views in `right_views`, and the right eye's copy of each buffer in the recording's `PlaceTable`.
- **The passes** (`stereo_echo.h`). A pass into the eyes' pictures is recorded once and run twice, the left's first. One that has a
  target of another kind, or that the recorder refuses, is drawn into the left alone, and counted.
- **The dispatches.** One that stores into an eyes' picture is run for both. A buffer it writes on the way, for a later dispatch
  to read, gets a twin for the right eye, for that picture. A dispatch by group counts written so has each eye's own, also in the
  constants its program reads them from. A dispatch that only reads the eyes' pictures (the exposure) runs once.
- **The game's upscale** runs for both, and so does what the renderer puts in its place without a history: the Upscaler row's Off and
  MAKO Scaler, and the stand-ins on a graphics card that does not run the game's network (`dispatch_right`).
- **Copies, resolves, blits and clears** into an eyes' picture are made for both layers (`vk_xfer.cpp`), and so is the Sharpness.
- **What is hidden.** With Occlusion query counts on, a draw has a query for each eye, and the game is told the sum: a thing that either
  eye sees is seen.
- **Which head.** Each submission is drawn with the eyes of its own frame's head (`stereo_submissions.h`), kept from a picture's first
  submission to its last. With no head for 30 pictures (the title, a movie, a menu that stops the game) the left eye's alone is drawn,
  as with the row off, and the headset shows the flat screen; when the head is back the right eye's pictures are first filled from
  the left's, for what a frame reads of the one before.
- **Upscalers and ray tracing do not run** with it: each upscaler keeps the history of one picture, and each part of the ray tracing
  traces for one.
- **Draws share a pass by their boxes** (`draw_box.h`) only without it: the boxes are of the game's one camera, and two draws that are
  apart there may meet in an eye.
- **The mods' world layer** (`vk_world_layer.cpp`'s `eyes_to_draw`) has a pass for each eye: its shapes, models and the World roots
  drawn in the scene (`occlude="depth"`), with the scene's camera moved to that eye and tested against that eye's own depth. A World
  root of another kind is drawn at the window, so [the headset's picture](#the-picture) has none of them.
- **What draws into the left eye's alone:** the mods' screen effects and ReShade. They take the one image they are given, whose view
  is the left's.
- **NVIDIA's driver** tests the left eye's draws against an old clear after a copy filled both layers of a depth image. An empty pass
  over the left layer right before such a copy avoids it (`device_policy.h depth_left_attached`).

Every 10 s the log counts a frame's passes and dispatches run for both and those left with the left alone (`vk: stereo: a frame's passes
for both eyes ...`). `FAKE_XR_IPD` sets [the fake headset](fake-headset.md)'s eye distance: at 0 mm both eyes' pictures are the same to the
pixel, and at 63 near things shift more than far ones.

## The controllers

The headset's controllers are one more controller, beside the pads SDL and XInput read. `gpu/vk/vk_headset_controls.cpp`
makes one action set on the session: each hand's aim pose, trigger, grip, stick, stick click, the two face buttons and the
left Menu button, and its vibration, with bindings suggested for every controller `gpu/vk/headset_controls.h` lists (Touch,
Touch Plus and Pro, Index, Vive, Cosmos, Focus 3, Windows Mixed Reality, Reverb G2, Odyssey, Pico 4, the Steam Frame, the
simple controller). The Steam Frame's controllers are laid out as a gamepad, so its profile binds a pad's buttons too: the
bumpers, the right hand's X and Y, the left D-pad and View.
A profile an extension brings is turned on at the instance's start only where the runtime lists that extension. The
runtime binds the one in the player's hands; the log names it (`vk: headset: controllers: the left hand's is ...`). The
thread reads them at each frame it runs and keeps a copy; with no frame for 200 ms (the headset taken off) there are none.

`host/headset_pad.c` takes that copy as a pad's (`lsvk_headset_pad`, looked up by name, `host/rx_backend.c`), in
`host/nn_hid.c pads_read`, before the player's bindings, so its page binds them as any pad's:

| Controller | Pad | The game, by default |
|---|---|---|
| Right lower (A), right upper (B) | bottom, right face button | A, B |
| Left lower (X), left upper (Y) | left, top face button | X, Y |
| Triggers | triggers | ZL, ZR |
| Grips ([on the menu's panel](#moving-the-panel) they move it) | shoulders | L, R |
| Sticks, their clicks | sticks, their clicks | the sticks |
| Left Menu, a tap ([held](#the-menus-panel), it is Longshot's menu, as the right stick's click is) | Start | Plus |

The Steam Frame (`XR_VALVE_frame_controller_interaction`) has a gamepad's buttons, each where a pad has them. Without that
extension, SteamVR offers the Frame as Touch and lays Touch's bindings over it. Its letters are an Xbox pad's, so with no
other pad there, Auto layout takes the Frame as one (`host/prompts.c hos_pad_device`, from the renderer's
`LSVK_ACTIVE_GAMEPAD`) and its A B X Y are the game's A B X Y. The Frame's own inputs have actions only where the runtime
offers its profile: on another runtime the frames read nothing more than before. Its paths are those of Steamworks' Steam
Frame Input page (`input/bumper`; Valve's Unity package says `input/shoulder`, which SteamVR takes too and WiVRn does not).

A runtime refuses a controller's whole list of bindings over one path it does not have. The list is then what it takes one by
one (`suggest_all`), and the log names what it refused, so such a path costs that input and not the controller.

| Steam Frame | Pad | The game, by default |
|---|---|---|
| Right A, B, X, Y | bottom, right, left, top face button | A, B, X, Y |
| Left D-pad | D-pad | D-pad |
| Bumpers ([on the menu's panel](#moving-the-panel) they move it) | shoulders | L, R |
| Triggers | triggers | ZL, ZR |
| Sticks, their clicks | sticks, their clicks | the sticks |
| Right Menu (a tap, as above), left View | Start, Back | Plus, Minus |
| Grips | (unbound: a hand holding the controller presses them) | |

The sticks take the Controls page's Stick dead zone, Stick range and Invert camera as a pad's do. Touch-style
controllers give no Back (Minus) and no D-pad, so not the Insert menu's Back and Start pair either: the Bindings page puts
the game's Minus or D-pad on one of their buttons, and the menu opens from a held Menu button or right stick click
([the menu's panel](#the-menus-panel)). The Steam Frame's give both, but the pair opens the menu only with the game's
window in front, as a chord of the player's own on Open menu does: the menu reads no pad behind another window, and in
the headset another window is usually in front.
While they are there the pads count with the
game's window behind another one (unless `HOS_INPUT_BACKGROUND` says otherwise): the player is in the headset. The
ocarina's note rows then play from the pads there too, the keyboard's not (`row_play_word`). The right trigger's pull is a
pad's R2 for the game's rules (the Hookshot's Squeeze to fire and Let go to cancel; `hos_headset_zr_pull`), the deeper of it and the
pads', taken from the same reading as its buttons, where the player's pads reach the game (`read_input` read them: not
with an exclusive source's word, nor behind other windows with them not counting). ZR falling as what could hold it
changed is no let-go (`headset_pad.h hs_zr_fell_with_source`): the input's source (the window going behind, where
the keys stop counting and the pads count only as they do there; an exclusive source beginning, ending, or handing over
to the other: the control bridge's and `HOS_INPUT_EXCLUSIVE`'s script are two sources, `headset_pad.h HS_SOURCE_*`), or a
VR hand gone. With ZR still held (a pad's trigger past its press point, `host/pad_trigger.h`, a key, a Toggle), or let go with
the same source and every hand there, the Hookshot is the player's as before; a release in the very read a hand goes is
taken for that hand's, and an exclusive bridge press's end, which ends its exclusive input at the same read
(`host/control.c`), is never a let-go. No poll's age decides for another
source, and each value is read with those it is combined with: the pads' pull comes with their buttons and count from
one reading of the SDL poll (`pad_sdl.c hos_sdl_pads`: a stalled builder's none of them, SDL's own their last), cached
together by `pads_read`; a pad gone from that reading (unplugged, or the builder's stalled) is one fewer source; and the
VR controller's pull and hands come with its buttons. The pads' background counting holds the controllers a second
past a late headset frame (`hos_headset_live`), though their input goes stale at 200 ms. A VR controller's aim
readings are handed out while the headset still has their hand as the Aim hand, there with its aim tracked, and their
pose no older than 100 ms by the headset's own clock (`hos_headset_aim_live`), whatever the pads' poll is doing; a pad's
go with its own poll. A touchpad's Map and Pause press comes with the pads' buttons in the same reading too, and lets go after 100 ms
without a poll, as it always has. A replay's frames go by the assist, which starts again after; a recording's don't.

**Aim hand** (the VR tab, key `headset_aim_hand`: Off, Left, Right) makes that controller's aim a pad's motion sensors
(`host/pad_sdl.c motion_poll`, `host/headset_pad.h`): the turn between two of its poses as the gyroscope, the room's up in its
frame as the accelerometer, over the poses' own times, smoothed, through the motion rows' filter, sensitivity and inversion.
Each new pose is a reading of its own, held still or not, and the reading the game gets covers that pose's time. It takes
turns with the sources that give motion (a pad with its sensors on, the HID reader's controller) as they do with each
other: whichever was used last aims, and a press on a pad without a gyroscope leaves the aim where it is. A recenter, and
an orientation the runtime only estimates or keeps from before (not tracked: `headset_controls.h aim_usable`), start it
again from the next tracked pose rather than read the jump as a flick.

The game's vibration on each side goes to the controller in that hand (`lsvk_headset_rumble`), with the Controls page's
Vibration, Vibration strength and Test vibration as the pads have them. The headset's thread plays it, on every controller
the runtime has, used or not: a player on a gamepad with the headset on feels it in the gamepad, and the VR controllers
buzz where they lie. The Controls page's vibration line still tells only SDL's pads. The motion and the vibration go
through SDL's pad poll (`host/pad_sdl.c`); with no SDL controllers (`HOS_NO_SDL`, no SDL found, or its controller support
not starting) a thread of their own polls those two as often (`VR controllers (no SDL)`, only with the row on).

With the row off none of this is made: no action set, no thread, no pad. What still runs is a check of the row as the run
started (`HOS_SETTING_START`, a call to `game_settings_at_start()` and a test) where the host would ask the controllers:
each controller read and its test of whether the pads count behind other windows (`pads_read`, `pads_in_background`), the
Hookshot's read of the trigger pull, once a frame; and in SDL's pad poll, every 4 ms, the vibration's and, with Motion
controls on, the Aim hand's. Each vibration value the game sends also keeps its side's strongest motor in a float, stored
atomically (`hos_headset_rumble_side`), headset or not.

## The menu's panel

While Longshot's menu is open it also stands in the room, in both Views, on a panel: 4:3, and until a grip
[moves or sizes it](#moving-the-panel) 1.2 m wide, level and upright, 1.2 m from the head toward where it looked as the menu
opened. It stays there until the menu closes; a recenter, and putting the headset back on, place it again. The rules of its
picture, its laser and its buttons are `gpu/vk/headset_panel.h`'s, checked without a game by
`gpu/vk/tests/headset/headset_panel.cpp`; its pictures are `gpu/vk/vk_headset_panel.cpp`'s.

- **One layout.** While the panel is up the UI is laid out once a present at the panel's own 1440 x 1080, not the
  window's size. The panel shows that frame one to one, and the window the same frame scaled to fit, in its middle, with
  the mouse mapped back (`vk_ui.cpp` `for_panel`, `draw_fitted`). The panel leaves out what stands in the game's picture
  (World roots, the layer under its HUD) and the popped-out windows. So the panel is as sharp with a small window as
  with a large one, and nothing is laid out or drawn twice a present for two shapes. With the menu closed or no session
  running the UI is the window's, as without a headset.
- **The rows are the panel's whole width**, between the menu's usual margins, and the help card is under them, as wide:
  248 design px high whatever it says, so the rows stay where they are and nothing covers them. It is the menu's own
  layout (`game_ui::menu_layout`, `Screen::panel`, from `LS_UI_IN_PANEL`): the page, its scroll bar, tabs, questions
  and the laser's places all follow. Compact has its smaller text there, in the same places.
- **The world shows through a little.** The menu's frame draws a ground under itself in the theme's `$backdrop`
  (`menu_frame.rs` `PANEL_GROUND`), and its cards, banner and controller bar in `$cardCompact` over it; text, icons and
  what a page fills itself stay as they are. The picture is cleared to nothing, so it is premultiplied by its alpha, as
  the quad's blend takes it. A runtime blends in linear light and the window does not, so the same amount looks stronger in
  the headset than in the window, which has the same ground and cards over the game.
- **Its picture** is drawn by the UI's painter on the thread that presents (`record_headset_panel`, `ui::record_panel`),
  only when the UI changed, into one of up to four images, each made when first needed. With a window it goes in the
  present's command buffer, whose submit also signals a timeline of the panel's own; a present that ends with no image
  of a hidden window's submits it alone (`panel_alone`). Headless it goes in the replay's, under the replay's timeline:
  with the headset on the UI is ticked there at each present, no switch set.
  The headset's thread takes the newest one the GPU has finished, copies it into the panel's swapchain and gives the
  image back once its copy is done. No image free: that present draws none, and the next one does.
- **The laser** comes from the controller whose trigger was pulled last with the panel up, or whose grip took it (the right
  one at first; the other when that one is not tracked). It ends at the panel, with a dot there, and is not drawn when it
  points past it and the band beside it that [sizes it](#moving-the-panel). On the panel it is the menu's mouse
  (`LsVkPointer`): it hovers, its trigger clicks and [drags](#drag-to-scroll), and the right stick scrolls. The mouse
  takes over again when it moves or is pressed, and the laser when it moves, pulls or scrolls, but never in the other's
  drag. After the pad or the keys it rests where it was until it moves 24 pixels (`Turn`). A Keybind that listens for a
  key takes no laser press as its key: the press stops it.
- **A pull begun on the panel is the menu's** until the trigger is let go, even past the menu's close or the headset
  taken off meanwhile, and is taken out of the pad the host is given (`Laser::owns`): neither ZR nor the Hookshot's
  assist sees it. A trigger held as the menu opens clicks nothing until it was let go. One pulled off the panel stays
  the pad's, so the Bindings page can still take a trigger; the host keeps the pad from the game while the menu is open,
  as any pad.
- **A late present loses no press and moves none.** The headset's thread keeps each press and each let-go with the place on the
  panel where it was done, and a present takes one of them, the oldest (`Told`). One done within 50 ms is told where the laser is
  now, as the drag it begins or ends is; an older one, or one with more behind it, where it was done. So after a hitch a click is
  where the trigger was, not where the hand went on to; a flick between two presents scrolls, and two quick pulls are two clicks.
  Two whole pulls are kept, no more. With no present for a second (a window minimized) none is, and one still held is let go as
  no click.
- **The controller gone in the middle of a press**, or the panel, is no click: the menu is told of the release with no pointer
  in it (`LS_UI_IN_TOUCH` without `LS_UI_IN_POINTER_IN`). What was dragged stays where it was. So is a trigger let go while the
  controller is read but its aim is not known, or points away from the panel's plane: the last place is an old one. The aim lost
  and back with the trigger held, the drag goes on.
- **The Menu button** (left; the Steam Frame's right one, the Index's left trackpad press) opens and closes the menu
  when held half a second, whatever window is in front. Let go sooner it is Start, the game's Plus, pressed for 100 ms
  from the let-go: a tap's Plus comes as the button is let go, and a hold never sends one (`MenuButton`). With View
  held, or another button, a trigger or a grip pressed during it, it is Start at once and as long as it is held, so the
  Steam Frame's View and Menu pair and a shortcut that starts with Start work as on a pad, and no hold is counted. The
  hold reaches the game side as `LS_UI_BEGIN_MENU` (`api` `services/menu_input.rs`). No other pad's Start goes through
  this. A minimized window has no presents, so nothing opens the menu then, nor when it is back.
- **The right stick's click**, held half a second by itself, does the same, for a runtime that keeps the Menu button
  (SteamVR lists Touch's as its own System button). Its press is the game's at once, as on a pad (a click of it puts the
  game's camera back), so no click is late; once the hold is told it is let go for the game, until it really is.
  Let go and pressed again before a late present told it, the new press is the game's own, 100 ms after the first one's
  let-go (`HeldClick`).
  No hold is counted for a press with anything beside it, from before it or during it (`beside_stick_click`): another
  button of either hand, a trigger or a grip pulled, the stick itself 0.25 out of its middle. So both sticks' clicks stay
  the Progress window's, a chord with it the player's, and turning the camera with a firm thumb opens nothing. While a
  text field has the keys or a Keybind listens the hold does nothing, and the click stays the game's. Only a stick that
  clicks counts (`stick_opens_menu`): not the Vive wands' trackpad, nor a controller the tables do not have. What the
  player bound to it still acts on the press and is let go at the half second; as the one Open menu button it opens the
  menu once, by the tap or by the hold.

### Drag to scroll

The trigger held on a page and pulled up or down scrolls it as a touch screen does: the page follows the laser. The scroll
bar and the right stick scroll as before. The UI engine does this (`game/crates/ui/src/core/touch.rs`), for a pointer the
renderer says touches (`LS_UI_IN_TOUCH`): the laser while it has the menu's pointer, never the mouse, whose presses act as
they always did.

- **A press is held back until it is known what it is**, over a page, a list or an open dropdown, though it fits whole and
  has nothing to scroll (in Compact more pages do): a row is the same on every page. The engine's dropdowns, Keybinds and text
  fields act on the press itself, so without this a pull would open one. Let go within 24 pixels of the panel's 1440 of
  where it went down (as far as the laser's own wake) it is a click there, however the hand jerked. The control it went down
  on must still be there. It looks pressed meanwhile.
- **Past those 24 pixels it is no click any more.** More up or down than sideways, it scrolls: from there on, so the page
  does not jump, one to one, no further than its ends. Let go moving, the page glides on as after a touchpad (`scroll.rs`
  `PRECISE_GLIDE`); held still first, it stays. The trigger pulled while it glides, let go by the laser or by the stick,
  stops it and clicks nothing, a slider neither; the glide stops too as the menu closes or shows another page. Sideways
  from a slider, the slider gets its press where it went down and follows. Sideways from anything else, nothing.
- **What acts at once still does**: the scroll bar, a list's drag handles, and whatever is not on the page (the tabs, Exit).

### Moving the panel

A controller's grip moves the panel, and its grip or its trigger sizes it. The rules are for any panel in the room and are
`gpu/vk/headset_panel_move.h`'s, checked without a game by `gpu/vk/tests/headset/headset_panel_move.cpp`; a `Kind` holds a
panel's shape, home and limits (`kMenu`).

- **Where it stands is four numbers from the head** (`Spot`): degrees to the right of where the head looks, level; degrees
  above the head's height; metres away; metres wide. It always faces the head, with no roll. Home is 0, 0, 1.2 m, 1.2 m.
- **A grip on the panel moves it** (`Grab`): the point it took stays on the laser, so the panel follows the hand's turn and
  place, facing the head. That hand's stick makes the laser longer or shorter, up to 1 m a second.
- **A grip or a trigger at an edge sizes it** (`edges_at`): in a band just outside the panel, 5% of its width, where the laser is
  shown too, and in a rim just inside its sides and its bottom, 20 of its 1440 pixels. The rim is narrower than the margins the
  menu leaves free (`menu_layout.rs` checks it at every Menu size), and there is none inside the top, which the tabs reach: so a
  trigger there never takes a click from a control, and past it a trigger is always a click and a grip always moves the panel. The point it took follows the
  laser, and the panel's middle and shape stay. A side sizes the whole panel, as a corner does: its one 1440 x 1080 layout is also the window's frame, so another
  shape would lay the menu out again, and make its images again, at every step of a drag.
- **The limits** hold it in sight and its text readable: at most 60 degrees to a side and 45 up or down (from the look now
  while it is held, from the look as it is set otherwise), 0.5 to 3 m away, 0.6 to 1.5 m wide for each metre away. That is
  42 to 17 of its pixels a degree, where a Quest 3 shows about 25: under the 2 a linear filter shrinks by without leaving
  pixels out. So a push stops where the text would be too small, and goes on once the panel is larger.
- **A grip that starts on the panel or in its band is the menu's** until let go, past the menu's close too, as a trigger's pull is: the game
  reads no L or R of it. So is the holding hand's stick until it is back in the middle: it scrolls nothing. A grip pulled
  farther out, or with the menu closed, is L or R as ever. One pull holds the panel at a time, a grip's or a trigger's, nothing
  clicks meanwhile, and one pulled in a click's drag takes nothing. The Steam Frame binds no grips: its bumpers do this.
- **The laser's dot shows what a pull does there**: four small arrowheads where a grip moves the panel, two along the way it
  sizes at an edge or a corner, for a grip and a trigger alike; none on a controller with neither.
- **Its place and size are kept** in four hidden settings of the graphics mod (`headset_menu_side` and `_up` in tenths of a
  degree, `_away` and `_wide` in millimetres). As the panel is let go the headset's thread hands them over
  (`vk_headset_panel.cpp put`) and the thread that presents stores them (`settings/headset.cpp`). They are read, through
  the limits, as a run first sets the panel; after that the headset's thread has the newest itself (`Stand`), and the settings
  only some frames later. A moved panel's place is kept from the look it was set by, so one put to the left
  is set to the left again, though the player had turned to it. The controller gone, the menu closed or a recenter lets go
  of it; tracking lost holds it where it is.
- **Reset panel** (the VR tab, after View) puts it at home in front of where the head
  looks now, and keeps that.

## The thread

It ends a frame each time the runtime asks for one, with one layer for the game: in Third person a projection layer of the eyes while
the picture has a pose ([Third person](#third-person)), else a quad: the screen, 70 degrees wide from 3.5 m, level, set
in front of the head when the first frame is shown, after the headset was taken off, and after a recenter. The quad's
swapchain is written only when there is a newer picture; a runtime shows the image released last. Before the first picture
the screen is black, so a frame always has a layer. While the menu is open its panel, the laser and the laser's dot are
three quads after it ([the menu's panel](#the-menus-panel)).

The session has a queue of its own: the replay family's next one (`dev.headset_queue`), which the device makes with the row
on when the family has one to spare (`headset_rules::session_queue`). The runtime may use that queue inside the calls
XR_KHR_vulkan_enable names, so each is made through `held()` under the queue's own lock (`dev.headset_queue_mu`), one call at
a time and never across a wait of the thread's own (`xrWaitFrame`, `xrWaitSwapchainImage`, the fence). The controllers'
calls (`xrSyncActions`, the action states, `xrLocateSpace`, the vibration) are not among them: the thread makes them with no
lock held, and they put no work on a queue. An out-of-process
runtime's frame calls may wait for its server, and the server for the session's GPU work. On the replay's queue that work is
queued behind the replay's own, and the call holds `dev.present_mu`, which every replay submit takes; on its own queue a
runtime that waits holds the headset's screen alone. (PRF-39: with WiVRn on a Quest 3 the game stopped for 5 s every 30 to
60 s, the recorder blocked on `dev.present_mu`; the log did not say which thread held it.) The copy into the screen's
swapchain waits on the replay's timeline for the picture it reads: that wait is what makes the picture's writes seen on the
other queue, and the timeline is past its value already. The renderer's idle waits (`device_wait_idle_locked`, the probe's,
the benchmark's) then wait for the renderer's own queues one by one (`vkQueueWaitIdle`), never for the device: the session's
queue is the runtime's, and a runtime stalled there, or a copy left behind by a close that gave up on it, holds neither the
game nor its close. Where the family has no queue to spare (one queue, or two with the present gate taking the second), or
with `RX_VK_HEADSET_QUEUE=0`, the session is on the replay's queue under `dev.present_mu`, as before, and the idle waits are
the whole device's; the log says which (`on a queue of its own`, `on the replay's queue`, and why on its own line).

A call made through `held()` (the calls above that may use the queue) that takes 100 ms or more is said, with its name, its
time and its queue, once the queue's lock is let go: `vk: headset: the OpenXR runtime's xrEndFrame took ... ms, on the
session's own queue` (at most once a second, the others counted in the next line). The thread's own waits (`xrWaitFrame`,
`xrWaitSwapchainImage`) are not timed: they wait for the headset's display by design. A hold of the replay's queue's lock
that long is said too, by the thread that held it ([threads](threads.md)).

The thread records into a command buffer of its own, outside the recorder (`gpu/vk/tests/recorder/recorder_sync.cpp`).

| Case | What happens |
|---|---|
| The headset taken off, the runtime pausing (STOPPING) | The session ends, the game goes on in its window; it begins again when the runtime is ready |
| The session or the runtime lost, or the player quits it there | The headset is over for this run (one warn line); the game goes on in its window |
| A call of the thread fails | The same, the line names the call |
| The game closes | The session is asked to stop, the thread joined; 2 s at most. A close while the start makes the session lets it go, and no thread starts after a close. A copy the GPU has not finished by then is left with the session, its swapchain and the copy's pool for the process's exit, never destroyed under it (`gpu/vk/tests/headset/headset_close_gpu.cpp`) |
| The GPU lost | As without a headset |
| The runtime stalls in a call that may use the queue | On the session's own queue, its screen in the headset stops and the replay's submits go on (the line above names a call made through `held()`). The controllers are read at each frame, so after 200 ms they are gone as a pad (`hid: VR controllers gone`, their buttons let go) until the frames come again |

## Without a headset

[The fake headset](fake-headset.md) is an OpenXR runtime for tests: `dev.py smoke --headset` runs the game headless with it
and checks the session, its frames, the controllers' presses as the game's pad and what each eye sees (Linux).
