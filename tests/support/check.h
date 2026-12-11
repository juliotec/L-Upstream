// What every check includes: doctest (TEST_CASE, SUBCASE, CHECK, REQUIRE ...) and small helpers (tests/README.md).
#pragma once
#include "doctest.h"

#include <cstdlib>
#include <fstream>
#include <sstream>
#include <string>

// The checkout's root (the build passes it; ctest also sets LS_REPO).
inline std::string repo_path(const std::string& rel) {
  const char* env = std::getenv("LS_REPO");
  return std::string(env && *env ? env : LS_REPO) + "/" + rel;
}

// A file of the checkout as text ("" and a failed CHECK when it can't be read).
inline std::string read_repo_file(const std::string& rel) {
  std::ifstream f(repo_path(rel), std::ios::binary);
  CHECK_MESSAGE(f.good(), "cannot read ", rel);
  std::stringstream s;
  s << f.rdbuf();
  return s.str();
}

// Environment for a check that reads switches: set for this scope, restored after.
struct ScopedEnv {
  std::string name, old;
  bool had;
  ScopedEnv(const char* n, const char* value) : name(n) {
    const char* o = std::getenv(n);
    had = o != nullptr;
    if (had) old = o;
#ifdef _WIN32
    _putenv_s(n, value ? value : "");
#else
    if (value) setenv(n, value, 1); else unsetenv(n);
#endif
  }
  ~ScopedEnv() {
#ifdef _WIN32
    _putenv_s(name.c_str(), had ? old.c_str() : "");
#else
    if (had) setenv(name.c_str(), old.c_str(), 1); else unsetenv(name.c_str());
#endif
  }
};

#include <atomic>
#include <filesystem>
#include <vector>
#ifndef _WIN32
#include <unistd.h>
#else
#include <process.h>
#endif

// A fresh, empty folder for this check's files, under the build folder (removed when the check passes).
struct TempDir {
  std::filesystem::path path;
  TempDir() {
    static std::atomic<int> n{0};
    path = std::filesystem::path(LS_BUILD) / "tmp" /
           (std::to_string(
#ifdef _WIN32
                _getpid()
#else
                getpid()
#endif
                    ) + "-" + std::to_string(n++));
    std::filesystem::remove_all(path);
    std::filesystem::create_directories(path);
  }
  ~TempDir() {
    std::error_code e;
    std::filesystem::remove_all(path, e);
  }
  std::string operator/(const std::string& name) const { return (path / name).string(); }
};

// Bytes of a file ("" when it can't be read).
inline std::string read_file(const std::string& path) {
  std::ifstream f(path, std::ios::binary);
  std::stringstream s;
  s << f.rdbuf();
  return s.str();
}

inline void write_file(const std::string& path, const void* data, size_t size) {
  std::ofstream f(path, std::ios::binary);
  f.write(static_cast<const char*>(data), static_cast<std::streamsize>(size));
}

// Runs a command line; its exit status.
inline int run_command(const std::string& cmd) {
  return std::system(cmd.c_str());
}

// spirv-val on a module file (ls_test NEEDS spirv_val): whether it validates. extra: more flags, such as
// "--uniform-buffer-standard-layout".
inline bool spirv_valid(const std::string& file, const std::string& extra = "") {
  return run_command(std::string("\"") + LS_SPIRV_VAL + "\" --target-env vulkan1.3 " + extra + " \"" + file + "\"") == 0;
}
