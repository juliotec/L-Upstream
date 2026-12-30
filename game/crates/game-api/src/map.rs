//! The game's map screens: the pause map and the minimap, the marker layers mods draw on them, the game's own icons,
//! where things are on the screen, the map cursor, and Navi's lines.
//!
//! Positions on a page are in the page's own map space (`xz`, metres on the game's map, as `content.read.mapFrame`
//! places a page over the world). Screen positions are HUD pixels, as `ui.screen()` measures the screen.

use std::sync::Arc;

use crate::is_member;

/// The features of the UI drawn over a game's map screens.
pub const UI_SURFACES: [&str; 2] = ["ui.surface.map", "ui.surface.minimap"];
/// The PNGs a mod has at once, its markers' and those the services hold for it: the game's side refuses the next.
pub const MAX_PICTURES_PER_MOD: usize = 16;

/// Which map screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MapKind {
    /// The pause menu's map page (area or world view).
    Pause,
    /// The minimap in the HUD.
    Minimap,
}

/// The pause map's view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapView {
    /// One area's page (where icons are).
    Area,
    /// The world map page.
    World,
}

/// A map screen as it is this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// Which screen.
    pub kind: MapKind,
    /// The MapParam page loaded into it (`"Field"`, a dungeon's page); empty while none is loaded.
    pub page: String,
    /// The floor shown, for pages with floors.
    pub floor: Option<i32>,
    /// The pause map's view (the minimap's is always `Area`).
    pub view: MapView,
    /// Drawn this frame (the icon update ran within the last two frames).
    pub open: bool,
}

/// What changed on a map screen since the last frame step, for `map.changed`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenChange {
    /// The screen as it is now.
    pub now: Screen,
    /// `None` when the screen did not exist before.
    pub was: Option<Screen>,
}

/// A marker's picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Picture {
    /// One of the game's common UI textures by its name (`"MapIconTreasure_00"`, `"OcarinaMelodyIcon_00"`), at most
    /// [`MAX_PICTURE_NAME`] bytes; its shadow is its name with `Sh` before its number (`MapIconTreasureSh_00`) when
    /// the game has one.
    Game(String),
    /// A mod's PNG, by the host texture key the UI's image loader gave it (loaded at run time, no restart).
    Texture(u64),
}

/// Where a marker sits.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    /// The MapParam page.
    pub page: String,
    /// On the page, by the world's X and Z (metres, as the game places its own icons).
    pub xz: [f32; 2],
    /// `None` = every floor.
    pub floor: Option<i32>,
}

/// A marker's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerState {
    /// Drawn with its picture.
    Todo,
    /// Drawn with its done look.
    Done,
    /// Not drawn (kept, with its spot).
    Hidden,
}

/// One marker of a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    /// The layer's own id for it (unique in the layer).
    pub id: String,
    /// Where it sits.
    pub spot: Spot,
    /// Its picture.
    pub picture: Picture,
    /// Shown instead of `picture` when done; with none, `picture` with the game's done tick over it.
    pub done_picture: Option<Picture>,
    /// To do, done or hidden.
    pub state: MarkerState,
    /// Drawn on the pause map.
    pub on_pause: bool,
    /// Drawn on the minimap.
    pub on_minimap: bool,
    /// 1.0 = the game's own icon size.
    pub scale: f32,
    /// Its heart badges, as the game draws on a place with prize hearts (at most [`MAX_BADGES`]; none, none drawn).
    pub badges: Vec<Badge>,
    /// Drawn with its picture's shadow (the place icon's shadow pane); `false`, the pane hidden.
    pub shadow: bool,
}

/// One heart badge on a marker, as the game draws for a place's prize heart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Badge {
    /// Drawn collected.
    pub done: bool,
}

/// The badges a marker has at most: a place entry's prize hearts (`HeartPieceHash0`, `HeartPieceHash1`).
pub const MAX_BADGES: usize = 2;

