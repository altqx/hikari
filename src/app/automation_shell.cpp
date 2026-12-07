#include "hikari/app/automation_shell.h"

#include "hikari/application/automation_registry.h"
#include "hikari/application/script_resolution.h"
#include "hikari/backends/desktop_handoff.h"
#include "hikari/backends/helper_protocol.h"
#include "hikari/backends/karaoke_preview_runner.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QLocale>
#include <QRegularExpression>
#include <QTimer>
#include <QUrl>

#include <algorithm>
#include <chrono>
#include <numeric>
#include <ranges>
#include <string_view>
#include <absl/container/flat_hash_set.h>

namespace hikari::app {

namespace {

using application::HostServiceReply;

constexpr std::chrono::milliseconds kMacroCheckBudget{500};

std::vector<std::string> buttonLabels(const application::DialogRequest &request)
{
    if (request.buttons.empty())
        return {"OK", "Cancel"};
    std::vector<std::string> labels;
    for (std::string label : request.buttons) {
        std::erase(label, '&');
        labels.push_back(std::move(label));
    }
    return labels;
}

std::vector<api::DialogControlInfo> controlsOf(const application::DialogRequest &request)
{
    std::vector<api::DialogControlInfo> out;
    for (const application::DialogControl &c : request.controls) {
        if (application::dialogValueType(c.kind) == application::DialogValueType::None)
            continue;
        api::DialogControlInfo info{c.name, c.kind, c.kind == "checkbox" ? c.label : std::string(), c.hint, {}, {}, {}, {}};
        if (c.kind == "dropdown")
            info.items = c.items;
        if (c.kind == "intedit") {
            if (c.intMin != INT_MIN)
                info.min = c.intMin;
            if (c.intMax != INT_MAX)
                info.max = c.intMax;
        } else if (c.kind == "floatedit") {
            if (c.numberMin != -DBL_MAX)
                info.min = c.numberMin;
            if (c.numberMax != DBL_MAX)
                info.max = c.numberMax;
            info.step = c.step;
        }
        out.push_back(std::move(info));
    }
    return out;
}

bool answersDialog(const api::DialogAnswer &answer, const application::DialogRequest &request, const std::string &key)
{
    if (!answer.key.empty())
        return answer.key == key;
    const auto controls = controlsOf(request);
    return std::ranges::equal(answer.controls, controls, [](const api::DialogControlInfo &a, const api::DialogControlInfo &b) {
        return a.kind == b.kind && a.name == b.name;
    });
}

std::string buttonLabel(const application::DialogRequest &request, int pressed)
{
    const auto labels = buttonLabels(request);
    return pressed >= 0 && std::size_t(pressed) < labels.size() ? labels[std::size_t(pressed)] : std::string();
}

int buttonIndex(const application::DialogRequest &request, std::string label)
{
    std::erase(label, '&');
    const auto labels = buttonLabels(request);
    const auto at = std::ranges::find(labels, label);
    return label.empty() || at == labels.end() ? -1 : int(at - labels.begin());
}

bool windowsPaths()
{
#ifdef _WIN32
    return true;
#else
    return false;
#endif
}

QString absoluteScript(const std::string &script)
{
    return QDir::toNativeSeparators(QDir::cleanPath(QFileInfo(QString::fromStdString(script)).absoluteFilePath()));
}

application::AutomationFolders folders(const AutomationShell::Paths &paths)
{
    const auto native = [](const QString &dir) { return QDir::toNativeSeparators(dir).toStdString(); };
    return application::automationFolders(native(paths.automationDir),
                                          paths.userAutomationDir.isEmpty() ? std::string() : native(paths.userAutomationDir),
                                          windowsPaths());
}

QString megabytes(std::size_t bytes)
{
    return QLocale().toString(double(bytes) / (1 << 20), 'f', 1);
}

QString macroLimitMegabytes()
{
    return QLocale().toString(static_cast<int>(backends::helper::kMaxPayload >> 20));
}

QString sharedIncludes(const AutomationShell::Paths &paths)
{
    QStringList dirs;
    for (const auto &dir : folders(paths).include)
        dirs << QString::fromStdString(dir);
    return dirs.join(QLatin1Char('\n'));
}

class MediaAdapter : public application::MacroMediaPort {
public:
    MediaAdapter(AutomationShell::VideoSource video, application::DocumentFiles &files, application::Workspace &workspace)
        : m_video(std::move(video)), m_files(files), m_workspace(workspace)
    {
    }
    std::optional<std::int64_t> frameFromMs(std::int64_t ms) const override
    {
        const auto &s = m_video().session();
        if (s.state() != application::VideoSession::State::Ready)
            return std::nullopt;
        int frame = 0;
        for (int i = 0; i < s.frameCount(); ++i) {
            const auto start = s.frameStart(i);
            if (!start || start->microseconds() > ms * 1000)
                break;
            frame = i;
        }
        return frame;
    }
    std::optional<std::int64_t> msFromFrame(std::int64_t frame) const override
    {
        const auto &s = m_video().session();
        if (s.state() != application::VideoSession::State::Ready || s.frameCount() == 0)
            return std::nullopt;
        const auto start = s.frameStart(static_cast<int>(std::clamp<std::int64_t>(frame, 0, s.frameCount() - 1)));
        return start ? std::optional<std::int64_t>(start->microseconds() / 1000) : std::nullopt;
    }
    std::optional<VideoSize> videoSize() const override
    {
        const auto frame = m_video().session().lastFrame();
        if (m_video().session().state() != application::VideoSession::State::Ready || !frame)
            return std::nullopt;
        const auto geometry = m_video().session().sourceGeometry();
        const int g = std::gcd(geometry.width, geometry.height);
        return VideoSize{geometry.width, geometry.height, geometry.width / g, geometry.height / g};
    }
    std::optional<std::vector<std::int64_t>> keyframes() const override
    {
        const auto &s = m_video().session();
        if (s.state() != application::VideoSession::State::Ready)
            return std::nullopt;
        return std::vector<std::int64_t>(s.keyframes().begin(), s.keyframes().end());
    }
    void frame(std::int64_t index, bool withSubtitles, std::function<void(std::optional<Frame>)> reply) override
    {
        m_video().session().requestFrame(static_cast<int>(index), withSubtitles,
                                       [reply](std::shared_ptr<const application::IndexedFrame> f) {
                                           if (!f)
                                               return reply(std::nullopt);
                                           Frame out{f->width, f->height, {}};
                                           out.bgra.resize(static_cast<std::size_t>(f->width) * f->height * 4);
                                           for (int y = 0; y < f->height; ++y)
                                               std::copy_n(f->bgra.data() + static_cast<std::size_t>(y) * f->stride,
                                                           static_cast<std::size_t>(f->width) * 4,
                                                           out.bgra.data() + static_cast<std::size_t>(y) * f->width * 4);
                                           reply(std::move(out));
                                       });
    }
    bool smallFrames(const SmallFramesRequest &request, std::function<void(std::optional<SmallFrames>)> reply) override
    {
        auto &session = m_video().session();
        if (session.state() != application::VideoSession::State::Ready)
            return false;
        session.requestShrunkFrames(static_cast<int>(request.from), static_cast<int>(request.to), static_cast<int>(request.stride),
                                    request.maxEdge, request.luma,
                                    [reply](std::optional<application::IndexedSourcePort::ShrunkFrames> frames) {
                                        if (!frames)
                                            return reply(std::nullopt);
                                        reply(SmallFrames{frames->width, frames->height, std::move(frames->pixels)});
                                    });
        return true;
    }
    // Aegisub's get_audio_selection gives the current Line's times, not the audio box's selection.
    std::optional<std::pair<std::int64_t, std::int64_t>> audioSelection() const override
    {
        const application::AudioBox *box = audioBox ? audioBox() : nullptr;
        if (!box || !box->isOpen())
            return std::nullopt;
        const auto target = m_workspace.editingTarget();
        const auto *session = target ? m_files.session(*target) : nullptr;
        if (!session || !session->selection().active)
            return std::nullopt;
        // MUST KILL: reads the draft's times because previews run before Apply commits it
        if (const auto draft = session->draftRecord(); draft && draft->id == *session->selection().active)
            return std::pair<std::int64_t, std::int64_t>{draft->start.value.microseconds() / 1000,
                                                         draft->end.value.microseconds() / 1000};
        for (const auto *line : session->document().lines())
            if (line->id == *session->selection().active)
                return std::pair<std::int64_t, std::int64_t>{line->start.value.microseconds() / 1000,
                                                             line->end.value.microseconds() / 1000};
        return std::nullopt;
    }
    std::optional<Project> project() const override
    {
        Project p;
        p.videoFrameShown = m_video().session().reportedFrame().value_or(0);
        p.videoFile = m_video().session().path();
        if (const application::AudioBox *box = audioBox ? audioBox() : nullptr; box && box->isOpen())
            p.audioFile = box->path();
        if (keyframesFile)
            p.keyframesFile = keyframesFile();
        if (timecodesFile)
            p.timecodesFile = timecodesFile();
        if (videoZoom)
            p.videoZoom = videoZoom();
        return p;
    }
    std::optional<std::string> fileName() const override
    {
        const auto target = m_workspace.editingTarget();
        const auto destination = target ? m_files.destination(*target) : std::nullopt;
        if (!destination || destination->value.empty())
            return std::nullopt;
        return QFileInfo(QString::fromStdString(destination->value)).fileName().toStdString();
    }
    std::optional<const application::DisplayAudio *> peakAudio() const override
    {
        const application::AudioBox *box = audioBox ? audioBox() : nullptr;
        if (!box || !box->isOpen())
            return std::nullopt;
        return box->audio();
    }
    std::optional<application::AegisubFrameTimes> frameTimes() const override { return m_video().session().aegisubFrameTimes(); }
    // MUST KILL: the video path, frame count and frame-times serial stand in for the frame times
    std::string state() const
    {
        const auto &s = m_video().session();
        std::string out = s.path() + '\n' + std::to_string(static_cast<int>(s.state())) + ' ' +
                          std::to_string(s.frameCount()) + " times " + std::to_string(s.frameTimesSerial());
        if (const auto size = videoSize())
            out += " size " + std::to_string(size->width) + 'x' + std::to_string(size->height);
        if (const auto frames = keyframes())
            out += " keyframes " + std::to_string(frames->size()) + ' ' +
                   std::to_string(std::hash<std::string_view>{}(
                       std::string_view(reinterpret_cast<const char *>(frames->data()),
                                        frames->size() * sizeof(std::int64_t))));
        if (const auto selection = audioSelection())
            out += " audio " + std::to_string(selection->first) + '-' + std::to_string(selection->second);
        out += " frame " + std::to_string(project()->videoFrameShown) + '\n';
        const auto target = m_workspace.editingTarget();
        if (const auto destination = target ? m_files.destination(*target) : std::nullopt)
            out += destination->value;
        return out;
    }

