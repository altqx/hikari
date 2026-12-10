#include "hikari/app/crash_report.h"

#include "hikari/app/analytics.h"
#include "settings_store.h"

#include <QJsonArray>
#include <QLocale>
#include <QRegularExpression>
#include <QSysInfo>
#include <QUuid>
#include <QtVersion>

#include <algorithm>

namespace hikari::app::report {

namespace {

const QString kExtensions = QStringLiteral(
    "ass|ssa|srt|sub|idx|sup|vtt|sbv|smi|ttml|txt|mkv|mp4|m4v|avi|mov|webm|wmv|m2ts|mts|ts|flv|ogm|ogv|mpg|mpeg|vob|"
    "y4m|avs|vpy|wav|mp3|flac|aac|m4a|ogg|oga|opus|ac3|eac3|dts|mka|wma|w64|lua|moon|ttf|otf|ttc|pfb|woff2?|png|"
    "jpe?g|bmp|gif|webp|zip|7z|rar|json|ini|log|xml|pdf|md|cfg|hikarisub|aegisub|kf|wwxd|xvid|qp");
const QString kPathStart = QStringLiteral(R"((?:(?<![\w.\\/])[A-Za-z]:[\\/]|\\\\[^\\\s]+\\|(?<![\w.:/~\\])~?/)(?=\S))");

const QList<std::pair<QChar, QChar>> kQuotes{{u'\u201C', u'\u201D'}, {u'"', u'"'},   {u'\u2018', u'\u2019'},
                                              {u'\u00AB', u'\u00BB'}, {u'\u300C', u'\u300D'}, {u'\u300E', u'\u300F'},
                                              {u'\'', u'\''}};

QString fileNameOf(const QString &path)
{
    const qsizetype slash = std::max(path.lastIndexOf(u'/'), path.lastIndexOf(u'\\'));
    return path.mid(slash + 1);
}

QStringList longestFirst(const std::function<QStringList()> &texts)
{
    QStringList known = texts ? texts() : QStringList{};
    known.removeIf([](const QString &t) { return t.trimmed().size() < 4; });
    std::sort(known.begin(), known.end(), [](const QString &a, const QString &b) { return a.size() > b.size(); });
    return known;
}

QString plain(const QString &value)
{
    static const QRegularExpression ok(QStringLiteral("^[A-Za-z0-9_.+-]{1,32}$"));
    return ok.match(value).hasMatch() ? value : QStringLiteral("custom");
}

QString onOff(bool on)
{
    return on ? QStringLiteral("on") : QStringLiteral("off");
}

QString severityName(int level)
{
    return level == 2 ? QStringLiteral("Error") : level == 1 ? QStringLiteral("Warning") : QStringLiteral("Info");
}

QString padded(const QString &text, int width)
{
    return text.leftJustified(width, u' ');
}

QString hexAddress(quint64 value)
{
    return QStringLiteral("0x") + QString::number(value, 16);
}

}

QString Scrubber::placeholder(const QString &fileName)
{
    const QString key = fileName.toCaseFolded();
    auto it = m_files.find(key);
    if (it == m_files.end()) {
        const qsizetype dot = fileName.lastIndexOf(u'.');
        const QString ext = dot > 0 ? fileName.mid(dot + 1).toLower() : QString();
        QString name = QStringLiteral("file%1").arg(m_files.size() + 1);
        if (!ext.isEmpty() && plain(ext) == ext && ext.size() <= 10)
            name += u'.' + ext;
        it = m_files.insert(key, name);
    }
    return *it;
}

void Scrubber::setKnownTexts(std::function<QStringList()> texts, std::function<TextsKey()> textsKey)
{
    m_texts = std::move(texts);
    m_textsKey = std::move(textsKey);
    m_knownKey.reset();
    m_known.clear();
}

QStringList Scrubber::knownTexts()
{
    if (!m_textsKey)
        return longestFirst(m_texts);
    TextsKey key = m_textsKey();
    if (m_knownKey != key) {
        m_knownKey = std::move(key);
        m_known = longestFirst(m_texts);
    }
    return m_known;
}

QString Scrubber::scrub(const QString &input)
{
    QString text = input;
    const QStringList known = knownTexts();
    for (const QString &t : known)
        text.replace(t, QStringLiteral("\u2039text\u203A"));
    static const QRegularExpression fileUrl(QStringLiteral("file:/*(?=[A-Za-z]:|/)"), QRegularExpression::CaseInsensitiveOption);
    text.replace(fileUrl, QStringLiteral("/"));
    static const QRegularExpression pathToFile(kPathStart + QStringLiteral(R"([^\n\t"“”«»<>|]*?\.(?:)") + kExtensions +
                                                   QStringLiteral(R"()(?![A-Za-z0-9]))"),
                                               QRegularExpression::CaseInsensitiveOption);
    for (auto m = pathToFile.match(text); m.hasMatch(); m = pathToFile.match(text, m.capturedStart())) {
        const QString name = placeholder(fileNameOf(m.captured()));
        text.replace(m.capturedStart(), m.capturedLength(), name);
    }
    static const QRegularExpression folder(kPathStart + QStringLiteral(R"([^\s"“”«»<>|]+(?:[ \t]+[^\s"“”«»<>|/\\]*[/\\][^\s"“”«»<>|]*)*)"));
    text.replace(folder, QStringLiteral("\u2039folder\u203A"));
    if (m_names) {
        QStringList names = m_names();
        for (QString &n : names)
            n = fileNameOf(n);
        names.removeIf([](const QString &n) { return n.size() < 3; });
        std::sort(names.begin(), names.end(), [](const QString &a, const QString &b) { return a.size() > b.size(); });
        for (const QString &n : std::as_const(names))
            for (qsizetype at = text.indexOf(n, 0, Qt::CaseInsensitive); at >= 0;
                 at = text.indexOf(n, at, Qt::CaseInsensitive)) {
                const QString name = placeholder(n);
                text.replace(at, n.size(), name);
                at += name.size();
            }
    }
    // MUST KILL: the lookbehind is for speed; without it "----.q" backtracks quadratically.
    static const QRegularExpression bareFile(QStringLiteral(R"((?<![^\s"“”«»<>|/\\])(?!file\d+\.)[^\s"“”«»<>|/\\]+\.(?:)") +
                                                 kExtensions + QStringLiteral(R"()(?![A-Za-z0-9]))"),
                                             QRegularExpression::CaseInsensitiveOption);
    for (auto m = bareFile.match(text); m.hasMatch(); m = bareFile.match(text, m.capturedStart() + 1)) {
        const QString name = placeholder(m.captured());
        text.replace(m.capturedStart(), m.capturedLength(), name);
    }
    static const QRegularExpression placeholderOnly(QStringLiteral("^(file\\d+(\\.[a-z0-9]+)?|\u2039[a-z]+\u203A)$"));
    for (const auto &[open, close] : kQuotes) {
        qsizetype at = 0;
        while ((at = text.indexOf(open, at)) >= 0) {
            if (open == u'\'' && at > 0 && text.at(at - 1).isLetterOrNumber()) {
                ++at;
                continue;
            }
            const qsizetype end = text.indexOf(close, at + 1);
            if (end < 0)
                break;
            const QString inner = text.mid(at + 1, end - at - 1);
            if (inner.isEmpty() || placeholderOnly.match(inner).hasMatch()) {
                at = end + 1;
                continue;
            }
            static const QRegularExpression fontBefore(QStringLiteral("\\bfonts?\\s*$"), QRegularExpression::CaseInsensitiveOption);
            const bool font = fontBefore.match(text.left(at)).hasMatch();
            const QString with = font ? QStringLiteral("\u2039font\u203A") : QStringLiteral("\u2039text\u203A");
            text.replace(at + 1, inner.size(), with);
            at += with.size() + 2;
        }
    }
    return text;
}