/// The longest name of a marker's game picture, bytes ([`Picture::Game`]): the icon update binds none longer, and the
/// API refuses one.
pub const MAX_PICTURE_NAME: usize = 55;

/// A layer's key: the owning mod's index and the layer's name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LayerKey {
    /// The owning mod's number (the services', never reused in a run).
    pub owner: u32,
    /// The layer's name, the mod's own.
    pub name: String,
    /// Draw order between layers (lower first); ties by owner then name.
    pub order: i32,
}

/// Markers a page holds, every mod's layers together (the API's `LimitError` names it).
pub const MAX_MARKERS_PER_PAGE: usize = 512;
/// Layers a mod holds (the API's `LimitError` names it).
pub const MAX_LAYERS_PER_MOD: usize = 32;

/// A game icon kind the API names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameIconKind {
    /// A treasure chest.
    Chest,
    /// A Gold Skulltula's tick.
    Skull,
    /// A heart's tick.
    Heart,
    /// The boss room.
    Boss,
    /// A tablet.
    Tablet,
    /// A place (a shop, a facility).
    Facility,
    /// Any other.
    Other,
}

/// One of the game's own icons on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct GameIcon {
    /// What it is.
    pub kind: GameIconKind,
    /// The placement's id (16 hex digits) when the icon is of one.
    pub placement: Option<String>,
    /// Where it sits.
    pub spot: Spot,
    /// Shown now (after overrides).
    pub shown: bool,
    /// The game draws it as done (ticked, opened).
    pub done: bool,
    /// Where the screen showing its page draws it now, on the page as `spot.xz`: its picture's middle, which is off its
    /// spot for the boss room (its face beside its door), the Water Temple's tablets and the Magic Bean seller. `None`
    /// while no screen draws it.
    pub drawn: Option<[f32; 2]>,
}

/// How an override shows an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// As the game decides (the compass and the like).
    Game,
    /// Always shown.
    Always,
    /// Never shown.
    Never,
}

/// What an override selects.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IconSelector {
    /// Every icon of a kind.
    Kind(GameIconKind),
    /// One placement's icon.
    Placement(String),
}

/// An override of the game's own icons, held by the mod with the `map.game-icons` claim.
#[derive(Debug, Clone, PartialEq)]
pub struct Override {
    /// The icons it is of.
    pub select: IconSelector,
    /// Whether they show.
    pub show: Show,
    /// Force the done look on or off; `None` leaves it to the game.
    pub done: Option<bool>,
    /// The screen it is drawn on; `None`, both.
    pub on: Option<MapKind>,
}

/// What the map cursor is on.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A marker of a mod's layer.
    Marker {
        /// Its layer.
        layer: LayerKey,
        /// Its id in the layer.
        id: String,
    },
    /// One of the game's own icons.
    Game(GameIcon),
}

impl Target {
    /// Whether two targets are the same one: a marker by its layer and id, a game icon by its kind, placement and spot
    /// (what it shows, whether it is done, aside).
    #[must_use]
    pub fn is(&self, other: &Target) -> bool {
        match (self, other) {
            (Target::Marker { layer: la, id: ia }, Target::Marker { layer: lb, id: ib }) => {
                la.owner == lb.owner && la.name == lb.name && ia == ib
            }
            (Target::Game(x), Target::Game(y)) => x.kind == y.kind && x.placement == y.placement && x.spot == y.spot,
            _ => false,
        }
    }
}

/// The map cursor's events since the last frame step.
#[derive(Debug, Clone, PartialEq)]
pub enum CursorEvent {
    /// The cursor's target changed (`None`: on nothing).
    Focused(Option<Target>),
    /// Confirm or a click on a target.
    Chosen(Target),
}