    std::function<const application::AudioBox *()> audioBox;
    std::function<std::string()> keyframesFile;
    std::function<std::string()> timecodesFile;
    std::function<double()> videoZoom;

private:
    AutomationShell::VideoSource m_video;
    application::DocumentFiles &m_files;
    application::Workspace &m_workspace;
};

class EditorAdapter : public application::EditorPort {
public:
    EditorAdapter(AutomationShell::EditorSource editor, AutomationShell::ShellSource shell,
                  application::DocumentFiles &files, application::Workspace &workspace)
        : m_editor(std::move(editor)), m_shell(std::move(shell)), m_files(files), m_workspace(workspace)
    {
    }
    std::optional<std::pair<std::int64_t, std::int64_t>> selection() const override
    {
        if (!m_editor().hasLine())
            return std::nullopt;
        const auto [start, end] = m_editor().fieldSelection();
        return std::pair<std::int64_t, std::int64_t>{start, end};
    }
    void setSelection(std::int64_t start, std::int64_t end) override
    {
        m_editor().selectInField(static_cast<int>(start), static_cast<int>(end));
    }
    bool modified() const override
    {
        const auto target = m_workspace.editingTarget();
        auto *session = target ? m_files.session(*target) : nullptr;
        return session && session->draftLine().has_value();
    }
    void setStatusText(const std::string &text) override { m_shell().setStatusText(QString::fromStdString(text)); }

private:
    AutomationShell::EditorSource m_editor;
    AutomationShell::ShellSource m_shell;
    application::DocumentFiles &m_files;
    application::Workspace &m_workspace;
};

class ResolutionAdapter : public application::ScriptResolutionPort {
public:
    using Reply = std::function<void(std::optional<application::Resolution>)>;
    using Resolve = std::function<void(const application::ScriptResolutionRequest &, Reply)>;
    ResolutionAdapter(Resolve resolve, std::function<void()> withdraw)
        : m_resolve(std::move(resolve)), m_withdraw(std::move(withdraw))
    {
    }
    void resolve(const application::ScriptResolutionRequest &request, Reply reply) override
    {
        m_resolve(request, std::move(reply));
    }
    void withdraw() override { m_withdraw(); }

private:
    Resolve m_resolve;
    std::function<void()> m_withdraw;
};

QString refusalText(const application::MacroApplyFailure &failure)
{
    switch (failure.refusal.value_or(application::CommandRefusal::Invalid)) {
    case application::CommandRefusal::StaleRevision:
        return QCoreApplication::translate("HikariSub.Automation", "The document changed while the macro ran; nothing was changed.");
    case application::CommandRefusal::Protected:
        return QCoreApplication::translate("HikariSub.Automation", "The protected reference can’t be changed.");
    default: return QCoreApplication::translate("HikariSub.Automation", "The macro’s changes could not be applied; nothing was changed.");
    }
}

}

class AutomationShell::Templater final : public application::KaraokeTemplaterPort {
public:
    explicit Templater(AutomationShell &shell)
        : m_shell(shell), m_runner(shell.m_paths.helper, sharedIncludes(shell.m_paths))
    {
        m_runner.setServiceHandler([this](const application::HostServiceRequest &r,
                                          backends::LuaScriptHost::ServiceReply reply) {
            m_shell.m_router.handle(r, std::move(reply));
        });
    }

    std::string path() const
    {
        for (const auto &s : m_shell.m_manager.scripts())
            if (application::isBuiltinScript(s.path) &&
                (s.state == application::ScriptStatus::State::Ready ||
                 s.state == application::ScriptStatus::State::Running) &&
                s.info.macros.size() >= 2)
                return s.path;
        return {};
    }
    void update() { m_runner.setScript(QString::fromStdString(path())); }

