#include "hikari/app/update_checker.h"
#include "hikari/application/update_signature.h"
#include "desktop_guard.h"
#include "minisign_signer.h"

#include <QCryptographicHash>
#include <QDateTime>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

using hikari::app::PackageInfo;
using hikari::app::UpdateChecker;
using hikari::app::UpdateEnvironment;
using hikari::app::UpdateFeed;
using hikari::application::PackageKind;
using hikari::test::MinisignSigner;

namespace {

QString sha256(const QByteArray &bytes)
{
    return QString::fromLatin1(QCryptographicHash::hash(bytes, QCryptographicHash::Sha256).toHex());
}

void write(const QString &path, const QByteArray &bytes)
{
    QDir().mkpath(QFileInfo(path).absolutePath());
    QFile f(path);
    QVERIFY(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
    f.write(bytes);
}

}

#ifdef Q_OS_WIN
#define linuxKindsOnly() QSKIP("Linux package kinds; Windows' choice is tested by UpdateOffer.ByPackageKind")
#else
#define linuxKindsOnly() (void)0
#endif

class UpdateCheckerTest : public QObject {
    Q_OBJECT
    QTemporaryDir dir;
    MinisignSigner signer, stranger;

    UpdateFeed feed(const QByteArray &json, const QString &name = QStringLiteral("feed"))
    {
        const QString base = dir.filePath(name);
        write(base + QStringLiteral("/releases.json"), json);
        return UpdateFeed::local(QUrl::fromLocalFile(base + QLatin1Char('/')), {signer.publicKey()});
    }
    static const QByteArray kFeed;

    struct Published {
        QJsonObject release;
        QByteArray deb, appImage;
    };
    enum class Signed { Yes, No, ForAnotherRelease, ByAnotherKey };
    Published publish(const QString &feedDir, const QString &version, const QJsonValue &offerTo = QJsonArray{QStringLiteral("qt")},
                      bool withManifest = true, const QString &minGlibc = QStringLiteral("2.34"), Signed signedHow = Signed::Yes)
    {
        Published p;
        p.deb = "deb package " + version.toUtf8();
        p.appImage = "appimage " + version.toUtf8();
        const QString deb = QStringLiteral("hikarisub-%1-linux-amd64.deb").arg(version);
        const QString appImage = QStringLiteral("HikariSub-%1-linux-x86_64.AppImage").arg(version);
        const QString root = dir.filePath(feedDir) + QStringLiteral("/download/v") + version + QLatin1Char('/');
        write(root + deb, p.deb);
        write(root + appImage, p.appImage);
        QJsonArray assets{QJsonObject{{"name", deb}, {"size", qint64(p.deb.size())}, {"digest", "sha256:" + sha256(p.deb)}},
                          QJsonObject{{"name", appImage}, {"size", qint64(p.appImage.size())}, {"digest", "sha256:" + sha256(p.appImage)}}};
        if (withManifest) {
            const QJsonObject manifest{
                {"schema", 1},
                {"product", "HikariSub"},
                {"version", version},
                {"codebase", "qt"},
                {"offer_to", offerTo},
                {"packages",
                 QJsonObject{{"deb", QJsonObject{{"name", deb}, {"size", qint64(p.deb.size())}, {"sha256", sha256(p.deb)}, {"min_glibc", minGlibc}}},
                             {"appimage", QJsonObject{{"name", appImage}, {"size", qint64(p.appImage.size())}, {"sha256", sha256(p.appImage)}}}}}};
            const QByteArray bytes = QJsonDocument(manifest).toJson();
            write(root + QStringLiteral("hikarisub-update.json"), bytes);
            assets.append(QJsonObject{{"name", "hikarisub-update.json"}, {"size", qint64(bytes.size())}, {"digest", ""}});
            if (signedHow != Signed::No) {
                const std::string tag = signedHow == Signed::ForAnotherRelease ? "v9.9.9" : "v" + version.toStdString();
                const MinisignSigner &by = signedHow == Signed::ByAnotherKey ? stranger : signer;
                const QByteArray signature = QByteArray::fromStdString(by.sign(
                    bytes.toStdString(), hikari::application::releaseTrustedComment(tag, "hikarisub-update.json")));
                write(root + QStringLiteral("hikarisub-update.json.minisig"), signature);
                assets.append(QJsonObject{{"name", "hikarisub-update.json.minisig"}, {"size", qint64(signature.size())}, {"digest", ""}});
            }
        }
        p.release = QJsonObject{{"tag_name", "v" + version}, {"name", "HikariSub " + version}, {"draft", false},
                                {"prerelease", version.contains(QLatin1Char('-'))}, {"body", "Notes " + version},
                                {"html_url", "https://example.invalid/not-used"}, {"assets", assets}};
        return p;
    }

