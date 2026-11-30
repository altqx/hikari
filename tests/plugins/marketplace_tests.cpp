#include "hikari/plugins/marketplace.h"

#include "test_signer.h"

#include <gtest/gtest.h>

#include <fstream>

using namespace hikari::plugins;
using namespace hikari::plugins::test;
namespace fs = std::filesystem;
namespace minisign = hikari::minisign;
using Kind = IndexRefusal::Kind;

namespace {

const Signer kMarket = signer(9);
const Signer kAuthor = signer(7);
const std::vector<std::byte> kPackage = bytes("a .hikariplugin file");

std::string version(std::string_view number, int api, std::string_view extra = "")
{
    return R"({"version": ")" + std::string(number) + R"(", "api": )" + std::to_string(api) +
           R"(, "tier": "restricted", "name": "Hello", "summary": "Says hello", "license": "MIT", "authors": ["Ana"],)"
           R"( "permissions": {}, "url": "https://marketplace.hikarisub.org/p/com.example.hello/)" +
           std::string(number) + R"(.hikariplugin", "sha256": ")" + minisign::sha256Hex(kPackage) + R"(", "size": )" +
           std::to_string(kPackage.size()) +
           R"(, "published": "2026-11-01T10:00:00Z", "readme": "https://example.com/readme.md",)"
           R"( "screenshots": [{"url": "https://example.com/a.png", "caption": "Main", "width": 640, "height": 360}])" +
           std::string(extra) + "}";
}

std::string plugin(std::string_view versions, std::string_view extra = "")
{
    return R"({"id": "com.example.hello", "author": "ana", "authorName": "Ana", "repo": "https://github.com/ana/hello",)"
           R"( "publicKey": ")" +
           kAuthor.key.text() + R"(", "categories": ["Timing"], "versions": [)" + std::string(versions) + "]" +
           std::string(extra) + "}";
}

std::string index(std::int64_t serial, std::string_view plugins, std::string_view format = "1")
{
    return R"({"format": )" + std::string(format) + R"(, "serial": )" + std::to_string(serial) +
           R"(, "generated": "2026-11-02T10:00:00Z", "apiVersions": {"1": "1.0.0", "4": "1.4.0"},)"
           R"( "featured": ["com.example.hello"], "plugins": [)" +
           std::string(plugins) + "]}";
}

std::string comment(std::int64_t serial)
{
    return "file:index.json serial:" + std::to_string(serial) + " generated:2026-11-02T10:00:00Z";
}

std::expected<MarketIndex, IndexRefusal> read(const std::string &json, const std::string &trustedComment,
                                              std::int64_t highestSeen = 0, const Signer &by = kMarket)
{
    const auto data = bytes(json);
    const std::array trusted{kMarket.key};
    return readIndex(data, sign(by, data, trustedComment), trusted, highestSeen);
}

const std::string kIndex = index(5, plugin(version("1.1.0", 4) + "," + version("1.0.0", 1)));

Kind refusal(const std::expected<MarketIndex, IndexRefusal> &result)
{
    EXPECT_FALSE(result);
    return result ? Kind::Malformed : result.error().kind;
}

Manifest manifest(std::string_view id, std::string_view number, const Signer &by)
{
    Manifest m;
    m.id = id;
    m.version = number;
    m.api = 4;
    m.publicKey = by.key;
    return m;
}

}

TEST(Marketplace, PinsTheMarketplaceKeyNotTheReleaseKey)
{
    const auto key = minisign::parsePublicKey(kMarketplaceKey);
    ASSERT_TRUE(key);
    EXPECT_EQ(key->idText(), "EF622DD4D472E463");
}

TEST(Marketplace, PinsHikariSubsOwnAuthorKey)
{
    const OfficialAuthor official = OfficialAuthor::hikarisub();
    EXPECT_EQ(official.handle, "hikarisub");
    EXPECT_EQ(official.key.idText(), "C399EBCEA48BCB30");
}

