//! The map screens as the mod API reaches them ([`MapGame`]).

use game_api::is_member;

use super::*;

/// The sites the overrides of the game's icons need: with one missing, its kind of icon would never change.
const OVERRIDE_SITES: [&str; 9] = [
    "map.chestShown",
    "map.chestDone",
    "map.bossShown",
    "map.tabletsShown",
    "map.minimapTicks",
    "map.placeShown",
    "map.totals",
    "map.totalsOther",
    "map.totalsThird",
];

/// Whether the pause map is open on an area page: where its points and targets mean something (not the world view).
fn area_open() -> bool {
    imp::screen(MapKind::Pause).is_some_and(|s| s.open && s.view == MapView::Area)
}

/// Whether this build has `feature`, one of [`is_feature`]'s.
pub fn has(feature: &str) -> bool {
    let of = |member| is_member(feature, member);
    let placed = |sites: &[&str]| sites.iter().all(|s| game_sites::placed(s));
    imp::available()
        && match feature {
            "map.layer.file" => imp::host_pictures_available(),
            _ if of("map.layer") || of("map.add") => imp::markers_available(),
            _ if of("map.override") => placed(&OVERRIDE_SITES),
            _ if of("navi.say") => placed(&["navi.voiceTick"]),
            _ => true,
        }
}

impl MapGame for crate::Game {
    fn screen(&self, kind: MapKind) -> Option<Screen> {
        imp::screen(kind)
    }
    fn take_changes(&self) -> Vec<ScreenChange> {
        imp::take_changes()
    }
    fn page_at(&self, pos: [f32; 3], map: Option<&str>) -> Option<(String, Option<i32>)> {
        imp::page_at(pos, map)
    }
    fn world_to_page(&self, page: &str, pos: [f32; 3]) -> Option<[f32; 2]> {
        imp::world_to_page(page, pos)
    }
    fn remove_layer(&self, key: &LayerKey) {
        imp::remove_layer(key);
    }
    fn set_layers(&self, removed: &[LayerKey], layers: Vec<(LayerKey, Vec<Marker>)>) -> Result<(), &'static str> {
        imp::set_layers(removed, layers)
    }
    fn remove_owner(&self, owner: u32) {
        imp::remove_owner(owner);
    }
    fn game_icons(&self, page: &str) -> Vec<GameIcon> {
        imp::game_icons(page)
    }
    fn set_overrides(&self, overrides: Vec<Override>, totals: bool) {
        imp::set_overrides(overrides, totals);
    }
    fn to_screen(&self, kind: MapKind, spot: &Spot) -> Option<[f32; 2]> {
        imp::to_screen(kind, spot)
    }
    fn point_under(&self, point: [f32; 2]) -> Option<Spot> {
        area_open().then(|| imp::from_screen(point)).flatten()
    }
    fn target_at(&self, point: [f32; 2], radius: f32) -> Option<Target> {
        area_open().then(|| imp::target_at(point, radius)).flatten()
    }
    fn cursor_want(&self, owner: u32, on: bool, snap: bool) {
        imp::cursor_want(owner, on, snap);
    }
    fn cursor(&self) -> Option<[f32; 2]> {
        imp::cursor()
    }
    fn take_cursor_events(&self) -> Vec<CursorEvent> {
        imp::take_cursor_events()
    }
    fn set_floor(&self, floor: i32) -> bool {
        imp::set_floor(floor)
    }
    fn set_picture(&self, key: u64, pixels: Option<(u32, u32, &[u8])>) {
        imp::set_picture(key, pixels);
    }
    fn rest_picture(&self, key: u64) {
        imp::rest_picture(key);
    }
    fn placement(&self, kind: MapKind) -> Option<Placement> {
        imp::placement(kind)
    }
    fn marker_spot(&self, owner: u32, layer: &str, id: &str) -> Option<Spot> {
        imp::marker_spot(owner, layer, id)
    }
    fn placement_note(&self, kind: MapKind) -> String {
        imp::placement_note(kind)
    }
    fn set_marker_room(&self, on: bool) {
        imp::set_marker_room(on);
    }
    fn set_consumers(&self, on: bool) {
        imp::set_consumers(on);
    }
    fn set_page_frame(&self, page: &str, frame: Option<PageFrame>) {
        imp::set_page_frame(page, frame);
    }
    fn minimap_picture(&self) -> Option<String> {
        imp::minimap_picture()
    }
    fn set_see_through(&self, picture: &str, see: Option<SeeThrough>) {
        imp::set_see_through(picture, see);
    }
    fn field_picture(&self, kind: MapKind) -> Option<FieldPicture> {
        imp::field_picture(kind)
    }
    fn cursor_shown(&self) -> bool {
        imp::cursor_shown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_maps_features_are_here_with_their_sites() {
        let names =
            ["map", "map.layer", "map.add", "map.override", "map.cursor.enable", "navi", "navi.say", "ui.surface.map"];
        host_sys::fake::reset();
        assert!(names.iter().all(|n| !has(n)), "a build with no map site");
        host_sys::fake::set_build("t", crate::layout::queries::BUILD);
        crate::locations::fake::set(crate::locations::Location::minimap_class, 0x8100_0000);
        assert!(names.iter().all(|n| has(n)), "the build that places them");
        host_sys::fake::reset();
        crate::locations::fake::reset();
    }
}