    UpdateEnvironment environment(PackageKind kind, const QString &cache)
    {
        UpdateEnvironment env;
        env.package = PackageInfo{kind, {}};
        env.cacheDir = cache;
        env.glibcVersion = QStringLiteral("2.39");
        env.pkexec = QStringLiteral("/bin/false");
        return env;
    }

    static QVariantMap checkedOffer(UpdateChecker &checker)
    {
        QSignalSpy spy(&checker, &UpdateChecker::finished);
        checker.checkNow();
        if (!spy.wait(5000))
            return {};
        return spy.at(0).at(1).toMap();
    }

private slots:
    void reportsANewerStableReleaseOrAPrerelease()
    {
        const UpdateFeed f = feed(kFeed);
        UpdateChecker checker({}, f, QStringLiteral("0.1.0"));
        QSignalSpy spy(&checker, &UpdateChecker::finished);
        checker.checkNow();
        QVERIFY(spy.wait(5000));
        QCOMPARE(spy.at(0).at(0).toString(), QStringLiteral("available"));
        const auto release = spy.at(0).at(1).toMap();
        QCOMPARE(release.value(QStringLiteral("tag")).toString(), QStringLiteral("v0.1.2"));
        QCOMPARE(release.value(QStringLiteral("name")).toString(), QStringLiteral("v0.1.2"));
        QCOMPARE(release.value(QStringLiteral("notes")).toString(), QStringLiteral("Fixes"));
        QCOMPARE(release.value(QStringLiteral("url")).toString(), f.pageBase + QStringLiteral("v0.1.2"));
        QCOMPARE(release.value(QStringLiteral("offer")).toString(), QStringLiteral("notify"));
        checker.setStableOnly(false);
        checker.checkNow();
        QVERIFY(spy.wait(5000));
        QCOMPARE(spy.at(1).at(1).toMap().value(QStringLiteral("tag")).toString(), QStringLiteral("v0.2.0-rc.1"));
        QVERIFY(spy.at(1).at(1).toMap().value(QStringLiteral("prerelease")).toBool());
        QCOMPARE(checker.versionLabel(), QStringLiteral("0.1.0 (portable)"));
        QVERIFY(!checker.installsUpdates());
    }

    void upToDateAndFailuresOnlyWhenAsked()
    {
        UpdateChecker current({}, feed(kFeed), QStringLiteral("0.1.2"));
        QSignalSpy spy(&current, &UpdateChecker::finished);
        current.checkNow();
        QVERIFY(spy.wait(5000));
        QCOMPARE(spy.at(0).at(0).toString(), QStringLiteral("current"));
        UpdateChecker offline({}, UpdateFeed::local(QUrl::fromLocalFile(dir.filePath(QStringLiteral("missing/")))),
                              QStringLiteral("0.1.0"));
        QSignalSpy failed(&offline, &UpdateChecker::finished);
        offline.checkNow();
        QVERIFY(failed.wait(5000));
        QCOMPARE(failed.at(0).at(0).toString(), QStringLiteral("failed"));
        UpdateChecker garbage({}, feed("{\"message\": \"rate limited\"}", QStringLiteral("garbage")), QStringLiteral("0.1.0"));
        QSignalSpy none(&garbage, &UpdateChecker::finished);
        QSignalSpy listed(&garbage, &UpdateChecker::releasesRead);
        garbage.checkNow();
        QVERIFY(none.wait(5000));
        QCOMPARE(none.at(0).at(0).toString(), QStringLiteral("current"));
        QCOMPARE(listed.count(), 1);
        QCOMPARE(listed.at(0).at(0).toBool(), false);
        UpdateChecker malformed({}, feed("[null, {\"tag_name\": 7}]", QStringLiteral("malformed")),
                                QStringLiteral("0.1.0"));
        QSignalSpy malformedDone(&malformed, &UpdateChecker::finished);
        QSignalSpy malformedListed(&malformed, &UpdateChecker::releasesRead);
        malformed.checkNow();
        QVERIFY(malformedDone.wait(5000));
        QCOMPARE(malformedDone.at(0).at(0).toString(), QStringLiteral("current"));
        QCOMPARE(malformedListed.count(), 1);
        QCOMPARE(malformedListed.at(0).at(0).toBool(), false);
        UpdateChecker untagged({}, feed("[{\"tag_name\": \"\"}]", QStringLiteral("untagged")), QStringLiteral("0.1.0"));
        QSignalSpy untaggedListed(&untagged, &UpdateChecker::releasesRead);
        untagged.checkNow();
        QVERIFY(untaggedListed.wait(5000));
        QCOMPARE(untaggedListed.at(0).at(0).toBool(), false);
    }

