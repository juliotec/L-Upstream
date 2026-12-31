// (longshot) The start-up screen's view on Direct3D 12 (LsVkRenderer.startup_view, version 78): the game side draws the
// start-up screen and the Insert menu's banner from it (longshot-game ui.rs, screens/startup.rs), and takes the menu's
// language from its menu_lang. The Vulkan back end answers it in gpu/vk/vk_startup.cpp. Here no start-up screen shows (the
// shader preparation runs beside the game, d3d_prepare.cpp), so the view is never on: only the build's version, a
// development run's name and the menu's language are filled, which the game reads whether it shows the screen or not.
#include "d3d_internal.h"
#include "d3d_options.h"

#include "../vk/vk_progress.h"   // (version_text)

#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <cstring>
#include <string>

const char* lsvk_version();   // (gpu/vk/vk_version.cpp, built into this DLL with the build's LONGSHOT_VERSION)

namespace d3d {
namespace {

struct Lang {
    const char* code;
    const char* name;   // (its own)
};
/// The menu's languages, in the Menu language row's order after its Auto, and the game's (gpu/vk/vk_lang.cpp kLangs and
/// kGameLangs: the same in the same order, gpu/d3d12/tests/test_d3d12_startup_view.py)
constexpr Lang kMenuLangs[] = {
    {"en", "English"},          {"pt-BR", "Português (Brasil)"}, {"es-419", "Español (Latinoamérica)"},
    {"es", "Español (España)"}, {"fr", "Français"},              {"de", "Deutsch"},
    {"it", "Italiano"},         {"nl", "Nederlands"},            {"pl", "Polski"},
    {"ru", "Русский"},          {"ja", "日本語"},                 {"ko", "한국어"},
    {"zh-Hans", "简体中文"},      {"zh-Hant", "繁體中文"},
};
constexpr int kMenuLangCount = sizeof kMenuLangs / sizeof kMenuLangs[0];
constexpr Lang kGameLangs[] = {
    {"en-US", "English (US)"}, {"en-GB", "English (UK)"}, {"fr", "Français (France)"}, {"fr-CA", "Français (Canada)"},
    {"de", "Deutsch"}, {"it", "Italiano"}, {"es", "Español (España)"}, {"es-419", "Español (Latinoamérica)"},
    {"pt-BR", "Português (Brasil)"}, {"nl", "Nederlands"}, {"pl", "Polski"}, {"ru", "Русский"}, {"ja", "日本語"},
    {"ko", "한국어"}, {"zh-Hans", "简体中文"}, {"zh-Hant", "繁體中文"}};
constexpr int kGameLangCount = sizeof kGameLangs / sizeof kGameLangs[0];

bool same_code(const std::string& a, const char* b) {   // (as host/nn_applet.c: pt-br is pt-BR)
    const size_t n = strlen(b);
    if (a.size() != n) return false;
    for (size_t i = 0; i < n; i++)
        if (tolower((unsigned char)a[i]) != tolower((unsigned char)b[i])) return false;
    return true;
}

/// Text into a fixed field, cut at a character, never inside one (UTF-8), NUL-ended
void put(char* to, size_t cap, const std::string& t) {
    size_t n = std::min(t.size(), cap - 1);
    while (n > 0 && n < t.size() && ((unsigned char)t[n] & 0xc0) == 0x80) n--;
    memcpy(to, t.data(), n), to[n] = 0;
}

}  // namespace

/// The menu's language's code, as gpu/vk/vk_lang.cpp lang_now works it out: the Menu language row (its place in kMenuLangs
/// plus one), else Auto: the language the game plays in (played, the host's game_language: fr-CA), its code, else its first
/// part (fr), else English
const char* menu_lang_code(int menu_language, const char* played) {
    if (menu_language > 0) return kMenuLangs[std::clamp(menu_language - 1, 0, kMenuLangCount - 1)].code;
    const std::string code = played && *played ? played : "en-US";
    for (const Lang& l : kMenuLangs)
        if (same_code(code, l.code)) return l.code;
    const std::string first = code.substr(0, code.find('-'));
    for (const Lang& l : kMenuLangs)
        if (same_code(first, l.code)) return l.code;
    return kMenuLangs[0].code;
}

const char* menu_lang_now() {
    return menu_lang_code(settings_now().menu_language, host && host->game_language ? host->game_language() : nullptr);
}

void lang_lists(LsCapabilities* out) {
    out->n_menu_langs = 0, out->n_game_langs = 0;
    for (const Lang& l : kMenuLangs)
        if (out->n_menu_langs < LS_CAPS_LANGS) put(out->menu_langs[out->n_menu_langs++], LS_CAPS_NAME_BYTES, l.name);
    for (const Lang& l : kGameLangs)
        if (out->n_game_langs < LS_CAPS_LANGS) put(out->game_langs[out->n_game_langs++], LS_CAPS_NAME_BYTES, l.name);
}

/// A development run's name (LONGSHOT_BUILD_NAME), as gpu/vk/settings/tick.cpp test_run_name reads it; "" none
const std::string& run_name() {
    static const std::string name = [] {
        const char* n = getenv("LONGSHOT_BUILD_NAME");
        return std::string(n && *n ? n : "");
    }();
    return name;
}

int startup_fill(LsStartupView* out) {
    if (!out) return 0;
    *out = LsStartupView{};
    out->size = sizeof(LsStartupView);
    out->layout = LS_CAPS_LAYOUT;
    out->fraction = -1.0f;   // (no bar: the view is not on)
    static const std::string version = lsvk::version_text(lsvk_version());
    put(out->version, sizeof out->version, version);
    put(out->run_name, sizeof out->run_name, run_name());
    put(out->menu_lang, sizeof out->menu_lang, menu_lang_now());   // (any thread: the host's language is read once)
    // (the serial: a hash of what is filled, so the game side builds again only on a change)
    uint32_t h = 2166136261u;
    for (const unsigned char ch : std::string((const char*)out + 24, sizeof *out - 24)) h = (h ^ ch) * 16777619u;
    out->serial = h | 1u;
    return 1;
}

}  // namespace d3d
