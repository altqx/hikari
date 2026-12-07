#include "hikari/application/settings.h"

#include <gtest/gtest.h>

#include <cstdint>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <limits>
#include <memory>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

using namespace hikari::application;

namespace {

std::string escaped(std::string_view text)
{
    std::string out;
    for (const char c : text) {
        switch (c) {
        case '\\': out += "\\\\"; break;
        case '\t': out += "\\t"; break;
        case '\n': out += "\\n"; break;
        case '\r': out += "\\r"; break;
        case ',': out += "\\,"; break;
        default: out += c;
        }
    }
    return out;
}

std::string encoded(const SettingValue &value)
{
    if (const auto *b = std::get_if<bool>(&value))
        return *b ? "bool:true" : "bool:false";
    if (const auto *i = std::get_if<std::int64_t>(&value))
        return "int:" + std::to_string(*i);
    if (const auto *s = std::get_if<std::string>(&value))
        return "str:" + escaped(*s);
    const auto &list = std::get<std::vector<std::string>>(value);
    std::string out = "list" + std::to_string(list.size()) + ":";
    for (std::size_t i = 0; i < list.size(); ++i)
        out += (i ? "," : "") + escaped(list[i]);
    return out;
}

std::string encoded(const std::optional<SettingValue> &value)
{
    return value ? encoded(*value) : "none";
}

const char *typeName(SettingType type)
{
    switch (type) {
    case SettingType::Bool: return "Bool";
    case SettingType::Int: return "Int";
    case SettingType::String: return "String";
    case SettingType::StringList: return "StringList";
    }
    return "";
}

const char *dispositionName(SettingDisposition disposition)
{
    switch (disposition) {
    case SettingDisposition::Mapped: return "Mapped";
    case SettingDisposition::Unresolved: return "Unresolved";
    case SettingDisposition::Excluded: return "Excluded";
    }
    return "";
}

const char *flag(bool on)
{
    return on ? "1" : "0";
}

std::string definitionsTable()
{
    std::ostringstream out;
    out << "id\tlegacyKey\ttype\tscope\tdisposition\tlegacyAudioFile\tdefault\tprojectable\twidens\n";
    for (const SettingDefinition &d : settingDefinitions())
        out << d.id << '\t' << d.legacyKey << '\t' << typeName(d.type) << '\t' << scopeName(d.scope) << '\t'
            << dispositionName(d.disposition) << '\t' << flag(d.legacyAudioFile) << '\t' << encoded(d.defaultValue) << '\t'
            << flag(d.projectable) << '\t' << flag(d.widens) << '\n';
    return out.str();
}

std::vector<SettingValue> conversionInputs()
{
    constexpr auto max = std::numeric_limits<std::int64_t>::max();
    constexpr auto min = std::numeric_limits<std::int64_t>::min();
    std::vector<SettingValue> in{true, false};
    for (const std::int64_t i : {std::int64_t{0}, std::int64_t{1}, std::int64_t{-1}, std::int64_t{2}, max, min})
        in.emplace_back(i);
    for (const char *s : {"", "0", "1", "2", "false", "FALSE", "False", "true", "TRUE", "no", "off", " 12", "12 ",
                          "\t7\t", "+5", "-5", "++5", "+-5", "0x10", "1e3", "007", "1.5", "9223372036854775807",
                          "9223372036854775808", "-9223372036854775808", "-9223372036854775809", "12abc", "abc",
                          "Podgląd", "a,b", "a\tb", "back\\slash", " "})
        in.emplace_back(std::string(s));
    using List = std::vector<std::string>;
    for (const List &l : {List{}, List{""}, List{"0"}, List{"1"}, List{"true"}, List{"false"}, List{"12"}, List{" 3 "},
                          List{"a", "b"}, List{"1", "2"}, List{"a,b"}})
        in.emplace_back(l);
    return in;
}

std::string conversions()
{
    std::ostringstream out;
    out << "input\ttype\toutput\n";
    for (const SettingValue &value : conversionInputs())
        for (const SettingType type : {SettingType::Bool, SettingType::Int, SettingType::String, SettingType::StringList})
            out << encoded(value) << '\t' << typeName(type) << '\t' << encoded(convertSetting(value, type)) << '\n';
    return out.str();
}

std::string colours()
{
    std::ostringstream out;
    out << "input\toutput\n";
    for (const char *s : {"", "#", "#000000", "#FFFFFF", "#ffffff", "#12345678", "#123456", "#1234567", "#12345",
                          "123456", "#GG0000", "#00FF00FF", "#00ff00ff", "#0000FF80", " #000000", "#000000 ", "##00000",
                          "#-12345", "#+12345", "#12 456", "#ABCDEF01", "#abcdeF", "#FFFFFFFF", "#00000000"}) {
        const auto colour = parseSettingColour(s);
        out << escaped(s) << '\t' << (colour ? std::to_string(*colour) : "none") << '\n';
    }
    return out.str();
}

const SettingDefinition *firstWith(bool projectable, bool widens)
{
    for (const SettingDefinition &d : settingDefinitions())
        if (d.projectable == projectable && d.widens == widens && d.disposition == SettingDisposition::Mapped)
            return &d;
    return nullptr;
}

SettingValue sample(const SettingDefinition &d, int which)
{
    switch (d.type) {
    case SettingType::Bool: return which == 1;
    case SettingType::Int: return std::int64_t{100 + which};
    case SettingType::String: return std::string(which == 1 ? "user" : "project");
    case SettingType::StringList: return std::vector<std::string>{which == 1 ? "user" : "project"};
    }
    return false;
}

std::string layers()
{
    std::ostringstream out;
    out << "id\tprojectable\twidens\ttrusted\tuser\tproject\thasProject\tread\tfromProject\twaitsForTrust\tvalue\n";
    for (const auto [projectable, widens] : {std::pair{false, false}, std::pair{true, false}, std::pair{true, true}}) {
        const SettingDefinition *d = firstWith(projectable, widens);
        if (!d)
            continue;
        for (const bool trusted : {false, true})
            for (const bool user : {false, true})
                for (const bool project : {false, true})
                    for (const bool hasProject : {false, true}) {
                        MemorySettingsStorage userStorage;
                        auto projectStorage = std::make_shared<MemorySettingsStorage>();
                        if (user)
                            userStorage.write(*d, sample(*d, 1));
                        if (project)
                            projectStorage->write(*d, sample(*d, 2));
                        LayeredSettingsStorage layered(userStorage);
                        if (hasProject)
                            layered.setProject(projectStorage, trusted);
                        Settings settings(layered);
                        out << d->id << '\t' << flag(projectable) << '\t' << flag(widens) << '\t' << flag(trusted) << '\t'
                            << flag(user) << '\t' << flag(project) << '\t' << flag(hasProject) << '\t'
                            << encoded(layered.read(*d)) << '\t' << flag(layered.fromProject(*d)) << '\t'
                            << flag(layered.waitsForTrust(*d)) << '\t' << encoded(settings.value(d->id)) << '\n';
                    }
    }
    return out.str();
}

std::string operations()
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    std::vector<std::string> heard;
    settings.setObserver([&](const SettingDefinition &d) { heard.emplace_back(d.id); });
    std::ostringstream out;
    out << "op\tid\targ\treturn\theard\tvalue\tisSet\n";
    const auto row = [&](std::string_view op, std::string_view id, const std::string &arg, const std::string &result) {
        std::string calls;
        for (std::size_t i = 0; i < heard.size(); ++i)
            calls += (i ? "," : "") + heard[i];
        out << op << '\t' << id << '\t' << arg << '\t' << result << '\t' << calls << '\t' << encoded(settings.value(id))
            << '\t' << flag(settings.isSet(id)) << '\n';
        heard.clear();
    };
    const auto set = [&](std::string_view id, const SettingValue &value) {
        const bool kept = settings.set(id, value);
        row("set", id, encoded(value), flag(kept));
    };
    const auto reset = [&](std::string_view id) {
        settings.reset(id);
        row("reset", id, "", "");
    };
    set("grid.copyColumns", std::int64_t{0});
    set("grid.copyColumns", std::int64_t{3});
    set("grid.copyColumns", std::int64_t{3});
    set("grid.copyColumns", std::string("7"));
    set("grid.copyColumns", std::string("seven"));
    set("grid.copyColumns", true);
    reset("grid.copyColumns");
    reset("grid.copyColumns");
    set("program.theme", std::string("LightSentro"));
    set("video.ffms2Seeking", std::int64_t{1});
    set("no.such.setting", true);
    set("styles.previewText", std::string("Podgląd"));
    set("styles.previewText", std::string("Mine"));
    set("editor.spellchecker", std::string("false"));
    set("editor.spellchecker", std::vector<std::string>{"1"});
    set("recent.subtitles", std::string("one"));
    set("recent.subtitles", std::vector<std::string>{"a", "b"});
    set("audio.lockScrollOnCursor", false);
    reset("no.such.setting");
    reset("program.theme");
    row("value", "no.such.setting", "", "");
    settings.resetAll();
    row("resetAll", "grid.copyColumns", "", "");
    return out.str();
}