    void automaticCheckFollowsTheOptionAndTheSchedule()
    {
        const QString ini = dir.filePath(QStringLiteral("settings.toml"));
        const UpdateFeed missing = UpdateFeed::local(QUrl::fromLocalFile(dir.filePath(QStringLiteral("missing/"))));
        UpdateChecker checker(ini, missing, QStringLiteral("0.1.0"));
        QVERIFY(!checker.autoCheck());
        QVERIFY(checker.stableOnly());
        QVERIFY(checker.autoInstall());
        QVERIFY(!checker.checkOnStartup());
        checker.setAutoCheck(true);
        QSignalSpy spy(&checker, &UpdateChecker::finished);
        const qint64 before = QDateTime::currentSecsSinceEpoch();
        QVERIFY(checker.checkOnStartup());
        QTRY_VERIFY(!checker.checking());
        QCOMPARE(spy.count(), 0);
        QVERIFY(checker.nextCheck() >= before + 24 * 60 * 60);
        QVERIFY(!checker.checkOnStartup());
        checker.remindInAWeek();
        QVERIFY(checker.nextCheck() >= before + 7 * 24 * 60 * 60);
        checker.setAutoInstall(false);
        UpdateChecker again(ini, {}, QStringLiteral("0.1.0"));
        QVERIFY(again.autoCheck());
        QVERIFY(!again.autoInstall());
        QCOMPARE(again.nextCheck(), checker.nextCheck());
        UpdateChecker due(ini, feed(kFeed), QStringLiteral("0.1.0"));
        due.setNextCheck(0);
        QSignalSpy found(&due, &UpdateChecker::finished);
        QVERIFY(due.checkOnStartup());
        QVERIFY(found.wait(5000));
        QCOMPARE(found.at(0).at(0).toString(), QStringLiteral("available"));
        QCOMPARE(found.at(0).at(2).toBool(), false);
        const QString version = found.at(0).at(1).toMap().value(QStringLiteral("version")).toString();
        QVERIFY(!version.isEmpty());
        due.skipVersion(version);
        const QString skipCache = dir.filePath(QStringLiteral("cache-skip"));
        UpdateChecker skipping(ini, feed(kFeed), QStringLiteral("0.1.0"), environment(PackageKind::Deb, skipCache));
        QCOMPARE(skipping.skippedVersion(), version);
        skipping.setNextCheck(0);
        QSignalSpy quiet(&skipping, &UpdateChecker::finished);
        const qint64 skippedAt = QDateTime::currentSecsSinceEpoch();
        QVERIFY(skipping.checkOnStartup());
        QTRY_VERIFY(!skipping.checking());
        QCOMPARE(quiet.count(), 0);
        QVERIFY(skipping.nextCheck() >= skippedAt + 24 * 60 * 60);
        QCOMPARE(skipping.installer().state(), QStringLiteral("idle"));
        QCOMPARE(checkedOffer(skipping).value(QStringLiteral("version")).toString(), version);
        skipping.skipVersion(QString());
        UpdateChecker offered(ini, feed(kFeed), QStringLiteral("0.1.0"));
        QVERIFY(offered.skippedVersion().isEmpty());
        offered.setNextCheck(0);
        QSignalSpy shown(&offered, &UpdateChecker::finished);
        QVERIFY(offered.checkOnStartup());
        QVERIFY(shown.wait(5000));
        QCOMPARE(shown.at(0).at(1).toMap().value(QStringLiteral("version")).toString(), version);
    }