TEST(Marketplace, OnlyTheOfficialKeyMakesAPluginOfficial)
{
    const Signer stranger = signer(41);
    const OfficialAuthor official{"hikarisub", signer(40).key};
    EXPECT_TRUE(official.owns("hikarisub.macro-chains", official.key));
    EXPECT_FALSE(official.owns("hikarisub.macro-chains", stranger.key));
    EXPECT_FALSE(official.owns("hikarisub.macro-chains", std::nullopt));
    EXPECT_FALSE(official.owns("hikarisubs.macro-chains", official.key));
    EXPECT_FALSE(official.owns("hikari.macro-chains", official.key));
    EXPECT_FALSE(official.owns("hikarisub", official.key));
    EXPECT_FALSE(official.owns("com.hikarisub.tools", official.key));
}

TEST(Marketplace, ReadsASignedIndex)
{
    const auto result = read(kIndex, comment(5));
    ASSERT_TRUE(result) << result.error().detail;
    EXPECT_EQ(result->serial, 5);
    EXPECT_EQ(result->generated, "2026-11-02T10:00:00Z");
    EXPECT_EQ(result->apiVersions.at(4), "1.4.0");
    EXPECT_EQ(result->featured, std::vector<std::string>{"com.example.hello"});
    const Listing *listing = result->find("com.example.hello");
    ASSERT_NE(listing, nullptr);
    EXPECT_EQ(listing->publicKey, kAuthor.key);
    EXPECT_EQ(listing->categories, std::vector<std::string>{"Timing"});
    ASSERT_EQ(listing->versions.size(), 2u);
    const ListedVersion &newest = listing->versions.front();
    EXPECT_EQ(newest.version, "1.1.0");
    EXPECT_EQ(newest.size, static_cast<std::int64_t>(kPackage.size()));
    ASSERT_EQ(newest.screenshots.size(), 1u);
    EXPECT_EQ(newest.screenshots.front().caption, "Main");
    EXPECT_EQ(result->find("com.example.other"), nullptr);
}

TEST(Marketplace, RefusesAnIndexNotSignedByTheMarketplaceKey)
{
    EXPECT_EQ(refusal(read(kIndex, comment(5), 0, kAuthor)), Kind::Signature);

    auto data = bytes(kIndex);
    const std::string signature = sign(kMarket, data, comment(5));
    data.back() = std::byte{' '};
    const std::array trusted{kMarket.key};
    EXPECT_EQ(refusal(readIndex(data, signature, trusted, 0)), Kind::Signature);
}

TEST(Marketplace, RefusesASignatureForAnotherFileOrSerial)
{
    EXPECT_EQ(refusal(read(kIndex, "timestamp:1 file:test.hikariplugin")), Kind::OtherFile);
    EXPECT_EQ(refusal(read(kIndex, comment(6))), Kind::OtherFile);
    EXPECT_EQ(refusal(read(kIndex, "file:index.json serial:5 generated:2026-11-03T10:00:00Z")), Kind::OtherFile);
}

TEST(Marketplace, RefusesAnIndexOlderThanOneAlreadySeen)
{
    EXPECT_EQ(refusal(read(kIndex, comment(5), 6)), Kind::Older);
    EXPECT_TRUE(read(kIndex, comment(5), 5));
}

TEST(Marketplace, RefusesAnIndexThatFailsItsSchema)
{
    EXPECT_EQ(refusal(read(index(5, "", "2"), comment(5))), Kind::Malformed);
    EXPECT_EQ(refusal(read(index(5, plugin(version("1.0.0", 1, R"(, "extra": 1)"))), comment(5))), Kind::Malformed);
    const std::string badApi = R"({"format": 1, "serial": 5, "generated": "2026-11-02T10:00:00Z",)"
                               R"( "apiVersions": {"x": "1.0.0"}, "featured": [], "plugins": []})";
    EXPECT_EQ(refusal(read(badApi, comment(5))), Kind::Malformed);
    EXPECT_EQ(refusal(read("not json", comment(5))), Kind::Malformed);
}