System System::current(const QString &version, const QString &package, int screens, qreal scale, const QString &layout)
{
    System s;
    s.version = version;
    s.channel = version.contains(u'-') ? QStringLiteral("prerelease") : QStringLiteral("stable");
    s.package = package.isEmpty() ? QStringLiteral("build_tree") : package;
    s.os = Analytics::osId();
    static const QRegularExpression osVersion(QStringLiteral("^[A-Za-z0-9._-]{1,24}$"));
    s.osVersion = QSysInfo::productVersion();
    if (!osVersion.match(s.osVersion).hasMatch())
        s.osVersion = QStringLiteral("other");
    s.osName = osNameOf(QSysInfo::prettyProductName(), QSysInfo::productVersion(), QSysInfo::kernelType(),
                        QSysInfo::kernelVersion());
    s.arch = Analytics::archId();
    s.qtVersion = QString::fromLatin1(qVersion());
    s.screens = screens;
    s.scale = Analytics::scaleBucket(scale);
    s.layout = layout.isEmpty() ? QStringLiteral("custom") : plain(layout.toLower());
    return s;
}

QString System::osNameOf(const QString &product, const QString &version, const QString &kernelType,
                         const QString &kernelVersion)
{
    QString name = product.simplified();
    if (!version.isEmpty() && version != QLatin1String("unknown") && !name.contains(version))
        name += u' ' + version.simplified();
    if (kernelType == QLatin1String("linux")) {
        static const QRegularExpression majorMinor(QStringLiteral("^\\d+\\.\\d+"));
        const QString kernel = majorMinor.match(kernelVersion).captured();
        name += kernel.isEmpty() ? QStringLiteral(" (Linux)") : QStringLiteral(" (Linux %1)").arg(kernel);
    }
    return name.trimmed().left(80);
}