    void manifestsChooseTheReleaseAndItsPackage()
    {
        linuxKindsOnly();
        const QString name = QStringLiteral("manifests");
        const auto legacyOnly = publish(name, QStringLiteral("0.4.0"), QJsonArray{QStringLiteral("legacy")});
        const auto broken = publish(name, QStringLiteral("0.3.0"));
        write(dir.filePath(name) + QStringLiteral("/download/v0.3.0/hikarisub-update.json"), "{\"schema\": 1, \"version\": ");
        const auto wanted = publish(name, QStringLiteral("0.2.0"));
        const auto older = publish(name, QStringLiteral("0.1.5"));
        const UpdateFeed f = feed(QJsonDocument(QJsonArray{older.release, legacyOnly.release, wanted.release, broken.release}).toJson(), name);
        const QString cache = dir.filePath(QStringLiteral("cache-manifests"));
        UpdateChecker checker({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Deb, cache));
        const auto offer = checkedOffer(checker);
        QCOMPARE(offer.value(QStringLiteral("tag")).toString(), QStringLiteral("v0.2.0"));
        QCOMPARE(offer.value(QStringLiteral("offer")).toString(), QStringLiteral("install"));
        QCOMPARE(checker.versionLabel(), QStringLiteral("0.1.0 (deb)"));
        QVERIFY(checker.installsUpdates());
        auto &installer = checker.installer();
        QSignalSpy ready(&installer, &hikari::app::UpdateInstaller::ready);
        checker.downloadOffer();
        QVERIFY(ready.wait(5000));
        QCOMPARE(installer.state(), QStringLiteral("ready"));
        QCOMPARE(installer.readyVersion(), QStringLiteral("0.2.0"));
        const QString file = cache + QStringLiteral("/deb/0.2.0/hikarisub-0.2.0-linux-amd64.deb");
        QCOMPARE(installer.readyFile(), file);
        QFile downloaded(file);
        QVERIFY(downloaded.open(QIODevice::ReadOnly));
        QCOMPARE(downloaded.readAll(), wanted.deb);
        QVERIFY(QFileInfo::exists(cache + QStringLiteral("/pending-deb.json")));
    }

    void releasesWithoutManifestAreOnlyNamed()
    {
        linuxKindsOnly();
        const QString name = QStringLiteral("fallback");
        const auto plain = publish(name, QStringLiteral("0.2.0"), {}, false);
        const UpdateFeed f = feed(QJsonDocument(QJsonArray{plain.release}).toJson(), name);
        const QString cache = dir.filePath(QStringLiteral("cache-fallback"));
        UpdateChecker checker({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Deb, cache));
        const auto offer = checkedOffer(checker);
        QCOMPARE(offer.value(QStringLiteral("tag")).toString(), QStringLiteral("v0.2.0"));
        QCOMPARE(offer.value(QStringLiteral("offer")).toString(), QStringLiteral("notify"));
        QCOMPARE(offer.value(QStringLiteral("url")).toString(), f.pageBase + QStringLiteral("v0.2.0"));
        checker.downloadOffer();
        QCOMPARE(checker.installer().state(), QStringLiteral("idle"));
        QVERIFY(!QFileInfo::exists(cache + QStringLiteral("/deb")));
    }

