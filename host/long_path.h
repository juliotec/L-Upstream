/* (longshot) A module's path as Windows loads it from a deep folder. Past MAX_PATH, LoadLibrary takes a plain path only where
   the PC's LongPathsEnabled policy is on, whatever the program's manifest says (longPathAware); with the extended-length
   prefix \\?\ it takes one everywhere. The renderer's loaders, the host's and the back ends', name their files through this.
   No Windows call in it: tests/ run it on any system */
#pragma once

#include <stddef.h>
#include <wchar.h>

/* full, an absolute path, into out (room characters): as it is when short, already prefixed or not absolute; else with the
   prefix (\\server\share: \\?\UNC\server\share), under which a / is no separator and a doubled one is no name, so each run
   of them becomes one \. 0 when it does not fit */
static inline int long_path(const wchar_t *full, wchar_t *out, size_t room) {
    const size_t n = wcslen(full);
    const int slashes = (full[0] == L'\\' || full[0] == L'/') && (full[1] == L'\\' || full[1] == L'/');
    const int special = slashes && (full[2] == L'?' || full[2] == L'.');
    const int drive = full[0] && full[1] == L':' && (full[2] == L'\\' || full[2] == L'/');
    if (n < 240 || special || !(drive || slashes)) {
        if (n >= room) return 0;
        wmemcpy(out, full, n + 1);
        return 1;
    }
    const wchar_t *prefix = slashes ? L"\\\\?\\UNC\\" : L"\\\\?\\";
    size_t at = wcslen(prefix);
    if (at >= room) return 0;
    wmemcpy(out, prefix, at);
    for (const wchar_t *q = slashes ? full + 2 : full; *q; q++) {
        const wchar_t c = *q == L'/' ? L'\\' : *q;
        if (c == L'\\' && out[at - 1] == L'\\') continue;
        if (at + 1 >= room) return 0;
        out[at++] = c;
    }
    out[at] = 0;
    return 1;
}
