// (longshot) The DLSS plugin found and opened (dlss_plugin.h): longshot_dlss.so / .dll in the game's folder, beside the
// renderer. Opened once and never closed: NGX's threads may run in it until the process ends.
#pragma once

#include "dlss_plugin.h"

#include <filesystem>
#include <string>

#ifdef _WIN32
#include <windows.h>
#else
#include <dlfcn.h>
#endif

namespace lsvk::dlss_loader {

/// The table of the plugin at `file`; null when there is none (`why` empty: a build without DLSS, nothing to say) or it
/// cannot be used (`why` says what)
inline const LsNgxApi* open(const std::filesystem::path& file, std::string& why) {
    why.clear();
    std::error_code ec;
    if (!std::filesystem::is_regular_file(file, ec) || ec) return nullptr;
#ifdef _WIN32
    const HMODULE lib = LoadLibraryExW(file.c_str(), nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (!lib) return why = "Windows would not load it (error " + std::to_string(GetLastError()) + ")", nullptr;
    const auto entry = reinterpret_cast<LsNgxEntry>(reinterpret_cast<void*>(GetProcAddress(lib, LS_NGX_ENTRY)));
#else
    void* const lib = dlopen(file.c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!lib) {
        const char* e = dlerror();
        return why = std::string("it did not load: ") + (e ? e : "no reason given"), nullptr;
    }
    const auto entry = reinterpret_cast<LsNgxEntry>(dlsym(lib, LS_NGX_ENTRY));
#endif
    if (!entry) return why = "it is not Longshot's DLSS plugin", nullptr;
    const LsNgxApi* api = entry(LS_NGX_ABI);
    if (!api || api->abi != LS_NGX_ABI || api->size != sizeof(LsNgxApi))
        return why = "it is of another version of Longshot: build again", nullptr;
    return api;
}

}  // namespace lsvk::dlss_loader