    void releasesWithABadOrMissingSignatureAreSkipped()
    {
        linuxKindsOnly();
        const QString name = QStringLiteral("signatures");
        const auto replayed = publish(name, QStringLiteral("0.5.0"), QJsonArray{QStringLiteral("qt")}, true,
                                      QStringLiteral("2.34"), Signed::ForAnotherRelease);
        const auto stranger = publish(name, QStringLiteral("0.4.0"), QJsonArray{QStringLiteral("qt")}, true,
                                      QStringLiteral("2.34"), Signed::ByAnotherKey);
        const auto unsignedRelease = publish(name, QStringLiteral("0.3.0"), QJsonArray{QStringLiteral("qt")}, true,
                                             QStringLiteral("2.34"), Signed::No);
        const auto tampered = publish(name, QStringLiteral("0.2.5"));
        write(dir.filePath(name) + QStringLiteral("/download/v0.2.5/hikarisub-update.json"),
              QJsonDocument(QJsonObject{{"schema", 1}, {"version", "0.2.5"}, {"codebase", "qt"},
                                        {"offer_to", QJsonArray{QStringLiteral("qt")}}, {"packages", QJsonObject{}}})
                  .toJson());
        const auto good = publish(name, QStringLiteral("0.2.0"));
        const UpdateFeed f = feed(QJsonDocument(QJsonArray{replayed.release, stranger.release, unsignedRelease.release,
                                                           tampered.release, good.release})
                                      .toJson(),
                                  name);
        UpdateChecker checker({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Deb, dir.filePath(QStringLiteral("cache-signatures"))));
        const auto offer = checkedOffer(checker);
        QCOMPARE(offer.value(QStringLiteral("tag")).toString(), QStringLiteral("v0.2.0"));
        QCOMPARE(offer.value(QStringLiteral("offer")).toString(), QStringLiteral("install"));
        UpdateChecker untrusting({}, UpdateFeed::local(f.releases.adjusted(QUrl::RemoveFilename), {}), QStringLiteral("0.1.0"),
                                 environment(PackageKind::Deb, dir.filePath(QStringLiteral("cache-untrusting"))));
        QSignalSpy none(&untrusting, &UpdateChecker::finished);
        untrusting.checkNow();
        QVERIFY(none.wait(5000));
        QCOMPARE(none.at(0).at(0).toString(), QStringLiteral("current"));
    }

    void theOfferFollowsThePackageKind()
    {
        linuxKindsOnly();
        const QString name = QStringLiteral("kinds");
        const auto r = publish(name, QStringLiteral("0.2.0"), QJsonArray{QStringLiteral("qt")}, true, QStringLiteral("2.40"));
        const UpdateFeed f = feed(QJsonDocument(QJsonArray{r.release}).toJson(), name);
        UpdateChecker deb({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Deb, dir.filePath(QStringLiteral("cache-kinds"))));
        const auto requirement = checkedOffer(deb);
        QCOMPARE(requirement.value(QStringLiteral("offer")).toString(), QStringLiteral("requirement"));
        QCOMPARE(requirement.value(QStringLiteral("requirement")).toString(), QStringLiteral("2.40"));
        QVERIFY(!requirement.value(QStringLiteral("requirementIsOs")).toBool());
        UpdateChecker rpm({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Rpm, dir.filePath(QStringLiteral("cache-kinds"))));
        QCOMPARE(checkedOffer(rpm).value(QStringLiteral("offer")).toString(), QStringLiteral("notify"));
        const QString aurCache = dir.filePath(QStringLiteral("cache-aur"));
        UpdateChecker aur({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Arch, aurCache));
        QVERIFY(!aur.installsUpdates());
        QCOMPARE(aur.versionLabel(), QStringLiteral("0.1.0 (AUR)"));
        QCOMPARE(checkedOffer(aur).value(QStringLiteral("offer")).toString(), QStringLiteral("aur"));
        aur.setAutoCheck(true);
        aur.setNextCheck(0);
        QSignalSpy automatic(&aur, &UpdateChecker::finished);
        QVERIFY(aur.checkOnStartup());
        QVERIFY(automatic.wait(5000));
        QCOMPARE(automatic.at(0).at(1).toMap().value(QStringLiteral("offer")).toString(), QStringLiteral("aur"));
        QCOMPARE(aur.installer().state(), QStringLiteral("idle"));
        QVERIFY(!QFileInfo::exists(aurCache));
    }

