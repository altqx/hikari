#include "colour_picker_controller.h"
#include "grid_filter_controller.h"
#include "settings_files.h"
#include "settings_store.h"
#include "shift_times_controller.h"
#include "tag_buttons_controller.h"

#include "hikari/application/hotkeys.h"
#include "hikari/application/owned_file.h"
#include "toml_file.h"

#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLockFile>
#include <QSaveFile>
#include <QSettings>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

#include <semaphore>
#include <thread>
#include <vector>

#ifdef Q_OS_WIN
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <RestartManager.h>
#endif

using namespace hikari;
using hikari::ui::SettingsFiles;
using hikari::ui::SettingsStore;

namespace {

application::SettingValue sampleFor(const application::SettingDefinition &setting)
{
    using application::SettingType;
    switch (setting.type) {
    case SettingType::Bool:
        return !std::get<bool>(setting.defaultValue);
    case SettingType::Int:
        return std::get<std::int64_t>(setting.defaultValue) + 1234567890123;
    case SettingType::String:
        return std::get<std::string>(setting.defaultValue) + reinterpret_cast<const char *>(u8"ż, \"x\"\n\t{y}");
    case SettingType::StringList:
        return std::vector<std::string>{"a, b", "", reinterpret_cast<const char *>(u8"ąć"), "x\ty"};
    }
    return false;
}

bool shortcutSetting(std::string_view id)
{
    return id == application::kHotkeysSetting || id == application::kAudioHotkeysSetting ||
           id == application::kAutomationHotkeysSetting;
}

QByteArray readAll(const QString &path)
{
    QFile file(path);
    return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
}

void writeAll(const QString &path, const QByteArray &bytes)
{
    QFile file(path);
    QVERIFY(file.open(QIODevice::WriteOnly | QIODevice::Truncate));
    file.write(bytes);
}

#ifdef Q_OS_WIN
struct Holders {
    QStringList names;
    bool thisProcess = false;
};

Holders holdersOf(const QString &path)
{
    Holders out;
    DWORD session = 0;
    WCHAR key[CCH_RM_SESSION_KEY + 1] = {};
    if (RmStartSession(&session, 0, key) != ERROR_SUCCESS)
        return out;
    const std::wstring native = QDir::toNativeSeparators(path).toStdWString();
    LPCWSTR files[] = {native.c_str()};
    if (RmRegisterResources(session, 1, files, 0, nullptr, 0, nullptr) == ERROR_SUCCESS) {
        std::vector<RM_PROCESS_INFO> processes;
        UINT needed = 0;
        UINT count = 0;
        DWORD reasons = 0;
        DWORD result = ERROR_MORE_DATA;
        while (result == ERROR_MORE_DATA) {
            processes.resize(needed);
            count = needed;
            result = RmGetList(session, &needed, &count, processes.data(), &reasons);
        }
        if (result == ERROR_SUCCESS)
            for (UINT i = 0; i < count; ++i) {
                const DWORD id = processes[i].Process.dwProcessId;
                out.thisProcess = out.thisProcess || id == GetCurrentProcessId();
                out.names << QStringLiteral("%1 (%2)").arg(QString::fromWCharArray(processes[i].strAppName)).arg(id);
            }
    }
    RmEndSession(session);
    return out;
}

QString heldBy(const Holders &holders)
{
    return holders.names.isEmpty() ? QStringLiteral("no holder left by the time it was asked")
                                   : QStringLiteral("held by ") + holders.names.join(QStringLiteral(", "));
}
#endif

// Windows refuses to replace a file that any process has open; editors try again, so this does too,
// unless the holder is the test itself.
QString saveAsAnotherProgram(const QString &path, const QByteArray &bytes)
{
    QElapsedTimer waited;
    waited.start();
    for (;;) {
        QSaveFile file(path);
        if (file.open(QIODevice::WriteOnly) && file.write(bytes) == bytes.size() && file.commit())
            return {};
        const QString error = file.errorString();
#ifdef Q_OS_WIN
        const Holders holders = holdersOf(path);
        if (holders.thisProcess || waited.elapsed() > 2000)
            return error + QStringLiteral("; ") + heldBy(holders);
        qWarning("another program's save was refused (%s); %s", qPrintable(error), qPrintable(heldBy(holders)));
        Sleep(50);
#else
        return error;
#endif
    }
}

toml::table tomlOf(const QString &path)
{
    auto parsed = ui::parseTomlFile(readAll(path).toStdString(), 1);
    if (auto *table = std::get_if<toml::table>(&parsed))
        return *table;
    return {};
}

QJsonObject jsonOf(const QString &path)
{
    return QJsonDocument::fromJson(readAll(path)).object();
}

QStringList qLines(const std::vector<std::string> &lines)
{
    QStringList out;
    for (const auto &l : lines)
        out << QString::fromStdString(l);
    return out;
}

QVariant iniVariant(const application::SettingValue &value)
{
    return SettingsStore::toVariant(value);
}

QString iniKey(const application::SettingDefinition &s)
{
    return QString::fromUtf8(application::scopeName(s.scope).data()) + QLatin1Char('/') +
           QString::fromUtf8(s.id.data(), qsizetype(s.id.size()));
}

application::HotkeyMap changedHotkeys()
{
    using namespace application;
    HotkeyMap map = defaultHotkeys();
    map[HotkeyId{hotkeyIdOf("GLOBAL_SAVE_SUBS"), GlobalHotkey}].accel = "Ctrl-Shift-W";
    map[HotkeyId{hotkeyIdOf("GLOBAL_SAVE_SUBS"), GridHotkey}] = Hotkey{"", "F7"};
    map[HotkeyId{hotkeyIdOf("GLOBAL_UNDO"), GlobalHotkey}].accel.clear();
    map[HotkeyId{hotkeyIdOf("AUDIO_COMMIT"), AudioHotkey}].accel = "Num Enter";
    return map;
}

}

