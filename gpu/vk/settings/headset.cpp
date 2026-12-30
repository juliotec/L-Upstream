// The Insert menu's panel in the headset (docs/dev/reference/headset.md#moving-the-panel): the place and size a grip gave it,
// kept in the game's settings, and its Reset panel button.
#include "headset_panel_move.h"
#include "settings/internal.h"
#include "settings/module.h"
#include "settings/settings_apply.h"
#include "vk_headset.h"
#include "vk_headset_panel.h"

namespace lsvk {
namespace {

void store(const headset_panel::Saved& s) {
    game_setting_store("headset_menu_side", s.side);
    game_setting_store("headset_menu_up", s.up);
    game_setting_store("headset_menu_away", s.away);
    game_setting_store("headset_menu_wide", s.wide);
}

}  // namespace

void headset_panel_tick() {
    if (!headset::on()) return;
    headset_panel::Saved s;
    if (headset::panel::moved(s)) store(s);
}

RENDERER_ACTION(headset_menu_reset, "headset_menu_reset", false) {
    store(headset_panel::saved(headset_panel::kMenu.home));
    if (headset::on()) headset::panel::reset();
}

}  // namespace lsvk