    void automaticCheckDownloadsWhenInstallingIsOn()
    {
        linuxKindsOnly();
        const QString name = QStringLiteral("automatic");
        const auto r = publish(name, QStringLiteral("0.2.0"));
        const UpdateFeed f = feed(QJsonDocument(QJsonArray{r.release}).toJson(), name);
        const QString cache = dir.filePath(QStringLiteral("cache-automatic"));
        UpdateChecker checker({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Deb, cache));
        checker.setAutoCheck(true);
        checker.setNextCheck(0);
        QSignalSpy told(&checker, &UpdateChecker::finished);
        QSignalSpy ready(&checker.installer(), &hikari::app::UpdateInstaller::ready);
        QVERIFY(checker.checkOnStartup());
        QVERIFY(ready.wait(5000));
        QCOMPARE(told.count(), 0);
        QCOMPARE(checker.installer().state(), QStringLiteral("ready"));

        UpdateChecker off({}, f, QStringLiteral("0.1.0"), environment(PackageKind::Deb, dir.filePath(QStringLiteral("cache-off"))));
        off.setAutoInstall(false);
        off.setAutoCheck(true);
        off.setNextCheck(0);
        QSignalSpy offTold(&off, &UpdateChecker::finished);
        QVERIFY(off.checkOnStartup());
        QVERIFY(offTold.wait(5000));
        QCOMPARE(offTold.at(0).at(1).toMap().value(QStringLiteral("offer")).toString(), QStringLiteral("install"));
        QCOMPARE(off.installer().state(), QStringLiteral("idle"));
    }

    void releasePagesAreOnlyTheFeedsOwn()
    {
        const UpdateFeed github = UpdateFeed::github();
        QCOMPARE(github.releases.toString(), QStringLiteral("https://api.github.com/repos/altqx/hikari/releases?per_page=50"));
        QVERIFY(github.paginate);
        UpdateChecker checker({}, github, QStringLiteral("0.1.0"));
        QCOMPARE(checker.releasePageOf(QStringLiteral("0.2.0")), QStringLiteral("https://github.com/altqx/hikari/releases/tag/v0.2.0"));
        QCOMPARE(checker.releasePageOf(QStringLiteral("../x")), QString());
        hikari::test::desktop::clear();
        checker.openReleasePage(QStringLiteral("https://example.invalid/altqx/hikari/releases/tag/v0.2.0"));
        checker.openReleasePage(QString());
        QVERIFY(hikari::test::desktop::opened().isEmpty());
        checker.openReleasePage(checker.releasePageOf(QStringLiteral("0.2.0")));
        QCOMPARE(hikari::test::desktop::opened(),
                 QList<QUrl>{QUrl(QStringLiteral("https://github.com/altqx/hikari/releases/tag/v0.2.0"))});
    }

    void aChangeFromAnyWriterIsFollowedAndKept()
    {
        hikari::ui::SettingsStore store(dir.filePath(QStringLiteral("followed.toml")));
        UpdateChecker checker(store, {}, QStringLiteral("0.1.0"));
        checker.setAutoCheck(true);
        QSignalSpy options(&checker, &UpdateChecker::optionsChanged);
        store.reset(QStringLiteral("updater.autoCheck"));
        QVERIFY(!checker.autoCheck());
        store.setValue(QStringLiteral("updater.skippedVersion"), QStringLiteral("0.2.0"));
        QCOMPARE(checker.skippedVersion(), QStringLiteral("0.2.0"));
        QCOMPARE(options.count(), 2);
        checker.remindInAWeek();
        QCOMPARE(options.count(), 2);
        QVERIFY(!store.boolean("updater.autoCheck"));
        QVERIFY(!store.isSet(QStringLiteral("updater.autoCheck")));
        QCOMPARE(store.text("updater.skippedVersion"), QStringLiteral("0.2.0"));
    }
};

const QByteArray UpdateCheckerTest::kFeed = R"([
  {"tag_name": "v0.3.0", "name": "Draft", "draft": true, "prerelease": false, "html_url": "d", "body": ""},
  {"tag_name": "v0.1.1", "name": "Old", "draft": false, "prerelease": false, "html_url": "o", "body": ""},
  {"tag_name": "v0.2.0-rc.1", "name": "RC", "draft": false, "prerelease": false, "html_url": "rc", "body": ""},
  {"tag_name": "v0.1.5", "name": "Flagged", "draft": false, "prerelease": true, "html_url": "f", "body": ""},
  {"tag_name": "v0.1.2", "name": null, "draft": false, "prerelease": false,
   "html_url": "https://example.invalid/r/0.1.2", "body": "Fixes"}
])";

QTEST_GUILESS_MAIN(UpdateCheckerTest)
#include "update_checker_tests.moc"
