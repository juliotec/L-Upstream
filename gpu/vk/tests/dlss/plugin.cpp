// The DLSS plugin (gpu/vk/dlss_plugin.h) as the renderer opens it (dlss_loader.h), with fake ones (fake_plugin.c): this
// build's is used through its table; another build's, a stranger's and a broken file are refused with a line that says why;
// none at all is a build without DLSS, and says nothing. And NVIDIA's SDK is named in the plugin's folder alone.
#include "check.h"
#include "std_all.h"
#define VK_NO_PROTOTYPES
#include "dlss_loader.h"
#include "source_text.h"
#include <fstream>
#include <regex>
namespace fs = std::filesystem;
using lsvk::dlss_loader::open;

TEST_CASE("this build's plugin is used through its table") {
    std::string why = "left from before";
    const LsNgxApi* api = open(FAKE_GOOD, why);
    REQUIRE_MESSAGE(api, why);
    CHECK(why.empty());
    static std::string said;
    const wchar_t* dirs[] = {L"a", L"b"};
    LsNgxStart s{};
    s.runtime_dirs = dirs, s.runtime_dir_count = 2, s.log = [](const char* m) { said = m; };
    CHECK(api->start(&s) == LS_NGX_OK);
    CHECK(said == "started");
    LsDlssSizes z{};
    CHECK(api->sr_sizes(nullptr, 3840, 2160, LS_DLSS_PERFORMANCE, &z) == LS_NGX_OK);
    CHECK((z.width == 1920 && z.height == 1080 && z.max_width == 3840));
}

TEST_CASE("a plugin the renderer cannot use is refused, and why is said") {
    std::string why;
    for (const char* other : {FAKE_OTHER_ABI, FAKE_OTHER_SIZE}) {
        CHECK(!open(other, why));
        CHECK_MESSAGE(why.find("another version of Longshot") != std::string::npos, why);
    }
    CHECK(!open(FAKE_NO_ENTRY, why));
    CHECK_MESSAGE(why.find("not Longshot's DLSS plugin") != std::string::npos, why);
    TempDir tmp;
    const fs::path broken = fs::absolute(tmp / LS_NGX_PLUGIN);
    std::ofstream(broken) << "not a library";
    CHECK(!open(broken, why));
    CHECK(!why.empty());
}

TEST_CASE("no plugin is a build without DLSS: nothing to say") {
    TempDir tmp;
    std::string why = "left from before";
    CHECK(!open(fs::absolute(tmp / LS_NGX_PLUGIN), why));
    CHECK(why.empty());
    fs::create_directories(tmp / LS_NGX_PLUGIN);   // (a folder of its name is none either)
    CHECK(!open(fs::absolute(tmp / LS_NGX_PLUGIN), why));
    CHECK(why.empty());
}

TEST_CASE("NVIDIA's SDK is in the plugin's folder alone, and the plugin's name agrees") {
    const std::regex sdk("#\\s*include\\s*[<\"]nvsdk_ngx");
    int plugin = 0;
    for (const auto& e : fs::recursive_directory_iterator(repo_path("gpu/vk"))) {
        const fs::path& p = e.path();
        const std::string ext = p.extension().string();
        if (!e.is_regular_file() || (ext != ".cpp" && ext != ".h" && ext != ".c" && ext != ".def")) continue;
        std::ifstream in(p, std::ios::binary);
        const std::string text((std::istreambuf_iterator<char>(in)), {});
        if (!std::regex_search(text, sdk)) continue;
        CHECK_MESSAGE(p.parent_path().filename() == "dlss_plugin", p.string(), " includes NVIDIA's SDK");
        plugin++;
    }
    CHECK(plugin > 0);
    const std::string header = read_repo_file("gpu/vk/dlss_plugin.h");
    const std::string link = src_block(read_repo_file("builder/crates/build-compile/src/lib.rs"), "pub fn dlss_plugin_name(");
    for (const char* name : {"\"longshot_dlss.dll\"", "\"longshot_dlss.so\""}) {
        CHECK(src_has(header, std::string("#define LS_NGX_PLUGIN ") + name));
        CHECK(src_has(link, name));
    }
    CHECK(src_has(header, "#define LS_NGX_ENTRY \"longshot_dlss_api\""));
    CHECK(src_has(read_repo_file("gpu/vk/dlss_plugin/dlss_plugin.cpp"), "const LsNgxApi* longshot_dlss_api(uint32_t abi)"));
}