QList<Setting> settingsSummary(const ui::SettingsStore &settings)
{
    const auto number = [&](const char *id) { return QString::number(settings.integer(id)); };
    const QString language = settings.text("program.language");
    QList<Setting> out{
        {QStringLiteral("theme"), plain(settings.text("appearance.theme"))},
        {QStringLiteral("theme follows system"), onOff(settings.boolean("appearance.followSystem"))},
        {QStringLiteral("title bar"), plain(settings.text("appearance.titleBar"))},
        {QStringLiteral("language"), language.isEmpty() ? QStringLiteral("system") : plain(language)},
        {QStringLiteral("subtitle renderer"),
         settings.text("video.subtitleProvider").isEmpty() ? QStringLiteral("default")
                                                           : plain(settings.text("video.subtitleProvider"))},
        {QStringLiteral("video player"), number("video.playbackPlayer")},
        {QStringLiteral("audio output"), number("audio.outputHostApi")},
        {QStringLiteral("spellchecker"),
         settings.boolean("editor.spellchecker") ? QStringLiteral("on, ") + plain(settings.text("editor.dictionaryLanguage"))
                                                 : QStringLiteral("off")},
        {QStringLiteral("grammar check"), number("grammar.language")},
        {QStringLiteral("autosave"), QStringLiteral("every %1 edits, keep %2")
                                         .arg(number("editor.saveAfterCharacterCount"), number("autosave.maxFiles"))},
        {QStringLiteral("usage data"), onOff(settings.boolean("privacy.usageData"))},
        {QStringLiteral("always send crash reports"), onOff(settings.boolean("privacy.alwaysSendCrashReports"))},
    };
    return out;
}

namespace {

bool inApp(const crash::Frame &frame)
{
    static const QRegularExpression ours(QStringLiteral("^(lib)?hikari"), QRegularExpression::CaseInsensitiveOption);
    return ours.match(frame.module).hasMatch();
}

}

QString freezeFingerprint(const crash::Record &record)
{
    if (!record.freeze() || record.diagnosis.isEmpty())
        return {};
    QStringList parts{record.type, record.startup ? QStringLiteral("startup") : QStringLiteral("running"), record.diagnosis};
    const auto top = std::ranges::find_if(record.frames, inApp);
    if (record.diagnosis != QLatin1String(crash::kStarved) && top != record.frames.end())
        parts << top->module + u'+' + hexAddress(top->offset);
    return parts.join(u' ');
}

QString Report::kind() const
{
    if (!record)
        return QStringLiteral("issue");
    return record->freeze() ? QStringLiteral("freeze") : QStringLiteral("crash");
}

