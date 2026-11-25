#include "hikari/plugins/package.h"
#include "hikari/plugins/manifest_text.h"
#include "hikari/plugins/qml_imports.h"
#include "hikari/plugins/text.h"

#include "test_signer.h"

#include <gtest/gtest.h>

#include <fstream>
#include <sstream>

using namespace hikari::plugins;
using hikari::plugins::test::bytes;
using Kind = PackageProblem::Kind;

namespace {

constexpr std::string_view kManifest = R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0",
    "api": 1, "main": "lua/main.lua", "authors": ["Ana"]})";

std::vector<PackageFile> plugin(std::vector<PackageFile> extra = {})
{
    std::vector<PackageFile> files{{"hikari-plugin.json", bytes(kManifest)}, {"lua/main.lua", bytes("return {}")}};
    files.insert(files.end(), extra.begin(), extra.end());
    return files;
}

PackageProblem problem(std::vector<PackageFile> files)
{
    const auto result = openPackage(std::move(files), 1);
    EXPECT_FALSE(result);
    return result ? PackageProblem{} : result.error();
}

std::string bigEndian(std::uint32_t value, int count)
{
    std::string out;
    for (int shift = (count - 1) * 8; shift >= 0; shift -= 8)
        out += char((value >> shift) & 0xFF);
    return out;
}

std::vector<std::byte> png(std::uint32_t width, std::uint32_t height, std::size_t size = 0)
{
    std::string s = std::string("\x89PNG\r\n\x1A\n", 8) + bigEndian(13, 4) + "IHDR" + bigEndian(width, 4) +
                    bigEndian(height, 4) + std::string("\x08\x06\0\0\0", 5);
    s.resize(std::max(s.size(), size), '\0');
    return bytes(s);
}

std::vector<std::byte> jpeg(std::uint32_t width, std::uint32_t height, bool frame = true)
{
    std::string s("\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00", 20);
    if (frame)
        s += std::string("\xFF\xC2\x00\x11\x08", 5) + bigEndian(height, 2) + bigEndian(width, 2) + '\x03' + std::string(9, '\0');
    s += std::string("\xFF\xDA\x00\x02\xFF\xD9", 6);
    return bytes(s);
}

std::string svg(std::string_view body, std::string_view root = R"(viewBox="0 0 24 24")")
{
    return std::string(R"(<?xml version="1.0" encoding="UTF-8"?>)") + "\n<svg xmlns=\"http://www.w3.org/2000/svg\" " +
           std::string(root) + ">" + std::string(body) + "</svg>\n";
}

std::vector<PackageFile> withMedia(std::string_view fields, std::vector<PackageFile> extra)
{
    std::string manifest(kManifest);
    manifest.insert(manifest.rfind('}'), std::string(", ") + std::string(fields));
    std::vector<PackageFile> files{{"hikari-plugin.json", bytes(manifest)}, {"lua/main.lua", bytes("return {}")}};
    files.insert(files.end(), extra.begin(), extra.end());
    return files;
}

PackageProblem mediaProblem(std::string_view fields, std::vector<PackageFile> extra)
{
    PackageProblem p = problem(withMedia(fields, std::move(extra)));
    EXPECT_EQ(p.kind, Kind::Media) << fields;
    return p;
}

std::string iconRefusal(std::string path, std::vector<std::byte> data)
{
    const PackageProblem p = mediaProblem(R"("icon": ")" + path + R"(")", {{path, std::move(data)}});
    EXPECT_EQ(p.path, path);
    return p.detail;
}

std::string svgRefusal(std::string_view text)
{
    return iconRefusal("icon.svg", bytes(text));
}

std::string shotRefusal(std::string path, std::vector<std::byte> data)
{
    const PackageProblem p = mediaProblem(R"("screenshots": [{"path": ")" + path + R"(", "caption": "c"}])", {{path, std::move(data)}});
    EXPECT_EQ(p.path, path);
    return p.detail;
}

bool opens(std::string_view fields, std::vector<PackageFile> extra)
{
    const auto result = openPackage(withMedia(fields, std::move(extra)), 1);
    EXPECT_TRUE(result) << fields << ": " << (result ? std::string() : result.error().path + " " + result.error().detail);
    return bool(result);
}

TEST(PluginPackage, AWellFormedPackageOpens)
{
    const auto package = openPackage(plugin({{"README.md", bytes("hi")}, {"lua/lib/util.lua", {}}}), 1);
    ASSERT_TRUE(package);
    EXPECT_EQ(package->manifest.main, "lua/main.lua");
    EXPECT_EQ(package->files.size(), 4u);
}

TEST(PluginPackage, PathsThatEscapeOrCannotExistAreRefused)
{
    for (const char *path : {"../evil.lua", "/etc/passwd", "lua/../../x", "a\\b.lua", "C:x", "lua//x", "lua/./x",
                             "CON", "nul.txt", "lpt1.lua", "trailing.", "trailing ", "lua/", "", "a\nb"}) {
        const PackageProblem p = problem(plugin({{path, bytes("x")}}));
        EXPECT_EQ(p.kind, Kind::BadPath) << path;
        EXPECT_EQ(p.path, path);
    }
}

TEST(PluginPackage, PathsThatCollideAreRefused)
{
    EXPECT_EQ(problem(plugin({{"LUA/MAIN.lua", {}}})).kind, Kind::BadPath);
    EXPECT_EQ(problem(plugin({{"lua", {}}})).path, "lua");
}