TEST(Marketplace, NewestSkipsRevokedVersionsAndOnesThisApiCannotRun)
{
    const std::string revoked = R"(, "revoked": {"reason": "Leaked a token"})";
    auto result = read(index(5, plugin(version("1.2.0", 1, revoked) + "," + version("1.1.0", 4) + "," + version("1.0.0", 1))),
                       comment(5));
    ASSERT_TRUE(result) << result.error().detail;
    const Listing &listing = result->plugins.front();
    ASSERT_NE(listing.newest(4), nullptr);
    EXPECT_EQ(listing.newest(4)->version, "1.1.0");
    EXPECT_EQ(listing.newest(1)->version, "1.0.0");
    ASSERT_TRUE(listing.versions.front().revoked);
    EXPECT_EQ(listing.versions.front().revoked->reason, "Leaked a token");

    result = read(index(5, plugin(version("1.0.0", 1), revoked)), comment(5));
    ASSERT_TRUE(result);
    EXPECT_TRUE(result->plugins.front().revoked);
    EXPECT_EQ(result->plugins.front().newest(4), nullptr);
}

std::string perPlatform(std::string_view number, std::string_view platform)
{
    hikari::api::Json v = *hikari::api::Json::parse(version(number, 1));
    std::erase_if(v.asObject(), [](const hikari::api::Json::Member &m) {
        return m.key == "url" || m.key == "sha256" || m.key == "size";
    });
    v["packages"] = *hikari::api::Json::parse(R"({")" + std::string(platform) +
                                              R"(": {"url": "https://example.com/p.hikariplugin", "sha256": ")" +
                                              minisign::sha256Hex(kPackage) + R"(", "size": 20}})");
    return v.dump();
}

std::string_view otherPlatform()
{
    return thisPlatform() == "linux-x64" ? "windows-x64" : "linux-x64";
}

TEST(Marketplace, AVersionWithPackagesPerPlatformTakesThisComputersOne)
{
    auto result = read(index(5, plugin(perPlatform("1.1.0", otherPlatform()) + "," + perPlatform("1.0.0", thisPlatform()))),
                       comment(5));
    ASSERT_TRUE(result) << result.error().detail;
    const Listing &listing = result->plugins.front();
    EXPECT_FALSE(listing.versions.front().forThisComputer);
    EXPECT_TRUE(listing.versions.front().url.empty());
    ASSERT_NE(listing.newest(1), nullptr);
    EXPECT_EQ(listing.newest(1)->version, "1.0.0");
    EXPECT_EQ(listing.newest(1)->url, "https://example.com/p.hikariplugin");
    EXPECT_EQ(listing.newest(1)->size, 20);

    result = read(index(5, plugin(perPlatform("1.0.0", otherPlatform()))), comment(5));
    ASSERT_TRUE(result);
    EXPECT_EQ(result->plugins.front().newest(1), nullptr);
}

TEST(Marketplace, AVersionHasOnePackageOrPackagesPerPlatformNotBoth)
{
    std::string both = perPlatform("1.0.0", thisPlatform());
    both.insert(1, R"("url": "https://example.com/a.hikariplugin", "sha256": ")" + minisign::sha256Hex(kPackage) +
                       R"(", "size": 20, )");
    EXPECT_EQ(refusal(read(index(5, plugin(both)), comment(5))), Kind::Malformed);
    std::string neither = perPlatform("1.0.0", thisPlatform());
    hikari::api::Json v = *hikari::api::Json::parse(neither);
    std::erase_if(v.asObject(), [](const hikari::api::Json::Member &m) { return m.key == "packages"; });
    EXPECT_EQ(refusal(read(index(5, plugin(v.dump())), comment(5))), Kind::Malformed);
}

TEST(Marketplace, ARevocationNamesTheVersionToOfferInstead)
{
    const std::string revoked = R"(, "revoked": {"reason": "Leaked a token"})";
    auto result = read(index(5, plugin(version("1.2.0", 1, revoked) + "," + version("1.1.0", 4) + "," + version("1.0.0", 1))),
                       comment(5));
    ASSERT_TRUE(result) << result.error().detail;
    const Listing &listing = result->plugins.front();
    EXPECT_EQ(revocation(listing, "1.2.0", 4), (Revoked{"Leaked a token", "1.1.0"}));
    EXPECT_EQ(revocation(listing, "1.2.0", 1), (Revoked{"Leaked a token", "1.0.0"}));
    EXPECT_EQ(revocation(listing, "1.1.0", 4), std::nullopt);
    EXPECT_EQ(revocation(listing, "0.9.0", 4), std::nullopt);

    result = read(index(5, plugin(version("1.0.0", 1, revoked))), comment(5));
    ASSERT_TRUE(result);
    EXPECT_EQ(revocation(result->plugins.front(), "1.0.0", 4), (Revoked{"Leaked a token", ""}));

    result = read(index(5, plugin(version("1.0.0", 1), R"(, "revoked": {"reason": "Malware"})")), comment(5));
    ASSERT_TRUE(result);
    EXPECT_EQ(revocation(result->plugins.front(), "1.0.0", 4), (Revoked{"Malware", ""}));
}