QString Report::recordText() const
{
    if (!record)
        return {};
    QStringList lines;
    if (record->slowStart())
        lines << QStringLiteral("Slow start")
              << QStringLiteral("  The window took %1 s to show, %2").arg(record->seconds).arg(record->version);
    else if (record->freeze())
        lines << QStringLiteral("Freeze")
              << QStringLiteral("  The window did not respond for %1 s, %2").arg(record->seconds).arg(record->version);
    else
        lines << QStringLiteral("Crash") << QStringLiteral("  %1 (%2) in %3").arg(record->type, record->mechanism, record->version);
    if (record->cpuMs && !record->diagnosis.isEmpty()) {
        QStringList measured{QStringLiteral("its thread ran %1 s").arg(double(*record->cpuMs) / 1000, 0, 'f', 1)};
        if (record->load)
            measured << QStringLiteral("load %1 per CPU").arg(*record->load, 0, 'f', 2);
        if (record->memoryStallMs)
            measured << QStringLiteral("memory stalls %1 s").arg(double(*record->memoryStallMs) / 1000, 0, 'f', 1);
        if (record->memoryLoad)
            measured << QStringLiteral("memory %1% in use").arg(*record->memoryLoad);
        lines << QStringLiteral("  %1: %2").arg(record->diagnosis, measured.join(QStringLiteral(", ")));
    }
    if (record->freeze())
        lines << QStringLiteral("  Main thread:");
    const auto add = [&lines](const QList<crash::Frame> &frames) {
        for (qsizetype i = 0; i < frames.size(); ++i)
            lines << QStringLiteral("  #%1 %2 +0x%3")
                         .arg(padded(QString::number(i), 2), padded(frames[i].module, 18),
                              QString::number(frames[i].offset, 16));
        if (frames.isEmpty())
            lines << QStringLiteral("  (no frames)");
    };
    add(record->frames);
    if (!record->renderFrames.isEmpty()) {
        lines << QStringLiteral("  Render thread:");
        add(record->renderFrames);
    }
    return lines.join(u'\n');
}

QString Report::systemText() const
{
    QString text = QStringLiteral("System\n  HikariSub %1 (%2) · %3\n  %4 · %5 · Qt %6 · %7 screen(s) at %8 · layout %9")
                       .arg(system.version, system.channel, system.package, system.osName, system.arch, system.qtVersion)
                       .arg(system.screens)
                       .arg(system.scale, system.layout);
    QStringList ai;
    for (const auto &[key, name] : {std::pair{"ai_component_version", "AI component"}, std::pair{"ai_runtime_version", "Bun"},
                                    std::pair{"ai_anthropic_version", "Anthropic"}, std::pair{"ai_openai_version", "OpenAI"},
                                    std::pair{"ai_google_version", "Google Gen AI"}})
        if (const QString version = system.ai.value(QLatin1String(key)).toString(); !version.isEmpty())
            ai << QLatin1String(name) + QLatin1Char(' ') + version;
    if (!ai.isEmpty())
        text += QStringLiteral("\n  ") + ai.join(QStringLiteral(" · "));
    if (!windows.isEmpty()) {
        QStringList parts{windows.size() == 1 ? QStringLiteral("1 window") : QStringLiteral("%1 windows").arg(windows.size())};
        for (qsizetype i = 0; i < windows.size(); ++i)
            parts << QStringLiteral("window %1%2: %3").arg(i + 1)
                         .arg(windows[i].active ? QStringLiteral(" (active)") : QString(),
                              windows[i].tabs == 1 ? QStringLiteral("1 tab") : QStringLiteral("%1 tabs").arg(windows[i].tabs));
        text += QStringLiteral("\n  ") + parts.join(QStringLiteral(" · "));
    }
    return text;
}

QJsonArray windowsJson(const QList<Window> &windows)
{
    QJsonArray out;
    for (const Window &w : windows)
        out.append(QJsonObject{{QStringLiteral("tabs"), w.tabs}, {QStringLiteral("active"), w.active}});
    return out;
}