class SettingsStoreTests : public QObject {
    Q_OBJECT

private slots:
    void everySettingRoundTripsThroughTheFiles()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            SettingsStore store(file);
            for (const auto &s : application::settingDefinitions())
                if (s.disposition != application::SettingDisposition::Excluded && !shortcutSetting(s.id))
                    QVERIFY2(store.settings().set(s.id, sampleFor(s)), s.id.data());
        }
        SettingsStore again(file);
        for (const auto &s : application::settingDefinitions()) {
            if (s.disposition == application::SettingDisposition::Excluded || shortcutSetting(s.id)) {
                QVERIFY(!again.settings().isSet(s.id));
                continue;
            }
            QVERIFY2(again.settings().isSet(s.id), s.id.data());
            QVERIFY2(again.settings().value(s.id) == sampleFor(s), s.id.data());
        }
        const toml::table settings = tomlOf(file);
        QCOMPARE(settings["grid"]["hideColumns"].value_or(std::int64_t{0}),
                 std::get<std::int64_t>(sampleFor(*application::findSetting("grid.hideColumns"))));
        QVERIFY(settings["appearance"]["colours"].is_array());
        QVERIFY(settings["appearance"]["darkTheme"].is_string());
        QVERIFY(settings["toolbar"]["actions"].is_array());
        QVERIFY(settings["editor"]["tagButton"].is_array());
        QVERIFY(!settings["program"]["theme"]);
        QVERIFY(!settings["workspace"]["windowSize"]);
        QVERIFY(settings["workspace"]["shiftTimesOn"].is_boolean());
        QVERIFY(!settings["recent"]);
        QVERIFY(readAll(file).startsWith("version = 1\n"));
        const QJsonObject state = jsonOf(dir.filePath(QStringLiteral("state.json")));
        QCOMPARE(state.value(QLatin1String("version")).toInt(), 1);
        QVERIFY(state.value(QLatin1String("workspace")).toObject().contains(QLatin1String("windowSize")));
        QVERIFY(state.value(QLatin1String("recent")).toObject().value(QLatin1String("subtitles")).isArray());
        QVERIFY(state.value(QLatin1String("privacy")).toObject().contains(QLatin1String("usageDataId")));
        QVERIFY(!QFileInfo::exists(dir.filePath(QStringLiteral("hikari.ini"))));
    }

    void onlyValuesThatDifferFromTheDefaultAreWritten()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            SettingsStore store(file);
            store.set("audio.cacheFilesLimit", 20);
            store.set("audio.volume", 50);
            store.set("recent.subtitles", QStringList{QStringLiteral("/a.ass")});
            store.set("workspace.settingsPage", QStringLiteral("general"));
        }
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[audio]\ncacheFilesLimit = 20\n"));
        QCOMPARE(jsonOf(dir.filePath(QStringLiteral("state.json"))).keys(),
                 (QStringList{QStringLiteral("recent"), QStringLiteral("version")}));
        {
            SettingsStore store(file);
            QVERIFY(!store.contains("audio.volume"));
            QCOMPARE(store.integer("audio.cacheFilesLimit"), 20);
            store.set("audio.cacheFilesLimit", 10);
            store.reset("recent.subtitles");
        }
        QCOMPARE(readAll(file), QByteArray("version = 1\n"));
        QCOMPARE(readAll(dir.filePath(QStringLiteral("state.json"))), QByteArray("{\n    \"version\": 1\n}\n"));
    }

    void withoutAFileValuesStayInMemory()
    {
        SettingsStore store;
        QSignalSpy changed(&store, &SettingsStore::changed);
        QVERIFY(!store.boolean("subtitles.saveWithVideoName"));
        QVERIFY(store.setValue(QStringLiteral("subtitles.saveWithVideoName"), true));
        QVERIFY(store.boolean("subtitles.saveWithVideoName"));
        store.set("subtitles.saveWithVideoName", true);
        QCOMPARE(changed.count(), 1);
        QCOMPARE(changed.at(0).at(0).toString(), QStringLiteral("subtitles.saveWithVideoName"));
        store.resetAll();
        QVERIFY(!store.boolean("subtitles.saveWithVideoName"));
        QCOMPARE(changed.count(), 2);
        QVERIFY(!store.setValue(QStringLiteral("program.theme"), QStringLiteral("LightSentro")));
    }

    void storesOnOneFolderShareTheFiles()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore a(file);
        SettingsStore b(file);
        a.set("audio.volume", 70);
        QCOMPARE(b.integer("audio.volume"), 70);
        QVERIFY(!QFileInfo::exists(file));
        QCoreApplication::processEvents();
        QVERIFY(QFileInfo::exists(file));
    }

    void hotkeysStoreOnlyTheirChanges()
    {
        using namespace application;
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        const HotkeyMap map = changedHotkeys();
        const auto main = hotkeyLines(map, false);
        const auto audio = hotkeyLines(map, true);
        const QStringList macros{QStringLiteral("Script Karaoke Templater-Apply\tCtrl+Alt+K\tApply\tabc123"),
                                 QStringLiteral("Script b.lua-0\tF9\tB macro\t")};
        {
            SettingsStore store(file);
            store.set(kHotkeysSetting.data(), qLines(main));
            store.set(kAudioHotkeysSetting.data(), qLines(audio));
            store.set(kAutomationHotkeysSetting.data(), macros);
        }
        const QByteArray text = readAll(dir.filePath(QStringLiteral("hotkeys.toml")));
        QCOMPARE(text, QByteArray("version = 1\n"
                                  "\n[global]\n"
                                  "GLOBAL_SAVE_SUBS = \"Ctrl+Shift+W\"  # Save\n"
                                  "GLOBAL_UNDO = \"\"  # Undo\n"
                                  "\n[grid]\n"
                                  "GLOBAL_SAVE_SUBS = \"F7\"  # Save\n"
                                  "\n[audio]\n"
                                  "AUDIO_COMMIT = \"Num+Enter\"  # Apply changes\n"
                                  "\n[automation]\n"
                                  "\"Script Karaoke Templater-Apply\" = { keys = \"Ctrl+Alt+K\", macro = \"Apply\", "
                                  "sha256 = \"abc123\" }\n"
                                  "\"Script b.lua-0\" = { keys = \"F9\", macro = \"B macro\", sha256 = \"\" }\n"));
        SettingsStore again(file);
        HotkeyMap read;
        readHotkeyLines(read, again.settings().list(kHotkeysSetting));
        readHotkeyLines(read, again.settings().list(kAudioHotkeysSetting));
        HotkeyMap expected;
        readHotkeyLines(expected, main);
        readHotkeyLines(expected, audio);
        QVERIFY(read == expected);
        QCOMPARE(again.list(kAutomationHotkeysSetting.data()), macros);
        again.set(kHotkeysSetting.data(), qLines(hotkeyLines(defaultHotkeys(), false)));
        QVERIFY(!again.contains(kHotkeysSetting.data()));
        QVERIFY(again.contains(kAudioHotkeysSetting.data()));
    }

    void hotkeysFileFromBeforeTheShortcutRenamesKeepsItsBindings()
    {
        using namespace application;
        QTemporaryDir dir;
        QFile hotkeys(dir.filePath(QStringLiteral("hotkeys.toml")));
        QVERIFY(hotkeys.open(QIODevice::WriteOnly));
        hotkeys.write("version = 1\n"
                      "\n[global]\n"
                      "GLOBAL_OPEN_ASS_PROPERTIES = \"Ctrl+Alt+F2\"  # ASS file properties\n"
                      "GLOBAL_OPEN_AUTO_SAVE = \"Ctrl+Alt+F3\"  # Open auto save\n"
                      "\n[editor]\n"
                      "EDITBOX_CHANGE_FONT = \"Ctrl+Alt+F4\"  # Font selection\n"
                      "\n[audio]\n"
                      "AUDIO_COMMIT = \"Ctrl+Alt+F5\"  # Commit\n"
                      "AUDIO_COMMIT_ALT = \"Ctrl+Alt+F6\"  # Commit alt\n");
        hotkeys.close();
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        HotkeyMap read;
        readHotkeyLines(read, store.settings().list(kHotkeysSetting));
        readHotkeyLines(read, store.settings().list(kAudioHotkeysSetting));
        const struct {
            const char *symbol;
            int window;
            const char *keys;
            const char *name;
        } renamed[] = {{"GLOBAL_OPEN_ASS_PROPERTIES", GlobalHotkey, "Ctrl+Alt+F2", "Script properties"},
                       {"GLOBAL_OPEN_AUTO_SAVE", GlobalHotkey, "Ctrl+Alt+F3", "Open autosave…"},
                       {"EDITBOX_CHANGE_FONT", EditorHotkey, "Ctrl+Alt+F4", "Choose font…"},
                       {"AUDIO_COMMIT", AudioHotkey, "Ctrl+Alt+F5", "Apply changes"},
                       {"AUDIO_COMMIT_ALT", AudioHotkey, "Ctrl+Alt+F6", "Apply changes alt"}};
        for (const auto &r : renamed) {
            const int id = hotkeyIdOf(r.symbol);
            const auto it = read.find(HotkeyId{id, r.window});
            QVERIFY2(it != read.end(), r.symbol);
            QCOMPARE(it->second.accel, accelOfQtKeys(r.keys));
            QCOMPARE(hotkeyName(id), std::string(r.name));
        }
    }

    void defaultHotkeysRoundTripThroughTheirText()
    {
        using namespace application;
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        HotkeyMap moved;
        for (const auto &[at, hotkey] : defaultHotkeys())
            if (at.type != AudioHotkey)
                moved[HotkeyId{at.id, at.type == VideoHotkey ? GlobalHotkey : VideoHotkey}] = hotkey;
        {
            SettingsStore store(file);
            store.set(kHotkeysSetting.data(), qLines(hotkeyLines(moved, false)));
        }
        SettingsStore again(file);
        HotkeyMap read;
        readHotkeyLines(read, again.settings().list(kHotkeysSetting));
        HotkeyMap expected;
        readHotkeyLines(expected, hotkeyLines(moved, false));
        QVERIFY(read == expected);
    }

    void aHotkeyArrayGivesItsFirstShortcut()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(dir.filePath(QStringLiteral("hotkeys.toml")),
                 "version = 1\nfutureOption = \"keep\"\n[global]\nGLOBAL_SAVE_SUBS = [\"Ctrl+Shift+W\", \"F2\"]\nGLOBAL_UNDO = [\"F3\"]\n"
                 "LATER_COMMAND = \"F4\"  # a later version's\n");
        SettingsStore store(file);
        application::HotkeyMap read;
        application::readHotkeyLines(read, store.settings().list(application::kHotkeysSetting));
        QCOMPARE(read.at({application::hotkeyIdOf("GLOBAL_SAVE_SUBS"), application::GlobalHotkey}).accel,
                 std::string("Ctrl-Shift-W"));
        QCOMPARE(read.at({application::hotkeyIdOf("GLOBAL_UNDO"), application::GlobalHotkey}).accel, std::string("F3"));
        QVERIFY(store.ignored() == std::vector<std::string>{"global.GLOBAL_SAVE_SUBS: only the first shortcut is used"});
        read[{application::hotkeyIdOf("GLOBAL_REDO"), application::GlobalHotkey}].accel = "F6";
        store.set(application::kHotkeysSetting.data(), qLines(application::hotkeyLines(read, false)));
        store.sync();
        const toml::table hotkeys = tomlOf(dir.filePath(QStringLiteral("hotkeys.toml")));
        QCOMPARE(hotkeys["global"]["GLOBAL_SAVE_SUBS"].value_or(std::string()), std::string("Ctrl+Shift+W"));
        QCOMPARE(hotkeys["global"]["LATER_COMMAND"].value_or(std::string()), std::string("F4"));
        QCOMPARE(hotkeys["futureOption"].value_or(std::string()), std::string("keep"));
    }

    void listsAreArraysAndTables()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        const QString odd = QStringLiteral("{\n\t\\b1\n\tx\n\tBold\n}");
        const QStringList answers{QStringLiteral("k2\t{\"answered\":{\"blur\":2},\"button\":1,\"sent\":{}}"),
                                  QStringLiteral("k1\t{\"answered\":{},\"button\":0,\"sent\":{\"a\":\"b\"}}")};
        const QStringList presets{
            QStringLiteral("k1\t[{\"name\":\"Soft\",\"values\":{\"blur\":2.5,\"mode\":\"fade\",\"on\":true}}]")};
        {
            SettingsStore store(file);
            store.set("editor.tagButtons", 3);
            store.set("editor.tagButton1", QStringLiteral("{\n\t\\b1\n\t0\n\tBold\n\ttag-bold\n}"));
            store.set("editor.tagButton3", odd);
            store.set("editor.tagButton5", QStringLiteral("{\n\t\\i1\n\t1\n\tItalic\n}"));
            store.set("grid.filterStyles", QStringList{QStringLiteral("Sign"), QStringLiteral("Default")});
            store.set("workspace.dialogGeometry",
                      QStringList{QStringLiteral("settings\t120,80,900,640"), QStringLiteral("find\t-5,7,400,300")});
            store.set("workspace.pickerFolders", QStringList{QStringLiteral("openSubtitles\tfile:///home/me/subs")});
            store.set("workspace.saveTiers", QStringList{QStringLiteral("styleCatalogs\tmine")});
            store.set("automation.dialogAnswers", answers);
            store.set("automation.dialogPresets", presets);
        }
        const toml::table settings = tomlOf(file);
        const auto *slotList = settings["editor"]["tagButton"].as_array();
        QVERIFY(slotList);
        QCOMPARE(int(slotList->size()), 5);
        QCOMPARE((*slotList)[0].as_table()->at("tag").value_or(std::string()), std::string("\\b1"));
        QCOMPARE((*slotList)[0].as_table()->at("icon").value_or(std::string()), std::string("tag-bold"));
        QVERIFY((*slotList)[1].as_table()->empty());
        QCOMPARE((*slotList)[2].as_table()->at("text").value_or(std::string()), odd.toStdString());
        QCOMPARE((*slotList)[4].as_table()->at("name").value_or(std::string()), std::string("Italic"));
        QCOMPARE(int(settings["grid"]["filterStyles"].as_array()->size()), 2);
        QCOMPARE(settings["automation"]["dialogPresets"]["k1"][0]["values"]["blur"].value_or(0.0), 2.5);
        const QJsonObject state = jsonOf(dir.filePath(QStringLiteral("state.json")));
        const QJsonObject workspace = state.value(QLatin1String("workspace")).toObject();
        QCOMPARE(workspace.value(QLatin1String("dialogGeometry")).toObject().value(QLatin1String("find")).toArray(),
                 (QJsonArray{-5, 7, 400, 300}));
        QCOMPARE(workspace.value(QLatin1String("pickerFolders")).toObject().value(QLatin1String("openSubtitles")),
                 QJsonValue(QStringLiteral("file:///home/me/subs")));
        QCOMPARE(workspace.value(QLatin1String("saveTiers")).toObject().value(QLatin1String("styleCatalogs")),
                 QJsonValue(QStringLiteral("mine")));
        const QJsonArray answerList =
            state.value(QLatin1String("automation")).toObject().value(QLatin1String("dialogAnswers")).toArray();
        QCOMPARE(answerList.at(0).toObject().value(QLatin1String("key")).toString(), QStringLiteral("k2"));
        QCOMPARE(answerList.at(0).toObject().value(QLatin1String("button")).toInt(), 1);

        SettingsStore again(file);
        QCOMPARE(again.text("editor.tagButton1"), QStringLiteral("{\n\t\\b1\n\t0\n\tBold\n\ttag-bold\n}"));
        QVERIFY(!again.contains("editor.tagButton2"));
        QCOMPARE(again.text("editor.tagButton3"), odd);
        QCOMPARE(again.text("editor.tagButton5"), QStringLiteral("{\n\t\\i1\n\t1\n\tItalic\n}"));
        QCOMPARE(again.list("workspace.saveTiers"), QStringList{QStringLiteral("styleCatalogs\tmine")});
        QCOMPARE(again.list("workspace.dialogGeometry"),
                 (QStringList{QStringLiteral("find\t-5,7,400,300"), QStringLiteral("settings\t120,80,900,640")}));
        QCOMPARE(again.list("automation.dialogAnswers"), answers);
        QCOMPARE(again.list("automation.dialogPresets"), presets);
        ui::TagButtonsController buttons(again);
        QCOMPARE(buttons.count(), 3);
        QCOMPARE(buttons.button(0).icon, QStringLiteral("tag-bold"));
        again.reset("editor.tagButton5");
        again.reset("editor.tagButton3");
        QVERIFY(again.sync());
        QCOMPARE(int(tomlOf(file)["editor"]["tagButton"].as_array()->size()), 1);
    }

    void unknownKeysStay()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(file, "version = 1 # comment\n[audio]\nfutureOption = \"x\"\n[later]\nthing = 3\n");
        {
            SettingsStore store(file);
            store.set("audio.volume", 70);
        }
        const toml::table settings = tomlOf(file);
        QCOMPARE(settings["audio"]["futureOption"].value_or(std::string()), std::string("x"));
        QCOMPARE(settings["later"]["thing"].value_or(std::int64_t{0}), std::int64_t{3});
        QCOMPARE(settings["audio"]["volume"].value_or(std::int64_t{0}), std::int64_t{70});
        QVERIFY(!readAll(file).contains("comment"));
    }

    void handEditedValuesConvert()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(file, "version = 1\n[audio]\ncacheFilesLimit = \"20\"\nautoCommit = 0\nvolume = { x = 1 }\n"
                       "[grid]\nfilterStyles = \"Sign\"\n");
        SettingsStore store(file);
        QCOMPARE(store.integer("audio.cacheFilesLimit"), 20);
        QVERIFY(!store.boolean("audio.autoCommit"));
        QCOMPARE(store.integer("audio.volume"), 50);
        QCOMPARE(store.list("grid.filterStyles"), QStringList{QStringLiteral("Sign")});
    }

    void aBeta3FileTakesThePrereleaseDefaultForStableOnly()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(file, "version = 1\n[updater]\nautoCheck = true\n");
        application::setInstalledVersion("0.1.0-beta.4");
        {
            SettingsStore store(file);
            QVERIFY(!store.boolean("updater.checkForStable"));
            store.set("updater.checkForStable", false);
        }
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[updater]\nautoCheck = true\n"));
        {
            SettingsStore store(file);
            store.set("updater.checkForStable", true);
        }
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[updater]\nautoCheck = true\ncheckForStable = true\n"));
        application::setInstalledVersion("0.1.0");
        writeAll(file, "version = 1\n[updater]\nautoCheck = true\n");
        SettingsStore store(file);
        QVERIFY(store.boolean("updater.checkForStable"));
    }

    void hikariIniConvertsIntoTheThreeFiles()
    {
        using namespace application;
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        const HotkeyMap map = changedHotkeys();
        std::map<std::string_view, SettingValue> expected;
        {
            QSettings s(ini, QSettings::IniFormat);
            s.setValue(QStringLiteral("registry/schema"), 1);
            for (const auto &setting : settingDefinitions()) {
                if (setting.disposition == SettingDisposition::Excluded || shortcutSetting(setting.id))
                    continue;
                SettingValue v = sampleFor(setting);
                if (setting.id == "workspace.dialogGeometry")
                    v = std::vector<std::string>{"settings\t120,80,900,640", "find\t1,2,3,4"};
                else if (setting.id == "workspace.pickerFolders")
                    v = std::vector<std::string>{"openSubtitles\tfile:///x"};
                else if (setting.id == "automation.dialogAnswers")
                    v = std::vector<std::string>{"k1\t{\"answered\":{\"a\":1},\"button\":0,\"sent\":{}}"};
                else if (setting.id == "automation.dialogPresets")
                    v = std::vector<std::string>{"k1\t[{\"name\":\"P\",\"values\":{\"a\":\"b\"}}]"};
                else if (setting.id == "editor.tagButton2")
                    v = std::string("{\n\t\\blur2\n\t1\n\tBlur\n}");
                s.setValue(iniKey(setting), iniVariant(v));
                expected[setting.id] = v;
            }
            s.setValue(iniKey(*findSetting(kHotkeysSetting)), qLines(hotkeyLines(map, false)));
            s.setValue(iniKey(*findSetting(kAudioHotkeysSetting)), qLines(hotkeyLines(map, true)));
            s.setValue(iniKey(*findSetting(kAutomationHotkeysSetting)),
                       QStringList{QStringLiteral("Script a.lua-0\tCtrl+K\tA\tsha")});
        }
        const QByteArray before = readAll(ini);
        {
            SettingsStore store(file);
            QVERIFY(store.converted());
            QVERIFY(store.problems().empty());
            for (const auto &[id, v] : expected) {
                auto want = v;
                if (id == "workspace.dialogGeometry")
                    want = std::vector<std::string>{"find\t1,2,3,4", "settings\t120,80,900,640"};
                QVERIFY2(store.settings().value(id) == want, id.data());
            }
            HotkeyMap read, stored;
            readHotkeyLines(read, store.settings().list(kHotkeysSetting));
            readHotkeyLines(read, store.settings().list(kAudioHotkeysSetting));
            readHotkeyLines(stored, hotkeyLines(map, false));
            readHotkeyLines(stored, hotkeyLines(map, true));
            QVERIFY(read == stored);
            QCOMPARE(store.list(kAutomationHotkeysSetting.data()), QStringList{QStringLiteral("Script a.lua-0\tCtrl+K\tA\tsha")});
        }
        QVERIFY(!QFileInfo::exists(ini));
        QCOMPARE(readAll(ini + QStringLiteral(".old")), before);
        for (const auto *name : {"settings.toml", "hotkeys.toml", "state.json"})
            QVERIFY2(QFileInfo::exists(dir.filePath(QLatin1String(name))), name);
        QCOMPARE(tomlOf(file)["editor"]["tagButton"][1]["tag"].value_or(std::string()), std::string("\\blur2"));
        QVERIFY(jsonOf(dir.filePath(QStringLiteral("state.json")))
                    .value(QLatin1String("workspace"))
                    .toObject()
                    .value(QLatin1String("dialogGeometry"))
                    .toObject()
                    .value(QLatin1String("find"))
                    .isArray());
        {
            QSettings s(ini, QSettings::IniFormat);
            s.setValue(QStringLiteral("profile/audio.volume"), 3);
        }
        SettingsStore again(file);
        QVERIFY(!again.converted());
        QCOMPARE(again.integer("audio.volume"), int(std::get<std::int64_t>(expected.at("audio.volume"))));
        QVERIFY(QFileInfo::exists(ini));
    }

    void interimKeysConvertOntoTheirSettings()
    {
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            QSettings s(ini, QSettings::IniFormat);
            s.setValue(QStringLiteral("SelectLines/Options"), 1289);
            s.setValue(QStringLiteral("SelectLines/Recent"), QStringList{QStringLiteral("b"), QStringLiteral("a")});
            s.setValue(QStringLiteral("Subtitles/SaveWithVideoName"), true);
            s.setValue(QStringLiteral("Video/DontAskForBadResolution"), true);
            s.setValue(QStringLiteral("Convert/fps"), QStringLiteral("25"));
            s.setValue(QStringLiteral("Convert/prefix"), QStringLiteral("{\\an8}"));
            s.setValue(QStringLiteral("Convert/timePerCharacter"), 90);
            s.setValue(QStringLiteral("Updates/AutoCheck"), true);
            s.setValue(QStringLiteral("Updates/NextCheck"), qint64(1790000000));
            s.setValue(QStringLiteral("ShiftTimes/forward"), false);
            s.setValue(QStringLiteral("ShiftTimes/byFrames"), true);
            s.setValue(QStringLiteral("ShiftTimes/tagTimes"), true);
            s.setValue(QStringLiteral("ShiftTimes/timeMs"), 1500);
            s.setValue(QStringLiteral("ShiftTimes/styles"), QStringLiteral("Default,Sign"));
            s.setValue(QStringLiteral("ShiftTimes/postprocessor"), 19);
            s.setValue(QStringLiteral("ShiftTimes/Profiles"), QStringList{QStringLiteral("p1: 1000;0;0;0;0;0;0;0;0")});
            s.setValue(QStringLiteral("ColorPicker/Recent"), QStringLiteral("&H000000FF& &H0000FF00&"));
            s.setValue(QStringLiteral("ScriptInfo/LinkResolutions"), true);
            s.setValue(QStringLiteral("Grid/FilterBy"), 5);
            s.setValue(QStringLiteral("Grid/FilterStyles"), QStringList{QStringLiteral("Sign")});
            s.setValue(QStringLiteral("Grid/FilterInverted"), true);
            s.setValue(QStringLiteral("Grid/HiddenColumns"), 8193);
            s.setValue(QStringLiteral("Grid/CopyColumns"), 6);
            s.setValue(QStringLiteral("Editor/TagButtons"), 2);
            s.setValue(QStringLiteral("Editor/TagButton2"), QStringLiteral("{\n\t\\blur2\n\t1\n\tBlur\n}"));
            s.setValue(QStringLiteral("Recent/Subtitles"), QStringList{QStringLiteral("/a.ass"), QStringLiteral("/b.ass")});
            s.setValue(QStringLiteral("Recovery/Capacity"), 7);
            s.setValue(QStringLiteral("AutomationHotkeys/Script 1-0"),
                       QStringList{QStringLiteral("Ctrl+Alt+B"), QStringLiteral("Blur"), QStringLiteral("abc")});
            s.setValue(QStringLiteral("Grid/PasteColumns"), 3);
            s.setValue(QStringLiteral("profile/grid.pasteColumns"), 9);
            s.setValue(QStringLiteral("Unrelated/Key"), QStringLiteral("dropped"));
        }
        SettingsStore store(file);
        QCOMPARE(store.integer("selectLines.options"), 1289);
        QCOMPARE(store.list("selectLines.recentSelections"), (QStringList{QStringLiteral("b"), QStringLiteral("a")}));
        QVERIFY(store.boolean("subtitles.saveWithVideoName"));
        QVERIFY(store.boolean("video.dontAskForBadResolution"));
        QCOMPARE(store.text("convert.fps"), QStringLiteral("25"));
        QCOMPARE(store.text("convert.assTagsToInsertInLine"), QStringLiteral("{\\an8}"));
        QCOMPARE(store.integer("convert.timePerCharacter"), 90);
        QCOMPARE(store.text("convert.style"), QStringLiteral("Default"));
        QVERIFY(store.boolean("updater.autoCheck"));
        QVERIFY(store.boolean("updater.checkForStable"));
        QCOMPARE(store.integer64("updater.nextCheck"), qint64(1790000000));
        QCOMPARE(store.integer("shiftTimes.options"), 16 | 32);
        QCOMPARE(store.integer("shiftTimes.time"), 1500);
        QCOMPARE(store.text("shiftTimes.styles"), QStringLiteral("Default,Sign"));
        QCOMPARE(store.integer("postprocessor.on"), 19);
        QCOMPARE(store.list("shiftTimes.profiles").size(), 1);
        QCOMPARE(store.text("colourPicker.recentColours"), QStringLiteral("&H000000FF& &H0000FF00&"));
        QVERIFY(store.boolean("scriptProperties.linkResolutions"));
        QCOMPARE(store.integer("grid.filterBy"), 5);
        QCOMPARE(store.list("grid.filterStyles"), QStringList{QStringLiteral("Sign")});
        QVERIFY(store.boolean("grid.filterInverted"));
        QCOMPARE(store.integer("grid.hideColumns"), 8193);
        QCOMPARE(store.integer("grid.copyColumns"), 6);
        QCOMPARE(store.integer("grid.pasteColumns"), 9);
        QCOMPARE(store.integer("editor.tagButtons"), 2);
        QCOMPARE(store.list("recent.subtitles"), (QStringList{QStringLiteral("/a.ass"), QStringLiteral("/b.ass")}));
        QCOMPARE(store.integer("autosave.maxFiles"), 7);
        QCOMPARE(store.list(application::kAutomationHotkeysSetting.data()),
                 QStringList{QStringLiteral("Script 1-0\tCtrl+Alt+B\tBlur\tabc")});
        QVERIFY(!readAll(file).contains("Unrelated"));
        ui::TagButtonsController buttons(file);
        QCOMPARE(buttons.count(), 2);
        QCOMPARE(buttons.button(1).tag, QStringLiteral("\\blur2"));
        QCOMPARE(buttons.button(1).name, QStringLiteral("Blur"));
        ui::GridFilterController filter(file);
        QCOMPARE(filter.filterBy(), 5);
        QVERIFY(filter.inverted());
        ui::ColourPickerController picker(file);
        QCOMPARE(picker.recent().at(0).toMap().value(QStringLiteral("r")).toInt(), 255);
        ui::ShiftTimesController shift(file);
        QVERIFY(!shift.settings().forward);
        QVERIFY(shift.settings().byFrames);
        QVERIFY(shift.settings().tagTimes);
        QVERIFY(!shift.settings().moveToVideoTime);
        QCOMPARE(shift.settings().timeMs, 1500);
        QCOMPARE(shift.settings().postprocessor, 3);
        QCOMPARE(shift.shiftPresetNames(), QStringList{QStringLiteral("p1")});
    }

    void withdrawnColourSettingsLeaveTheProfile()
    {
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            QSettings s(ini, QSettings::IniFormat);
            s.setValue(QStringLiteral("registry/schema"), 1);
            for (const auto id : application::retiredSettings())
                s.setValue(QStringLiteral("profile/") + QString::fromLatin1(id.data(), qsizetype(id.size())),
                           QStringLiteral("#112233"));
            s.setValue(QStringLiteral("profile/appearance.highContrastBlack.accent"), QStringLiteral("#00FF00"));
            s.setValue(QStringLiteral("profile/audio.spectrumOn"), true);
            s.setValue(QStringLiteral("workspace/workspace.editorOn"), false);
            s.setValue(QStringLiteral("workspace/workspace.audioBoxHeight"), 230);
        }
        {
            SettingsStore store(file);
            QCOMPARE(store.list("appearance.colours"), QStringList{QStringLiteral("highContrastBlack/accent=#00FF00")});
            QVERIFY(store.boolean("audio.spectrumOn"));
            QCOMPARE(store.integer("workspace.audioBoxHeight"), 230);
        }
        const QByteArray text = readAll(file) + readAll(dir.filePath(QStringLiteral("state.json")));
        QVERIFY(!text.contains("spectrumBackground"));
        QVERIFY(!text.contains("icons"));
        QVERIFY(!text.contains("editorOn"));
        QVERIFY(text.contains("audioBoxHeight"));
    }

    void trustedScriptFoldersBecomeTrustedFoldersOnce()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(file, "version = 1\n\n[automation]\nrunLogTimes = true\ntrustedFolders = [\"/subs/kfx\"]\n");
        {
            SettingsStore store(file);
            QCOMPARE(store.list("trust.folders"), QStringList{QStringLiteral("/subs/kfx")});
        }
        const QByteArray text = readAll(file);
        QVERIFY(!text.contains("trustedFolders"));
        QVERIFY(text.contains("[trust]\nfolders = [ \"/subs/kfx\" ]"));
        QVERIFY(text.contains("runLogTimes = true"));

        writeAll(file, "version = 1\n\n[automation]\ntrustedFolders = [\"/old\"]\n\n[trust]\nfolders = [\"/new\"]\n");
        SettingsStore store(file);
        QCOMPARE(store.list("trust.folders"), QStringList{QStringLiteral("/new")});
    }

    void theOldHideTagsFlagBecomesTheTagsMode_data()
    {
        QTest::addColumn<QByteArray>("grid");
        QTest::addColumn<int>("mode");
        QTest::newRow("off") << QByteArray("hideTags = false\ntagsSwapCharacter = \"\"\n") << 0;
        QTest::newRow("default symbol") << QByteArray("hideTags = true\n") << 1;
        QTest::newRow("own symbol") << QByteArray("hideTags = true\ntagsSwapCharacter = \"*\"\n") << 1;
        QTest::newRow("empty symbol") << QByteArray("hideTags = true\ntagsSwapCharacter = \"\"\n") << 2;
        QTest::newRow("already migrated") << QByteArray("hideTags = true\ntagsMode = 0\n") << 0;
    }

    void theOldHideTagsFlagBecomesTheTagsMode()
    {
        QFETCH(QByteArray, grid);
        QFETCH(int, mode);
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(file, "version = 1\n\n[grid]\nfontSize = 12\n" + grid);
        {
            SettingsStore store(file);
            QCOMPARE(store.integer("grid.tagsMode"), mode);
            QCOMPARE(store.integer("grid.fontSize"), 12);
        }
        QVERIFY(!readAll(file).contains("hideTags"));
    }

    void anInisHideTagsFlagBecomesTheTagsMode()
    {
        QTemporaryDir dir;
        {
            QSettings s(dir.filePath(QStringLiteral("hikari.ini")), QSettings::IniFormat);
            s.setValue(QStringLiteral("registry/schema"), 1);
            s.setValue(QStringLiteral("profile/grid.hideTags"), true);
            s.setValue(QStringLiteral("profile/grid.tagsSwapCharacter"), QString());
        }
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            SettingsStore store(file);
            QCOMPARE(store.integer("grid.tagsMode"), 2);
        }
        QVERIFY(!readAll(file).contains("hideTags"));
    }

    void oldAccentAndColourSettingsFoldIntoTheThemeLists()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(file, "version = 1\n\n[appearance]\ntheme = \"light\"\nlightAccent = \"blue\"\ndarkAccent = \"purple\"\n"
                       "accents = [\"dark=red\"]\n\n[appearance.highContrastWhite]\nborder = \"#123456\"\n");
        {
            SettingsStore store(file);
            QCOMPARE(store.list("appearance.accents"), (QStringList{QStringLiteral("dark=red"), QStringLiteral("light=blue")}));
            QCOMPARE(store.list("appearance.colours"), QStringList{QStringLiteral("highContrastWhite/line=#123456")});
            QCOMPARE(store.text("appearance.theme"), QStringLiteral("light"));
        }
        const QByteArray text = readAll(file);
        QVERIFY(!text.contains("lightAccent"));
        QVERIFY(!text.contains("darkAccent"));
        QVERIFY(!text.contains("border"));
    }

    void anInisTrustedScriptFoldersBecomeTrustedFolders()
    {
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        {
            QSettings s(ini, QSettings::IniFormat);
            s.setValue(QStringLiteral("registry/schema"), 1);
            s.setValue(QStringLiteral("profile/automation.trustedFolders"), QStringList{QStringLiteral("/subs/kfx")});
        }
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        QCOMPARE(store.list("trust.folders"), QStringList{QStringLiteral("/subs/kfx")});
    }

    void aBrokenFileIsKeptAndItsSettingsAreDefaults()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        const QByteArray broken = "version = 1\n[audio]\nvolume = 70\ncacheFilesLimit = = 3\n";
        writeAll(file, broken);
        writeAll(dir.filePath(QStringLiteral("settings.toml.broken")), "older");
        writeAll(dir.filePath(QStringLiteral("state.json")), "{\"version\": 1, \"recent\": {\"video\": [\"/v.mkv\"]}}");
        {
            SettingsStore store(file);
            QCOMPARE(store.integer("audio.volume"), 50);
            QCOMPARE(store.list("recent.video"), QStringList{QStringLiteral("/v.mkv")});
            QCOMPARE(int(store.problems().size()), 1);
            const auto problem = store.problems().front();
            QCOMPARE(problem.failure.line, 4);
            QVERIFY(problem.failure.column > 0);
            QVERIFY(!problem.failure.message.empty());
            QCOMPARE(QString::fromStdU16String(problem.keptAs.u16string()),
                     dir.filePath(QStringLiteral("settings.toml.broken-2")));
            QVERIFY(!QFileInfo::exists(file));
            store.set("audio.delay", 5);
        }
        QCOMPARE(readAll(dir.filePath(QStringLiteral("settings.toml.broken-2"))), broken);
        QCOMPARE(readAll(dir.filePath(QStringLiteral("settings.toml.broken"))), QByteArray("older"));
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[audio]\ndelay = 5\n"));
    }

    void aNewerVersionIsBroken_data()
    {
        QTest::addColumn<QString>("name");
        QTest::addColumn<QByteArray>("text");
        QTest::newRow("settings newer") << QStringLiteral("settings.toml") << QByteArray("version = 2\n[audio]\nvolume = 7\n");
        QTest::newRow("settings no version") << QStringLiteral("settings.toml") << QByteArray("[audio]\nvolume = 7\n");
        QTest::newRow("hotkeys text version") << QStringLiteral("hotkeys.toml") << QByteArray("version = \"1\"\n");
        QTest::newRow("state newer") << QStringLiteral("state.json") << QByteArray("{\"version\": 2}");
        QTest::newRow("state bad json") << QStringLiteral("state.json") << QByteArray("{\"version\": 1,\n \"recent\": }");
    }

    void aNewerVersionIsBroken()
    {
        QFETCH(QString, name);
        QFETCH(QByteArray, text);
        QTemporaryDir dir;
        writeAll(dir.filePath(name), text);
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        QCOMPARE(int(store.problems().size()), 1);
        QCOMPARE(QFileInfo(QString::fromStdU16String(store.problems().front().file.u16string())).fileName(), name);
        QVERIFY(!store.contains("audio.volume"));
        QCOMPARE(readAll(dir.filePath(name + QStringLiteral(".broken"))), text);
        if (name == QLatin1String("state.json") && text.contains("recent")) {
            QCOMPARE(store.problems().front().failure.line, 2);
        }
    }

    void aConversionThatCannotBeWrittenIsTriedAgainWhole()
    {
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            QSettings s(ini, QSettings::IniFormat);
            s.setValue(QStringLiteral("profile/audio.volume"), 70);
            s.setValue(QStringLiteral("profile/recent.video"), QStringList{QStringLiteral("/v.mkv")});
        }
        const QString blocked = dir.filePath(QStringLiteral("state.json"));
        QVERIFY(QDir().mkpath(blocked + QStringLiteral("/x")));
        SettingsStore store(file);
        QVERIFY(!store.converted());
        QCOMPARE(store.integer("audio.volume"), 70);
        QVERIFY(!QFileInfo::exists(file));
        QVERIFY(QFileInfo::exists(ini));
        store.set("audio.delay", 5);
        store.sync();
        QVERIFY(!QFileInfo::exists(file));
        QVERIFY(QDir(blocked).removeRecursively());
        store.sync();
        QVERIFY(QFileInfo::exists(ini + QStringLiteral(".old")));
        QVERIFY(!QFileInfo::exists(ini));
        QVERIFY2(readAll(blocked).contains("/v.mkv"), readAll(blocked).constData());
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[audio]\ndelay = 5\nvolume = 70\n"));
    }

    void aFileThatCannotBeWrittenIsWrittenLater()
    {
        QTemporaryDir dir;
        const QString state = dir.filePath(QStringLiteral("state.json"));
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        QVERIFY(QDir().mkpath(state + QStringLiteral("/x")));
        store.set("recent.video", QStringList{QStringLiteral("/v.mkv")});
        store.sync();
        QVERIFY(QFileInfo(state).isDir());
        QVERIFY(QDir(state).removeRecursively());
        store.sync();
        QVERIFY(readAll(state).contains("/v.mkv"));
    }

    void aLockedFolderIsWrittenOnceFree()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        QLockFile other(dir.filePath(QStringLiteral(".settings.lock")));
        QVERIFY(other.tryLock());
        store.set("audio.volume", 70);
        store.sync();
        QVERIFY(!QFileInfo::exists(file));
        QCOMPARE(store.integer("audio.volume"), 70);
        other.unlock();
        QTRY_VERIFY(readAll(file).contains("volume = 70"));
    }

    void anotherProcessesChangesStay()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        auto other = std::make_shared<SettingsFiles>(dir.path());
        store.set("audio.volume", 70);
        store.sync();
        other->write(*application::findSetting("audio.delay"), std::int64_t{5});
        other->flush();
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[audio]\ndelay = 5\nvolume = 70\n"));
        other->remove(*application::findSetting("audio.volume"));
        other->flush();
        QCOMPARE(readAll(file), QByteArray("version = 1\n\n[audio]\ndelay = 5\n"));
    }

    void handEditsShowWhileItRuns()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        store.set("audio.volume", 70);
        store.sync();
        QSignalSpy changed(&store, &SettingsStore::changed);

        writeAll(file, "version = 1\n\n[audio]\nvolume = 40\n");
        QTRY_COMPARE(store.integer("audio.volume"), 40);
        QVERIFY(changed.contains(QVariantList{QStringLiteral("audio.volume")}));

        writeAll(file, "version = 1\n[audio\n");
        QTRY_VERIFY(!store.fileProblem().isEmpty());
        QCOMPARE(store.integer("audio.volume"), 40);
        store.set("audio.delay", 5);
        store.sync();
        QCOMPARE(readAll(file), QByteArray("version = 1\n[audio\n"));

        const QString refused = saveAsAnotherProgram(file, "version = 1\n\n[audio]\nvolume = 30\n");
        QVERIFY2(refused.isEmpty(), qPrintable(refused));
        QTRY_VERIFY(store.fileProblem().isEmpty());
        QCOMPARE(store.integer("audio.volume"), 30);
        QCOMPARE(store.integer("audio.delay"), 5);
        store.sync();
        QTRY_COMPARE(readAll(file), QByteArray("version = 1\n\n[audio]\ndelay = 5\nvolume = 30\n"));

        writeAll(file, "version = 1\n\n[audio]\nvolume = 20\n");
        QTRY_COMPARE(store.integer("audio.volume"), 20);
    }

    void anotherProgramReplacesTheFileBetweenReads()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        const auto version = [](int n) { return QStringLiteral("version = 1\n\n[audio]\nvolume = %1\n").arg(n).toUtf8(); };
        writeAll(file, version(0) + QByteArray(64 * 1024, '#'));
        std::binary_semaphore saved{0};
        std::binary_semaphore read{0};
        int unread = 0;
        int stale = 0;
        std::thread reader([&] {
            const auto path = std::filesystem::path(file.toStdU16String());
            for (int n = 1; n <= 200; ++n) {
                saved.acquire();
                const auto bytes = application::readOwnedFile(path);
                if (!bytes)
                    ++unread;
                else if (!QByteArray::fromStdString(*bytes).startsWith(version(n)))
                    ++stale;
                read.release();
            }
        });
        int failed = 0;
        QString firstError;
        for (int n = 1; n <= 200; ++n) {
            QSaveFile replaced(file);
            if (!replaced.open(QIODevice::WriteOnly) || replaced.write(version(n) + QByteArray(64 * 1024, '#')) < 0 ||
                !replaced.commit()) {
                if (!failed++) {
                    firstError = QStringLiteral("save %1: %2").arg(n).arg(replaced.errorString());
#ifdef Q_OS_WIN
                    firstError += QStringLiteral("; ") + heldBy(holdersOf(file));
#endif
                }
            }
            saved.release();
            read.acquire();
        }
        reader.join();
        QVERIFY2(failed == 0, qPrintable(QStringLiteral("%1 of 200 saves failed; first %2").arg(failed).arg(firstError)));
        QCOMPARE(unread, 0);
        QCOMPARE(stale, 0);
    }

    void aReplacedFileReloadsAfterEachSave()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        store.set("audio.volume", 70);
        store.sync();
        for (int n = 1; n <= 20; ++n) {
            const QString refused =
                saveAsAnotherProgram(file, QStringLiteral("version = 1\n\n[audio]\nvolume = %1\n").arg(n).toUtf8());
            QVERIFY2(refused.isEmpty(), qPrintable(QStringLiteral("save %1: %2").arg(n).arg(refused)));
            QTest::qWait(n % 3 == 0 ? 160 : 20);
        }
        QTRY_COMPARE(store.integer("audio.volume"), 20);
        QVERIFY(store.fileProblem().isEmpty());
    }

    void aSaveWaitsOutAShortHoldOnTheFile()
    {
#ifdef Q_OS_WIN
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        store.set("audio.volume", 70);
        QVERIFY(store.sync());
        QVERIFY(readAll(file).contains("volume = 70"));
        HANDLE held = CreateFileW(reinterpret_cast<const wchar_t *>(file.utf16()), GENERIC_READ,
                                  FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, 0, nullptr);
        QVERIFY(held != INVALID_HANDLE_VALUE);
        std::thread release([held] {
            Sleep(300);
            CloseHandle(held);
        });
        store.set("audio.volume", 40);
        QVERIFY(store.sync());
        release.join();
        QVERIFY(readAll(file).contains("volume = 40"));
        QVERIFY(!QFileInfo::exists(file + QStringLiteral(".writing")));
#else
        QSKIP("only Windows keeps a file that is open without delete sharing from being replaced");
#endif
    }

    void aSaveTriesAgainAfterALongerHold()
    {
#ifdef Q_OS_WIN
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        store.set("audio.volume", 70);
        QVERIFY(store.sync());
        HANDLE held = CreateFileW(reinterpret_cast<const wchar_t *>(file.utf16()), GENERIC_READ,
                                  FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, 0, nullptr);
        QVERIFY(held != INVALID_HANDLE_VALUE);
        std::thread release([held] {
            Sleep(2000);
            CloseHandle(held);
        });
        store.set("audio.volume", 40);
        QVERIFY(!store.sync());
        QVERIFY(readAll(file).contains("volume = 70"));
        QTRY_VERIFY_WITH_TIMEOUT(readAll(file).contains("volume = 40"), 10000);
        release.join();
#else
        QSKIP("only Windows keeps a file that is open without delete sharing from being replaced");
#endif
    }

    void aReadOnlyFileFailsWithoutWaiting()
    {
#ifdef Q_OS_WIN
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        SettingsStore store(file);
        store.set("audio.volume", 70);
        QVERIFY(store.sync());
        QVERIFY(QFile::setPermissions(file, QFileDevice::ReadOwner | QFileDevice::ReadUser));
        store.set("audio.volume", 40);
        QElapsedTimer took;
        took.start();
        QVERIFY(!store.sync());
        QVERIFY2(took.elapsed() < 500, qPrintable(QStringLiteral("%1 ms").arg(took.elapsed())));
        QVERIFY(readAll(file).contains("volume = 70"));
        QVERIFY(QFile::setPermissions(file, QFileDevice::ReadOwner | QFileDevice::WriteOwner));
#else
        QSKIP("only Windows refuses to replace a read-only file");
#endif
    }

    void aHikariIniThatCannotBeReadIsNotConverted()
    {
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        writeAll(ini, "[profile]\naudio.volume=70\n");
        if (QFile probe(ini); !QFile::setPermissions(ini, {}) || probe.open(QIODevice::ReadOnly))
            QSKIP("the file reads without permissions (Windows, root, or a file system without them)");
        {
            SettingsStore store(file);
            QVERIFY(!store.converted());
            QCOMPARE(int(store.problems().size()), 1);
            QCOMPARE(QFileInfo(QString::fromStdU16String(store.problems().front().file.u16string())).fileName(),
                     QStringLiteral("hikari.ini"));
            store.set("audio.delay", 5);
        }
        QVERIFY(!QFileInfo::exists(file));
        QVERIFY(!QFileInfo::exists(ini + QStringLiteral(".old")));
        QVERIFY(QFile::setPermissions(ini, QFileDevice::ReadOwner | QFileDevice::WriteOwner));
        SettingsStore again(file);
        QVERIFY(again.converted());
        QCOMPARE(again.integer("audio.volume"), 70);
    }

    void aFileKeepsItsPermissions()
    {
#ifdef Q_OS_WIN
        QSKIP("no POSIX permissions");
#endif
        QTemporaryDir dir;
        const QString state = dir.filePath(QStringLiteral("state.json"));
        writeAll(state, "{\"version\": 1}");
        const auto owner = QFileDevice::ReadOwner | QFileDevice::WriteOwner;
        QVERIFY(QFile::setPermissions(state, owner));
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        store.set("recent.video", QStringList{QStringLiteral("/v.mkv")});
        store.sync();
        QVERIFY(readAll(state).contains("/v.mkv"));
        QCOMPARE(QFile::permissions(state) & ~(QFileDevice::ReadUser | QFileDevice::WriteUser), owner);
    }

    void aConvertedFileIsAsPrivateAsHikariIni()
    {
#ifdef Q_OS_WIN
        QSKIP("no POSIX permissions");
#endif
        QTemporaryDir dir;
        const QString ini = dir.filePath(QStringLiteral("hikari.ini"));
        writeAll(ini, "[profile]\naudio.volume=70\n");
        const auto owner = QFileDevice::ReadOwner | QFileDevice::WriteOwner;
        QVERIFY(QFile::setPermissions(ini, owner));
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        QVERIFY(store.converted());
        for (const auto *name : {"settings.toml", "hotkeys.toml", "state.json"})
            QVERIFY2((QFile::permissions(dir.filePath(QLatin1String(name))) &
                      ~(QFileDevice::ReadUser | QFileDevice::WriteUser)) == owner,
                     name);
    }

    void aFolderInAFilesPlaceIsNotRead()
    {
        QTemporaryDir dir;
        QVERIFY(QDir().mkpath(dir.filePath(QStringLiteral("state.json/x"))));
        SettingsStore store(dir.filePath(QStringLiteral("settings.toml")));
        QCOMPARE(int(store.problems().size()), 1);
        QVERIFY(store.problems().front().keptAs.empty());
        store.set("recent.video", QStringList{QStringLiteral("/v.mkv")});
        store.sync();
        QVERIFY(QFileInfo(dir.filePath(QStringLiteral("state.json"))).isDir());
    }

    void shiftTimesPanelStartsFromTheLegacyOptions()
    {
        SettingsStore store;
        ui::ShiftTimesController shift(store);
        QCOMPARE(shift.settings().timeMs, 2000);
        QVERIFY(!shift.settings().forward);
        QVERIFY(!store.contains("shiftTimes.time"));
        QVERIFY(!store.contains("shiftTimes.options"));
        QVERIFY(!store.contains("postprocessor.on"));
        QVERIFY(!store.contains("shiftTimes.profiles"));
        auto map = shift.settingsMap();
        map.insert(QStringLiteral("forward"), true);
        shift.setSettingsMap(map);
        QCOMPARE(store.integer("shiftTimes.options"), 1);
        QCOMPARE(store.integer("shiftTimes.time"), 2000);
    }

    void shiftTimesKeepsBitsLegacyDoesNotKnow()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            SettingsStore store(file);
            store.set("shiftTimes.options", 128 | 1);
        }
        ui::ShiftTimesController shift(file);
        QVERIFY(shift.settings().forward);
        auto map = shift.settingsMap();
        map.insert(QStringLiteral("forward"), false);
        map.insert(QStringLiteral("moveToVideoTime"), true);
        shift.setSettingsMap(map);
        QCOMPARE(SettingsStore(file).integer("shiftTimes.options"), 128 | 4);
    }

    void shiftProfilesBecomePresetsOnce()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("settings.toml"));
        {
            SettingsStore store(file);
            application::ShiftTimesSettings startOnly;
            startOnly.timeMs = 1500;
            startOnly.whichTimes = 1;
            store.set("shiftTimes.profiles",
                      QStringList{QString::fromStdString(application::shiftProfileText("Start only", startOnly))});
            store.set("shiftTimes.whichLines", 2);
            ui::ShiftTimesController shift(store);
            QCOMPARE(shift.shiftPresetNames(), QStringList{QStringLiteral("Start only")});
            QVERIFY(!store.contains("shiftTimes.profiles"));
            QCOMPARE(store.list("shiftTimes.presets").size(), 1);
            QCOMPARE(shift.settingsMap().value(QStringLiteral("ppWhichLines")).toInt(), 2);
            QVERIFY(shift.applyPreset(QStringLiteral("shift"), QStringLiteral("Start only")));
            QCOMPARE(shift.settings().timeMs, 1500);
            QCOMPARE(shift.settings().whichTimes, 1);
            QCOMPARE(shift.shiftPreset(), QStringLiteral("Start only"));
            auto map = shift.settingsMap();
            map.insert(QStringLiteral("postprocessor"), 1);
            map.insert(QStringLiteral("leadIn"), 150);
            shift.setSettingsMap(map);
            QCOMPARE(shift.shiftPreset(), QStringLiteral("Start only"));
            QVERIFY(shift.savePreset(QStringLiteral("postprocessor"), QStringLiteral("TV")));
            shift.setTimingPreset(QStringLiteral("TV"));
            QVERIFY(!shift.savePreset(QStringLiteral("other"), QStringLiteral("TV")));
        }
        SettingsStore store(file);
        store.set("shiftTimes.profiles", QStringList{QStringLiteral("Late: Time: 9000")});
        ui::ShiftTimesController shift(store);
        QCOMPARE(shift.shiftPresetNames(), QStringList{QStringLiteral("Start only")});
        QCOMPARE(shift.postprocessorPresetNames(), QStringList{QStringLiteral("TV")});
        QCOMPARE(shift.shiftPreset(), QStringLiteral("Start only"));
        QCOMPARE(shift.postprocessorPreset(), QStringLiteral("TV"));
        QCOMPARE(shift.timingPreset(), QStringLiteral("TV"));
        QVERIFY(shift.renamePreset(QStringLiteral("postprocessor"), QStringLiteral("TV"), QStringLiteral("Fansub TV")));
        QCOMPARE(shift.timingPreset(), QStringLiteral("Fansub TV"));
        QVERIFY(shift.deletePreset(QStringLiteral("postprocessor"), QStringLiteral("Fansub TV")));
        QVERIFY(shift.timingPreset().isEmpty());
        QVERIFY(shift.postprocessorPreset().isEmpty());
    }
};

QTEST_GUILESS_MAIN(SettingsStoreTests)
#include "settings_store_tests.moc"
