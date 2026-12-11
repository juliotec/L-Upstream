// A mod's settings as text, for the checks that pin a row's declaration (game/mods/<mod>/mod.toml): a [[settings]] table
// by its id, a key's value on its line, and the quoted strings of a value (an options array).
#pragma once
#include <regex>
#include <string>
#include <vector>

// A [[settings]] table of a mod.toml, by its id: from its id line to the next table ("" when there is none)
inline std::string mod_setting(const std::string& toml, const std::string& id) {
    const size_t at = toml.find("\nid = \"" + id + "\"\n");
    if (at == std::string::npos) return "";
    const size_t end = toml.find("\n[[", at);
    return toml.substr(at, end == std::string::npos ? std::string::npos : end - at);
}

// A key's value, to its line's end ("" when the table has no such key)
inline std::string toml_line(const std::string& table, const std::string& key) {
    const size_t at = table.find("\n" + key + " = ");
    if (at == std::string::npos) return "";
    const size_t from = at + key.size() + 4;
    return table.substr(from, table.find('\n', from) - from);
}

// The strings quoted in a value, in order (["a", "b"] gives a, b; empty ones left out)
inline std::vector<std::string> toml_strings(const std::string& value) {
    std::vector<std::string> out;
    static const std::regex q(R"re("([^"]+)")re");
    for (std::sregex_iterator m(value.begin(), value.end(), q), end; m != end; ++m) out.push_back((*m)[1]);
    return out;
}
