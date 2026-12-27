// lsvk::settings_now() / settings_start() (gpu/vk/settings/settings.h, defined in vk_menu.cpp) as a check's cut of
// renderer code reads them: one snapshot, all zero (every setting its Auto, as before the game's first) unless the
// fixture sets a field of lsvk::test_settings() first. Unqualified calls from outside namespace lsvk find them too.
// Include it at file scope, before the cut code (#include "settings_stand_in.h").
#pragma once
#include "game/settings_abi.h"
namespace lsvk {
inline LsSettings& test_settings() { static LsSettings s{}; return s; }
inline const LsSettings& settings_now() { return test_settings(); }
inline const LsSettings& settings_start() { return test_settings(); }
}  // namespace lsvk
using lsvk::settings_now;
using lsvk::settings_start;