    bool available() const override { return m_runner.ready() && !path().empty(); }
    void preview(const application::MacroSnapshot &snapshot, PreviewDone done) override
    {
        m_runner.run(snapshot, std::move(done));
    }
    void cancelPreview() override { m_runner.cancel(); }
    bool apply(bool selectedOnly) override
    {
        const std::string script = path();
        return !script.empty() && m_shell.run(script, selectedOnly ? 1 : 0, RunOrigin::Menu);
    }
    backends::KaraokePreviewRunner &runner() { return m_runner; }

private:
    AutomationShell &m_shell;
    backends::KaraokePreviewRunner m_runner;
};

AutomationShell::AutomationShell(Paths paths, application::DocumentFiles &files, application::Workspace &workspace,
                                 EditorSource editor, VideoSource video, ShellSource shell,
                                 application::IndexedSourcePort &, QObject *parent)
    : QObject(parent), m_paths(std::move(paths)), m_files(files), m_workspace(workspace), m_editor(std::move(editor)),
      m_video(video), m_shell(std::move(shell)),
      m_manager(m_paths.helper, sharedIncludes(m_paths))
{
    for (const auto &dir : folders(m_paths).made)
        QDir().mkpath(QDir::fromNativeSeparators(QString::fromStdString(dir)));
    m_media = std::make_unique<MediaAdapter>(video, files, workspace);
    m_editorPort = std::make_unique<EditorAdapter>(m_editor, m_shell, files, workspace);
    m_router.setMedia(m_media.get());
    m_router.setEditor(m_editorPort.get());
    m_router.setClipboard(&m_clipboard);
    m_router.setTextMeasure(&m_measure);
    m_router.setGlyphOutlines(&m_glyphs);
    m_router.setFilePicker(&m_picker);
    m_resolutionPort = std::make_unique<ResolutionAdapter>(
        [this](const application::ScriptResolutionRequest &request, ResolutionAdapter::Reply reply) {
            resolveScriptResolution(request, std::move(reply));
        },
        [this] { m_resolutionPrompt.withdraw(); });
    m_router.setScriptResolution(m_resolutionPort.get());
    m_router.setPathContext([this] {
        application::AutomationPathContext c;
        c.automationDir = QDir::toNativeSeparators(m_paths.automationDir).toStdString();
        if (!m_paths.userAutomationDir.isEmpty())
            c.userAutomationDir = QDir::toNativeSeparators(m_paths.userAutomationDir).toStdString();
        c.dictionaryDir = QDir::toNativeSeparators(QDir(m_paths.automationDir).filePath(QStringLiteral("../Dictionary")))
                              .toStdString();
        const auto target = m_workspace.editingTarget();
        if (const auto destination = target ? m_files.destination(*target) : std::nullopt)
            c.subtitlePath = QDir::toNativeSeparators(QString::fromStdString(destination->value)).toStdString();
        c.videoPath = m_video().session().path();
#ifdef _WIN32
        c.windows = true;
#endif
        return c;
    });
    m_manager.setCompileCache(m_paths.compileCache);
    m_manager.setServiceHandler([this](const application::HostServiceRequest &r, backends::LuaScriptHost::ServiceReply reply) {
        m_router.handle(r, std::move(reply));
    });
    m_dialogs.setMemory(&m_dialogMemory);
    m_manager.setDialogHandler([this](const application::DialogRequest &request, backends::LuaScriptHost::DialogReply reply) {
        presentDialog(request, std::move(reply));
    });
    connect(&m_manager, &backends::AutomationManager::runFinished, this, [this] { m_router.withdraw(); });
    connect(&m_manager, &backends::AutomationManager::runFinished, this, &AutomationShell::finished);
    connect(&m_manager, &backends::AutomationManager::checkFinished, this, &AutomationShell::takeChecks);
    connect(&m_manager, &backends::AutomationManager::changed, this, &AutomationShell::progressChanged);
    connect(&m_manager, &backends::AutomationManager::changed, this, &AutomationShell::continueLastScript);
    connect(&m_manager, &backends::AutomationManager::changed, this, &AutomationShell::dropBuiltinClashes,
            Qt::QueuedConnection);
    connect(&m_manager, &backends::AutomationManager::logged, this,
            [this](const QString &, const QString &text, int level) { runLogged(text, level); });
    connect(&m_manager, &backends::AutomationManager::progressChanged, this,
            [this](const QString &, double p) { runProgress(p); });
    connect(&m_manager, &backends::AutomationManager::taskChanged, this,
            [this](const QString &, const QString &t) { runTaskText(t); });
    m_cardTimer.setSingleShot(true);
    connect(&m_manager, &backends::AutomationManager::macroStarted, this, [this](const QString &path) {
        if (!m_run || m_run->active != m_run->path || path.toStdString() != m_run->path)
            return;
        m_macroStarted = true;
        m_cardTimer.stop();
        updateCardTimer();
    });
    connect(&m_runs, &ui::AutomationRuns::removed, this, [this](int id) {
        if (id == m_runId && !running() && !m_cardState.isEmpty()) {
            m_cardState.clear();
            emit progressChanged();
        }
    });
    connect(&m_cardTimer, &QTimer::timeout, this, [this] {
        if (running() && !waitingForUser())
            showCard();
    });
    connect(&m_dialogs, &ui::AutomationDialogController::changed, this, &AutomationShell::updateCardTimer);
    connect(&m_picker, &ui::AutomationFilePickerController::changed, this, &AutomationShell::updateCardTimer);
    connect(&m_resolutionPrompt, &ui::ScriptResolutionPromptController::changed, this,
            &AutomationShell::updateCardTimer);
    connect(&m_manager, &backends::AutomationManager::titleChanged, this, [this](const QString &, const QString &t) {
        m_title = t.left(ui::AutomationRuns::kMaxText);
        emit progressChanged();
    });
    connect(&m_manager, &backends::AutomationManager::dialogWithdrawn, this, [this] { m_dialogs.withdraw(); });
    connect(&m_manager, &backends::AutomationManager::servicesWithdrawn, this, [this] { m_router.withdraw(); });
    m_manager.setIncludesFor([this](const std::string &script) { return includesFor(script); });
    m_managerController = std::make_unique<ui::AutomationManagerController>(*this);
    m_managerController->setDocumentScript([this](const std::string &path) {
        return std::ranges::find(m_documentScripts.scripts(), path) != m_documentScripts.scripts().end();
    });
    m_managerController->setAutoload(
        [this] {
            QStringList off;
            for (const QString &script : autoloadScripts())
                if (!autoloadEnabled(script) && !m_manager.host(script.toStdString()))
                    off << script;
            return off;
        },
        [this](const QString &script, bool enabled) { setAutoloadEnabled(script, enabled); });
    m_packages = std::make_unique<ScriptPackages>(*this, recommendedScripts());
}

void AutomationShell::runLogged(const QString &text, int level)
{
    if (m_log.size() < ui::AutomationRuns::kMaxChars)
        m_log += text.left(ui::AutomationRuns::kMaxChars - m_log.size());
    if (running() && !text.isEmpty()) {
        m_runs.append(m_runId, text, level);
        m_logged = true;
        if (m_run)
            showCard();
    }
    emit progressChanged();
}

void AutomationShell::runProgress(double percent)
{
    m_progress = percent;
    m_progressKnown = true;
    if (running())
        m_runs.setProgress(m_runId, percent);
    emit progressChanged();
}

void AutomationShell::runTaskText(const QString &text)
{
    m_taskText = text.left(ui::AutomationRuns::kMaxText);
    if (running())
        m_runs.setTask(m_runId, m_taskText);
    emit progressChanged();
}

QString AutomationShell::userAutomationRoot() const
{
    return m_paths.userAutomationDir.isEmpty() ? m_paths.automationDir : m_paths.userAutomationDir;
}

bool AutomationShell::runTask(const QString &title, const QString &script, TaskDone done)
{
    using Host = backends::LuaScriptHost;
    if (busy())
        return false;
    auto host = std::make_unique<Host>(m_paths.helper, script, sharedIncludes(m_paths));
    host->setCompileCache(m_paths.compileCache);
    Host *h = host.get();
    h->setServiceHandler([this](const application::HostServiceRequest &r, Host::ServiceReply reply) {
        m_router.handle(r, std::move(reply));
    });
    h->setDialogHandler([this](const application::DialogRequest &request, Host::DialogReply reply) {
        m_dialogs.present(m_title, request, std::move(reply));
    });
    connect(h, &Host::loaded, this, [this, h] {
        if (!h->run(0))
            endTask(Host::RunOutcome::Failed, h->lastError());
    });
    connect(h, &Host::loadFailed, this, [this](const QString &message) { endTask(Host::RunOutcome::Failed, message); });
    connect(h, &Host::unavailable, this, [this](const QString &reason) { endTask(Host::RunOutcome::HelperLost, reason); });
    connect(h, &Host::finished, this, &AutomationShell::endTask);
    connect(h, &Host::logged, this, &AutomationShell::runLogged);
    connect(h, &Host::progressChanged, this, &AutomationShell::runProgress);
    connect(h, &Host::taskChanged, this, &AutomationShell::runTaskText);
    connect(h, &Host::macroStarted, this, [this] {
        m_macroStarted = true;
        m_cardTimer.stop();
        updateCardTimer();
    });
    connect(h, &Host::dialogWithdrawn, this, [this] { m_dialogs.withdraw(); });
    connect(h, &Host::forceStopOffered, this, &AutomationShell::progressChanged);
    connect(h, &Host::servicesWithdrawn, this, [this] { m_router.withdraw(); });
    m_task = Task{std::move(host), std::move(done)};
    m_macroStarted = false;
    m_cardTimer.stop();
    m_cardLeft = m_cardDelay;
    m_title = title;
    m_taskText.clear();
    m_log.clear();
    m_lastMessage.clear();
    m_lastOutcome.clear();
    m_progress = 0;
    m_keepLog = false;
    m_problems = 0;
    m_logged = false;
    m_cancelling = false;
    m_progressKnown = false;
    m_cardState = QStringLiteral("notice");
    m_cardText.clear();
    m_runId = m_runs.begin(m_title, QStringLiteral("DependencyControl"), QString());
    h->load();
    emit progressChanged();
    return true;
}

void AutomationShell::endTask(backends::LuaScriptHost::RunOutcome outcome, const QString &message)
{
    using Outcome = backends::LuaScriptHost::RunOutcome;
    if (!m_task)
        return;
    Task task = std::move(*m_task);
    m_task.reset();
    m_router.withdraw();
    m_dialogs.withdraw();
    const QString text = task.done(outcome, message);
    const QString ended = outcome == Outcome::Ok          ? QStringLiteral("applied")
                          : outcome == Outcome::Cancelled ? QStringLiteral("cancelled")
                                                          : QStringLiteral("failed");
    m_lastMessage = text;
    m_lastOutcome = ended;
    finishCard(ended, text, QString());
    if (outcome == Outcome::Ok)
        m_cardState.clear();
    task.host.release()->deleteLater();
    emit progressChanged();
    continueLastScript();
}

std::string AutomationShell::hostState() const
{
    return static_cast<const MediaAdapter *>(m_media.get())->state();
}

void AutomationShell::setAudioBox(std::function<const application::AudioBox *()> box)
{
    static_cast<MediaAdapter *>(m_media.get())->audioBox = std::move(box);
}

void AutomationShell::setProjectSources(std::function<std::string()> keyframesFile,
                                        std::function<std::string()> timecodesFile, std::function<double()> videoZoom)
{
    auto *media = static_cast<MediaAdapter *>(m_media.get());
    media->keyframesFile = std::move(keyframesFile);
    media->timecodesFile = std::move(timecodesFile);
    media->videoZoom = std::move(videoZoom);
}

bool AutomationShell::isTemplaterRun(const std::string &path) const
{
    return m_templater && !path.empty() && path == m_templater->path();
}

application::KaraokeTemplaterPort &AutomationShell::templater()
{
    if (!m_templater) {
        m_templater = std::make_unique<Templater>(*this);
        connect(&m_manager, &backends::AutomationManager::changed, this, [this] { m_templater->update(); });
        connect(&m_templater->runner(), &backends::KaraokePreviewRunner::readyChanged, this,
                &AutomationShell::progressChanged);
        m_templater->update();
    }
    return *m_templater;
}

AutomationShell::~AutomationShell()
{
    m_windowProjects = nullptr;
    m_runProjectRoot = nullptr;
    m_manager.shutdown();
}

QString AutomationShell::includeDir() const
{
    return QDir(m_paths.automationDir).filePath(QStringLiteral("automation/Include"));
}

QStringList AutomationShell::includeFolders() const
{
    QStringList dirs;
    for (const auto &dir : folders(m_paths).include)
        dirs << QString::fromStdString(dir);
    return dirs;
}

QString AutomationShell::autoloadDir() const
{
    return QDir(m_paths.automationDir).filePath(QStringLiteral("automation/Autoload"));
}

namespace {

std::vector<std::string> scriptNames(const std::string &folder)
{
    std::vector<std::string> names;
    const QDir dir(QString::fromStdString(folder));
    for (const QString &file : dir.entryList({QStringLiteral("*.lua"), QStringLiteral("*.moon")}, QDir::Files, QDir::Name))
        names.push_back(file.toStdString());
    return names;
}

QStringList qtList(const std::vector<std::string> &paths)
{
    QStringList out;
    for (const auto &path : paths)
        out << QString::fromStdString(path);
    return out;
}

}

application::AutoloadPlan AutomationShell::autoloadPlan() const
{
    std::vector<application::FolderListing> base;
    for (const auto &folder : folders(m_paths).autoload)
        base.emplace_back(folder, scriptNames(folder));
    std::vector<application::WindowScripts> windows;
    if (m_windowProjects)
        for (const auto &[window, project] : m_windowProjects())
            windows.push_back({window, project,
                               project.root.empty()
                                   ? std::vector<std::string>()
                                   : scriptNames(application::projectAutoloadFolder(project.root, windowsPaths()))});
    return application::planAutoload(base, windows, windowsPaths());
}

QStringList AutomationShell::autoloadScripts() const
{
    return qtList(autoloadPlan().load);
}

void AutomationShell::setWindowProjects(std::function<std::map<int, application::WindowProject>()> projects)
{
    m_windowProjects = std::move(projects);
    m_plan = autoloadPlan();
}

void AutomationShell::projectsChanged()
{
    const auto before = m_plan.load;
    m_plan = autoloadPlan();
    if (!m_autoloaded) {
        emit windowScriptsChanged();
        return;
    }
    for (const auto &script : before)
        if (std::ranges::find(m_plan.load, script) == m_plan.load.end() && m_manager.host(script)
            && !(m_run && m_run->active == script))
            unload(script);
    for (const auto &script : m_plan.load)
        if (!m_manager.host(script) && autoloadEnabled(QString::fromStdString(script)))
            m_manager.load(script);
    m_managerController->refresh();
    emit windowScriptsChanged();
}

bool AutomationShell::shownIn(const QString &script, int shellWindow) const
{
    const std::string path = script.toStdString();
    if (std::ranges::find(m_plan.load, path) == m_plan.load.end())
        return true;
    const auto shown = m_plan.shown.find(shellWindow);
    return shown == m_plan.shown.end() ? true : std::ranges::find(shown->second, path) != shown->second.end();
}

QStringList AutomationShell::lockedScripts(int shellWindow) const
{
    const auto locked = m_plan.locked.find(shellWindow);
    return locked == m_plan.locked.end() ? QStringList() : qtList(locked->second);
}

QString AutomationShell::tierOf(const QString &script, int shellWindow) const
{
    const auto projects = m_windowProjects ? m_windowProjects() : std::map<int, application::WindowProject>();
    const auto project = projects.find(shellWindow);
    const auto shown = m_plan.shown.find(shellWindow);
    const std::string path = script.toStdString();
    if (project == projects.end() || project->second.root.empty() || shown == m_plan.shown.end()
        || std::ranges::find(shown->second, path) == shown->second.end())
        return {};
    return application::scriptInFolder(path, application::projectAutoloadFolder(project->second.root, windowsPaths()),
                                       windowsPaths())
               ? QStringLiteral("project")
               : QStringLiteral("mine");
}

QString AutomationShell::includesFor(const std::string &script) const
{
    std::vector<std::string> roots;
    if (m_windowProjects)
        for (const auto &[window, project] : m_windowProjects())
            if (project.trusted && !project.root.empty())
                roots.push_back(project.root);
    return qtList(application::includeFoldersFor(absoluteScript(script).toStdString(), folders(m_paths).include, roots,
                                                 windowsPaths()))
        .join(QLatin1Char('\n'));
}

bool AutomationShell::autoloadEnabled(const QString &script) const
{
    return !m_settings || !m_settings->list("automation.disabledAutoload")
                               .contains(QFileInfo(script).fileName(),
                                         windowsPaths() ? Qt::CaseInsensitive : Qt::CaseSensitive);
}

void AutomationShell::setAutoloadEnabled(const QString &script, bool enabled)
{
    if (!m_settings || autoloadEnabled(script) == enabled)
        return;
    const std::string path = script.toStdString();
    using State = backends::LuaScriptHost::State;
    const auto *host = m_manager.host(path);
    if (!enabled && host && (host->state() == State::Loading || host->state() == State::Running
                             || (m_run && m_run->active == path)))
        return;
    const QString name = QFileInfo(script).fileName();
    QStringList disabled = m_settings->list("automation.disabledAutoload");
    if (enabled)
        disabled.removeIf([&](const QString &off) {
            return off.compare(name, windowsPaths() ? Qt::CaseInsensitive : Qt::CaseSensitive) == 0;
        });
    else
        disabled << name;
    m_settings->set("automation.disabledAutoload", disabled);
    if (enabled && !m_manager.host(path))
        m_manager.load(path);
    else if (!enabled && m_manager.host(path))
        unload(path);
}

void AutomationShell::autoload()
{
    m_plan = autoloadPlan();
    m_autoloaded = true;
    m_manager.load(std::string(application::kBuiltinKaraokeTemplater));
    for (const QString &script : autoloadScripts())
        if (autoloadEnabled(script))
            m_manager.load(script.toStdString());
    m_managerController->refresh();
}

void AutomationShell::reloadAutoload()
{
    m_plan = autoloadPlan();
    const std::string builtin(application::kBuiltinKaraokeTemplater);
    if (!m_manager.reload(builtin) && !m_manager.host(builtin))
        m_manager.load(builtin);
    for (const QString &script : autoloadScripts()) {
        if (!autoloadEnabled(script))
            continue;
        const std::string path = script.toStdString();
        if (m_manager.host(path))
            m_manager.reload(path);
        else
            m_manager.load(path);
    }
}

namespace {

std::string narrow(const std::u8string &s)
{
    return std::string(s.begin(), s.end());
}

std::u8string wide(const std::string &s)
{
    return std::u8string(s.begin(), s.end());
}

QString prettyName(const std::string &path)
{
    return QFileInfo(QString::fromStdString(path)).fileName();
}

}

void AutomationShell::loadDocumentScript(const std::string &path)
{
    if (m_manager.host(path))
        m_manager.reload(path);
    else
        m_manager.load(path);
}

void AutomationShell::loadScript(const QUrl &file)
{
    const QString local = file.toLocalFile();
    if (local.isEmpty())
        return;
    const std::string path = QDir::toNativeSeparators(local).toStdString();
    if (const auto target = m_workspace.editingTarget())
        m_trustDecisions[trustKey(*target, path)] = true;
    if (m_documentScripts.empty())
        addFromDocument([this, path] { addPickedScript(path); });
    else
        addPickedScript(path);
}

void AutomationShell::addPickedScript(const std::string &path)
{
    if (!m_documentScripts.add(path)) {
        loadDocumentScript(path);
        return;
    }
    loadDocumentScript(path);
    const auto target = m_workspace.editingTarget();
    auto *s = target ? session(*target) : nullptr;
    if (!s)
        return;
    const std::string before = application::documentScriptsValue(s->document()).value_or(std::string());
    const std::string value = application::scriptInfoWithScript(before, path);
    if (before.empty() || m_readScriptInfo.contains(before))
        m_readScriptInfo.insert(value);
    s->run(application::Command{"Changing the subtitle header", s->revision(), {},
                                [&](core::Document &d) { return application::setDocumentScriptsValue(d, value); }});
    if (m_documentChanged)
        m_documentChanged();
}

std::string AutomationShell::trustKey(application::DocumentId document, const std::string &script) const
{
    const auto destination = m_files.destination(document);
    const std::string file = destination && !destination->value.empty() ? destination->value
                                                                        : '#' + std::to_string(document.value);
    return file + '\n' + script;
}

QStringList AutomationShell::trustedFolders() const
{
    return m_settings ? m_settings->list("trust.folders") : QStringList();
}

bool AutomationShell::trusted(const std::string &script) const
{
    const std::string path = absoluteScript(script).toStdString();
    const auto f = folders(m_paths);
    std::vector<std::string> trusted = f.autoload;
    trusted.push_back(f.include.back());
    for (const QString &folder : trustedFolders())
        trusted.push_back(folder.toStdString());
    return std::ranges::any_of(trusted, [&](const std::string &folder) {
        return application::scriptInFolder(path, folder, windowsPaths());
    });
}

bool AutomationShell::permitted(application::DocumentId document, const std::string &script) const
{
    const auto decided = m_trustDecisions.find(trustKey(document, script));
    return (decided != m_trustDecisions.end() && decided->second) || trusted(script);
}

void AutomationShell::addFromDocument(std::function<void()> then)
{
    addFromDocument(std::move(then), false);
}

void AutomationShell::askToLoadDocumentScripts()
{
    addFromDocument({}, true);
}

void AutomationShell::addFromDocument(std::function<void()> then, bool askAgain)
{
    if (m_trust) {
        if (then)
            m_trust->then.push_back(std::move(then));
        return;
    }
    const auto target = m_workspace.editingTarget();
    const auto *s = target ? session(*target) : nullptr;
    const auto value = s ? application::documentScriptsValue(s->document()) : std::nullopt;
    std::vector<std::string> ask;
    if (value && (askAgain || m_documentScripts.reads(*value))) {
        const auto &listed = m_documentScripts.scripts();
        for (std::string &path : application::scriptInfoScriptPaths(*value)) {
            if (path.empty() || std::ranges::find(listed, path) != listed.end() ||
                std::ranges::find(ask, path) != ask.end() || trusted(path))
                continue;
            const auto decided = m_trustDecisions.find(trustKey(*target, path));
            if (decided != m_trustDecisions.end() && (decided->second || !askAgain))
                continue;
            if (QFileInfo(QString::fromStdString(path)).isFile())
                ask.push_back(std::move(path));
        }
    }
    if (ask.empty()) {
        if (target)
            readDocumentScripts(*target);
        if (then)
            then();
        return;
    }
    QStringList scripts, folders;
    const auto fileCase = windowsPaths() ? Qt::CaseInsensitive : Qt::CaseSensitive;
    for (const auto &path : ask) {
        const QString absolute = absoluteScript(path);
        if (!scripts.contains(absolute, fileCase))
            scripts << absolute;
        const QString folder = QDir::toNativeSeparators(QFileInfo(absolute).absolutePath());
        if (!folders.contains(folder, fileCase))
            folders << folder;
    }
    m_trust = TrustQuestion{++m_trustSerial, *target, std::move(ask), {}};
    if (then)
        m_trust->then.push_back(std::move(then));
    emit trustRequested(m_trust->id, scripts, folders);
}

void AutomationShell::answerTrust(int id, const QString &answer)
{
    if (!m_trust || m_trust->id != id)
        return;
    TrustQuestion question = std::move(*m_trust);
    m_trust.reset();
    const bool load = answer == QLatin1String("load") || answer == QLatin1String("always");
    for (const auto &script : question.scripts)
        m_trustDecisions[trustKey(question.document, script)] = load;
    if (answer == QLatin1String("always") && m_settings) {
        QStringList folders = trustedFolders();
        for (const auto &script : question.scripts) {
            const QString folder = QDir::toNativeSeparators(QFileInfo(absoluteScript(script)).absolutePath());
            if (!folders.contains(folder, windowsPaths() ? Qt::CaseInsensitive : Qt::CaseSensitive))
                folders << folder;
        }
        m_settings->set("trust.folders", folders);
        m_settings->sync();
    }
    if (session(question.document)) {
        readDocumentScripts(question.document);
        for (const auto &script : question.scripts)
            if (load && m_documentScripts.add(script))
                loadDocumentScript(script);
        for (auto &then : question.then)
            then();
    }
    emit trustAnswered();
}

void AutomationShell::readDocumentScripts(application::DocumentId document)
{
    const auto *s = session(document);
    const auto value = s ? application::documentScriptsValue(s->document()) : std::nullopt;
    std::vector<std::string> added;
    if (value)
        m_readScriptInfo.insert(*value);
    m_documentScripts.readScriptInfo(
        value ? *value : std::string(),
        [&](const std::string &path) {
            return QFileInfo(QString::fromStdString(path)).isFile() && permitted(document, path);
        },
        &added);
    for (const auto &path : added)
        loadDocumentScript(path);
}

QStringList AutomationShell::documentScriptsToLoad()
{
    const auto target = m_workspace.editingTarget();
    const auto *s = target ? session(*target) : nullptr;
    const auto value = s ? application::documentScriptsValue(s->document()) : std::nullopt;
    QStringList out;
    if (!value)
        return out;
    const bool read = m_readScriptInfo.contains(*value);
    const auto declined = [&](const std::string &path) {
        const auto decided = m_trustDecisions.find(trustKey(*target, path));
        return decided != m_trustDecisions.end() && !decided->second;
    };
    // No file check: checking a UNC path contacts its server.
    const auto &listed = m_documentScripts.scripts();
    const absl::flat_hash_set<std::string_view> loaded(listed.begin(), listed.end());
    absl::flat_hash_set<std::string> offered;
    for (std::string &path : application::scriptInfoScriptPaths(*value))
        if (!path.empty() && !loaded.contains(path) && (!read || declined(path)) && offered.insert(path).second)
            out << QString::fromStdString(path);
    return out;
}

void AutomationShell::menuOpened()
{
    if (!m_workspace.editingTarget())
        return;
    addFromDocument();
    for (const auto &script : m_manager.scripts())
        if (m_manager.modifiedSinceLoad(script.path))
            m_manager.reload(script.path);
    startChecks();
}

void AutomationShell::startChecks()
{
    const auto target = m_workspace.editingTarget();
    auto *s = target ? session(*target) : nullptr;
    if (!s)
        return;
    const auto snapshot = application::macroSnapshotOf(s->document(), s->selection());
    bool changed = false;
    const auto scripts = m_manager.scripts();
    for (auto it = m_checks.begin(); it != m_checks.end();) {
        if (std::ranges::any_of(scripts, [&](const auto &script) { return script.path == it->first; })) {
            ++it;
        } else {
            it = m_checks.erase(it);
            changed = true;
        }
    }
    for (const auto &script : scripts) {
        const bool checkable = std::ranges::any_of(script.info.macros, [](const auto &m) { return m.hasValidate || m.hasIsActive; });
        if (!checkable || script.state != application::ScriptStatus::State::Ready) {
            changed = m_checks.erase(script.path) > 0 || changed;
            continue;
        }
        MacroChecks &c = m_checks[script.path];
        const bool same = c.serial == s->serial() && c.revision == s->revision() && c.generation == script.generation &&
                          c.selected == snapshot.selected && c.active == snapshot.active;
        if (same && (c.pending || c.done))
            continue;
        const bool inFlight = c.pending;
        c = MacroChecks{.serial = s->serial(), .revision = s->revision(), .generation = script.generation,
                        .selected = snapshot.selected, .active = snapshot.active};
        if (inFlight) {
            c.pending = c.rerun = true;
            if (auto *host = m_manager.host(script.path))
                host->stopCheck();
        } else {
            c.pending = m_manager.check(script.path, snapshot, kMacroCheckBudget);
            if (const auto *host = m_manager.host(script.path); !c.pending && host && host->refusedSize()) {
                c.refusedSize = host->refusedSize();
                c.done = true;
            }
        }
        changed = true;
    }
    if (changed) {
        ++m_checksRevision;
        emit checksChanged();
    }
}

void AutomationShell::takeChecks(const QString &qpath)
{
    const auto it = m_checks.find(qpath.toStdString());
    if (it == m_checks.end())
        return;
    MacroChecks &c = it->second;
    c.pending = false;
    if (c.rerun) {
        c.rerun = false;
        startChecks();
        return;
    }
    const auto *host = m_manager.host(it->first);
    if (host && host->lastChecks()) {
        c.done = true;
        for (const auto &check : *host->lastChecks())
            c.byOrdinal[check.index] = check;
    }
    ++m_checksRevision;
    emit checksChanged();
}

QVariantMap AutomationShell::macroCheck(const QString &script, int ordinal) const
{
    using Verdict = application::MacroCheck::Verdict;
    const auto it = m_checks.find(script.toStdString());
    const auto *host = it == m_checks.end() ? nullptr : m_manager.host(it->first);
    if (!host || ordinal < 0 || static_cast<std::size_t>(ordinal) >= host->info().macros.size())
        return {};
    const auto &macro = host->info().macros[static_cast<std::size_t>(ordinal)];
    if (!macro.hasValidate && !macro.hasIsActive)
        return {};
    if (it->second.pending)
        return {{QStringLiteral("note"), QCoreApplication::translate("HikariSub.Automation", "Checking…")}};
    if (const auto size = it->second.refusedSize)
        return {{QStringLiteral("reason"),
                 //: Why a macro is greyed out in the Automation menu; %1 and %2 are sizes in megabytes.
                 QCoreApplication::translate("HikariSub.Automation",
                                             "Can’t run on this document: it needs %1 MB, and a macro can use at most %2 MB")
                     .arg(megabytes(*size), macroLimitMegabytes())}};
    const auto found = it->second.byOrdinal.find(ordinal);
    if (found == it->second.byOrdinal.end())
        return {};
    const application::MacroCheck &check = found->second;
    const QString help = QString::fromStdString(check.help);
    QVariantMap out;
    if (check.verdict == Verdict::Invalid)
        out.insert(QStringLiteral("reason"),
                   help.isEmpty() ? QCoreApplication::translate("HikariSub.Automation", "Can’t run on this selection") : help);
    else if (check.verdict == Verdict::Failed)
        out.insert(QStringLiteral("reason"),
                   QCoreApplication::translate("HikariSub.Automation", "Its validation function stopped with an error"));
    else if (check.verdict == Verdict::Valid && !help.isEmpty())
        out.insert(QStringLiteral("help"), help);
    if (check.active)
        out.insert(QStringLiteral("active"), *check.active);
    return out;
}

QVariantMap AutomationShell::commandCheck(const QString &command) const
{
    const std::string wanted = command.toStdString();
    if (!wanted.starts_with("macro:"))
        return {};
    for (const auto &script : m_manager.scripts()) {
        if (script.state != application::ScriptStatus::State::Ready && script.state != application::ScriptStatus::State::Running)
            continue;
        const std::string prefix = "macro:" + application::scriptFileName(script.path) + ":";
        for (std::size_t i = 0; i < script.info.macros.size(); ++i)
            if (wanted == prefix + std::to_string(i))
                return macroCheck(QString::fromStdString(script.path), int(i));
    }
    return {};
}

void AutomationShell::runLastLoadedScript()
{
    if (m_documentScripts.empty())
        addFromDocument([this] { finishRunLastLoadedScript(); });
    else
        finishRunLastLoadedScript();
}

void AutomationShell::finishRunLastLoadedScript()
{
    if (m_documentScripts.empty()) {
        emit notice(QStringLiteral("info"), QCoreApplication::translate("HikariSub.MainWindow", "Run the last loaded script"),
                    QCoreApplication::translate("HikariSub.Automation", "This subtitle file does not have any scripts added"), {});
        return;
    }
    const std::string path = m_documentScripts.scripts().back();
    if (m_manager.modifiedSinceLoad(path))
        m_manager.reload(path);
    m_pendingLast = path;
    continueLastScript();
}

void AutomationShell::continueLastScript()
{
    if (!m_pendingLast)
        return;
    const auto *host = m_manager.host(*m_pendingLast);
    using State = backends::LuaScriptHost::State;
    if (host && (host->state() == State::Loading || host->state() == State::Idle))
        return;
    if (host && busy())
        return;
    const std::string path = *m_pendingLast;
    m_pendingLast.reset();
    if (!host)
        return;
    if (host->state() == State::LoadFailed) {
        emit notice(QStringLiteral("error"), QCoreApplication::translate("HikariSub.MainWindow", "Run the last loaded script"),
                    QCoreApplication::translate("HikariSub.Automation", "%1 did not load. Its error is in Details.").arg(prettyName(path)),
                    host->lastError());
        editScript(QString::fromStdString(path));
        return;
    }
    if (host->info().macros.empty()) {
        emit notice(QStringLiteral("info"), QCoreApplication::translate("HikariSub.MainWindow", "Run the last loaded script"),
                    QCoreApplication::translate("HikariSub.Automation", "%1 has no macros to run").arg(prettyName(path)),
                    {});
        return;
    }
    if (!run(path, 0, RunOrigin::LastScript) && host->state() == State::Unavailable)
        emit notice(QStringLiteral("error"), QCoreApplication::translate("HikariSub.MainWindow", "Run the last loaded script"),
                    QCoreApplication::translate("HikariSub.Automation", "The script’s helper ended; reload the script to use it again."),
                    {});
}

void AutomationShell::editScript(const QString &script)
{
    if (application::isBuiltinScript(script.toStdString()))
        return;
    const QString editor = m_settings ? m_settings->text("automation.scriptEditor") : QString();
    if (editor.isEmpty() || QGuiApplication::queryKeyboardModifiers().testFlag(Qt::ShiftModifier)) {
        emit chooseScriptEditor(script);
        return;
    }
    startEditor(editor, script);
}

void AutomationShell::editWith(const QUrl &editorFile, const QString &script)
{
    const QString editor = QDir::toNativeSeparators(editorFile.isLocalFile() ? editorFile.toLocalFile()
                                                                             : editorFile.toString());
    if (!QFileInfo(editor).isFile())
        return;
    if (m_settings) {
        m_settings->set("automation.scriptEditor", editor);
        m_settings->sync();
    }
    startEditor(editor, script);
}

void AutomationShell::startEditor(const QString &editor, const QString &script)
{
    if (!backends::desktop::startDetached(editor, {script}))
        emit notice(QStringLiteral("error"), QCoreApplication::translate("HikariSub.Automation", "Edit script"),
                    QCoreApplication::translate("HikariSub.Automation", "Cannot start editor."), {});
}

void AutomationShell::unload(const std::string &path)
{
    if (application::isBuiltinScript(path))
        return;
    m_manager.unload(path);
    m_documentScripts.remove(path);
}

void AutomationShell::dropBuiltinClashes()
{
    const auto scripts = m_manager.scripts();
    const auto ready = [](const application::ScriptStatus &s) {
        return s.state == application::ScriptStatus::State::Ready;
    };
    const auto builtin = std::ranges::find_if(
        scripts, [&](const application::ScriptStatus &s) { return application::isBuiltinScript(s.path) && ready(s); });
    if (builtin == scripts.end())
        return;
    std::set<std::string> names;
    for (const auto &m : builtin->info.macros)
        names.insert(m.name);
    for (const auto &s : scripts) {
        if (application::isBuiltinScript(s.path) || !ready(s))
            continue;
        QStringList clashing;
        for (const auto &m : s.info.macros)
            if (names.contains(m.name))
                clashing << QString::fromStdString(m.name);
        if (clashing.isEmpty())
            continue;
        if (m_builtinClashes.insert(s.path).second) {
            const QString message =
                QCoreApplication::translate("HikariSub.Automation",
                                            "Not loaded: its macros %1 are the built-in Karaoke Templater’s, "
                                            "which runs them instead.")
                    .arg(clashing.join(QStringLiteral(", ")));
            const int id = m_runs.begin(QString::fromStdString(s.info.name), prettyName(s.path), QString());
            m_runs.note(id, message, ui::AutomationRuns::kHostError);
            m_runs.finish(id, QStringLiteral("failed"), message);
        }
        unload(s.path);
    }
}

bool AutomationShell::rerunLast()
{
    return m_last && run(m_last->first, m_last->second);
}

void AutomationShell::forgetRepeat()
{
    if (!m_repeat)
        return;
    m_repeat.reset();
    emit progressChanged();
}

bool AutomationShell::repeatLast()
{
    if (!m_repeat)
        return false;
    RepeatRecord record = *m_repeat;
    std::optional<int> ordinal;
    for (const auto &script : m_manager.scripts()) {
        if (script.path != record.path)
            continue;
        const auto &macros = script.info.macros;
        if (record.ordinal >= 0 && static_cast<std::size_t>(record.ordinal) < macros.size() &&
            macros[static_cast<std::size_t>(record.ordinal)].name == record.macro)
            ordinal = record.ordinal;
        for (std::size_t i = 0; !ordinal && i < macros.size(); ++i)
            if (macros[i].name == record.macro)
                ordinal = static_cast<int>(i);
    }
    if (!ordinal) {
        m_repeat.reset();
        m_lastMessage = QCoreApplication::translate("HikariSub.Automation",
                                                    "The last run’s macro is no longer loaded, so it can’t be repeated.");
        emit progressChanged();
        return false;
    }
    if (!run(record.path, *ordinal))
        return false;
    m_run->repeat = std::move(record.dialogs);
    m_run->replaying = true;
    m_log = QCoreApplication::translate("HikariSub.Automation", "Repeated with the last answers") + QLatin1Char('\n');
    emit progressChanged();
    return true;
}

QString AutomationShell::repeatText() const
{
    if (!m_repeat)
        return QCoreApplication::translate("HikariSub.Automation", "Repeat last run");
    const QString macro = QString::fromStdString(m_repeat->macro);
    const auto answers = std::ranges::find_if(m_repeat->dialogs | std::views::reverse,
                                              [](const AnsweredDialog &d) { return !application::isQuestion(d.request); });
    if (answers == (m_repeat->dialogs | std::views::reverse).end())
        return QCoreApplication::translate("HikariSub.Automation", "Repeat last run: %1").arg(macro);
    const auto &last = *answers;
    const auto pressed = static_cast<std::size_t>(std::max(0, last.answer.pressed));
    const QString button = last.request.buttons.empty()
                               ? QCoreApplication::translate("HikariSub.Automation", "OK")
                               : QString::fromStdString(pressed < last.request.buttons.size() ? last.request.buttons[pressed] : std::string());
    return QCoreApplication::translate("HikariSub.Automation", "Repeat last run: %1, as %2 with the same answers")
        .arg(macro, QString(button).replace(QRegularExpression(QStringLiteral("&(.)")), QStringLiteral("\\1")));
}

void AutomationShell::presentDialog(const application::DialogRequest &request, backends::LuaScriptHost::DialogReply reply)
{
    if (!m_run) {
        m_dialogs.present(m_title, request, std::move(reply));
        return;
    }
    const QString source = QString::fromStdString(m_run->path + '\n' + m_run->macro);
    const QString key = ui::ScriptDialogMemory::keyOf(QString::fromStdString(m_run->active), request);
    m_dialogMemory.setProjectRoot(m_run->projectRoot);
    auto answered = [this, request, key, reply = std::move(reply)](application::DialogResult result, bool remember) {
        const bool cancelled = application::cancelAnswer(request, result.pressed);
        if (m_run) {
            m_run->dialogs.push_back({request, result, key.toStdString()});
            m_run->cancelledAtDialog = m_run->cancelledAtDialog || cancelled;
        }
        auto last = application::lastDialogAnswer(request, result);
        if (remember && !cancelled && !last.answered.empty())
            m_dialogMemory.remember(key, std::move(last));
        reply(std::move(result));
    };
    auto byUser = [answered](application::DialogResult result) { answered(std::move(result), true); };
    ui::AutomationDialogController::Shown shown;
    shown.memoryKey = key;
    if (m_run->answers) {
        const auto &given = m_run->answers->dialogs;
        const std::size_t at = m_run->dialogs.size();
        const bool matches = at < given.size() && answersDialog(given[at], request, key.toStdString());
        if (matches) {
            const auto filled = application::filledByName(request, application::initialDialogResult(request), given[at].values);
            const int pressed = buttonIndex(request, given[at].button);
            if (!m_run->answers->showAnswered && !application::isQuestion(request) && pressed >= 0) {
                auto result = filled;
                result.pressed = pressed;
                return answered(std::move(result), false);
            }
            shown.values = filled;
        } else {
            shown.notice = QCoreApplication::translate(
                "HikariSub.Automation", "This dialog has changed since the plugin recorded it, so it is shown with its answers filled in.");
            if (at < given.size())
                shown.values = application::filledByName(request, application::initialDialogResult(request), given[at].values);
        }
        m_dialogs.present(m_title, request, std::move(byUser), source, std::move(shown));
        return;
    }
    if (m_run->repeat) {
        const std::size_t at = m_run->dialogs.size();
        const auto &recorded = *m_run->repeat;
        const bool inRecord = at < recorded.size();
        const bool same = m_run->replaying && inRecord && application::sameDialog(recorded[at].request, request);
        if (same && !application::isQuestion(request))
            return answered(application::replayedAnswer(request, recorded[at].answer), true);
        if (same) {
            shown.notice = QCoreApplication::translate("HikariSub.Automation",
                                                       "Repeat last run asks questions again rather than answering them for you.");
            m_dialogs.present(m_title, request, std::move(byUser), source, std::move(shown));
            return;
        }
        shown.notice =
            !m_run->replaying ? QCoreApplication::translate(
                                    "HikariSub.Automation",
                                    "An earlier dialog of this run has changed, so this one is shown with your last answers filled in.")
            : inRecord ? QCoreApplication::translate("HikariSub.Automation",
                                                     "This dialog has changed since the last run, so it is shown with your last answers filled in.")
                       : QCoreApplication::translate("HikariSub.Automation",
                                                     "The last run did not show this dialog, so it is shown with your last answers filled in.");
        m_run->replaying = false;
        application::NamedDialogValues last;
        if (const auto own = m_dialogMemory.lastAnswer(key))
            last = own->answered;
        else if (inRecord)
            last = application::namedDialogValues(recorded[at].request, recorded[at].answer);
        shown.values = application::filledByName(request, application::initialDialogResult(request), last);
    } else if (m_dialogMemory.fillLastAnswers()) {
        if (const auto last = m_dialogMemory.lastAnswer(key))
            shown.values = application::safePrefill(request, *last);
    }
    m_dialogs.present(m_title, request, std::move(byUser), source, std::move(shown));
}

bool AutomationShell::forceStopOffered() const
{
    const auto *host = m_task ? m_task->host.get() : m_run ? m_manager.host(m_run->active) : nullptr;
    return host && host->forceStopAvailable();
}

void AutomationShell::cancelRun()
{
    if (running() && !m_cancelling) {
        m_cancelling = true;
        showCard();
        emit progressChanged();
    }
    if (m_task)
        m_task->host->cancel();
    else
        m_manager.cancel();
}

void AutomationShell::finishCard(const QString &ended, const QString &text, const QString &validationError)
{
    m_cardTimer.stop();
    m_macroStarted = false;
    m_cancelling = false;
    QString state;
    QString said = text;
    if (ended == QLatin1String("applied"))
        state = m_keepLog ? QStringLiteral("problems") : QStringLiteral("applied");
    else if (ended == QLatin1String("cancelled") || ended == QLatin1String("declined"))
        state = QStringLiteral("cancelled");
    else
        state = QStringLiteral("failed");
    if (ended == QLatin1String("invalid"))
        said = QCoreApplication::translate("HikariSub.Automation", "Its validation did not let it run; nothing was changed.");
    if (!validationError.isEmpty())
        m_runs.note(m_runId, validationError, ui::AutomationRuns::kHostError);
    if (!said.isEmpty())
        m_runs.note(m_runId, said, state == QLatin1String("failed") ? ui::AutomationRuns::kHostError
                                                                   : ui::AutomationRuns::kHostInfo);
    m_runs.finish(m_runId, state, said);
    m_cardText = said.left(ui::AutomationRuns::kMaxText);
    if (ended == QLatin1String("declined") || (state == QLatin1String("applied") && !m_logged))
        m_cardState.clear();
    else
        m_cardState = state;
}

void AutomationShell::dismissCard()
{
    if (running() || m_cardState.isEmpty())
        return;
    m_cardState.clear();
    emit progressChanged();
}

bool AutomationShell::waitingForUser() const
{
    return m_dialogs.isOpen() || m_picker.isOpen() || m_resolutionPrompt.isOpen();
}

void AutomationShell::updateCardTimer()
{
    if (!running() || !m_macroStarted || m_cardState != QLatin1String("notice"))
        return;
    if (waitingForUser()) {
        if (m_cardTimer.isActive()) {
            m_cardLeft = std::max(0, m_cardTimer.remainingTime());
            m_cardTimer.stop();
        }
    } else if (!m_cardTimer.isActive()) {
        m_cardTimer.start(m_cardLeft);
    }
}

void AutomationShell::showCard()
{
    m_cardTimer.stop();
    if (running() && m_cardState != QLatin1String("running")) {
        m_cardState = QStringLiteral("running");
        emit progressChanged();
    }
}

bool AutomationShell::forceStopRun()
{
    if (m_task)
        return m_task->host->forceStop();
    return m_run && m_manager.forceStop(m_run->active);
}

std::vector<api::MacroInfo> AutomationShell::macros() const
{
    const int window = m_workspace.activeWindow();
    std::vector<api::MacroInfo> out;
    for (const auto &script : m_manager.scripts()) {
        if (script.state != application::ScriptStatus::State::Ready && script.state != application::ScriptStatus::State::Running)
            continue;
        const bool shown = shownIn(QString::fromStdString(script.path), window);
        for (std::size_t i = 0; i < script.info.macros.size(); ++i) {
            api::MacroInfo info{script.info.name, application::scriptFileName(script.path), script.info.macros[i].name,
                                script.info.macros[i].description, int(i), shown, {}};
            if (!shown)
                info.disabledReason = QCoreApplication::translate("HikariSub.Automation",
                                                                  "This window’s project doesn’t show the script.")
                                          .toStdString();
            out.push_back(std::move(info));
        }
    }
    return out;
}

api::MacroStart AutomationShell::runMacro(const api::MacroRequest &request, std::function<void(api::LuaRun)> done)
{
    std::optional<std::string> path;
    int ordinal = -1;
    bool shown = true;
    int named = 0;
    for (const auto &script : m_manager.scripts()) {
        if (application::scriptFileName(script.path) != request.file)
            continue;
        if (++named > 1)
            return api::MacroStart::Ambiguous;
        for (std::size_t i = 0; i < script.info.macros.size(); ++i)
            if (script.info.macros[i].name == request.macro) {
                path = script.path;
                ordinal = int(i);
                shown = script.state != application::ScriptStatus::State::LoadFailed &&
                        shownIn(QString::fromStdString(script.path), m_workspace.activeWindow());
                break;
            }
    }
    if (!path)
        return api::MacroStart::NotFound;
    if (!shown)
        return api::MacroStart::Disabled;
    if (busy())
        return api::MacroStart::Busy;
    if (!m_workspace.editingTarget())
        return api::MacroStart::NoDocument;
    if (!runAnswered(*path, ordinal, Answers{request.answers, request.showAnswered}, std::move(done)))
        return api::MacroStart::Disabled;
    return api::MacroStart::Started;
}

bool AutomationShell::runAnswered(const std::string &path, int ordinal, Answers answers, std::function<void(api::LuaRun)> done)
{
    if (!run(path, ordinal, RunOrigin::Menu))
        return false;
    if (!answers.dialogs.empty())
        m_run->answers = std::move(answers);
    m_run->done = std::move(done);
    return true;
}

bool AutomationShell::run(const std::string &path, int ordinal, RunOrigin origin)
{
    if (busy())
        return false;
    const auto target = m_workspace.editingTarget();
    auto *s = target ? session(*target) : nullptr;
    if (!s) {
        m_lastMessage = QCoreApplication::translate("HikariSub.Automation", "Open a document to run a macro on.");
        emit progressChanged();
        return false;
    }
    std::string macro;
    for (const auto &script : m_manager.scripts())
        if (script.path == path && ordinal >= 0 && static_cast<std::size_t>(ordinal) < script.info.macros.size())
            macro = script.info.macros[static_cast<std::size_t>(ordinal)].name;
    if (m_beforeRun)
        m_beforeRun();
    auto snapshot = application::snapshotForMacro(*s);
    m_editor().reloadFromSession();
    if (!snapshot) {
        m_lastMessage = QCoreApplication::translate("HikariSub.Automation",
                                                    "The line being edited can’t be committed, so the macro can’t start.");
        emit progressChanged();
        return false;
    }
    s->setReadOnly(true);
    Run started{*target, std::move(*snapshot), 0, path, macro, ordinal, origin};
    started.generation = m_files.generation(*target);
    started.validations = application::dependencyValidations(m_manager.scripts(), path);
    if (m_runProjectRoot)
        started.projectRoot = m_runProjectRoot();
    m_macroStarted = false;
    m_cardTimer.stop();
    m_cardLeft = m_cardDelay;
    if (!startStep(started)) {
        s->setReadOnly(false);
        reportTooLarge(started);
        return false;
    }
    m_run = std::move(started);
    m_last = {path, ordinal};
    m_title = QString::fromStdString(macro);
    m_taskText.clear();
    m_log.clear();
    m_lastMessage.clear();
    m_lastOutcome.clear();
    m_progress = 0;
    m_keepLog = false;
    m_problems = 0;
    m_logged = false;
    m_cancelling = false;
    m_progressKnown = false;
    m_cardState = QStringLiteral("notice");
    m_cardText.clear();
    m_runId = m_runs.begin(m_title, prettyName(path), m_shell().editingTitle());
    updateCardTimer();
    if (m_documentChanged)
        m_documentChanged();
    emit progressChanged();
    if (isTemplaterRun(path))
        emit karaokeRunStarted(m_run->target.value);
    return true;
}

bool AutomationShell::startStep(Run &run)
{
    using State = backends::LuaScriptHost::State;
    for (; run.step < run.validations.size(); ++run.step) {
        const auto &v = run.validations[run.step];
        const auto *host = m_manager.host(v.path);
        if (!host || host->state() != State::Ready)
            continue;
        run.active = v.path;
        return m_manager.validate(v.path, v.ordinal, run.snapshot);
    }
    run.active = run.path;
    return m_manager.run(run.path, run.ordinal, run.snapshot, true);
}

bool AutomationShell::reportTooLarge(const Run &run)
{
    const auto *host = m_manager.host(run.active);
    if (!host || !host->refusedSize())
        return false;
    m_lastMessage =
        QCoreApplication::translate("HikariSub.Automation",
                                    "“%1” can’t run on this document: it needs %2 MB, and a macro can use at most %3 MB.")
            .arg(QString::fromStdString(run.macro), megabytes(*host->refusedSize()), macroLimitMegabytes());
    emit notice(QStringLiteral("error"),
                run.origin == RunOrigin::LastScript
                    ? QCoreApplication::translate("HikariSub.MainWindow", "Run the last loaded script")
                    : QCoreApplication::translate("HikariSub.Automation", "Automation"),
                m_lastMessage,
                QCoreApplication::translate("HikariSub.Automation",
                                            "Run the macro on a smaller file, for example a copy with only the lines it needs."));
    emit progressChanged();
    return true;
}

void AutomationShell::resolveScriptResolution(const application::ScriptResolutionRequest &request,
                                              std::function<void(std::optional<application::Resolution>)> reply)
{
    auto *s = m_run ? session(m_run->target) : nullptr;
    if (!s || s->document().format() != core::SubtitleFormat::Ass ||
        !application::lacksScriptResolution(request.written))
        return reply(std::nullopt);
    std::optional<application::Resolution> video;
    if (const auto size = m_media->videoSize(); size && size->width > 0 && size->height > 0)
        video = application::Resolution{size->width, size->height};
    if (video && m_settings && m_settings->boolean("automation.scriptResolutionFromVideo")) {
        m_run->resolution = *video;
        return reply(*video);
    }
    const application::Resolution layout = application::layoutResolution(s->document(), video);
    if (!m_resolutionPrompt.asking()) {
        m_run->resolution = layout;
        return reply(layout);
    }
    ui::ScriptResolutionPromptController::Question question;
    question.script = prettyName(request.script.empty() ? m_run->path : request.script);
    question.suggested = layout;
    question.video = video;
    m_resolutionPrompt.ask(std::move(question), [this, reply](std::optional<ui::ScriptResolutionPromptController::Answer> answer) {
        if (!m_run)
            return;
        if (!answer) {
            m_run->declined = true;
            m_manager.cancel();
            return;
        }
        if (answer->alwaysFromVideo && m_settings) {
            m_settings->set("automation.scriptResolutionFromVideo", true);
            m_settings->sync();
        }
        m_run->resolution = answer->resolution;
        reply(answer->resolution);
    });
}

void AutomationShell::karaokeReport(const ui::KaraokeReport &report)
{
    const QString summary = ui::karaokeReportSummary(report);
    m_shell().setStatusText(summary);
    QTimer::singleShot(10'000, Qt::PreciseTimer, this, [this, summary, serial = ++m_statusSerial] {
        if (serial == m_statusSerial && m_shell().statusText() == summary)
            m_shell().setStatusText(QString());
    });
    const QString details = ui::karaokeReportDetails(report);
    if (m_logLine)
        m_logLine(details, LogLine::Quiet);
    m_runs.note(m_runId, details, ui::AutomationRuns::kHostInfo);
    m_keepLog = report.problems > 0;
    m_problems = report.problems;
}