QList<Window> windowsOf(const QJsonArray &json)
{
    QList<Window> out;
    for (const QJsonValue &v : json) {
        const QJsonObject w = v.toObject();
        out << Window{std::max(0, w.value(QStringLiteral("tabs")).toInt()), w.value(QStringLiteral("active")).toBool()};
    }
    return out;
}

QString Report::settingsText() const
{
    QStringList lines{QStringLiteral("Settings")};
    for (const Setting &s : settings)
        lines << QStringLiteral("  ") + padded(s.id, 26) + s.value;
    return lines.join(u'\n');
}

QString Report::logText() const
{
    QStringList lines{QStringLiteral("Log (last %1 lines)").arg(log.size())};
    for (const QString &l : log)
        lines << QStringLiteral("  ") + l;
    if (log.isEmpty())
        lines << QStringLiteral("  (empty)");
    return lines.join(u'\n');
}

QStringList boundLog(QStringList lines)
{
    if (lines.size() > kLogLines)
        lines = lines.mid(lines.size() - kLogLines);
    qsizetype total = 0;
    qsizetype first = lines.size();
    while (first > 0) {
        QString &line = lines[first - 1];
        if (line.size() > kLogLineChars)
            line = line.left(kLogLineChars - 1) + u'…';
        if (total + line.size() + 1 > kLogChars)
            break;
        total += line.size() + 1;
        --first;
    }
    return lines.mid(first);
}

QString Report::text(const QString &note) const
{
    QStringList parts;
    if (const QString n = note.trimmed().left(kNoteChars); !n.isEmpty())
        parts << QStringLiteral("Note\n  ") + QString(n).replace(u'\n', QStringLiteral("\n  "));
    if (record)
        parts << recordText();
    parts << systemText() << settingsText() << logText();
    return parts.join(QStringLiteral("\n\n"));
}

QJsonObject Report::exceptionProperties() const
{
    if (!record)
        return {};
    QJsonArray images;
    QList<quint64> imageBases;
    const auto exception = [&](const QString &type, const QList<crash::Frame> &stack) {
        QJsonArray frames;
        for (const crash::Frame &frame : stack) {
            QJsonObject f{{QStringLiteral("platform"), QStringLiteral("native")},
                          {QStringLiteral("module"), frame.module},
                          {QStringLiteral("offset"), hexAddress(frame.offset)}};
            if (!frame.debugId.isEmpty()) {
                f.insert(QStringLiteral("instruction_addr"), hexAddress(frame.base + frame.offset));
                f.insert(QStringLiteral("image_addr"), hexAddress(frame.base));
                if (!imageBases.contains(frame.base)) {
                    imageBases << frame.base;
                    images.append(QJsonObject{{QStringLiteral("code_file"), frame.module},
                                              {QStringLiteral("debug_id"), frame.debugId},
                                              {QStringLiteral("image_addr"), hexAddress(frame.base)}});
                }
            }
            frames.append(f);
        }
        return QJsonObject{
            {QStringLiteral("type"), type},
            {QStringLiteral("value"), type},
            {QStringLiteral("mechanism"),
             QJsonObject{{QStringLiteral("type"), record->mechanism}, {QStringLiteral("handled"), false}}},
            {QStringLiteral("stacktrace"),
             QJsonObject{{QStringLiteral("type"), QStringLiteral("raw")}, {QStringLiteral("frames"), frames}}}};
    };
    QJsonArray exceptions{exception(record->type, record->frames)};
    if (!record->renderFrames.isEmpty())
        exceptions.append(exception(QLatin1String(crash::kFreezeRenderThreadType), record->renderFrames));
    QJsonObject out{{QStringLiteral("$exception_list"), exceptions},
                    {QStringLiteral("$exception_level"), recovered ? QStringLiteral("error") : QStringLiteral("fatal")},
                    {QStringLiteral("crashed_version"), record->version},
                    {QStringLiteral("report_id"), id}};
    if (record->freeze()) {
        out.insert(QStringLiteral("freeze_seconds"), record->seconds);
        out.insert(QStringLiteral("freeze_phase"), record->startup ? QStringLiteral("startup") : QStringLiteral("running"));
        if (record->cpuMs)
            out.insert(QStringLiteral("freeze_cpu_ms"), *record->cpuMs);
        if (record->load)
            out.insert(QStringLiteral("freeze_load"), *record->load);
        if (record->memoryStallMs)
            out.insert(QStringLiteral("freeze_memory_stall_ms"), *record->memoryStallMs);
        if (record->memoryLoad)
            out.insert(QStringLiteral("freeze_memory_load"), *record->memoryLoad);
        if (!record->diagnosis.isEmpty()) {
            out.insert(QStringLiteral("freeze_diagnosis"), record->diagnosis);
            out.insert(QStringLiteral("$exception_fingerprint"), freezeFingerprint(*record));
        }
        if (freezesSkipped > 0) {
            out.insert(QStringLiteral("freezes_skipped"), freezesSkipped);
            out.insert(QStringLiteral("longest_skipped_seconds"), longestSkippedSeconds);
        }
    }
    if (!images.isEmpty())
        out.insert(QStringLiteral("$debug_images"), images);
    return out;
}