std::string migrations()
{
    std::ostringstream out;
    out << "table\tfrom\tto\textra\n";
    for (const InterimKey &k : interimKeys())
        out << "interim\t" << k.key << '\t' << k.setting << "\t\n";
    for (const InterimBit &b : interimShiftOptionBits())
        out << "interimBit\t" << b.key << "\t\t" << b.bit << '\n';
    for (const RenamedSetting &r : renamedSettings())
        out << "renamed\t" << r.from << '\t' << r.to << "\t\n";
    for (const FoldedSetting &f : foldedSettings())
        out << "folded\t" << f.from << '\t' << f.to << '\t' << f.entryKey << '\n';
    for (const std::string_view id : retiredSettings())
        out << "retired\t" << id << "\t\t\n";
    for (const bool hide : {false, true})
        for (const std::optional<std::string> &swap : {std::optional<std::string>(), std::optional<std::string>(""),
                                                      std::optional<std::string>("*")})
            out << "gridTagsMode\t" << flag(hide) << '\t' << (swap ? "str:" + escaped(*swap) : "none") << '\t'
                << static_cast<std::int64_t>(gridTagsModeOfHideTags(hide, swap)) << '\n';
    using List = std::vector<std::string>;
    for (const FoldedSetting &f : foldedSettings())
        for (const List &list : {List{}, List{std::string(f.entryKey) + "=old"}, List{"other=1"}})
            out << "foldInto\t" << f.from << '\t' << encoded(SettingValue(list)) << '\t'
                << encoded(SettingValue(foldInto(list, f, "new"))) << '\n';
    return out.str();
}