TEST(PluginPackage, AMissingManifestOrMainIsRefused)
{
    EXPECT_EQ(problem({{"lua/main.lua", {}}}).kind, Kind::NoManifest);
    EXPECT_EQ(problem({{"sub/hikari-plugin.json", bytes(kManifest)}, {"lua/main.lua", {}}}).kind, Kind::NoManifest);
    const PackageProblem missing = problem({{"hikari-plugin.json", bytes(kManifest)}});
    EXPECT_EQ(missing.kind, Kind::MissingMain);
    EXPECT_EQ(missing.path, "lua/main.lua");
}

TEST(PluginPackage, AManifestProblemCarriesThrough)
{
    const PackageProblem p = problem({{"hikari-plugin.json", bytes("[]")}, {"lua/main.lua", {}}});
    EXPECT_EQ(p.kind, Kind::Manifest);
    EXPECT_EQ(p.manifest.kind, ManifestProblem::Kind::Schema);
}

TEST(PluginPackage, OversizePackagesAreRefused)
{
    std::vector<PackageFile> many = plugin();
    for (std::size_t i = 0; i < kMaxPackageFiles; ++i)
        many.push_back({"f" + std::to_string(i), {}});
    EXPECT_EQ(problem(std::move(many)).kind, Kind::TooLarge);
    EXPECT_EQ(problem(plugin({{"big.bin", std::vector<std::byte>(kMaxPackageBytes)}})).kind, Kind::TooLarge);
}

std::vector<PackageFile> withPrograms(std::vector<PackageFile> extra)
{
    const std::string other = thisPlatform() == "linux-x64" ? "windows-x64" : "linux-x64";
    const std::string manifest = R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1,
        "main": "lua/main.lua", "authors": ["Ana"], "permissions": {"programs": "Checks"},
        "contributes": {"programs": [{"id": "tool", "title": "Tool", "platforms": {
            ")" + std::string(thisPlatform()) + R"(": {"path": "bin/here/tool"}, ")" + other + R"(": {"path": "bin/other/tool"}}}]}})";
    std::vector<PackageFile> files{{"hikari-plugin.json", bytes(manifest)}, {"lua/main.lua", bytes("return {}")}};
    files.insert(files.end(), extra.begin(), extra.end());
    return files;
}

TEST(PluginPackage, APackageBuiltForOnePlatformMayHold256Megabytes)
{
    const std::vector<std::byte> big(kMaxPackageBytes + 1);
    EXPECT_TRUE(openPackage(withPrograms({{"bin/here/tool", bytes("x")}, {"big.bin", big}}), 1));
    EXPECT_EQ(problem(withPrograms({{"bin/here/tool", bytes("x")}, {"bin/other/tool", bytes("y")}, {"big.bin", big}})).kind,
              Kind::TooLarge);
    EXPECT_EQ(problem(withPrograms({{"bin/here/tool", bytes("x")}, {"big.bin", std::vector<std::byte>(kMaxPlatformPackageBytes)}}))
                  .kind,
              Kind::TooLarge);
}

TEST(PluginPackage, APackageWithoutMainOpens)
{
    const std::string manifest = R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "authors": ["Ana"]})";
    const auto opened = openPackage({{"hikari-plugin.json", bytes(manifest)}}, 1);
    ASSERT_TRUE(opened);
    EXPECT_TRUE(opened->manifest.main.empty());
}

TEST(PluginPackage, AProgramPluginNeedsItsProgramForThisComputer)
{
    const std::string other = thisPlatform() == "linux-x64" ? "windows-x64" : "linux-x64";
    auto manifest = [](const std::string &platform) {
        return R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "authors": ["Ana"],
            "main": {"program": "core"}, "permissions": {"programs": "Is the plugin"},
            "contributes": {"programs": [{"id": "core", "title": "Core", "api": true, "platforms": {")" + platform +
               R"(": {"path": "bin/core"}}}]}})";
    };
    EXPECT_TRUE(openPackage({{"hikari-plugin.json", bytes(manifest(std::string(thisPlatform())))}, {"bin/core", bytes("x")}}, 1));
    const PackageProblem elsewhere = problem({{"hikari-plugin.json", bytes(manifest(other))}, {"bin/core", bytes("x")}});
    EXPECT_EQ(elsewhere.kind, Kind::MainProgramUnavailable);
    EXPECT_EQ(elsewhere.path, "Core");
}

TEST(PluginPackage, ABundledProgramForThisComputerMustBeInThePackage)
{
    const PackageProblem missing = problem(withPrograms({{"bin/other/tool", bytes("y")}}));
    EXPECT_EQ(missing.kind, Kind::MissingProgram);
    EXPECT_EQ(missing.path, "bin/here/tool");
}