TEST(Marketplace, ADownloadMustMatchTheListedSizeAndHash)
{
    const auto result = read(kIndex, comment(5));
    ASSERT_TRUE(result);
    const ListedVersion &listed = result->plugins.front().versions.front();
    EXPECT_FALSE(listedPackageProblem(listed, kPackage));
    EXPECT_TRUE(listedPackageProblem(listed, bytes("a .hikariplugin fil")));
    EXPECT_TRUE(listedPackageProblem(listed, bytes("a .hikariplugin filE")));
}

TEST(Marketplace, APackageMustBeTheListedPluginSignedByTheListedKey)
{
    const auto result = read(kIndex, comment(5));
    ASSERT_TRUE(result);
    const Listing &listing = result->plugins.front();
    const ListedVersion &listed = listing.versions.front();
    EXPECT_FALSE(listedManifestProblem(listing, listed, manifest("com.example.hello", "1.1.0", kAuthor), std::nullopt));
    EXPECT_FALSE(listedManifestProblem(listing, listed, manifest("com.example.hello", "1.1.0", kAuthor), kAuthor.key));
    EXPECT_TRUE(listedManifestProblem(listing, listed, manifest("com.example.other", "1.1.0", kAuthor), std::nullopt));
    EXPECT_TRUE(listedManifestProblem(listing, listed, manifest("com.example.hello", "1.0.0", kAuthor), std::nullopt));
    EXPECT_TRUE(listedManifestProblem(listing, listed, manifest("com.example.hello", "1.1.0", kMarket), std::nullopt));
    Manifest unsigned_ = manifest("com.example.hello", "1.1.0", kAuthor);
    unsigned_.publicKey.reset();
    EXPECT_TRUE(listedManifestProblem(listing, listed, unsigned_, std::nullopt));
    Manifest otherApi = manifest("com.example.hello", "1.1.0", kAuthor);
    otherApi.api = 1;
    EXPECT_TRUE(listedManifestProblem(listing, listed, otherApi, std::nullopt));
    Manifest unrestricted = manifest("com.example.hello", "1.1.0", kAuthor);
    unrestricted.tier = Tier::Unrestricted;
    EXPECT_TRUE(listedManifestProblem(listing, listed, unrestricted, std::nullopt));
    EXPECT_TRUE(listedManifestProblem(listing, listed, manifest("com.example.hello", "1.1.0", kAuthor), kMarket.key));
}

namespace {

std::string textsFile(std::int64_t serial, std::string_view korean)
{
    return R"({"format": 1, "serial": )" + std::to_string(serial) +
           R"(, "generated": "2026-11-02T10:00:00Z", "plugins": {"com.example.hello": {"1.0.0": {"ko": )" + std::string(korean) +
           "}}}}";
}

std::string textsComment(std::int64_t serial)
{
    return "file:index-i18n.json serial:" + std::to_string(serial) + " generated:2026-11-02T10:00:00Z";
}

std::optional<MarketTexts> readTexts(const std::string &json, const std::string &trustedComment, std::int64_t serial,
                                     const Signer &by = kMarket)
{
    const auto data = bytes(json);
    const std::array trusted{kMarket.key};
    return readIndexTexts(data, sign(by, data, trustedComment), trusted, serial);
}

ListedVersion listedHello(std::string_view permissions)
{
    std::string listed = version("1.0.0", 1);
    const std::string none = R"("permissions": {})";
    listed.replace(listed.find(none), none.size(), R"("permissions": )" + std::string(permissions));
    const auto market = read(index(3, plugin(listed)), comment(3));
    EXPECT_TRUE(market.has_value());
    return market ? market->plugins.at(0).versions.at(0) : ListedVersion{};
}

}