/// A rectangle in HUD pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left.
    pub x: f32,
    /// Top.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// Where a map screen's map is drawn this frame, for the UI's map surface: its clip and the page→screen transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The map's visible area.
    pub clip: Rect,
    /// screen = origin + xz * scale (the map is never rotated).
    pub origin: [f32; 2],
    /// Pixels a metre, in x and in z.
    pub scale: [f32; 2],
    /// 0..1 while the screen fades or slides in or out.
    pub alpha: f32,
}

/// A page's frame in the world, as the maps' files place it (`content.read.mapFrame`, `content.read.mapParam`): what
/// [`MapGame::page_at`] finds a point's page and floor by.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageFrame {
    /// The world's X at the page picture's two edges (either order).
    pub x: [f32; 2],
    /// The world's Z at its two other edges (either order).
    pub z: [f32; 2],
    /// Its floors (the map screen's numbers: 0 is 1F, -1 B1) and the height each starts at (`Floor[].TransY`); empty
    /// for a page with no floors.
    pub floors: Vec<(i32, f32)>,
}

/// A field minimap picture's opaque part, a bit a texel ([`MapGame::set_see_through`]): the minimap draws its page's picture
/// whole inside its clip, and a field's picture is see-through round the area's map (Sacred Forest Meadow's is a
/// strip), so a marker whose centre is over a see-through texel is over no map, and is not drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeeThrough {
    w: u32,
    h: u32,
    /// Row by row from the top, each row starting a word, a bit set where the texel is opaque.
    bits: Vec<u64>,
}

impl SeeThrough {
    /// How far round the picture's opaque texels its part reaches, in texels across and down: the game draws a few of
    /// its own places in the soft edge round an area's map, up to 17.4 texels past its opaque texels (the Great Fairy
    /// fountains of Hyrule Castle, Death Mountain Trail, the Desert Colossus and Ganon's castle), and a mod's marker on
    /// one of them is drawn as the game's own icon is.
    pub const MARGIN: usize = 18;

    /// The opaque part of an RGBA8 picture `w` x `h` (rows top first): its texels at least `alpha` opaque, and those
    /// within [`Self::MARGIN`] of one. `None` when `rgba` is not the picture's size. Unlike the rest of this file it
    /// is not cheap (a pass over the whole picture, and the margin grown from it): made on a worker thread. It holds
    /// the mask alone, a bit a texel, and grows it in place with a few rows' scratch, so its own memory is the mask's
    /// (8 MiB at an 8192-side picture) plus some tens of KiB, whatever the picture's bytes.
    #[must_use]
    pub fn from_rgba(w: u32, h: u32, rgba: &[u8], alpha: u8) -> Option<Self> {
        let (wu, hu) = (w as usize, h as usize);
        let n = wu.checked_mul(hu).filter(|&n| n > 0)?;
        if rgba.len() != n.checked_mul(4)? {
            return None;
        }
        let rw = wu.div_ceil(64);
        // (the mask straight from the picture's rows: a bit a texel, never a byte a texel)
        let mut bits = vec![0u64; hu.checked_mul(rw)?];
        for (y, row) in rgba.chunks_exact(wu * 4).enumerate() {
            let out = &mut bits[y * rw..(y + 1) * rw];
            for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
                if px[3] >= alpha {
                    out[x / 64] |= 1 << (x % 64);
                }
            }
        }
        grow_across(&mut bits, wu, hu);
        grow_down(&mut bits, wu, hu);
        Some(Self { w, h, bits })
    }

    /// Whether the texel at `at` (fractions of the picture's width and height from its top left) is opaque: not off
    /// the picture.
    #[must_use]
    pub fn opaque(&self, at: [f32; 2]) -> bool {
        let (x, y) = (at[0] * self.w as f32, at[1] * self.h as f32);
        if !(x >= 0.0 && y >= 0.0 && x < self.w as f32 && y < self.h as f32) {
            return false;
        }
        let (x, y) = (x as usize, y as usize);
        let rw = (self.w as usize).div_ceil(64);
        (self.bits[y * rw + x / 64] >> (x % 64)) & 1 == 1
    }
}

