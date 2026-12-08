#pragma once

#include "hikari/app/crash_record.h"

#include <QDateTime>
#include <QHash>
#include <QJsonArray>
#include <QJsonObject>
#include <QList>
#include <QString>
#include <QStringList>
#include <QUrl>

#include <cstdint>
#include <functional>
#include <optional>
#include <vector>

namespace hikari::ui {
class SettingsStore;
}

namespace hikari::app::report {

class Scrubber {
public:
    using TextsKey = std::vector<std::uint64_t>;

    // Called at each scrub(): the open files' names.
    void setKnownNames(std::function<QStringList()> names) { m_names = std::move(names); }
    /// The open files' Lines' texts. `textsKey` must change whenever `texts` might give something else; while it
    /// stays the same, `texts` is not called again. Without a key, `texts` is called at each scrub().
    void setKnownTexts(std::function<QStringList()> texts, std::function<TextsKey()> textsKey = {});

    QString scrub(const QString &text);

private:
    QString placeholder(const QString &fileName);
    const QStringList &knownTexts();

    std::function<QStringList()> m_names;
    std::function<QStringList()> m_texts;
    std::function<TextsKey()> m_textsKey;
    std::optional<TextsKey> m_knownKey;
    QStringList m_known;
    QHash<QString, QString> m_files;
};

struct System {
    QString version;
    QString channel;  // stable, prerelease
    QString package;  // installer, portable, appimage, deb, rpm, aur, build_tree
    QString os;       // windows, linux, other
    QString osVersion;
    QString osName;   // for people: "Omarchy 4.0.0 (Linux 7.2)", "Windows 11 Version 24H2"
    QString arch;
    QString qtVersion;
    int screens = 1;
    QString scale;    // Analytics::scaleBucket
    QString layout;   // a preset's id, "saved" or "custom"
    QJsonObject ai;   // Analytics::kAiVersionProperties; empty with AI off

    static System current(const QString &version, const QString &package, int screens, qreal scale,
                          const QString &layout);
    static QString osNameOf(const QString &product, const QString &version, const QString &kernelType,
                            const QString &kernelVersion);
};

struct Setting {
    QString id;
    QString value;
};
// Ids and values from a closed list; any other value is "custom".
QList<Setting> settingsSummary(const ui::SettingsStore &settings);

struct Window {
    int tabs = 0;
    bool active = false;
    bool operator==(const Window &) const = default;
};
QJsonArray windowsJson(const QList<Window> &windows);
QList<Window> windowsOf(const QJsonArray &json);

constexpr int kLogLines = 200;
constexpr int kLogChars = 64 * 1024;
constexpr int kLogLineChars = 1000;
constexpr int kNoteChars = 4000;
// The last kLogLines of lines, within kLogChars in all, each cut at kLogLineChars.
QStringList boundLog(QStringList lines);

// A freeze's $exception_fingerprint: type, phase, diagnosis and the top frame in HikariSub's own modules. A starved
// freeze leaves the frame out, so each phase's starved freezes group as one issue. Empty without a diagnosis.
QString freezeFingerprint(const crash::Record &record);

struct Report {
    QString id;                         // a UUID, shared by its events
    std::optional<crash::Record> record; // none: an issue report
    QDateTime when;                     // when it crashed or froze
    System system;
    QList<Setting> settings;
    QList<Window> windows;              // in the order they were opened
    QStringList log;                    // scrubbed, oldest first
    bool exceptionSent = false;         // usage data sent its $exception already
    bool exceptionHeld = false;         // a freeze the session's send limit keeps from sending its $exception
    int freezesSkipped = 0;             // freezes held back since the last $exception sent
    int longestSkippedSeconds = 0;
    bool recovered = false;             // a freeze the window came back from

    QString kind() const; // crash, freeze or issue
    QString text(const QString &note) const;
    QString recordText() const;
    QString systemText() const;
    QString settingsText() const;
    QString logText() const;

    // PostHog's $exception and crash_report event properties.
    QJsonObject exceptionProperties() const;
    QJsonObject reportProperties(const QString &note) const;

    QJsonObject toJson() const;
    static std::optional<Report> fromJson(const QJsonObject &json);
};

struct Issue {
    enum Kind { Bug, Feature, Question };
    Kind kind = Bug;
    QString title;
    // By form field id (.github/ISSUE_TEMPLATE: bug.yml, feature.yml, question.yml).
    QList<std::pair<QString, QString>> fields;

    static QString templateFile(Kind kind);
    QString markdown() const;
    // Over maxLength the link holds the title only and complete is false.
    struct Link {
        QUrl url;
        bool complete = true;
    };
    Link link(int maxLength = kMaxLinkLength) const;
    static constexpr int kMaxLinkLength = 8000;
    static QUrl newIssueBase();

    static Issue fromReport(const Report &report, const QString &note);
};

}