TEST(MarketplaceTexts, ReadsTheTextsSignedForTheIndexsSerial)
{
    const std::string korean = R"({"/name": "안녕"})";
    EXPECT_TRUE(readTexts(textsFile(3, korean), textsComment(3), 3));
    EXPECT_FALSE(readTexts(textsFile(3, korean), textsComment(3), 4));
    EXPECT_FALSE(readTexts(textsFile(3, korean), comment(3), 3));
    EXPECT_FALSE(readTexts(textsFile(3, korean), textsComment(3), 3, kAuthor));
    EXPECT_FALSE(readTexts("not json", textsComment(3), 3));
    const std::string big = textsFile(3, R"({"/description": ")" + std::string(kMaxIndexTextsBytes, 'a') + R"("})");
    EXPECT_FALSE(readTexts(big, textsComment(3), 3));
}

TEST(MarketplaceTexts, TheLocaleOverridesTheLanguageOverEnglish)
{
    const auto texts = readTexts(textsFile(3, R"({"/name": "안녕", "/summary": "인사합니다", "/screenshots/0/caption": "기본"})"),
                                 textsComment(3), 3);
    ASSERT_TRUE(texts);
    const ListedVersion english = listedHello("{}");
    const ListedVersion korean = inLanguage(english, "com.example.hello", *texts, "ko_KR");
    EXPECT_EQ(korean.name, "안녕");
    EXPECT_EQ(korean.summary, "인사합니다");
    EXPECT_EQ(korean.screenshots.at(0).caption, "기본");
    EXPECT_EQ(inLanguage(english, "com.example.hello", *texts, "").name, "Hello");
    EXPECT_EQ(inLanguage(english, "com.example.hello", *texts, "pl").name, "Hello");
    EXPECT_EQ(inLanguage(english, "com.example.other", *texts, "ko").name, "Hello");
}

TEST(MarketplaceTexts, OnlyTextPointersApply)
{
    const std::string permissions =
        R"({"network": {"hosts": ["example.com"], "reason": "Talks to example.com"}, "files": [{"id": "in", "title": "Input", "reason": "Reads it"}]})";
    const auto texts = readTexts(textsFile(3, R"({"/permissions/network": "x", "/permissions/network/hosts/0": "evil.com",)"
                                              R"( "/url": "https://evil.com/p.hikariplugin", "/sha256": "00", "/version": "9.9.9",)"
                                              R"( "/permissions/files/0/id": "out", "/screenshots/0/url": "https://evil.com/a.png",)"
                                              R"( "/permissions/network/reason": "번역", "/permissions/files/0/title": "입력",)"
                                              R"( "/permissions/files/5/title": "없음", "/permissions/background": "늘"})"),
                                 textsComment(3), 3);
    ASSERT_TRUE(texts);
    const ListedVersion english = listedHello(permissions);
    const ListedVersion korean = inLanguage(english, "com.example.hello", *texts, "ko");
    EXPECT_EQ(korean.url, english.url);
    EXPECT_EQ(korean.sha256, english.sha256);
    EXPECT_EQ(korean.version, english.version);
    EXPECT_EQ(korean.screenshots.at(0).url, english.screenshots.at(0).url);
    const auto &network = *korean.permissions.find("network");
    EXPECT_EQ(network.find("hosts")->asArray().at(0).asString(), "example.com");
    EXPECT_EQ(network.find("reason")->asString(), "번역");
    const auto &files = korean.permissions.find("files")->asArray();
    EXPECT_EQ(files.size(), 1u);
    EXPECT_EQ(files.at(0).find("id")->asString(), "in");
    EXPECT_EQ(files.at(0).find("title")->asString(), "입력");
    EXPECT_EQ(korean.permissions.find("background"), nullptr);
}

TEST(Marketplace, KeepsTheHighestSerialSeen)
{
    const fs::path dir = fs::temp_directory_path() / ("hikari-marketplace-" + std::to_string(::testing::UnitTest::GetInstance()->random_seed()));
    fs::remove_all(dir);
    const fs::path file = dir / "user/marketplace.json";
    EXPECT_EQ(loadHighestSerial(file), 0);
    ASSERT_TRUE(saveHighestSerial(file, 12));
    EXPECT_EQ(loadHighestSerial(file), 12);
    EXPECT_FALSE(fs::exists(dir / "user/marketplace.json.partial"));
    std::ofstream(file) << "{\"serial\": \"12\"}";
    EXPECT_EQ(loadHighestSerial(file), 0);
    fs::remove_all(dir);
}