/// The bit at `x` of a row of `w` bits, its words `row`.
fn row_bit(row: &[u64], x: usize) -> bool {
    (row[x / 64] >> (x % 64)) & 1 == 1
}

/// Each row's set bits spread [`SeeThrough::MARGIN`] either way, in place, a row at a time (the rows' scratch is
/// one row, the one being grown).
fn grow_across(bits: &mut [u64], w: usize, h: usize) {
    let rw = w.div_ceil(64);
    let r = SeeThrough::MARGIN;
    let mut row = vec![0u64; rw];
    for y in 0..h {
        let at = y * rw;
        row.copy_from_slice(&bits[at..at + rw]);
        // (how many are set within `r` of `x`, kept as `x` moves along the row)
        let mut near = (0..r.min(w)).filter(|&x| row_bit(&row, x)).count();
        for x in 0..w {
            if x + r < w && row_bit(&row, x + r) {
                near += 1;
            }
            if x > r && row_bit(&row, x - r - 1) {
                near -= 1;
            }
            let word = &mut bits[at + x / 64];
            let m = 1u64 << (x % 64);
            if near > 0 {
                *word |= m;
            } else {
                *word &= !m;
            }
        }
    }
}

/// Each column's set bits spread [`SeeThrough::MARGIN`] above and below, in place, a row at a time: the rows a row
/// reads after it are still the picture's, and those before it are kept in a ring of the margin's rows until their
/// last reader leaves the window.
fn grow_down(bits: &mut [u64], w: usize, h: usize) {
    let rw = w.div_ceil(64);
    let r = SeeThrough::MARGIN;
    // (the last `r + 1` rows written, as they were)
    let mut past = vec![0u64; (r + 1) * rw];
    // (how many set rows are in the window, a column each)
    let mut near = vec![0u16; w];
    for y in 0..r.min(h) {
        let row = &bits[y * rw..(y + 1) * rw];
        for (x, n) in near.iter_mut().enumerate() {
            if row_bit(row, x) {
                *n += 1;
            }
        }
    }
    for y in 0..h {
        if y + r < h {
            let row = &bits[(y + r) * rw..(y + r + 1) * rw];
            for (x, n) in near.iter_mut().enumerate() {
                if row_bit(row, x) {
                    *n += 1;
                }
            }
        }
        let slot = y % (r + 1);
        past[slot * rw..(slot + 1) * rw].copy_from_slice(&bits[y * rw..(y + 1) * rw]);
        let row = &mut bits[y * rw..(y + 1) * rw];
        for (x, &n) in near.iter().enumerate() {
            let m = 1u64 << (x % 64);
            if n > 0 {
                row[x / 64] |= m;
            } else {
                row[x / 64] &= !m;
            }
        }
        if y >= r {
            // (the row that left the window: its ring slot is the one its own step wrote, still unread)
            let old = (y - r) % (r + 1);
            let row = &past[old * rw..(old + 1) * rw];
            for (x, n) in near.iter_mut().enumerate() {
                if row_bit(row, x) {
                    *n -= 1;
                }
            }
        }
    }
}

/// A field minimap's picture as its screen shows it this frame: its opaque part, and map space onto it as fractions of the
/// picture. A caller with many spots makes one and keeps it.
#[derive(Clone)]
pub struct FieldPicture {
    /// The picture's opaque part.
    pub see: Arc<SeeThrough>,
    /// Where a point of the page is on the picture: `[a, b, c, d, tx, ty]`, x' = a x + c z + tx, y' = b x + d z + ty.
    pub uv: [f32; 6],
}

impl FieldPicture {
    /// Whether a point `xz` of the page is over the picture's opaque part.
    #[must_use]
    pub fn pictured(&self, xz: [f32; 2]) -> bool {
        let [a, b, c, d, tx, ty] = self.uv;
        self.see.opaque([a * xz[0] + c * xz[1] + tx, b * xz[0] + d * xz[1] + ty])
    }
}