QJsonObject Report::reportProperties(const QString &note) const
{
    QJsonObject settingsJson;
    for (const Setting &s : settings)
        settingsJson.insert(s.id, s.value);
    QJsonObject out{{QStringLiteral("report_id"), id},
                    {QStringLiteral("kind"), kind()},
                    {QStringLiteral("version"), system.version},
                    {QStringLiteral("channel"), system.channel},
                    {QStringLiteral("$os"), system.os},
                    {QStringLiteral("$os_version"), system.osVersion},
                    {QStringLiteral("arch"), system.arch},
                    {QStringLiteral("package"), system.package},
                    {QStringLiteral("qt_version"), system.qtVersion},
                    {QStringLiteral("settings"), settingsJson},
                    {QStringLiteral("log"), log.join(u'\n')}};
    if (std::ranges::count(windows, true, &Window::active) == 1)
        out.insert(QStringLiteral("windows"), windowsJson(windows));
    for (auto it = system.ai.begin(); it != system.ai.end(); ++it)
        out.insert(it.key(), it.value());
    if (const QString n = note.trimmed().left(kNoteChars); !n.isEmpty())
        out.insert(QStringLiteral("note"), n);
    return out;
}

QJsonObject Report::toJson() const
{
    QJsonObject out{{QStringLiteral("id"), id},
                    {QStringLiteral("when"), when.toUTC().toString(Qt::ISODate)},
                    {QStringLiteral("exceptionSent"), exceptionSent},
                    {QStringLiteral("exceptionHeld"), exceptionHeld},
                    {QStringLiteral("freezesSkipped"), freezesSkipped},
                    {QStringLiteral("longestSkippedSeconds"), longestSkippedSeconds},
                    {QStringLiteral("recovered"), recovered},
                    {QStringLiteral("log"), QJsonArray::fromStringList(log)},
                    {QStringLiteral("windows"), windowsJson(windows)}};
    if (record) {
        const auto json = [](const QList<crash::Frame> &stack) {
            QJsonArray frames;
            for (const crash::Frame &f : stack) {
                QJsonArray frame{f.module, hexAddress(f.offset)};
                if (!f.debugId.isEmpty())
                    frame << hexAddress(f.base) << f.debugId;
                frames.append(frame);
            }
            return frames;
        };
        QJsonObject rec{{QStringLiteral("type"), record->type},
                        {QStringLiteral("mechanism"), record->mechanism},
                        {QStringLiteral("version"), record->version},
                        {QStringLiteral("seconds"), record->seconds},
                        {QStringLiteral("frames"), json(record->frames)}};
        if (!record->renderFrames.isEmpty())
            rec.insert(QStringLiteral("renderFrames"), json(record->renderFrames));
        if (record->startup)
            rec.insert(QStringLiteral("startup"), true);
        if (record->cpuMs)
            rec.insert(QStringLiteral("cpuMs"), *record->cpuMs);
        if (record->load)
            rec.insert(QStringLiteral("load"), *record->load);
        if (record->memoryStallMs)
            rec.insert(QStringLiteral("memoryStallMs"), *record->memoryStallMs);
        if (record->memoryLoad)
            rec.insert(QStringLiteral("memoryLoad"), *record->memoryLoad);
        if (!record->diagnosis.isEmpty())
            rec.insert(QStringLiteral("diagnosis"), record->diagnosis);
        out.insert(QStringLiteral("record"), rec);
    }
    return out;
}

