// When NGX does not say which device extensions DLSS Frame Generation needs (vk_dlss.cpp dlss_fg_device_extensions, cut),
// its own lines are written to the log under the failure: 0xbad00001 alone could not tell an RTX 30 from NvAPI failing
// to learn the GPU's architecture. A stand-in NGX says a line through the callback it is given.
#include "check.h"
#include "std_all.h"
#include <filesystem>
namespace fs = std::filesystem;
// ---- a stand-in Vulkan and NGX (the results' values are dlss_plugin.h's, NGX's own)
struct VkExtensionProperties { char extensionName[256]; uint32_t specVersion; };
#define VK_NVX_BINARY_IMPORT_EXTENSION_NAME "VK_NVX_binary_import"
#define VK_NVX_IMAGE_VIEW_HANDLE_EXTENSION_NAME "VK_NVX_image_view_handle"
enum LsNgxResult : unsigned {
    LS_NGX_OK = 1, LS_NGX_NOT_SUPPORTED = 0xBAD00001u
};
bool ngx_failed(LsNgxResult r) { return ((unsigned)r & 0xFFF00000u) == 0xBAD00000u; }
struct LsNgxStart { void (*log)(const char*); };
LsNgxResult answer;
LsNgxResult ngx_fg_extensions(const LsNgxStart& s, uint32_t* n, VkExtensionProperties** props) {
    // (NGX says why through the log it was given, if any: "unsupported hw detected" is _nvngx.dll's own line)
    if (s.log) s.log("error: unsupported hw detected\n");
    *n = 0, *props = nullptr;
    return answer;
}
// ---- the renderer's
struct { void *instance = (void*)1, *physical = (void*)1; } dev;
bool fg_possible() { return true; }
fs::path game_dir() { return fs::current_path(); }
std::wstring wide(const fs::path& p) { return p.wstring(); }
std::vector<fs::path> runtime_dirs(const fs::path& game) { return {game / "ngx"}; }
std::string said;
template <class... A> void logf(const char* f, A... a) {
    char b[2048];
    snprintf(b, sizeof b, f, a...);
    said += b, said += "\n";
}
#include "cut/dlss_ngx_log.inc"
LsNgxStart ngx_start_of(const std::wstring&, const std::vector<const wchar_t*>&) { return {ngx_log}; }
#include "cut/dlss_fg_device_extensions.inc"

TEST_CASE("a failed DLSS FG requirements query logs NGX's own lines") {
    std::vector<VkExtensionProperties> all(2);
    strcpy(all[0].extensionName, VK_NVX_BINARY_IMPORT_EXTENSION_NAME);
    strcpy(all[1].extensionName, VK_NVX_IMAGE_VIEW_HANDLE_EXTENSION_NAME);
    std::vector<const char*> want;
    answer = LS_NGX_NOT_SUPPORTED;
    dlss_fg_device_extensions(want, all);
    CAPTURE(said);
    CHECK_MESSAGE(said.find("0xbad00001") != std::string::npos, "the log does not hold NGX's answer");
    CHECK_MESSAGE(said.find("ngx: error: unsupported hw detected") != std::string::npos,
                  "the query failed and the log does not hold NGX's own line");
    // (a query that succeeds writes none of NGX's lines: they stay kept, for a later start that fails)
    said.clear();
    answer = LS_NGX_OK;
    dlss_fg_device_extensions(want, all);
    CHECK_MESSAGE(said.find("ngx: ") == std::string::npos, "NGX's lines written though the query succeeded");
}