void AutomationShell::finished(const QString &, backends::LuaScriptHost::RunOutcome outcome, const QString &message)
{
    if (!m_run)
        return;
    using Outcome = backends::LuaScriptHost::RunOutcome;
    if (m_run->step < m_run->validations.size() && outcome == Outcome::Ok) {
        if (m_run->resolution)
            application::setStagedScriptResolution(m_run->snapshot.info, *m_run->resolution);
        ++m_run->step;
        if (startStep(*m_run)) {
            emit progressChanged();
            return;
        }
        outcome = reportTooLarge(*m_run) ? Outcome::Failed : Outcome::HelperLost;
    }
    Run run = std::move(*m_run);
    m_run.reset();
    std::vector<api::DialogAnswer> answers;
    for (const AnsweredDialog &d : run.dialogs)
        answers.push_back(api::DialogAnswer{d.key, application::namedDialogValues(d.request, d.answer),
                                            buttonLabel(d.request, d.answer.pressed), controlsOf(d.request)});
    if (!run.cancelledAtDialog && (outcome == Outcome::Ok || outcome == Outcome::Failed))
        m_repeat = RepeatRecord{run.path, run.macro, run.ordinal, std::move(run.dialogs)};
    auto *s = session(run.target);
    const bool reloaded = s && m_files.generation(run.target) != run.generation;
    if (s)
        s->setReadOnly(false);
    if (reloaded)
        s = nullptr;
    m_router.withdraw();
    m_dialogs.withdraw();
    if (s && run.resolution && s->revision() == run.snapshot.revision)
        run.snapshot.info = application::macroSnapshotOf(s->document(), s->selection()).info;
    bool ok = false;
    QString text;
    QString ended;
    switch (outcome) {
    case Outcome::Ok: {
        const auto *host = m_manager.host(run.path);
        if (s && host && host->lastResult()) {
            const auto applied = application::applyMacroResult(*s, run.snapshot, *host->lastResult(), run.macro);
            ok = applied.has_value();
            if (!ok)
                text = refusalText(applied.error());
            else if (const auto report = ui::readKaraokeReport(host->lastResult()->report)) {
                karaokeReport(*report);
                emit karaokeApplied(run.target.value, QByteArray::fromStdString(host->lastResult()->report));
            }
        } else if (reloaded) {
            text = QCoreApplication::translate("HikariSub.Automation",
                                               "The subtitles were reloaded while the macro ran; nothing was changed.");
        } else if (!s) {
            text = QCoreApplication::translate("HikariSub.Automation",
                                               "Its document was closed while the macro ran; nothing was changed.");
        } else {
            text = QCoreApplication::translate("HikariSub.Automation",
                                               "The macro’s changes could not be applied; nothing was changed.");
        }
        ended = ok ? QStringLiteral("applied") : QStringLiteral("refused");
        break;
    }
    case Outcome::Failed:
        text = message;
        ended = QStringLiteral("failed");
        break;
    case Outcome::Cancelled:
        ended = run.declined ? QStringLiteral("declined") : QStringLiteral("cancelled");
        if (!run.declined)
            text = QCoreApplication::translate("HikariSub.Automation", "The macro was cancelled; nothing was changed.");
        break;
    case Outcome::HelperLost:
        text = QCoreApplication::translate("HikariSub.Automation", "The script’s helper ended; reload the script to use it again.");
        ended = QStringLiteral("lost");
        break;
    case Outcome::ForceStopped:
        text = QCoreApplication::translate("HikariSub.Automation",
                                           "The macro was force stopped; reload the script to use it again.");
        ended = QStringLiteral("stopped");
        break;
    case Outcome::NotValid:
        ended = QStringLiteral("invalid");
        if (!message.isEmpty() && m_logLine)
            m_logLine(message, LogLine::QuietError);
        if (run.origin != RunOrigin::Menu)
            emit notice(QStringLiteral("error"),
                        run.origin == RunOrigin::LastScript
                            ? QCoreApplication::translate("HikariSub.MainWindow", "Run the last loaded script")
                            : QCoreApplication::translate("HikariSub.Automation", "Automation"),
                        QCoreApplication::translate("HikariSub.Automation", "Validation Lua script “%1” failed")
                            .arg(prettyName(run.active)),
                        message);
        break;
    }
    if (!text.isEmpty() && m_log.size() < ui::AutomationRuns::kMaxChars)
        m_log += ((m_log.isEmpty() || m_log.endsWith(QLatin1Char('\n')) ? QString() : QStringLiteral("\n")) + text)
                     .left(ui::AutomationRuns::kMaxChars - m_log.size());
    m_lastMessage = text;
    m_lastOutcome = ended;
    const std::string reported = ended == QLatin1String("invalid") ? "declined" : ended.toStdString();
    if (m_macroRan)
        m_macroRan(Ran{run.target, run.path, run.macro, reported, answers});
    if (run.done)
        run.done(api::LuaRun{reported, text.toStdString(), m_log.toStdString(), application::scriptFileName(run.path),
                             run.target, std::move(answers)});
    finishCard(ended, text, outcome == Outcome::NotValid ? message : QString());
    if (isTemplaterRun(run.path))
        emit karaokeRunEnded(run.target.value, ended, text, m_runId);
    m_editor().reloadFromSession();
    if (m_documentChanged)
        m_documentChanged();
    emit progressChanged();
    emit runCompleted(ok, text);
}

}