impl PageFrame {
    /// Whether the point's X and Z are on the page.
    #[must_use]
    pub fn holds(&self, pos: [f32; 3]) -> bool {
        let within = |v: f32, r: [f32; 2]| v >= r[0].min(r[1]) && v <= r[0].max(r[1]);
        within(pos[0], self.x) && within(pos[2], self.z)
    }

    /// The floor a height is on: the highest whose start is at or below it (the lowest below them all). `None` with
    /// no floors.
    #[must_use]
    pub fn floor_at(&self, y: f32) -> Option<i32> {
        let lowest = self.floors.iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|f| f.0);
        self.floors.iter().filter(|f| f.1 <= y).max_by(|a, b| a.1.total_cmp(&b.1)).map(|f| f.0).or(lowest)
    }

    /// Its area, for the smallest page holding a point.
    #[must_use]
    pub fn area(&self) -> f32 {
        (self.x[1] - self.x[0]).abs() * (self.z[1] - self.z[0]).abs()
    }
}

/// Whether the API feature `name` is one of the map screens'.
#[must_use]
pub fn is_feature(name: &str) -> bool {
    is_member(name, "map") || UI_SURFACES.contains(&name)
}

/// A game's map screens. Main thread; every call cheap, and none blocks.
pub trait MapGame: Send + Sync {
    /// A screen as it is this frame.
    fn screen(&self, _kind: MapKind) -> Option<Screen> {
        None
    }
    /// The changes since the last call.
    fn take_changes(&self) -> Vec<ScreenChange> {
        Vec::new()
    }
    /// The page (and floor) a world position is on.
    fn page_at(&self, _pos: [f32; 3], _map: Option<&str>) -> Option<(String, Option<i32>)> {
        None
    }
    /// A world position in a page's map space.
    fn world_to_page(&self, _page: &str, _pos: [f32; 3]) -> Option<[f32; 2]> {
        None
    }
    /// The layers that changed: `removed` dropped, each of `layers` given its markers whole (diffed by id). An error
    /// takes none of it.
    fn set_layers(&self, _removed: &[LayerKey], _layers: Vec<(LayerKey, Vec<Marker>)>) -> Result<(), &'static str> {
        Ok(())
    }
    /// A layer dropped.
    fn remove_layer(&self, _key: &LayerKey) {}
    /// A mod's layers and cursor dropped.
    fn remove_owner(&self, _owner: u32) {}
    /// The game's icons on a page.
    fn game_icons(&self, _page: &str) -> Vec<GameIcon> {
        Vec::new()
    }
    /// The overrides, replaced.
    fn set_overrides(&self, _overrides: Vec<Override>, _totals: bool) {}
    /// A point of a page on the screen.
    fn to_screen(&self, _kind: MapKind, _spot: &Spot) -> Option<[f32; 2]> {
        None
    }
    /// The point of the open pause map's page under a point of the screen.
    fn point_under(&self, _point: [f32; 2]) -> Option<Spot> {
        None
    }
    /// The target nearest a point of the open pause map.
    fn target_at(&self, _point: [f32; 2], _radius: f32) -> Option<Target> {
        None
    }
    /// A mod wants the cursor, or no longer does.
    fn cursor_want(&self, _owner: u32, _on: bool, _snap: bool) {}
    /// The cursor's point.
    fn cursor(&self) -> Option<[f32; 2]> {
        None
    }
    /// Whether the cursor is shown on the open pause map now: the input service takes the right stick and A from the
    /// game while it is.
    fn cursor_shown(&self) -> bool {
        false
    }
    /// The cursor's events since the last call.
    fn take_cursor_events(&self) -> Vec<CursorEvent> {
        Vec::new()
    }
    /// A floor shown on the open pause map: whether it is.
    fn set_floor(&self, _floor: i32) -> bool {
        false
    }
    /// A mod's PNG's pixels for its texture key ([`Picture::Texture`]: RGBA8, width, height, rows top first), or `None`:
    /// let go. Given once a key, when decoded.
    fn set_picture(&self, _key: u64, _pixels: Option<(u32, u32, &[u8])>) {}
    /// A PNG given ([`Self::set_picture`]) that no layer names now, held for its next naming: its textures let go for
    /// other pictures, its pixels kept.
    fn rest_picture(&self, _key: u64) {}
    /// Where a screen's map is drawn this frame, while it is open: the UI's map surface.
    fn placement(&self, _kind: MapKind) -> Option<Placement> {
        None
    }
    /// What `placement` read, or why it has none, for a run's log.
    fn placement_note(&self, _kind: MapKind) -> String {
        String::new()
    }
    /// A layer's marker's spot: a map root's `MapAnchor` that follows it.
    fn marker_spot(&self, _owner: u32, _layer: &str, _id: &str) -> Option<Spot> {
        None
    }
    /// The map screens made from now on have room for the mods' markers.
    fn set_marker_room(&self, _on: bool) {}
    /// Whether something of the mods' reads the map screens each frame.
    fn set_consumers(&self, _on: bool) {}
    /// A page's frame in the world, or none: what [`Self::page_at`] finds a page by.
    fn set_page_frame(&self, _page: &str, _frame: Option<PageFrame>) {}
    /// The picture the minimap shows on a field, whose opaque part is read for [`Self::set_see_through`].
    fn minimap_picture(&self) -> Option<String> {
        None
    }
    /// A field minimap picture's opaque part, or none: the markers over its see-through part are hidden.
    fn set_see_through(&self, _picture: &str, _see: Option<SeeThrough>) {}
    /// The picture a screen shows this frame, if any: what the map surface keeps each spot to, read once for many spots.
    fn field_picture(&self, _kind: MapKind) -> Option<FieldPicture> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The opaque part as it is defined, over plain booleans: the texels at least `alpha` opaque, and every texel
    /// within [`SeeThrough::MARGIN`] of one.
    fn by_hand(w: usize, h: usize, rgba: &[u8], alpha: u8) -> Vec<bool> {
        let opaque: Vec<bool> = rgba.as_chunks::<4>().0.iter().map(|px| px[3] >= alpha).collect();
        let r = SeeThrough::MARGIN;
        let mut out = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                out[y * w + x] = (y.saturating_sub(r)..=(y + r).min(h - 1))
                    .any(|yy| (x.saturating_sub(r)..=(x + r).min(w - 1)).any(|xx| opaque[yy * w + xx]));
            }
        }
        out
    }

    /// #4229: the opaque part is a texel's alpha against the threshold, grown the margin across and down, for every
    /// width (rows not a whole word too), height (past the margin) and threshold; and its memory is the mask's: the
    /// 8192-side cap's picture has its side in bits a row, not bytes a texel.
    #[test]
    fn a_pictures_part_is_its_opaque_texels_and_their_margin() {
        for (w, h) in [(1, 1), (5, 3), (64, 2), (65, 3), (130, 70), (8192, 1), (1, 8192)] {
            let mut seed = 0x2545_f491_4f6c_dd1du64;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let rgba: Vec<u8> = (0..w * h).flat_map(|_| [0, 0, 0, (next() % 256) as u8]).collect();
            for alpha in [0u8, 128, 255] {
                let see = SeeThrough::from_rgba(w as u32, h as u32, &rgba, alpha).expect("its size");
                let want = by_hand(w, h, &rgba, alpha);
                for y in 0..h {
                    for x in 0..w {
                        let at = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
                        assert_eq!(see.opaque(at), want[y * w + x], "{w}x{h} at {x},{y}, alpha {alpha}");
                    }
                }
                assert_eq!(see.bits.len(), h * (w.div_ceil(64)), "a bit a texel: the mask alone");
            }
        }
        assert_eq!(SeeThrough::from_rgba(2, 2, &[0; 15], 128), None, "not its size");
    }
}