std::optional<Report> Report::fromJson(const QJsonObject &json)
{
    Report r;
    r.id = json.value(QStringLiteral("id")).toString();
    if (QUuid::fromString(r.id).isNull())
        return std::nullopt;
    r.when = QDateTime::fromString(json.value(QStringLiteral("when")).toString(), Qt::ISODate);
    r.exceptionSent = json.value(QStringLiteral("exceptionSent")).toBool();
    r.exceptionHeld = json.value(QStringLiteral("exceptionHeld")).toBool();
    r.freezesSkipped = qMax(0, json.value(QStringLiteral("freezesSkipped")).toInt());
    r.longestSkippedSeconds = qMax(0, json.value(QStringLiteral("longestSkippedSeconds")).toInt());
    r.recovered = json.value(QStringLiteral("recovered")).toBool();
    for (const QJsonValue &l : json.value(QStringLiteral("log")).toArray())
        r.log << l.toString();
    r.log = boundLog(r.log);
    r.windows = windowsOf(json.value(QStringLiteral("windows")).toArray());
    const QJsonObject rec = json.value(QStringLiteral("record")).toObject();
    if (!rec.isEmpty()) {
        crash::Record record{rec.value(QStringLiteral("type")).toString(), rec.value(QStringLiteral("mechanism")).toString(),
                             rec.value(QStringLiteral("version")).toString(), {}, rec.value(QStringLiteral("seconds")).toInt()};
        static const QRegularExpression module(QStringLiteral("^[A-Za-z0-9_.+-]{1,80}$"));
        static const QRegularExpression address(QStringLiteral("^0x[0-9a-f]{1,16}$"));
        const auto stack = [](const QJsonArray &json) -> std::optional<QList<crash::Frame>> {
            QList<crash::Frame> frames;
            for (const QJsonValue &f : json) {
                const QJsonArray parts = f.toArray();
                const QString name = parts.at(0).toString();
                const QString offset = parts.at(1).toString();
                if ((parts.size() != 2 && parts.size() != 4) || !module.match(name).hasMatch() ||
                    !address.match(offset).hasMatch())
                    return std::nullopt;
                crash::Frame frame{name, offset.mid(2).toULongLong(nullptr, 16)};
                if (parts.size() == 4) {
                    const QString base = parts.at(2).toString();
                    const QString debugId = parts.at(3).toString();
                    if (name == QLatin1String("other") || !address.match(base).hasMatch() ||
                        !crash::debugIdPattern().match(debugId).hasMatch())
                        return std::nullopt;
                    frame.base = base.mid(2).toULongLong(nullptr, 16);
                    frame.debugId = debugId;
                }
                frames.append(frame);
            }
            if (frames.size() > crash::kMaxFrames)
                return std::nullopt;
            return frames;
        };
        const auto frames = stack(rec.value(QStringLiteral("frames")).toArray());
        const auto renderFrames = stack(rec.value(QStringLiteral("renderFrames")).toArray());
        if (!frames || !renderFrames || (!record.freeze() && !renderFrames->isEmpty()))
            return std::nullopt;
        record.frames = *frames;
        record.renderFrames = *renderFrames;
        if (record.freeze()) {
            record.startup = rec.value(QStringLiteral("startup")).toBool();
            const auto count = [&rec](const char *key) -> std::optional<qint64> {
                const QJsonValue v = rec.value(QLatin1String(key));
                return v.isDouble() && v.toDouble() >= 0 && v.toDouble() <= 1e9 ? std::optional(qint64(v.toDouble())) : std::nullopt;
            };
            record.cpuMs = count("cpuMs");
            record.memoryStallMs = count("memoryStallMs");
            if (const auto load = rec.value(QStringLiteral("load")); load.isDouble() && load.toDouble() >= 0 && load.toDouble() < 1e4)
                record.load = load.toDouble();
            if (const auto memory = count("memoryLoad"); memory && *memory <= 100)
                record.memoryLoad = int(*memory);
            const QString diagnosis = rec.value(QStringLiteral("diagnosis")).toString();
            if (diagnosis == QLatin1String(crash::kBusy) || diagnosis == QLatin1String(crash::kStarved) ||
                diagnosis == QLatin1String(crash::kBlocked))
                record.diagnosis = diagnosis;
        }
        r.record = record;
    }
    return r;
}