TEST(InstallLink, TakesThePluginIdOfAnInstallLink)
{
    EXPECT_EQ(installLinkId("hikarisub://plugin/install?id=alice.karaoke-tools"), "alice.karaoke-tools");
    EXPECT_EQ(installLinkId("HikariSub://plugin/install?id=com.example.hello"), "com.example.hello");
    EXPECT_EQ(installLinkId("hikarisub://plugin/install?id=a1.b2-c3.d4"), "a1.b2-c3.d4");
}

TEST(InstallLink, RefusesOtherActionsAndSchemes)
{
    for (const char *link : {"hikarisub://plugin/uninstall?id=com.example.hello", "hikarisub://plugin/open?id=com.example.hello",
                             "hikarisub://settings/install?id=com.example.hello", "hikarisub:plugin/install?id=com.example.hello",
                             "hikarisub:///plugin/install?id=com.example.hello", "https://plugin/install?id=com.example.hello",
                             "file:///plugin/install?id=com.example.hello", "hikarisub://Plugin/Install?id=com.example.hello",
                             "hikarisub://plugin/install/?id=com.example.hello", "hikarisub://plugin/install?ID=com.example.hello",
                             "hikarisub://", "hikarisub", ""})
        EXPECT_FALSE(installLinkId(link)) << link;
}

TEST(InstallLink, RefusesIdsOutsideTheManifestPattern)
{
    for (const char *link : {"hikarisub://plugin/install?id=", "hikarisub://plugin/install?id=hello",
                             "hikarisub://plugin/install?id=Com.Example.Hello", "hikarisub://plugin/install?id=com..hello",
                             "hikarisub://plugin/install?id=.com.hello", "hikarisub://plugin/install?id=com.hello.",
                             "hikarisub://plugin/install?id=com.-hello", "hikarisub://plugin/install?id=com.hello-",
                             "hikarisub://plugin/install?id=com.he_llo", "hikarisub://plugin/install?id=com.hello/x",
                             "hikarisub://plugin/install?id=com.h\xC3\xA9llo"})
        EXPECT_FALSE(installLinkId(link)) << link;
}

TEST(InstallLink, RefusesExtraOrEncodedParts)
{
    for (const char *link : {"hikarisub://plugin/install?id=com.example.hello&id=evil.plugin",
                             "hikarisub://plugin/install?id=com.example.hello&url=https://evil.test/p.hikariplugin",
                             "hikarisub://plugin/install?id=com.example.hello#x", "hikarisub://plugin/install?id=com.example.hello/",
                             "hikarisub://plugin/install?id=com%2Eexample.hello", "hikarisub://plugin/install?id=com.example.hello%00",
                             "hikarisub://plugin%2Finstall?id=com.example.hello", "hikarisub://user@plugin/install?id=com.example.hello",
                             "hikarisub://plugin:80/install?id=com.example.hello", " hikarisub://plugin/install?id=com.example.hello",
                             "hikarisub://plugin/install?id=com.example.hello ", "hikarisub://plugin/install?id=com.example.hello\n",
                             "hikarisub://plugin/install?=com.example.hello", "hikarisub://plugin/install?id=com.example.hello?"})
        EXPECT_FALSE(installLinkId(link)) << link;
    EXPECT_FALSE(installLinkId(std::string_view("hikarisub://plugin/install?id=com.example.hello\0x", 50)));
}

TEST(InstallLink, RefusesOversizedLinks)
{
    const std::string longest = "a." + std::string(98, 'b');
    EXPECT_EQ(installLinkId("hikarisub://plugin/install?id=" + longest), longest);
    EXPECT_FALSE(installLinkId("hikarisub://plugin/install?id=" + longest + "c"));
    EXPECT_FALSE(installLinkId("hikarisub://plugin/install?id=a." + std::string(100000, 'b')));
}