std::filesystem::path golden(std::string_view name)
{
    return std::filesystem::path(HIKARI_SETTINGS_GOLDENS) / name;
}

void matches(std::string_view name, const std::string &now)
{
    if (std::getenv("HIKARI_WRITE_SETTINGS_GOLDENS")) {
        std::filesystem::create_directories(golden(name).parent_path());
        std::ofstream out(golden(name), std::ios::binary);
        ASSERT_TRUE(out << now) << golden(name).string();
        out.close();
        ASSERT_TRUE(out) << golden(name).string();
        GTEST_SKIP() << "wrote " << golden(name).string();
    }
    std::ifstream in(golden(name), std::ios::binary);
    ASSERT_TRUE(in) << golden(name).string();
    const std::string frozen{std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>()};
    EXPECT_EQ(now, frozen) << name << " no longer matches the C++; HIKARI_WRITE_SETTINGS_GOLDENS=1 rewrites it";
}

}

TEST(SettingsGoldens, Definitions)
{
    matches("definitions.tsv", definitionsTable());
}

TEST(SettingsGoldens, Conversions)
{
    matches("conversions.tsv", conversions());
}

TEST(SettingsGoldens, Colours)
{
    matches("colours.tsv", colours());
}

TEST(SettingsGoldens, Layers)
{
    matches("layers.tsv", layers());
}

TEST(SettingsGoldens, Operations)
{
    matches("operations.tsv", operations());
}

TEST(SettingsGoldens, Migrations)
{
    matches("migrations.tsv", migrations());
}