QString Issue::templateFile(Kind kind)
{
    switch (kind) {
    case Feature: return QStringLiteral("feature.yml");
    case Question: return QStringLiteral("question.yml");
    case Bug: break;
    }
    return QStringLiteral("bug.yml");
}

QUrl Issue::newIssueBase()
{
    return QUrl(QStringLiteral("https://github.com/altqx/hikari/issues/new"));
}

QString Issue::markdown() const
{
    static const QHash<QString, QString> headings{
        {QStringLiteral("what-happened"), QStringLiteral("What happened")},
        {QStringLiteral("steps"), QStringLiteral("Steps to reproduce")},
        {QStringLiteral("expected"), QStringLiteral("What you expected")},
        {QStringLiteral("crash-report"), QStringLiteral("Crash or freeze report")},
        {QStringLiteral("wanted"), QStringLiteral("What you’d like")},
        {QStringLiteral("why"), QStringLiteral("What it would help with")},
        {QStringLiteral("question"), QStringLiteral("Your question")},
        {QStringLiteral("system"), QStringLiteral("System and settings")},
        {QStringLiteral("log"), QStringLiteral("Log excerpt")},
    };
    QStringList parts;
    if (!title.isEmpty())
        parts << QStringLiteral("## ") + title;
    for (const auto &[id, value] : fields) {
        if (value.trimmed().isEmpty())
            continue;
        const bool code = id == QLatin1String("crash-report") || id == QLatin1String("system") || id == QLatin1String("log");
        parts << QStringLiteral("### ") + headings.value(id, id) + u'\n' +
                     (code ? QStringLiteral("```\n") + value + QStringLiteral("\n```") : value);
    }
    return parts.join(QStringLiteral("\n\n"));
}

Issue::Link Issue::link(int maxLength) const
{
    const auto item = [](const QString &key, const QString &value) {
        return key.toLatin1() + '=' + QUrl::toPercentEncoding(value);
    };
    const QByteArray base = newIssueBase().toEncoded() + '?' + item(QStringLiteral("template"), templateFile(kind)) + '&' +
                            item(QStringLiteral("title"), title);
    QByteArray full = base;
    for (const auto &[id, value] : fields)
        if (!value.trimmed().isEmpty())
            full += '&' + item(id, value);
    if (full.size() > maxLength)
        return {QUrl::fromEncoded(base, QUrl::StrictMode), false};
    return {QUrl::fromEncoded(full, QUrl::StrictMode), true};
}

Issue Issue::fromReport(const Report &report, const QString &note)
{
    Issue issue;
    issue.kind = Bug;
    if (report.record)
        issue.title = report.record->slowStart()
                          ? QStringLiteral("Slow start: the window took %1 s to show in %2")
                                .arg(report.record->seconds)
                                .arg(report.system.version)
                      : report.record->freeze()
                          ? QStringLiteral("Freeze: the window did not respond for %1 s in %2")
                                .arg(report.record->seconds)
                                .arg(report.system.version)
                          : QStringLiteral("Crash: %1 in %2").arg(report.record->type, report.system.version);
    issue.fields = {{QStringLiteral("what-happened"), note.trimmed()},
                    {QStringLiteral("crash-report"), report.recordText()},
                    {QStringLiteral("system"), report.systemText() + QStringLiteral("\n\n") + report.settingsText()},
                    {QStringLiteral("log"), report.log.join(u'\n')}};
    return issue;
}

}