TEST(PluginPackage, MediaThatFollowsTheRulesOpens)
{
    EXPECT_TRUE(opens(R"("icon": "media/icon.png", "screenshots": [{"path": "media/a.png", "caption": "A"},
        {"path": "b.jpg", "caption": "B"}, {"path": "c.png", "caption": "C"}, {"path": "d.jpg", "caption": "D"}])",
                      {{"media/icon.png", png(256, 256, 256 * 1024)},
                       {"media/a.png", png(1920, 1080, 2 * 1024 * 1024)},
                       {"b.jpg", jpeg(1280, 720)},
                       {"c.png", png(1366, 768)},
                       {"d.jpg", jpeg(1600, 900)},
                       {"README.md", bytes(std::string(128 * 1024 - 4, 'a') + "\xC3\xA9\xC3\xA9")}}));
    EXPECT_TRUE(opens(R"("icon": "icon.svg")",
                      {{"icon.svg", bytes(svg(R"(<!-- <script> --><defs><linearGradient id="g"/></defs>)"
                                              R"~(<use href="#g" xlink:href="#g" style="fill: url( '#g')"/>)~"
                                              R"(<style><![CDATA[ rect { fill: url(#g) } ]]></style><svg:rect width="1"/>)",
                                              R"(xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0,0,48,48")"))}}));
    EXPECT_TRUE(opens(R"("summary": "Hi")", {{"readme.md", bytes("\xFF")}, {"docs/README.md", bytes("\xFF")}}));
}

TEST(PluginPackage, MediaPathsMustNameAPackageFileExactly)
{
    const std::string missing = "names no file in the package (the case must match)";
    EXPECT_EQ(mediaProblem(R"("icon": "icon.png")", {}).detail, missing);
    const PackageProblem cased = mediaProblem(R"("icon": "Icon.png")", {{"icon.png", png(256, 256)}});
    EXPECT_EQ(cased.path, "Icon.png");
    EXPECT_EQ(cased.detail, missing);
    EXPECT_EQ(mediaProblem(R"("screenshots": [{"path": "s.png", "caption": "c"}])", {}).detail, missing);
    const PackageProblem repeated = mediaProblem(
        R"("screenshots": [{"path": "s.png", "caption": "a"}, {"path": "s.png", "caption": "b"}])", {{"s.png", png(1280, 720)}});
    EXPECT_EQ(repeated.path, "s.png");
    EXPECT_EQ(repeated.detail, "repeats another screenshot");
}

TEST(PluginPackage, APngIconIsARealPngOf256By256AndAt256KiB)
{
    std::vector<std::byte> notPng = png(256, 256);
    notPng[1] = std::byte{'Q'};
    EXPECT_EQ(iconRefusal("icon.png", notPng), "isn't a PNG");
    std::vector<std::byte> noHeader = png(256, 256);
    noHeader[12] = std::byte{'X'};
    EXPECT_EQ(iconRefusal("icon.png", noHeader), "isn't a PNG");
    std::vector<std::byte> shortHeader = png(256, 256);
    shortHeader[11] = std::byte{12};
    EXPECT_EQ(iconRefusal("icon.png", shortHeader), "isn't a PNG");
    EXPECT_EQ(iconRefusal("icon.png", bytes("\x89PNG\r\n\x1A\n")), "isn't a PNG");
    EXPECT_EQ(iconRefusal("icon.png", jpeg(256, 256)), "isn't a PNG");
    EXPECT_EQ(iconRefusal("icon.png", png(128, 128)), "is 128x128 px, not 256x256 px");
    EXPECT_EQ(iconRefusal("icon.png", png(256, 255)), "is 256x255 px, not 256x256 px");
    EXPECT_EQ(iconRefusal("icon.png", png(256, 256, 256 * 1024 + 1)), "is larger than 256 KiB");
}

TEST(PluginPackage, AnSvgIconIsSmallSquareUtf8AndInert)
{
    EXPECT_EQ(svgRefusal(svg(std::string(64 * 1024, ' '))), "is larger than 64 KiB");
    EXPECT_EQ(svgRefusal(svg("<text>\xC3</text>")), "isn't UTF-8");
    EXPECT_EQ(svgRefusal(R"(<html viewBox="0 0 1 1"><svg/></html>)"), "has a root element other than <svg>");
    EXPECT_EQ(svgRefusal("just text"), "has no <svg> root element");
    EXPECT_EQ(svgRefusal(svg("", "")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("", R"(viewBox="0 0 24 12")")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("", R"(viewBox="0 0 0 0")")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("", R"(viewBox="0 0 24")")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("", R"(viewBox="0 0 24 24 24")")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("", R"(viewBox="0 0 a a")")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("", R"(viewbox="0 0 24 24")")), "has no square viewBox on its <svg>");
    EXPECT_EQ(svgRefusal(svg("<g><script>alert(1)</script></g>")), "holds a <script> element");
    EXPECT_EQ(svgRefusal(svg("<svg:SCRIPT/>")), "holds a <script> element");
    EXPECT_EQ(svgRefusal(svg("<foreignObject><div/></foreignObject>")), "holds a <foreignObject> element");
    EXPECT_EQ(svgRefusal(svg("", R"~(viewBox="0 0 24 24" onload="x()")~")), "has an onload attribute");
    EXPECT_EQ(svgRefusal(svg(R"(<rect ONCLICK='x()'/>)")), "has an ONCLICK attribute");
    EXPECT_EQ(svgRefusal(svg(R"(<a href="https://example.com"/>)")), "has an href that points outside the file");
    EXPECT_EQ(svgRefusal(svg(R"(<image xlink:href="data:image/png;base64,AA"/>)")), "has an xlink:href that points outside the file");
    EXPECT_EQ(svgRefusal(svg(R"~(<a href="&#106;avascript:x()"/>)~")), "has an href that points outside the file");
    EXPECT_EQ(svgRefusal(svg(R"~(<rect style="fill: url(https://example.com/a)"/>)~")), "has a url( that points outside the file");
    EXPECT_EQ(svgRefusal(svg(R"(<style>@font-face { src: URL("f.woff") }</style>)")), "has a url( that points outside the file");
    EXPECT_EQ(svgRefusal(svg(R"~(<rect style="fill: u&#x72;l(x.svg)"/>)~")), "has a url( that points outside the file");
    EXPECT_EQ(svgRefusal(svg(R"~(<rect fill="url()"/>)~")), "has a url( that points outside the file");
    EXPECT_EQ(svgRefusal(R"~(<!DOCTYPE svg [<!ATTLIST svg onload CDATA "x()">]><svg viewBox="0 0 1 1"/>)~"),
              "declares entities or attributes in its DOCTYPE");
    for (const char *broken : {"<svg viewBox=\"0 0 1 1\"", "<svg viewBox=0>", "<svg viewBox=\"0 0 1 1\"><!-- open",
                               "<svg viewBox=\"0 0 1 1\" x>", "<>", "<svg viewBox=\"0 0 1 1\"><![CDATA[ x"})
        EXPECT_EQ(svgRefusal(broken), "isn't well-formed XML") << broken;
}

TEST(PluginPackage, AScreenshotIsA16By9PngOrJpgFrom720pTo1080p)
{
    EXPECT_EQ(shotRefusal("s.png", jpeg(1280, 720)), "isn't a PNG");
    EXPECT_EQ(shotRefusal("s.jpg", png(1280, 720)), "isn't a JPEG");
    EXPECT_EQ(shotRefusal("s.jpg", jpeg(1280, 720, false)), "has no JPEG frame header");
    EXPECT_EQ(shotRefusal("s.jpg", bytes("\xFF\xD8\xFF")), "has no JPEG frame header");
    const std::string rule = "; a screenshot is 16:9, from 1280x720 to 1920x1080 px";
    EXPECT_EQ(shotRefusal("s.png", png(1279, 719)), "is 1279x719 px" + rule);
    EXPECT_EQ(shotRefusal("s.png", png(1921, 1081)), "is 1921x1081 px" + rule);
    EXPECT_EQ(shotRefusal("s.jpg", jpeg(2560, 1440)), "is 2560x1440 px" + rule);
    EXPECT_EQ(shotRefusal("s.png", png(1280, 800)), "is 1280x800 px" + rule);
    EXPECT_EQ(shotRefusal("s.jpg", jpeg(1440, 1080)), "is 1440x1080 px" + rule);
    EXPECT_EQ(shotRefusal("s.png", png(1368, 768)), "is 1368x768 px" + rule);
    EXPECT_EQ(shotRefusal("s.png", png(1280, 720, 2 * 1024 * 1024 + 1)), "is larger than 2 MiB");
}

TEST(PluginPackage, TheIconAndScreenshotsComeToAt8MiB)
{
    std::string fields = R"("icon": "icon.png", "screenshots": [)";
    std::vector<PackageFile> extra{{"icon.png", png(256, 256, 256 * 1024)}};
    for (int i = 0; i < 4; ++i) {
        const std::string path = "s" + std::to_string(i) + ".png";
        fields += (i ? ", " : "") + (R"({"path": ")" + path + R"(", "caption": "c"})");
        extra.push_back({path, png(1920, 1080, i < 3 ? 2 * 1024 * 1024 : 2 * 1024 * 1024 - 256 * 1024)});
    }
    EXPECT_TRUE(opens(fields + "]", extra));
    fields += R"(, {"path": "last.jpg", "caption": "c"}])";
    extra.push_back({"last.jpg", jpeg(1280, 720)});
    const PackageProblem p = mediaProblem(fields, extra);
    EXPECT_EQ(p.path, "last.jpg");
    EXPECT_EQ(p.detail, "takes the icon and screenshots past 8 MiB together");
}

TEST(PluginPackage, AReadmeIsUtf8AndAt128KiB)
{
    const PackageProblem large = mediaProblem(R"("summary": "Hi")", {{"README.md", bytes(std::string(128 * 1024 + 1, 'a'))}});
    EXPECT_EQ(large.path, "README.md");
    EXPECT_EQ(large.detail, "is larger than 128 KiB");
    EXPECT_EQ(mediaProblem(R"("summary": "Hi")", {{"README.md", bytes("caf\xE9")}}).detail, "isn't UTF-8");
    EXPECT_EQ(problem(plugin({{"README.md", bytes("\xC0\xAF")}})).kind, Kind::Media);
}

}

TEST(PluginPackage, AQmlPanelNeedsItsFileAndOnlyTheSupportedImports)
{
    constexpr std::string_view manifest = R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0",
        "api": 1, "main": "lua/main.lua", "authors": ["Ana"], "tier": "unrestricted",
        "contributes": {"panels": [{"id": "notes", "title": "Notes", "qml": "qml/Notes.qml"}]}})";
    const auto files = [&](std::vector<PackageFile> extra) {
        std::vector<PackageFile> out{{"hikari-plugin.json", bytes(manifest)}, {"lua/main.lua", bytes("return {}")}};
        out.insert(out.end(), extra.begin(), extra.end());
        return out;
    };
    const PackageProblem missing = problem(files({}));
    EXPECT_EQ(missing.kind, Kind::MissingPanel);
    EXPECT_EQ(missing.path, "qml/Notes.qml");

    constexpr std::string_view panel = "import QtQuick\nimport QtQuick.Controls\nimport \"parts\"\nItem {}\n";
    EXPECT_TRUE(openPackage(files({{"qml/Notes.qml", bytes(panel)}, {"qml/parts/Row.qml", bytes("import QtQuick\nItem {}")}}), 1));

    const PackageProblem refused = problem(files({{"qml/Notes.qml", bytes(panel)},
                                                   {"qml/parts/Row.qml", bytes("import QtQuick\nimport Hikari.Ui\nItem {}")}}));
    EXPECT_EQ(refused.kind, Kind::QmlImport);
    EXPECT_EQ(refused.path, "qml/parts/Row.qml");
    EXPECT_EQ(refused.detail, "Hikari.Ui");

    const PackageProblem script = problem(files({{"qml/Notes.qml", bytes(panel)}, {"qml/util.js", bytes(".import \"/etc/x.js\" as X\n")}}));
    EXPECT_EQ(script.kind, Kind::QmlImport);
    EXPECT_EQ(script.detail, "\"/etc/x.js\"");

    EXPECT_TRUE(openPackage(plugin({{"qml/Stray.qml", bytes("import Hikari.Ui\nItem {}")}}), 1))
        << "a package without QML panels isn't read for imports";
}

TEST(PluginPackage, ContentFilesMustBeThereAndPassTheirChecks)
{
    constexpr std::string_view manifest = R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0",
        "api": 1, "main": "lua/main.lua", "authors": ["Ana"],
        "contributes": {"styles": [{"id": "signs", "title": "Signs", "path": "styles/signs.sty"}],
                        "karaokePresets": [{"id": "glow", "path": "presets/glow.ass"}],
                        "graphs": [{"id": "sparkle", "title": "Sparkle", "path": "graphs/sparkle.json"}],
                        "layouts": [{"id": "quiet", "title": "Quiet", "path": "layouts/quiet.json"}]}})";
    const auto files = [&](std::vector<PackageFile> extra) {
        std::vector<PackageFile> out{{"hikari-plugin.json", bytes(manifest)}, {"lua/main.lua", bytes("return {}")}};
        out.insert(out.end(), extra.begin(), extra.end());
        return out;
    };
    const PackageFile styles{"styles/signs.sty", bytes("Style: Sign,Arial,20")};
    const PackageFile preset{"presets/glow.ass", bytes("[Script Info]")};
    const PackageFile graph{"graphs/sparkle.json", bytes("{}")};
    const PackageFile layout{"layouts/quiet.json", bytes("{}")};

    const PackageProblem missing = problem(files({styles, graph, layout}));
    EXPECT_EQ(missing.kind, Kind::MissingContent);
    EXPECT_EQ(missing.path, "presets/glow.ass");
    EXPECT_EQ(problem(files({styles, preset, layout})).path, "graphs/sparkle.json");
    EXPECT_EQ(problem(files({styles, preset, graph})).path, "layouts/quiet.json");
    EXPECT_TRUE(openPackage(files({styles, preset, graph, layout}), 1)) << "with no checks set, a file need only be there";

    ContentFileChecks checks;
    checks.styleCatalogue = [](std::span<const std::byte>) { return std::optional<std::string>(); };
    checks.karaokePreset = [](std::span<const std::byte> data) {
        return data.size() < 20 ? std::optional<std::string>("is too short") : std::nullopt;
    };
    const auto refused = openPackage(files({styles, preset, graph, layout}), 1, checks);
    ASSERT_FALSE(refused);
    EXPECT_EQ(refused.error().kind, Kind::BadContent);
    EXPECT_EQ(refused.error().path, "presets/glow.ass");
    EXPECT_EQ(refused.error().detail, "is too short");
    EXPECT_TRUE(openPackage(files({styles, graph, layout, {"presets/glow.ass", bytes("[Script Info]\nTitle: Glow\n")}}), 1, checks));
    checks.graph = [](std::span<const std::byte>) { return std::optional<std::string>("is not a graph"); };
    const auto notAGraph = openPackage(files({styles, graph, layout, {"presets/glow.ass", bytes("[Script Info]\nTitle: Glow\n")}}), 1, checks);
    ASSERT_FALSE(notAGraph);
    EXPECT_EQ(notAGraph.error().path, "graphs/sparkle.json");
    EXPECT_EQ(notAGraph.error().detail, "is not a graph");
    checks.graph = nullptr;
    const PackageFile longPreset{"presets/glow.ass", bytes("[Script Info]\nTitle: Glow\n")};
    checks.layout = [](std::span<const std::byte> data) {
        return data.size() < 3 ? std::optional<std::string>("isn't a layout") : std::nullopt;
    };
    const auto notALayout = openPackage(files({styles, longPreset, graph, layout}), 1, checks);
    ASSERT_FALSE(notALayout);
    EXPECT_EQ(notALayout.error().kind, Kind::BadContent);
    EXPECT_EQ(notALayout.error().path, "layouts/quiet.json");
}

TEST(PluginPackage, ADictionaryNeedsBothFilesAndEachPassesItsCheck)
{
    constexpr std::string_view manifest = R"({"id": "com.example.hello", "name": "Hello", "version": "1.0.0",
        "api": 1, "main": "lua/main.lua", "authors": ["Ana"],
        "contributes": {"dictionaries": [{"language": "pl", "title": "Polski", "aff": "dict/pl.aff", "dic": "dict/pl.dic"}]}})";
    const auto files = [&](std::vector<PackageFile> extra) {
        std::vector<PackageFile> out{{"hikari-plugin.json", bytes(manifest)}, {"lua/main.lua", bytes("return {}")}};
        out.insert(out.end(), extra.begin(), extra.end());
        return out;
    };
    const PackageFile aff{"dict/pl.aff", bytes("SET UTF-8\n")};
    const PackageFile dic{"dict/pl.dic", bytes("1\nkot\n")};

    EXPECT_EQ(problem(files({dic})).path, "dict/pl.aff");
    const PackageProblem noDic = problem(files({aff}));
    EXPECT_EQ(noDic.kind, Kind::MissingContent);
    EXPECT_EQ(noDic.path, "dict/pl.dic");

    ContentFileChecks checks;
    checks.dictionaryDic = [](std::span<const std::byte> data) {
        return data.front() == std::byte{'0'} ? std::optional<std::string>("is empty") : std::nullopt;
    };
    EXPECT_TRUE(openPackage(files({aff, dic}), 1, checks));
    const auto refused = openPackage(files({aff, {"dict/pl.dic", bytes("0\n")}}), 1, checks);
    ASSERT_FALSE(refused);
    EXPECT_EQ(refused.error().kind, Kind::BadContent);
    EXPECT_EQ(refused.error().path, "dict/pl.dic");
    EXPECT_EQ(refused.error().detail, "is empty");
}

TEST(PluginPackage, TheImportRuleReadsQmlAndScriptsAsWritten)
{
    const std::pair<const char *, const char *> allowed[] = {
        {"qml/A.qml", "pragma ComponentBehavior: Bound\nimport QtQuick 2.15\nimport QtQuick.Controls as C\n"
                      "import QtQuick.Layouts; import Hikari.Plugin\nimport \"../lib\" as Lib\nimport \"./util.js\" as U\n"
                      "Item { property string s: \"import Hikari.Ui\" // import Hikari.Ui\n}\n"},
        {"qml/B.qml", "/* import Hikari.Ui */\nimport QtQuick\nItem { function f() { return x.import } }\n"},
        {"lib/u.js", ".pragma library\n.import QtQuick as Q\n.import \"other.js\" as O\nfunction f() { return 1 }\n"},
        {"lib/m.mjs", "import { a, b } from \"./parts.mjs\"\nimport \"../top.mjs\"\nexport * from \"./more.mjs\"\n"
                      "export function g() { return import(\"./late.mjs\") }\nconst s = 'import x from \"/abs\"'\n"},
    };
    for (const auto &[path, text] : allowed)
        EXPECT_EQ(qmlImportProblem(path, text), std::nullopt) << path;

    const std::tuple<const char *, const char *, const char *> refused[] = {
        {"qml/A.qml", "import QtQuick\nimport Hikari.Ui\nItem {}", "Hikari.Ui"},
        {"qml/A.qml", "import QtQuick.Window\nItem {}", "QtQuick.Window"},
        {"qml/A.qml", "import QtQml.Models\nItem {}", "QtQml.Models"},
        {"qml/A.qml", "import \"https://example.com/x\"\nItem {}", "\"https://example.com/x\""},
        {"qml/A.qml", "import \"qrc:/qt/qml/Hikari/Ui\"\nItem {}", "\"qrc:/qt/qml/Hikari/Ui\""},
        {"qml/A.qml", "import \"/usr/lib/qt6/qml\"\nItem {}", "\"/usr/lib/qt6/qml\""},
        {"qml/A.qml", "import \"../../outside\"\nItem {}", "\"../../outside\""},
        {"qml/A.qml", "import \"C:\\\\x\"\nItem {}", "\"C:\\x\""},
        {"lib/u.js", ".import Hikari.Ui as H\n", "Hikari.Ui"},
        {"lib/m.mjs", "import {\n  a\n} from \"file:///etc/x.mjs\"\n", "\"file:///etc/x.mjs\""},
        {"lib/m.mjs", "export { a } from \"../../x.mjs\"\n", "\"../../x.mjs\""},
        {"lib/m.mjs", "const m = import(\"/abs.mjs\")\n", "\"/abs.mjs\""},
    };
    for (const auto &[path, text, import] : refused)
        EXPECT_EQ(qmlImportProblem(path, text), std::optional<std::string>(import)) << text;
    EXPECT_TRUE(isQmlSource("a/B.qml") && isQmlSource("a.js") && isQmlSource("a.mjs") && !isQmlSource("a.lua"));
}

namespace {

std::string builtinTheme(const std::string &name)
{
    std::ifstream file(std::string(HIKARI_BUILTIN_THEMES) + "/" + name + ".json", std::ios::binary);
    std::stringstream text;
    text << file.rdbuf();
    return text.str();
}

std::vector<PackageFile> dataPackage(std::string_view contributes, std::vector<PackageFile> extra)
{
    const std::string manifest = R"({"id": "com.example.looks", "name": "Looks", "version": "1.0.0", "api": 1,
        "authors": ["Ana"], "contributes": )" + std::string(contributes) + "}";
    std::vector<PackageFile> files{{"hikari-plugin.json", bytes(manifest)}};
    files.insert(files.end(), extra.begin(), extra.end());
    return files;
}

std::string interfaceIcon(std::string_view body = R"(<path fill="none" stroke="currentColor" d="M2 2h12"/>)")
{
    return svg(body, R"(viewBox="0 0 16 16")");
}

PackageProblem refusal(std::vector<PackageFile> files, const ContentFileChecks &checks = {})
{
    const auto result = openPackage(std::move(files), 1, checks);
    EXPECT_FALSE(result);
    return result ? PackageProblem{} : result.error();
}

}

TEST(PluginPackage, ADataOnlyPackageNeedsNoMain)
{
    const auto package = openPackage(dataPackage(R"({"themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "dusk.json"}]})",
                                                 {{"dusk.json", bytes(builtinTheme("dark"))}}),
                                     1);
    ASSERT_TRUE(package) << package.error().path << " " << package.error().detail;
    EXPECT_TRUE(package->manifest.dataOnly());
}

TEST(PluginPackage, AThemeMustLoadAndMatchItsType)
{
    constexpr std::string_view dark = R"({"themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "dusk.json"}]})";
    const PackageProblem missing = refusal(dataPackage(dark, {}));
    EXPECT_EQ(missing.kind, Kind::MissingContent);
    EXPECT_EQ(missing.path, "dusk.json");

    const PackageProblem light = refusal(dataPackage(dark, {{"dusk.json", bytes(builtinTheme("light"))}}));
    EXPECT_EQ(light.kind, Kind::BadContent);
    EXPECT_EQ(light.detail, "is a light theme, and hikari-plugin.json lists it as dark");

    std::string dim = builtinTheme("dark");
    const std::size_t muted = dim.find(R"("muted": ")");
    ASSERT_NE(muted, std::string::npos);
    dim.replace(muted + 10, 7, "#505050");
    const PackageProblem contrast = refusal(dataPackage(dark, {{"dusk.json", bytes(dim)}}));
    EXPECT_EQ(contrast.kind, Kind::BadContent);
    EXPECT_TRUE(contrast.detail.starts_with("fails the theme check at /roles/muted: ")) << contrast.detail;

    const PackageProblem broken = refusal(dataPackage(dark, {{"dusk.json", bytes("{")}}));
    EXPECT_EQ(broken.kind, Kind::BadContent);
    EXPECT_TRUE(broken.detail.starts_with("fails the theme check at /: ")) << broken.detail;
}

TEST(PluginPackage, AnIconThemeCoversEveryRole)
{
    constexpr std::string_view round = R"({"iconThemes": [{"id": "round", "title": "Round", "path": "icons/round"}]})";
    ContentFileChecks checks;
    checks.iconRoles = {"open-subtitles", "save"};
    const PackageFile open{"icons/round/open-subtitles.svg", bytes(interfaceIcon())};
    const PackageFile save{"icons/round/save.svg", bytes(interfaceIcon())};

    const PackageProblem missing = refusal(dataPackage(round, {open}), checks);
    EXPECT_EQ(missing.kind, Kind::MissingContent);
    EXPECT_EQ(missing.path, "icons/round/save.svg");
    EXPECT_TRUE(openPackage(dataPackage(round, {open, save}), 1, checks));
    EXPECT_TRUE(openPackage(dataPackage(round, {open, save, {"icons/round/later.svg", bytes(interfaceIcon())}}), 1, checks))
        << "a role this HikariSub lacks is left alone";

    const PackageProblem coloured =
        refusal(dataPackage(round, {open, {"icons/round/save.svg", bytes(interfaceIcon(R"(<path fill="#FF0000" d="M0 0h1"/>)"))}}),
                checks);
    EXPECT_EQ(coloured.kind, Kind::BadContent);
    EXPECT_EQ(coloured.path, "icons/round/save.svg");
    EXPECT_EQ(coloured.detail, "draws fill in #FF0000; an interface icon draws in currentColor only");
}

TEST(PluginPackage, OwnIconsMustBeThereAndFollowTheIconRules)
{
    constexpr std::string_view spark = R"({"icons": [{"id": "spark", "path": "spark.svg"}]})";
    const PackageProblem missing = refusal(dataPackage(spark, {}));
    EXPECT_EQ(missing.kind, Kind::MissingContent);
    EXPECT_EQ(missing.path, "spark.svg");
    EXPECT_TRUE(openPackage(dataPackage(spark, {{"spark.svg", bytes(interfaceIcon(R"(<g id="accent"><circle fill="currentColor" r="2"/></g>)"))}}), 1));
    const PackageProblem wide = refusal(dataPackage(spark, {{"spark.svg", bytes(svg("<path/>"))}}));
    EXPECT_EQ(wide.kind, Kind::BadContent);
    EXPECT_EQ(wide.detail, "has no viewBox of 0 0 16 16 on its <svg>");
}

TEST(PluginPackage, InterfaceIconsDrawInCurrentColorOnly)
{
    const auto refusal = [](std::string body) { return interfaceIconProblem({"i.svg", bytes(interfaceIcon(body))}); };
    EXPECT_EQ(refusal(R"(<path fill="none" stroke="currentColor"/><rect fill="CurrentColor" stroke="inherit"/>)"), std::nullopt);
    EXPECT_EQ(refusal(R"(<path style="fill: none; stroke:currentColor; stroke-width: 1.5"/>)"), std::nullopt);
    EXPECT_EQ(refusal(R"(<path stroke="red"/>)"), "draws stroke in red; an interface icon draws in currentColor only");
    EXPECT_EQ(refusal(R"(<path style="stroke-width: 1; fill: #000"/>)"),
              "draws fill in #000; an interface icon draws in currentColor only");
    EXPECT_EQ(refusal(R"(<stop stop-color="white"/>)"), "draws stop-color in white; an interface icon draws in currentColor only");
    EXPECT_EQ(refusal(R"svg(<path fill="url(#g)"/>)svg"), "draws fill in url(#g); an interface icon draws in currentColor only");
    EXPECT_EQ(refusal("<style>path { fill: red }</style>"), "holds a <style> element");
    EXPECT_EQ(refusal("<script/>"), "holds a <script> element");
    EXPECT_EQ(interfaceIconProblem({"i.svg", bytes(svg("", R"(viewBox="0 0 24 24")"))}), "has no viewBox of 0 0 16 16 on its <svg>");
    EXPECT_EQ(interfaceIconProblem({"i.svg", bytes(svg("", R"(viewBox="0,0,16,16")"))}), std::nullopt);
}

namespace {

std::vector<PackageFile> withText(std::string_view english, std::vector<PackageFile> extra = {})
{
    const std::string manifest = R"({"id": "com.example.hello", "name": "%name%", "version": "1.0.0", "api": 1,
        "main": "lua/main.lua", "authors": ["Ana"],
        "contributes": {"commands": [{"id": "count", "title": "%count.title%"}]}})";
    std::vector<PackageFile> files{{"hikari-plugin.json", bytes(manifest)}, {"lua/main.lua", bytes("return {}")}};
    if (!english.empty())
        files.push_back({"i18n/en.json", bytes(english)});
    files.insert(files.end(), extra.begin(), extra.end());
    return files;
}

}

TEST(PluginPackage, AManifestTextKeyNeedsItsEnglishText)
{
    const PackageProblem none = refusal(withText(""));
    EXPECT_EQ(none.kind, Kind::MissingText);
    EXPECT_EQ(none.path, "hikari-plugin.json");
    EXPECT_EQ(none.at, "/name");
    EXPECT_EQ(none.detail, "name");

    const PackageProblem title = refusal(withText(R"({"name": "Hello"})"));
    EXPECT_EQ(title.kind, Kind::MissingText);
    EXPECT_EQ(title.at, "/contributes/commands/0/title");
    EXPECT_EQ(title.detail, "count.title");

    const auto package = openPackage(withText(R"({"name": "Hello", "count.title": "Count lines"})"), 1);
    ASSERT_TRUE(package) << package.error().path << " " << package.error().detail;
    EXPECT_EQ(package->manifest.name, "%name%") << "a package keeps its manifest as written";
}

TEST(PluginPackage, EveryI18nFileIsAJsonObjectOfStrings)
{
    constexpr std::string_view english = R"({"name": "Hello", "count.title": "Count lines"})";
    const PackageProblem broken = refusal(withText(english, {{"i18n/ko_KR.json", bytes(R"({"name": 1})")}}));
    EXPECT_EQ(broken.kind, Kind::BadContent);
    EXPECT_EQ(broken.path, "i18n/ko_KR.json");
    EXPECT_EQ(refusal(withText("[]")).path, "i18n/en.json");
}

TEST(PluginPackage, AThemeAccentTitleKeyNeedsItsEnglishText)
{
    std::string dusk = builtinTheme("dark");
    const std::size_t title = dusk.find(R"("title": ")", dusk.find(R"("accents")"));
    ASSERT_NE(title, std::string::npos);
    const std::size_t end = dusk.find('"', title + 10);
    dusk.replace(title + 10, end - (title + 10), "%dusk.accent%");
    constexpr std::string_view themes = R"({"themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "dusk.json"}]})";

    const PackageProblem missing = refusal(dataPackage(themes, {{"dusk.json", bytes(dusk)}}));
    EXPECT_EQ(missing.kind, Kind::MissingText);
    EXPECT_EQ(missing.path, "dusk.json");
    EXPECT_EQ(missing.at, "/accents/0/title");
    EXPECT_TRUE(openPackage(dataPackage(themes, {{"dusk.json", bytes(dusk)}, {"i18n/en.json", bytes(R"({"dusk.accent": "Ember"})")}}), 1));
}

TEST(PluginText, CatalogsFollowTheLanguageThenTheLocale)
{
    EXPECT_EQ(catalogFiles(""), (std::vector<std::string>{"i18n/en.json"}));
    EXPECT_EQ(catalogFiles("pt_BR"), (std::vector<std::string>{"i18n/en.json", "i18n/pt.json", "i18n/pt_BR.json"}));
    EXPECT_EQ(catalogFiles("pl"), (std::vector<std::string>{"i18n/en.json", "i18n/pl.json"}));
    EXPECT_EQ(textKey("%count.title%"), "count.title");
    EXPECT_FALSE(textKey("100%"));
    EXPECT_FALSE(textKey("%has space%"));
    EXPECT_FALSE(textKey("%%"));
}

TEST(PluginText, LocalizePutsTheCatalogsTextInPlaceAndKeepsTheAisInEnglish)
{
    auto manifest = parseManifest(R"({"id": "com.example.hello", "name": "%name%", "version": "1.0.0", "api": 1,
        "main": "lua/main.lua", "authors": ["Ana"], "summary": "Plain words",
        "permissions": {"background": "%why%"},
        "contributes": {
            "commands": [{"id": "count", "title": "%count.title%", "description": "%count.about%"}],
            "settings": [{"id": "mode", "title": "%mode%", "type": "string", "default": "a", "description": "%mode.about%"}],
            "aiTools": [{"command": "count", "description": "%count.about%", "mark": "read",
                         "parameters": {"type": "object", "additionalProperties": false}}]}})",
                                  1);
    ASSERT_TRUE(manifest) << manifest.error().at << " " << manifest.error().detail;
    hikari::api::Json english = hikari::api::Json::object();
    ASSERT_TRUE(mergeCatalog(english, R"({"name": "Hello", "count.title": "Count", "count.about": "Counts the lines",
        "mode": "Mode", "mode.about": "How it counts", "why": "It counts while you work"})", "i18n/en.json"));
    hikari::api::Json korean = english;
    ASSERT_TRUE(mergeCatalog(korean, R"({"name": "안녕", "count.title": "세기", "count.about": "줄을 셉니다"})", "i18n/ko.json"));

    localize(*manifest, korean, english);
    EXPECT_EQ(manifest->name, "안녕");
    EXPECT_EQ(manifest->englishName, "Hello");
    EXPECT_EQ(manifest->summary, "Plain words");
    EXPECT_EQ(manifest->commands[0].title, "세기");
    EXPECT_EQ(manifest->commands[0].description, "줄을 셉니다");
    EXPECT_EQ(manifest->aiTools[0].description, "Counts the lines");
    EXPECT_EQ(manifest->settings[0].title, "Mode") << "a key the language lacks falls back to i18n/en.json";
    EXPECT_EQ(manifest->settings[0].definition.find("description")->asString(), "How it counts");
    EXPECT_EQ(manifest->permissions.background, "It counts while you work");
}
