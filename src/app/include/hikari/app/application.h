#pragma once

#include "hikari/application/problems.h"
#include "hikari/application/row_marks.h"

#include "hikari/app/ai_karaoke.h"
#include "hikari/app/ai_plugins.h"
#include "hikari/app/ai_scripts.h"
#include "hikari/app/api_host.h"
#include "hikari/app/attachment_files.h"
#include "hikari/app/automation_hotkeys_controller.h"
#include "hikari/app/settings_import_controller.h"
#include "hikari/app/settings_import_store.h"
#include "hikari/app/hotkeys_controller.h"
#include "hikari/app/analytics.h"
#include "hikari/app/discord_presence.h"
#include "hikari/app/star_prompt.h"
#include "hikari/app/crash_reports.h"
#include "hikari/app/update_checker.h"
#include "hikari/app/whats_new.h"
#include "hikari/app/style_manager_controller.h"
#include "hikari/app/align_to_video_controller.h"
#include "hikari/app/video_analysis_controller.h"
#include "hikari/app/lyrics_import_controller.h"
#include "hikari/app/text_import_controller.h"
#include "hikari/app/kanji_timer_controller.h"
#include "hikari/app/qc_notes_controller.h"
#include "hikari/app/problems_controller.h"
#include "hikari/app/reading_problems.h"
#include "hikari/app/effects_problems.h"
#include "hikari/app/font_collector_controller.h"
#include "hikari/app/font_catalogs_controller.h"
#include "hikari/app/matroska_controller.h"
#include "hikari/app/localisation.h"
#include "hikari/app/automation_shell.h"
#include "hikari/app/lua_export_filters.h"
#include "hikari/app/plugin_manager.h"
#include "hikari/app/plugin_secrets.h"
#include "hikari/app/plugin_marketplace.h"
#include "hikari/app/plugin_runtime.h"
#include "hikari/app/language_providers.h"
#include "hikari/app/language_servers.h"
#include "hikari/app/user_folder.h"
#include "hikari/app/main_incubation.h"
#include "hikari/app/automation_reset_notice.h"
#include "hikari/app/project_windows.h"
#include "hikari/core/ass_attachments.h"
#include "hikari/core/conversion.h"
#include "hikari/core/grammar.h"
#include "hikari/application/ai_review.h"
#include "hikari/application/aegisub_frame_times.h"
#include "hikari/application/timecodes_file.h"
#include "hikari/application/associated_files.h"
#include "hikari/application/audio_devices.h"
#include "hikari/application/document_files.h"
#include "hikari/application/find_replace.h"
#include "hikari/application/grid_commands.h"
#include "hikari/application/grid_selection.h"
#include "hikari/application/options_dialog.h"
#include "hikari/application/recent_files.h"
#include "hikari/application/video_sources.h"
#include "hikari/application/recovery_store.h"
#include "hikari/application/session_file.h"
#include "hikari/application/spell_checker.h"
#include "hikari/application/subtitle_comparison.h"
#include "hikari/application/video_timing.h"
#include "hikari/application/visual_perspective.h"
#include "hikari/application/translation_mode.h"
#include "hikari/application/workspace.h"
#include "hikari/backends/audio_box_player.h"
#include "hikari/backends/git_reader.h"
#include "hikari/backends/portaudio_output.h"
#include "hikari/backends/ffms_indexed_source.h"
#include "hikari/backends/harper_client.h"
#include "hikari/backends/legacy_spelling.h"
#include "hikari/backends/lua_node_helper.h"
#include "hikari/backends/freetype_glyph_outlines.h"
#include "hikari/backends/libass_font_service.h"
#include "hikari/backends/libass_renderer.h"
#include "hikari/backends/subtitle_renderer_selection.h"
#include "hikari/backends/qt_general_player.h"
#ifdef _WIN32
#include "hikari/backends/directshow_player.h"
#endif
#include "hikari/backends/platform_files.h"
#include "file_write_queue.h"
#include "line_editor_controller.h"
#include "node_effects_controller.h"
#include "template_editor_controller.h"
#include "log_controller.h"
#include "colour_picker_controller.h"
#include "workspace_layout.h"
#include "shift_times_controller.h"
#include "export_recipes.h"
#include "tag_buttons_controller.h"
#include "grid_filter_controller.h"
#include "visual_tools_controller.h"
#include "video_view_controller.h"
#include "status_bar_controller.h"
#include "video_fullscreen_controller.h"
#include "settings_store.h"
#include "hikari/app/ai_features.h"
#include "hikari/app/ai_mcp.h"
#include "hikari/app/ai_mcp_servers.h"
#include "hikari/app/ai_settings.h"
#include "hikari/app/agent_controller.h"
#include "hikari/app/inline_ai_controller.h"
#include "hikari/app/review_controller.h"
#include "hikari/app/skills_settings.h"
#include "hikari/app/window_settings.h"
#include "shell_controller.h"
#include "video_controller.h"
#include "audio_controller.h"

#include <QChar>
#include <QDate>
#include <QFont>
#include <QDateTime>
#include <QLockFile>
#include <QTemporaryDir>
#include <QTimer>
#include <QElapsedTimer>
#include <QImage>
#include <QObject>
#include <QPointF>
#include <QPointer>
#include <QQuickWindow>
#include <QUrl>
#include <QFileInfo>
#include <QVariantMap>

#include <functional>
#include <deque>
#include <expected>
#include <filesystem>
#include <map>
#include <memory>
#include <set>
#include <tuple>
#include <absl/container/flat_hash_map.h>

namespace hikari::app {

class Application : public QObject {
    Q_OBJECT
signals:
    void sideBarsRestored(int shellWindow);
    void shellWindowRaiseRequested(int shellWindow);
    void closeFinished(bool done, const QString &problem);
    // A changed program font closed the Select dialog.
    void selectLinesDestroyed();
    void quitApprovedChanged();
    void lastUsedWindowChanged();
    void tabDraggingChanged();
    // Also when a save failed or another review took the quit review's place.
    void quitCancelled();
    void saveWithVideoNameChanged();
    void markCurrentFrameChanged();
    void askForBadResolutionChanged();
    // The video's size differs from the target's PlayRes: {subsWidth, subsHeight, videoWidth, videoHeight,
    // sameShape, shape ("bigger", "smaller", "wider" or "taller"), percent, missingLayout}. missingLayout:
    // the layout resolution question is folded into this one.
    void resolutionMismatch(const QVariantMap &sizes);
    // kind: missingMatrix, matrixMismatch, missingLayoutRes, layoutResMismatch, untaggedMatrix or hdr.
    void videoPropertyQuestion(const QVariantMap &question);
    void recentChanged();
    void projectsChanged();
    void recentProjectsChanged();
    void projectOffered(int shellWindow, const QString &root, const QString &name);
    void tabJoinedProject(int shellWindow);
    // description: the group the command would break (0: it would make a new
    // malformed group).
    void groupBreakRefused(qulonglong description, const QString &title);
    // An opened file has Aegisub folds that Convert Aegisub folds to line groups would convert.
    void aegisubFoldsFound(qulonglong document, int folds);
    void foldsConverted(int converted, int skipped);
    void spellingChanged();
    // The dictionary changed; a running check starts over with it.
    void spellCheckerRestarted();
    // Also when the Line editor's text has new findings.
    void grammarChanged();
    void grammarWalkChanged();
    void playbackPlayerChanged();
    void audioOutputChanged();
    void audioOutputsChanged();
    // kind: "styles" (some chosen styles missing), "noStyles" or "confirmFiles"
    // (replace in files); each waits for answerFindQuestion(id, ...).
    void findQuestion(int id, const QString &kind, const QVariantMap &question, int shellWindow);
    void findResultsChanged();
    // Also after its questions; settings: the tab as it is now, with the recent lists.
    void findFinished(const QVariantMap &settings);
    void findBusyChanged();
    // A file result opens into the Untitled target, which has changes: rows as
    // reviewOpen's.
    void findOpenReview(const QVariantList &rows);
    // Fires when a changed program font closes the Search tool.
    void findReplaceDestroyed();
    // The interface language changed while Options is open: the dictionaries' new names.
    void settingsListsChanged(const QStringList &dictionaries);

public:
    struct Options {
        // Empty: next to the application, else the build tree's.
        QString mediaHelper;
        // automationDir holds automation/{Autoload,Include}. Empty: next to the
        // application, else the build tree's.
        QString luaHelper;
        // Empty: next to the application, else the build tree's.
        QString pluginHelper;
        // How long a plugin's command, event or timer callback runs before its "still working" card shows.
        int pluginStillWorkingMs = 10'000;
        QString automationDir;
        // Empty: automationDir.
        QString userAutomationDir;
        // Where compiled MoonScript is kept between loads. Empty: compiled at every load.
        QString compileCacheDir;
        bool autoload = false;
        // The first start marks Getting started due.
        bool gettingStarted = false;
        // Plugins and the MCP server start once shell window 0 has loaded, for a main window built in slices.
        bool startServicesAfterMainWindow = false;
        // Aegisub 3.5's questions and warnings about the YCbCr Matrix and LayoutRes when a video opens.
        bool askVideoProperties = false;
        // Empty: in memory only.
        QString settingsFile;
        // Most preferred first; on the first start a leading Polish one picks Polish for
        // the interface and the spell checker.
        QStringList systemUiLanguages;
        // Empty: no autosave.
        QString recoveryDir;
        // Unset: the autosave.intervalSeconds setting.
        std::optional<int> autosaveIntervalMs;
        // Whether video playback may open an audio device.
        bool playbackAudio = true;
        // Unset: PortAudio, or with playbackAudio off an output without a device.
        std::function<std::unique_ptr<application::AudioOutputPort>(const backends::PortAudioOutput::Options &)>
            makeAudioOutput;
        // Whether audio.outputHostApi chooses the host API.
        bool outputHostApiSetting = backends::PortAudioOutput::onWindows;
        // Unset: QMediaDevices, or with playbackAudio off none.
        std::function<std::unique_ptr<application::AudioDevicesPort>()> makeAudioDevices;
        UpdateFeed updateFeed = UpdateFeed::github();
        // Empty: HIKARI_VERSION.
        QString appVersion;
        // The default installs nothing.
        UpdateEnvironment updateEnvironment;
        // Empty: "Catalog" beside the settings file, or a temporary directory without one.
        QString catalogDir;
        // Unset: no spell checker (only bracket errors are marked; SPELLCHECKER_ON is left
        // as it is).
        application::SpellingBackendLoader spellingBackend = backends::hunspellSpellingLoader();
        // Holds UserDic.udic and added dictionaries; empty: beside the settings file (none,
        // and no spell checker, without one).
        QString dictionaryDir;
        // Searched after dictionaryDir.
        QString bundledDictionaryDir;
        // Empty: next to the application, else the build tree's.
        QString harperLs;
        // harper-ls's own files; empty: "Harper" beside the settings file, or a temporary
        // directory without one.
        QString grammarDir;
        // MeCab's UniDic; empty: Dictionary/unidic-lite beside the executable, else the
        // build tree's.
        QString readingDictionaryDir;
        // Empty: "AudioCache" beside the settings file, or a temporary directory without one.
        QString audioCacheDir;
        // FFMS2 index files; empty: "Indices" beside the settings file, or none without one.
        QString indexDir;
        // Empty: beside the settings file, or a temporary directory without one.
        QString fontCatalogDir;
        // Unset: backends::desktop::selectInFolder.
        std::function<void(const QString &path)> revealInFolder;
        // HikariSub legacy's autosave folder, read only; empty: "Subs" in the first legacy
        // root that has one, or none without a settings file.
        QString legacyAutosaveDir;
        // Where legacy settings are looked for; unset: SettingsImportStore::defaultCandidates().
        std::optional<QStringList> legacySettingsFolders;
        // Empty: none (Open user folder does nothing).
        QString userFolder;
        UserFolder::MoveReport userFolderMove;
        UserFolder::SeedReport userFolderSeed;
        AutomationReset automationReset;
        // Empty: no plugins can be installed.
        PluginManager::Folders plugins;
        // Empty: no marketplace.
        MarketplaceFeed marketplace;
        // Null: the marketplace's own; tests serve it from a fake.
        QNetworkAccessManager *marketplaceNetwork = nullptr;
        // Empty: beside the settings file.
        QString presetsDir;
        // The default has no key: nothing is queued or sent.
        Analytics::Config analytics;
        // Empty paths keep nothing on disk.
        CrashReports::Config crashReports;
        DiscordPresence::Config presence;
        // Unset: the keychain and <userFolder>/ai.
        std::optional<AiFeatures::Ports> aiPorts;
        std::function<std::unique_ptr<application::ai::KeyStore>()> pluginKeychain;
        /// False: the default AI ports never look for, ask or start the Claude Code and Codex CLIs.
        bool externalAgents = true;
        StarPrompt::Config starPrompt;
    };
    explicit Application(QObject *parent = nullptr);
    explicit Application(Options options, QObject *parent = nullptr);
    ~Application() override;

    // The first becomes the editing target; an untouched empty Untitled tab is replaced.
    Q_INVOKABLE bool openFile(const QString &path);
    Q_INVOKABLE bool openReference(const QString &path);
    // No review: callers review first.
    Q_INVOKABLE bool closeEditingTarget();
    // A window or panel in `shellWindow` reports a presence activity key (docs/ux/discord-presence.md#modes).
    Q_INVOKABLE void presenceActivity(int shellWindow, const QString &key, bool going);
    Q_INVOKABLE QVariantMap presencePreview(const QVariantMap &values) const { return m_presence->preview(values); }
    Q_INVOKABLE QVariantList presencePlugins() const;
    // {key, name, when, layout} for each mode, in Settings order.
    Q_INVOKABLE QVariantList presenceModes() const;

    // then: "close", "new" or "quit". One row per Document with unsaved work: {id,
    // title, untitled, folder (native; "" when untitled)}; none: call finishClose().
    Q_INVOKABLE QVariantList reviewClose(const QString &then);
    // The `then` of the review in progress; "" without one.
    Q_INVOKABLE QString closeKind() const { return m_closeThen; }
    // choices: {id, save, path (Save As destination for an Untitled one)}. A Document
    // edited after its choice stays open; closeFinished reports the result.
    Q_INVOKABLE void resolveClose(const QVariantList &choices);
    Q_INVOKABLE void finishClose();
    Q_INVOKABLE void cancelClose();
    // A failed open changes nothing. Returns {ok, problem, rows}: rows as reviewClose's;
    // ok without rows: call finishClose().
    // here: open in the current tab even when subtitles.openInNewTab is on.
    Q_INVOKABLE QVariantMap reviewOpen(const QString &path, bool here = false);
    Q_INVOKABLE QVariantMap reviewOpenUrl(const QUrl &url) { return reviewOpen(url.toLocalFile()); }
    // One file: {kind: "subtitles" (reviewOpen it), "video" (openVideoFile it),
    // "session", or "" when handled}. Several: {kind: "files", rows}, rows as
    // reviewClose's when the target has unsaved work (then finishClose() or cancelClose()).
    Q_INVOKABLE QVariantMap openDropped(const QList<QUrl> &urls);
    // Opens in new tabs without review. Returns {kind: "video", path} when a video waits
    // for openSingleVideo, else as openDropped. Call only while forwardedOpenWaits() is false.
    // request: as openFolder's. Folders open first; the files then go to the window that took them.
    QVariantMap openForwarded(const QStringList &files, int request = 0);
    // True while a review or a startup session question is open.
    bool forwardedOpenWaits() const;
    bool quitting() const { return m_quitApproved || m_closeThen == QLatin1String("quit"); }
    int quitReviews() const { return m_quitReviews; }
    // Returns {subtitles}: same-named subtitles beside the video to offer ("" when none,
    // or the tab has them); then openVideo(path), or on "Yes" reviewOpenWithVideo.
    Q_INVOKABLE QVariantMap openVideoFile(const QString &path);
    Q_INVOKABLE QVariantMap openVideoFileUrl(const QUrl &url) { return openVideoFile(url.toLocalFile()); }
    Q_INVOKABLE void openVideo(const QString &path);
    Q_INVOKABLE QVariantMap reviewOpenWithVideo(const QString &subtitles, const QString &video,
                                                bool fullscreen = false);
    // With Ctrl alone held, shows the file in its folder instead and returns true.
    Q_INVOKABLE bool revealRecent(const QString &path);
    Q_INVOKABLE void showInFolder(const QString &path);
    Q_INVOKABLE void copyText(const QString &text);
    // answer: 0 load associated, 1 load from directory, 2 no; applyToAll answers the
    // rest of the same opening.
    void answerAssociation(int answer, bool applyToAll);
    // {path, label} rows; missing local files are left out.
    Q_INVOKABLE QVariantList recentSubtitles();
    // Most recent first: {path, name, folder, opened (invalid for an entry imported
    // from HikariSub legacy), missing}.
    Q_INVOKABLE QVariantList homeRecent();
    Q_INVOKABLE void removeRecent(const QString &path);
    Q_INVOKABLE void removeMissingRecent();
    std::vector<std::string> recentEntries() const { return m_recent.entries(); }
    // ADR 0030. request: 0 the default, 1 -n, 2 -r. {ok, window}: the window that shows the Project.
    Q_INVOKABLE QVariantMap openFolder(const QString &path, int shellWindow, int request = 0);
    Q_INVOKABLE QString projectName(int shellWindow) const { return m_projects->name(shellWindow); }
    Q_INVOKABLE QString projectRoot(int shellWindow) const { return m_projects->root(shellWindow); }
    Q_INVOKABLE QVariantList homeRecentProjects() const { return m_projects->recentRows(); }
    // The Settings Project tab: {values, yours} in the dialog's control form for the projectable settings,
    // and {sources}: "project" or "local" for each one a project file sets. Empty without a Project.
    Q_INVOKABLE QVariantMap openProjectSettings(int shellWindow);
    Q_INVOKABLE QStringList projectOverrides(int shellWindow) const;
    // Projectable settings the window's Project sets that wait for trust (ADR 0030).
    Q_INVOKABLE QStringList projectWaitsForTrust(int shellWindow) const;
    // Writes each value that differs from the window's to project.toml and removes `cleared` from it; false when a write failed.
    Q_INVOKABLE bool applyProjectSettings(int shellWindow, const QVariantMap &values, const QStringList &cleared);
    // The Project tab's plugin pages: the plugin manager's rows of the plugins that are on, each with only its projectable
    // settings, and each setting with `project`: the Project's value, missing when it has none.
    Q_INVOKABLE QVariantList projectPluginSettings(int shellWindow) const;
    // Sets a plugin setting in project.toml; "null" removes it. Why it was refused, or "".
    Q_INVOKABLE QString setProjectPluginSetting(int shellWindow, const QString &plugin, const QString &setting,
                                                const QString &json);
    // The Project is untrusted and holds scripts (.hikari/automation/), a [plugins] table or AI keys it names.
    Q_INVOKABLE bool projectNeedsTrust(int shellWindow) const;
    // Why projectNeedsTrust: "scripts" (scripts or plugin settings) and "keys".
    Q_INVOKABLE QStringList projectTrustReasons(int shellWindow) const;
    // Settings › Project › AI: {trusted, rows, valuesFound, credentialsExists, credentialsPath}. A row is {id, name,
    // needsKey, known, env, entry, used, from}; used is "yours", "env", "file", "untrusted", "noFile", "notFound" or
    // "noKey". No key is ever in it.
    Q_INVOKABLE QVariantMap projectAiKeys(int shellWindow) const;
    // `names` maps provider ids to {env, entry}; an empty pair removes the entry. False when a write failed.
    Q_INVOKABLE bool applyProjectAiKeys(int shellWindow, const QVariantMap &names);
    // .hikari/credentials.toml with an empty entry for each named one, and .hikari/.gitignore.
    Q_INVOKABLE bool createProjectCredentials(int shellWindow);
    Q_INVOKABLE void openProjectCredentials(int shellWindow);
    // Providers (or "keys") whose key project.toml holds; the values are ignored.
    Q_INVOKABLE QStringList projectKeyValuesFound(int shellWindow) const;
    // Moves the keys project.toml holds into the credentials file, naming them there instead.
    Q_INVOKABLE bool moveProjectKeysToCredentials(int shellWindow);
    // The key the trusted Project open at `root` names for `providerId`.
    std::optional<std::string> projectAiKey(const QString &root, std::string_view providerId) const;
    // Adds the window's Project folder to trust.folders, which applies the Project again.
    Q_INVOKABLE void trustProject(int shellWindow);
    // {trusted, named: the ids its [plugins] table names, missing: those a trusted one enables that
    // aren't installed}; empty without a Project.
    Q_INVOKABLE QVariantMap projectPlugins(int shellWindow) const;
    Q_INVOKABLE void removeRecentProject(const QString &path) { m_projects->remove(path); }
    Q_INVOKABLE void removeMissingRecentProjects() { m_projects->removeMissing(); }
    // Close project: the rows to review before the window's tabs close; finishClose then closes
    // them, keeps them as the Project's last tabs and leaves the window on Home without a Project.
    Q_INVOKABLE QVariantList reviewCloseProject(int shellWindow);
    // {count, names} of the window's Project's last tabs; count 0 while any tab is open there.
    Q_INVOKABLE QVariantMap projectLastTabs(int shellWindow) const;
    Q_INVOKABLE bool reopenProjectTabs(int shellWindow);
    // The toast for a tab moved into `shellWindow`; "" when that window has no Project.
    Q_INVOKABLE QString projectMoveText(int shellWindow) const;
    // [explorer] exclude as the window's Project and the user set it.
    Q_INVOKABLE QStringList explorerExcludes(int shellWindow) const;
    // The index in windowTabs(shellWindow) of the tab saved at `path`; -1 when none is.
    Q_INVOKABLE int tabOfFile(int shellWindow, const QString &path) const;
    // Opens `path` in a new current tab, or in the current tab while it is an untouched Untitled one.
    Q_INVOKABLE bool openInTab(const QString &path);
    // Open subtitles' filters for the running plugins' formats, and their format ids, in the same order.
    Q_INVOKABLE QStringList pluginOpenFilters() const;
    Q_INVOKABLE QStringList pluginOpenFormats() const;
    // As reviewOpen, but read only by the plugin format `format`; the result comes in pluginOpenReviewed.
    Q_INVOKABLE QVariantMap reviewOpenAs(const QString &path, const QString &format);
    QString projectOf(int shellWindow) const { return m_projects->root(shellWindow); }
    std::optional<api::ProjectState> activeProject() const;
    static std::vector<std::string> projectAiExclude(const std::string &root);
    static application::AiReview::Disk reviewDisk();
    ProjectWindows &projects() { return *m_projects; }
    // "modified" when the target's file is newer than when last read or written;
    // "removed" once when it is gone (the Document becomes unsaved).
    Q_INVOKABLE QString externalChange();
    // A failed or stale reload keeps the Document as it is.
    Q_INVOKABLE bool reloadTarget();
    Q_PROPERTY(QString encodingSuggestion READ encodingSuggestion NOTIFY encodingSuggestionChanged)
    Q_PROPERTY(bool canReopenWithEncoding READ canReopenWithEncoding NOTIFY encodingSuggestionChanged)
    Q_PROPERTY(bool canAttach READ canAttach NOTIFY attachmentsChanged)
    bool canReopenWithEncoding() const;
    // The label of the legacy encoding the target's file looks like it is in; empty for UTF-8 and once dismissed.
    QString encodingSuggestion() const;
    Q_INVOKABLE void dismissEncodingSuggestion();
    // {name, label} rows: the suggested encoding first, then the others Reopen with encoding offers.
    Q_INVOKABLE QVariantList reopenEncodings() const;
    // Reads the target's file as `name` (an ICU name) into UTF-8; the Document starts modified, so the next save
    // writes UTF-8. A file that is not text in `name` keeps the Document as it is.
    Q_INVOKABLE bool reopenWithEncoding(const QString &name);

    // An ASS editing target that takes edits.
    bool canAttach() const;
    // {name, font, size (decoded bytes)} for the editing target's attachments, in file order.
    Q_INVOKABLE QVariantList attachmentRows() const;
    // What to confirm before attaching `files`: one over 10 MB, a total over 50 MB, a font whose licence
    // restricts embedding.
    Q_INVOKABLE QStringList attachmentWarnings(bool fonts, const QList<QUrl> &files) const;
    // One undo step ("Attach fonts" or "Attach graphics"); fonts are named as Aegisub names them ("_0").
    // Nothing is attached when a file cannot be read.
    Q_INVOKABLE bool attachFiles(bool fonts, const QList<QUrl> &files);
    // One undo step ("Remove attachment"); rows as attachmentRows lists them.
    Q_INVOKABLE bool removeAttachments(QList<int> rows);
    // Where `row` extracts to in `folder`: its name without any folder part; empty when it has none.
    Q_INVOKABLE QUrl attachmentFile(const QUrl &folder, int row) const;
    // "written", "failed", or "exists" when `file` exists and `replace` is false.
    Q_INVOKABLE QString extractAttachment(int row, const QUrl &file, bool replace);
    // id 0: the editing target. Its next save writes over the change on disk.
    Q_INVOKABLE bool acceptFileOnDisk(qulonglong id);
    // Opens the file on disk as the read-only reference and compares the two; false
    // when it could not be read.
    Q_INVOKABLE bool compareWithFileOnDisk();

    Q_INVOKABLE bool saveAs(const QString &path);
    Q_INVOKABLE bool saveAsUrl(const QUrl &url) { return saveAs(url.toLocalFile()); }
    Q_INVOKABLE QString localPath(const QUrl &url) const { return url.toLocalFile(); }
    Q_INVOKABLE QUrl fileUrl(const QString &path) const { return QUrl::fromLocalFile(path); }
    Q_INVOKABLE QString folderOf(const QUrl &file) const
    {
        if (!file.isLocalFile())
            return {};
        const QString folder = QFileInfo(file.toLocalFile()).absolutePath();
        return QFileInfo(folder).isDir() ? QUrl::fromLocalFile(folder).toString() : QString();
    }
    Q_INVOKABLE bool targetUntitled() const;
    // "dialog" when Save must ask for a file, "readonly" for a read-only file, "" to
    // save in place.
    Q_INVOKABLE QString saveRoute() const;
    // {folder, file, filter, filters, formats, extension}: formats[i] is "ass" for the
    // filter that converts to ASS, else "".
    Q_INVOKABLE QVariantMap saveDialogValues() const;
    // Adds the format's extension when missing. "readonly" asks again; "" when the
    // save started.
    Q_INVOKABLE QString saveChosen(const QUrl &file);
    // Saves in-place tabs now; returns the others, in tab order, as {id, route, title}. Route "scriptInfo": ask with scriptInfoQuestion first.
    Q_INVOKABLE QVariantList saveAll();
    // As saveRoute, saveDialogValues, saveChosen and Save for Document id (0: the
    // editing target).
    Q_INVOKABLE QString saveRouteFor(qulonglong id) const;
    Q_INVOKABLE QVariantMap saveDialogValuesFor(qulonglong id) const;
    // format "ass" converts a Document of another format to ASS before it is saved.
    Q_INVOKABLE QString saveChosenFor(qulonglong id, const QUrl &file, const QString &format = {});
    // {} when saving as file in format keeps the Document's format; else {convert: true} with
    // changes (what converting to ASS does, to confirm first) or problem.
    Q_INVOKABLE QVariantMap assConversionPreview(qulonglong id, const QUrl &file, const QString &format) const;
    Q_INVOKABLE bool saveDocument(qulonglong id);
    Q_INVOKABLE bool turnOffTranslationMode();
    // translationHint: why the mode is unavailable (a PlainText Document); else empty.
    Q_PROPERTY(bool translatorModeAvailable READ translatorModeAvailable NOTIFY tabsChanged)
    Q_PROPERTY(QString translationHint READ translationHint NOTIFY tabsChanged)
    Q_PROPERTY(bool directShowPlayback READ directShowPlayback NOTIFY playbackPlayerChanged)
    Q_PROPERTY(QString timecodesFile READ timecodesFile NOTIFY timecodesChanged)
    Q_PROPERTY(QString keyframesFile READ keyframesFile NOTIFY keyframesChanged)
    bool translatorModeAvailable() const;
    QString translationHint() const;
    Q_INVOKABLE bool turnOnTranslationMode();
    Q_INVOKABLE void setMoveTags(bool on);
    // The target can take Translation mode, has it off and was not declined this session.
    Q_INVOKABLE bool translationQuestionDue() const;
    Q_INVOKABLE void declineTranslationMode();
    Q_PROPERTY(bool saveWithVideoName READ saveWithVideoName WRITE setSaveWithVideoName NOTIFY saveWithVideoNameChanged)
    bool saveWithVideoName() const { return m_settings->boolean("subtitles.saveWithVideoName"); }
    void setSaveWithVideoName(bool on);
    Q_PROPERTY(bool markCurrentFrame READ markCurrentFrame WRITE setMarkCurrentFrame NOTIFY markCurrentFrameChanged)
    bool markCurrentFrame() const { return m_settings->boolean("grid.markCurrentFrame"); }
    void setMarkCurrentFrame(bool on);
    Q_INVOKABLE void openWebsite();
    // kind: "panel" or "window" (guide_links.h); anything else opens the guide's home.
    Q_INVOKABLE void openUserGuide(const QString &kind, const QString &id);
    // Native separators; empty without one.
    Q_PROPERTY(QString userFolder READ userFolder CONSTANT)
    QString userFolder() const;
    Q_INVOKABLE void openUserFolder();
    Q_INVOKABLE void openWhatIsSent();
    Q_PROPERTY(bool quitApproved READ quitApproved NOTIFY quitApprovedChanged)
    // A find and replace question waits for its answer.
    Q_PROPERTY(bool findBusy READ findBusy NOTIFY findBusyChanged)
    bool quitApproved() const { return m_quitApproved; }

    // A refused move of the active Line (its draft) leaves everything as it was.
    Q_INVOKABLE void selectLine(qulonglong id);
    Q_INVOKABLE void extendSelection(int rows);
    Q_INVOKABLE void clickLine(qulonglong id, int modifiers, bool endColumn = false, bool doubleClick = false);
    Q_INVOKABLE void dragSelection(qulonglong id);
    // first: the first Line of a run of generated Lines.
    Q_INVOKABLE void toggleFold(qulonglong first);
    Q_INVOKABLE void selectAllLines();
    // Only the active Line moves (the Grid's active Line was hidden).
    Q_INVOKABLE void moveActiveLine(qulonglong id);

    // One undo step each. timing: "" plain, "video" (at the video frame's time, 4 s
    // long) or "frame" (copies of the selection timed to the video frame).
    Q_INVOKABLE bool insertLine(bool before, const QString &timing = {});
    Q_INVOKABLE bool duplicateLines();
    Q_INVOKABLE bool deleteLines();
    Q_INVOKABLE bool deleteText();
    Q_INVOKABLE bool deleteTextKeepTags();
    // AU20 text commands on the shown selection, one undo step each. command: "balancedBreak",
    // "breakLeft", "breakRight", "removeBreaks", "wrapAtBreaksOnly", "lowercase", "uppercase",
    // "titleCase", "sentenceCase", "fullWidth", "halfWidth", "swapAlternatives".
    Q_INVOKABLE bool textCommand(const QString &command);
    Q_INVOKABLE bool selectionWrapsAtBreaksOnly() const;
    // mode: 0 Show, 1 Replace with symbol, 2 Hide (application::GridTagsMode).
    Q_INVOKABLE void setGridTagsMode(int mode);
    Q_INVOKABLE void cycleGridTagsMode();
    // kind: "join", "previous", "next", "first", "last", "karaoke".
    Q_INVOKABLE bool joinLines(const QString &kind);
    Q_INVOKABLE bool swapLines();
    Q_INVOKABLE bool moveLines(bool up);
    Q_INVOKABLE bool canMoveLines(bool up) const;
    Q_INVOKABLE bool makeContinuous(bool withPrevious);
    Q_INVOKABLE bool setNewFps(const QString &oldFps, const QString &newFps);
    Q_INVOKABLE bool setFpsFromVideo();
    Q_INVOKABLE bool filterLines();
    Q_INVOKABLE bool hideSelectedLines();
    Q_INVOKABLE bool turnOffFiltering();
    // documentRow: the Document row the +/- mark's hidden block follows.
    Q_INVOKABLE bool toggleHiddenBlock(int documentRow);
    Q_INVOKABLE QStringList styleNames() const;
    // Lines using each style, by name; the target's styles are there with 0.
    Q_INVOKABLE QVariantMap styleLineCounts() const;
    // The target's shown Lines using style become the selection; false when none.
    Q_INVOKABLE bool selectLinesWithStyle(const QString &style);
    // {key, title, original, written, generations: [{generation, written}]}.
    Q_INVOKABLE QVariantList recoveryBundles() const;
    // Opens a new unsaved copy with its draft pending; the bundle stays until dismissed.
    Q_INVOKABLE bool recoverBundle(const QString &key, qulonglong generation);
    Q_INVOKABLE void dismissBundle(const QString &key);
    // Files as they were before a save replaced them; the recoveryBundles shape.
    Q_INVOKABLE QVariantList earlierSaves();
    Q_INVOKABLE bool openEarlierSave(const QString &key, qulonglong generation);
    Q_INVOKABLE void deleteEarlierSaves(const QString &key);
    // All when date is invalid; a running session's work is never touched. Returns the
    // count removed.
    Q_INVOKABLE int removeAutosavesOlderThan(const QDate &date);
    bool autosaveNow();
    ui::FileWriteQueue &recoveryWrites() { return m_recoveryWrites; }
    bool autosavePending(application::DocumentId document) const;
    int autosaveIntervalMs() const;
    // kind: "videoTime", "frames", "chars", "words", "wraps", "tagBlocks" or "karaoke".
    Q_INVOKABLE bool splitLines(const QString &kind);
    // Each selected Line in pieces of `count` frames, or seconds; frames need video.
    Q_INVOKABLE bool splitEvery(int count, bool seconds);
    // The active Line split at the Line editor's caret (`position` in the Original text field, role 0,
    // as it shows); times: "estimate", "keep" or "video". Commits the draft first; a refusal goes to the
    // status bar.
    Q_INVOKABLE bool splitAtCursor(const QString &times, int role, int position);
    Q_INVOKABLE bool canSplitAtCursor(int role, int position) const;
    Q_INVOKABLE bool canPasteTranslation() const;
    Q_INVOKABLE QUrl targetFolder() const;
    Q_INVOKABLE bool pasteTranslationFile(const QUrl &file);
    Q_INVOKABLE bool canShiftTranslation() const;
    // tool: "shift" or "postprocessor", with the remembered values. One step named after the panel.
    // Empty when done, else the message; frames, end fixes and the postprocessor need an exact timebase.
    Q_INVOKABLE QString applyShift(const QString &tool);
    // What applyShift would do: {problem (empty when it can run), changed, total, amount (ms, or frames
    // when byFrames), targetMs (the video or audio mark time, -1 without), rows: [{line (1-based),
    // startBefore, endBefore, start, end, text, rules: ["leadIn", "leadOut", "gapClosed", "overlapClosed",
    // "snappedStart", "snappedEnd"]}], more (changed lines not in rows), ruleCounts: {leadIn, leadOut, gapClosed,
    // overlapClosed, snapped}}.
    Q_INVOKABLE QVariantMap shiftPreview(const QString &tool, int shellWindow);
    Q_INVOKABLE bool hasKeyframes() const;
    // 0: none. Ids are never reused.
    Q_INVOKABLE qulonglong editingTargetId() const;
    Q_INVOKABLE bool exactTimebase() const;
    // Empty: loaded (or kept until a video opens); else the message.
    Q_INVOKABLE QString openKeyframes(const QUrl &file);
    // Writes the video's current keyframes as an Aegisub keyframes file. Empty: saved; else the message.
    Q_INVOKABLE QString saveKeyframesFile(const QUrl &file);
    // Drops the loaded keyframes file; the video's own keyframes come back.
    Q_INVOKABLE void closeKeyframes();
    // The current tab's loaded keyframes file; empty when none.
    QString keyframesFile() const;
    Q_INVOKABLE QString activeLineStyle() const;
    // {subsWidth, subsHeight, videoWidth, videoHeight, hasVideo, matrix, videoMatrix, matrices} (without a
    // video the video size is the subtitles'); matrix is "" unless the subtitles name one that converts, and
    // videoMatrix "" unless the video's does. Empty for a Document that is not ASS.
    Q_INVOKABLE QVariantMap resampleValues() const;
    // [left, right, top, bottom]: application::fittingEdges.
    Q_INVOKABLE QVariantList resampleEdges(int subsWidth, int subsHeight, int width, int height, bool crop) const;
    // `edges` as resampleEdges gives them; `matrix` converts the colours to it ("" keeps the matrix).
    Q_INVOKABLE bool resample(int subsWidth, int subsHeight, int width, int height, bool stretch,
                              bool adjustRotations = true, const QVariantList &edges = {},
                              const QString &matrix = {});
    // option: 0 only the resolution, 1 resample, 2 resample with stretch, 3 keep; resampling adjusts 3D
    // rotations. `setLayout` sets the layout resolution to the video's in the same step.
    Q_INVOKABLE bool matchVideoResolution(int option, bool setLayout = false);
    // The video's shown frame; null without one, or for a frame a player keeps as Y'CbCr.
    QImage shownFrame() const;
    // {data (the clipboard's Power-Pin data when it fits the selection), frames, firstFrame, relativeFrame,
    // lines, fitFlat}; empty without an exact video timebase or selected lines.
    Q_INVOKABLE QVariantMap perspectiveTrackingValues() const;
    // {state: "idle" | "ok" | "warning" | "error", text, canApply}.
    Q_INVOKABLE QVariantMap checkPerspectiveTracking(const QString &data, int relativeFrame) const;
    // Empty when done, else why not.
    Q_INVOKABLE QString applyPerspectiveTracking(const QString &data, int relativeFrame, int orgMode, bool fitFlat,
                                                 bool moveClips, bool scaleBorders);
    // {data (the clipboard's motion data), frames, firstFrame, relativeFrame, lines}; empty without frame
    // times or selected lines.
    Q_INVOKABLE QVariantMap motionDataValues() const;
    // {state, text, canApply, clipState, clipText, dataFrames}. dataStart > 0 extrapolates data shorter than the
    // selection, starting at that frame of it.
    Q_INVOKABLE QVariantMap checkMotionData(const QString &data, const QString &clipData, int relativeFrame,
                                            int dataStart) const;
    // The dialog's values by name; empty when done, else why not.
    Q_INVOKABLE QString applyMotionData(const QString &data, const QString &clipData, const QVariantMap &options);
    // Empty when done, else why not.
    Q_INVOKABLE QString revertMotionData();
    // {ok, text}: the toast's text, or why nothing was copied.
    Q_INVOKABLE QVariantMap copyMotionData();
    Q_INVOKABLE QVariantMap copyPowerPinTrack();
    Q_INVOKABLE QVariantMap extrapolateMoves();
    // {changed, deleted, rows: [{row, before, after, deleted}], more}: what removeTags(options) does,
    // the first 200 rows.
    Q_INVOKABLE QVariantMap tagRemovalPreview(const QVariantMap &options) const;
    // {ok, text}. Options: families (TagFamily ints), scope "start"/"inline"/"all", lines
    // "selected"/"file", and the Cleanup flags by their names.
    Q_INVOKABLE QVariantMap removeTags(const QVariantMap &options);
    // The selected run interpolated with the dialog's {accel, shortestRotation, cascade, excluded}: {count,
    // firstRow, lastRow, problem, startBlockOnly, changes [{id, tag, before, from, to, fromColour, toColour,
    // skip}], results [{row, text}]}. The video shows the result until clearInterpolationPreview().
    Q_INVOKABLE QVariantMap interpolationPlan(const QVariantMap &options);
    // Empty when done, else why not.
    Q_INVOKABLE QString applyInterpolation(const QVariantMap &options);
    Q_INVOKABLE void clearInterpolationPreview();
    // {lines, firstFrame, frames}; empty without frame times or selected lines.
    Q_INVOKABLE QVariantMap extendTrackingValues() const;
    // {state, text, canApply}.
    Q_INVOKABLE QVariantMap checkExtendTracking(int frames, bool after) const;
    // Empty when done, else why not.
    Q_INVOKABLE QString extendTrackedLines(int frames, bool after, bool origin);
    // {text} or {error}.
    Q_INVOKABLE QVariantMap readTrackingFile(const QUrl &url) const;
    // {state, text, canApply} for the dialog's options.
    Q_INVOKABLE QVariantMap checkLayerBuilders(const QVariantMap &options) const;
    // The video shows the selected Lines' stacks until cleared.
    Q_INVOKABLE void setLayerPreview(const QVariantMap &options);
    Q_INVOKABLE void clearLayerPreview();
    // Empty when built, else why not.
    Q_INVOKABLE QString applyLayerBuilders(const QVariantMap &options);
    // With the options the dialog last built with; {ok, text}.
    Q_INVOKABLE QVariantMap repeatLayerBuilders();
    // Hands the selected Lines to the window's node effects as a typesetting graph's targets.
    Q_INVOKABLE bool targetTypesettingGraph();
    // choice 1 sets the video's value, 2 (missingLayoutRes) the PlayRes; false when the question is stale.
    Q_INVOKABLE bool answerVideoProperty(const QVariantMap &question, int choice);
    // The question's setting then does what `choice` did: 0 leaves things as they are.
    Q_INVOKABLE void stopAskingVideoProperty(const QString &kind, int choice);
    Q_PROPERTY(bool includesCsri READ includesCsri CONSTANT)
    Q_PROPERTY(bool includesVsfilter READ includesVsfilter CONSTANT)
    static bool includesCsri();
    static bool includesVsfilter();
    Q_PROPERTY(bool askForBadResolution READ askForBadResolution WRITE setAskForBadResolution NOTIFY askForBadResolutionChanged)
    bool askForBadResolution() const { return !m_settings->boolean("video.dontAskForBadResolution"); }
    void setAskForBadResolution(bool on);
    // {find, with, matchCase, regex, field, dialogues, comments, mode, action} and the
    // recent searches.
    Q_INVOKABLE QVariantMap selectLinesSettings() const;
    // From now on the dialog's options and recent searches survive "Set default".
    Q_INVOKABLE QVariantMap openSelectLines();
    // Writes the options, not the recent searches (only a selection run writes those).
    Q_INVOKABLE void saveSelectLinesSettings(const QVariantMap &settings);
    // Returns the message to show.
    Q_INVOKABLE QString selectLines(const QVariantMap &settings, bool allTabs);
    // The chosen styles as an anchored pattern.
    Q_INVOKABLE QString selectStylesPattern(const QStringList &styles) const;
    Q_PROPERTY(bool spellingOn READ spellingOn WRITE setSpellingOn NOTIFY spellingChanged)
    Q_PROPERTY(QString dictionaryLanguage READ dictionaryLanguage NOTIFY spellingChanged)
    Q_PROPERTY(bool suggestionsOnDoubleClick READ suggestionsOnDoubleClick WRITE setSuggestionsOnDoubleClick NOTIFY spellingChanged)
    bool spellingOn() const;
    void setSpellingOn(bool on);
    QString dictionaryLanguage() const;
    // Restarts the spell checker and clears its marks, also for the current language.
    void setDictionaryLanguage(const QString &symbol);
    bool suggestionsOnDoubleClick() const;
    void setSuggestionsOnDoubleClick(bool on);
    // 1 (Translated) in translation mode, else 0.
    Q_INVOKABLE int spellingRole() const;
    // Flat [start, end) pairs of the field's text; none while spelling is off.
    Q_INVOKABLE QVariantList editorSpellingMarks(int role);
    // {word, start, end, suggestions}; empty when none.
    Q_INVOKABLE QVariantMap editorMisspellAt(int role, int position);
    Q_INVOKABLE bool replaceEditorMisspell(int role, int position, const QString &replacement);
    // `project`: into the window's Project dictionary.txt instead of the user's.
    Q_INVOKABLE bool addEditorWord(const QString &word, bool project = false);
    // options: {ignoreComments, ignoreUpperCase, project (Add to dictionary's tier)}. Each returns {found, available, line,
    // before, after, word, suggestions, replacement, changed, problem, unchanged,
    // restarted, lines, checked, tally, language, folder}: found false: no errors; available false: no
    // dictionary; line: the Grid's number; unchanged: the action did nothing; restarted: the Line changed
    // since the word was shown, so the walk started again from it; lines: the document's; checked: the
    // lines walked; tally: {found, replaced, ignored, added}; language: the dictionary's name; folder:
    // where dictionaries are looked for; from, to: the word in the Line editor's field, -1 when not shown;
    // off: spelling is turned off in Settings, not missing a dictionary.
    Q_INVOKABLE QVariantMap openSpellChecker(const QVariantMap &options, int shellWindow);
    Q_INVOKABLE QVariantMap spellCheckerActivated(const QVariantMap &options);
    Q_INVOKABLE QVariantMap spellCheckerReplace(const QString &replacement, const QVariantMap &options);
    Q_INVOKABLE QVariantMap spellCheckerReplaceAll(const QString &misspell, const QString &replacement,
                                                   const QVariantMap &options);
    Q_INVOKABLE QVariantMap spellCheckerIgnore(const QVariantMap &options);
    Q_INVOKABLE QVariantMap spellCheckerIgnoreAll(const QString &word, const QVariantMap &options);
    Q_INVOKABLE QVariantMap spellCheckerAddWord(const QString &word, const QVariantMap &options);
    Q_INVOKABLE void closeSpellChecker(int shellWindow);
    // [{symbol, name}]: the installed dictionaries, then the plugins'.
    Q_INVOKABLE QVariantList dictionaryChoices() const;
    // Into project.toml when the window's Project sets the language, else the user's settings.
    Q_INVOKABLE void chooseDictionaryLanguage(const QString &symbol, int shellWindow);
    Q_INVOKABLE QStringList addedDictionaryWords() const;
    Q_INVOKABLE bool removeDictionaryWords(const QStringList &words);
    Q_PROPERTY(bool grammarOn READ grammarOn NOTIFY grammarChanged)
    // The pinned harper-ls release.
    Q_PROPERTY(QString grammarVersion READ grammarVersion CONSTANT)
    bool grammarOn() const;
    QString grammarVersion() const;
    // Flat [start, end) pairs while the field's text is the one checked (none for a
    // comment, or while grammar check is off).
    Q_INVOKABLE QVariantList editorGrammarMarks(int role);
    // {rule, group (its index), groupName, message, suggestions, word (a spelling
    // finding), text, start, end}.
    Q_INVOKABLE QVariantMap editorGrammarAt(int role, int position);
    // Tags inside the finding's text are kept in order.
    Q_INVOKABLE bool replaceEditorGrammar(int role, int position, const QString &replacement);
    // The switched-off group's index (undo: setGrammarGroup(index, true)); -1 for a
    // rule Harper doesn't list.
    Q_INVOKABLE int ignoreGrammarRule(const QString &rule);
    Q_INVOKABLE void setGrammarGroup(int group, bool on);
    // {id, name, description, rules}.
    Q_INVOKABLE QVariantList grammarGroups() const;
    Q_INVOKABLE bool addGrammarWord(const QString &word, bool project = false);
    // Each returns {on, walking, done, checked, total, count, index (1-based among
    // count), found, line, groupName, message, before, text, after, suggestions,
    // replacement, word, problem}; found false with done: no findings.
    // grammarWalkIgnoreRule's also has ignoredGroup. Only dialogue Lines are checked.
    Q_INVOKABLE QVariantMap startGrammarWalk(int shellWindow);
    Q_INVOKABLE QVariantMap grammarWalkState(int shellWindow);
    Q_INVOKABLE QVariantMap cancelGrammarWalk();
    Q_INVOKABLE QVariantMap grammarWalkReplace(const QString &replacement);
    Q_INVOKABLE QVariantMap grammarWalkIgnore();
    Q_INVOKABLE QVariantMap grammarWalkIgnoreRule();
    Q_INVOKABLE QVariantMap grammarWalkAddWord(bool project = false);
    Q_INVOKABLE void closeGrammarWalk(int shellWindow);
    // {rows, unlisted}: a row for each of the first core::kListedProblems ({document,
    // line (ids), number (the Grid's 1-based row), check, detail}), unlisted the rest.
    Q_INVOKABLE QVariantMap checkKaraoke() const;
    // False when the target changed, lacks the Line, or the editor refuses to leave it.
    Q_INVOKABLE bool showKaraokeLine(qulonglong document, qulonglong line);
    // {format, options (export flags, lines "all"/"selected"/"shown", fps), extensions (by format),
    // all, selected, shown (Dialogue counts), videoFps (0 without video), folder, name}: the editing
    // target's last export choice, else the last export's; empty without an editing target.
    Q_INVOKABLE QVariantMap exportSetup() const;
    // Writes a copy of the editing target (its Document is never changed) and remembers the choice.
    // options.steps, [{id, on, settings}], run on the copy first for HikariSub's own formats; a failing step
    // writes nothing. {ok, problem} or {ok, file, document, written, comments, empty, notes: [{line, number,
    // losses}]}, both with steps: [{id, name, state, lines, problem, error}] when steps ran and stepsFailed when
    // one failed; {pending} while a Lua step runs, the result then coming from pluginExportFinished
    // ({ok: false, stopped, steps} after stopExport).
    Q_INVOKABLE QVariantMap exportTo(const QUrl &file, const QString &format, const QVariantMap &options);
    // Stops a pending exportTo's steps; nothing is written.
    Q_INVOKABLE void stopExport();
    // Before export's lists for the editing target: {available: [{id, name, priority, hasConfig, script}],
    // newList, fromFile (empty without an Export Filters line): [{id, on, settings}], recipes: [{name, tier,
    // hidden}], hasProject}.
    Q_INVOKABLE QVariantMap exportSteps() const;
    // Asks a Lua step's script for its settings dialog, showing `settings`; exportStepDialogReady answers.
    Q_INVOKABLE bool askExportStepDialog(const QString &id, const QVariantMap &settings);
    // The settings a step's dialog values give, by control name.
    Q_INVOKABLE QVariantMap exportStepSettings(const QString &id, const QVariantList &values) const;
    Q_INVOKABLE QVariantList exportRecipe(const QString &name, const QString &tier) const;
    Q_INVOKABLE bool saveExportRecipe(const QString &name, const QString &tier, const QVariantList &steps);
    Q_INVOKABLE bool removeExportRecipe(const QString &name, const QString &tier);
    Q_INVOKABLE bool renameExportRecipe(const QString &tier, const QString &from, const QString &to);
    // The panel's values: {scope ("document", "openDocuments", "folder"),
    // replaceShown, find, replace, styles, filters, folder, field ("text", "style",
    // "actor", "effect"), lines ("all", "selected", "fromSelection"), matchCase, regex,
    // matchAt ("anywhere", "start", "end"), inText ("all", "outsideTags",
    // "insideTags"), includeComments, subfolders, hiddenFolders} plus the recent lists
    // {finds, replacements, filterList, paths}. openFindReplace reads the recent lists.
    Q_INVOKABLE QVariantMap openFindReplace();
    Q_INVOKABLE QVariantMap findReplaceSettings() const;
    Q_INVOKABLE void saveFindReplaceSettings(const QVariantMap &settings);
    // action: "find", "findPrevious", "findAll", "replace" or "replaceAll"; Find all
    // and Replace all work in the values' scope. findFinished ends it. Ignored while
    // findBusy.
    Q_INVOKABLE void runFindReplace(const QString &action, const QVariantMap &settings);
    // {total, current} in the shell window's current tab; current is 0 when the last match
    // is not one of them.
    Q_INVOKABLE QVariantMap findCount(const QVariantMap &settings, int shellWindow);
    // Empty unless the values hold an invalid regular expression.
    Q_INVOKABLE QString findPatternError(const QVariantMap &settings) const;
    Q_INVOKABLE void findNext();
    Q_INVOKABLE void findPrevious();
    // answer: "ok", "yes", "no" or "cancel".
    Q_INVOKABLE void answerFindQuestion(int id, const QString &answer);
    bool findBusy() const;
    // The text selected in the Line editor, or find as it is.
    Q_INVOKABLE QString findReplaceActivated(const QString &find, int shellWindow);
    Q_INVOKABLE void resetFindReplace();
    // Rows {header, text, line, before, match, after, checked, visible}.
    Q_INVOKABLE QVariantList findResults(int shellWindow) const;
    Q_INVOKABLE bool findResultsShown(int shellWindow) const;
    Q_INVOKABLE bool canReplaceFindResults(int shellWindow) const;
    Q_INVOKABLE void checkFindResults(bool check);
    Q_INVOKABLE void toggleFindResult(int row);
    Q_INVOKABLE void toggleFindGroup(int row);
    Q_INVOKABLE void showFindResult(int row);
    Q_INVOKABLE void replaceFindResults(const QString &replacement);
    void setFindQuestionHandler(std::function<int(int kind, const QString &text)> handler);
    // Default: ReplaceBackup beside the settings file, none without one.
    void setReplaceBackupFolder(const QString &folder) { m_replaceBackup = folder; }
    Q_INVOKABLE QVariantMap scriptProperties();
    Q_INVOKABLE bool applyScriptProperties(const QVariantMap &values, const QVariantMap &edits, bool linkResolutions);
    // With scriptProperties.askForChange on: the {key, from, to} the next save would write, for the dialog to ask about.
    Q_INVOKABLE QVariantList scriptInfoQuestion(qulonglong id) const;
    // The keys the next save of `id` writes while askForChange is on; none skips them.
    Q_INVOKABLE void approveScriptInfo(qulonglong id, const QStringList &keys);
    Q_INVOKABLE bool shiftTranslation(int mode);
    Q_INVOKABLE bool changeAlignment(int an);
    // edge: 0 left, 1 centre, 2 right, 3 top, 4 middle, 5 bottom; grid.alignToVideoFrame picks the reference.
    Q_INVOKABLE bool alignLines(int edge);
    Q_INVOKABLE bool distributeLines(bool vertical);
    Q_INVOKABLE bool positionToMargins();
    Q_INVOKABLE bool marginsToPosition();
    Q_INVOKABLE bool phantom(bool keepEnd);
    // tag: 0 blur, 1 bord, 2 shad, 3 alpha, 4 an, 5 fsp.
    Q_INVOKABLE bool cycleTag(int tag, bool back);
    Q_INVOKABLE bool makeGroups();
    // description: the id of the group's description Line.
    Q_INVOKABLE bool toggleGroup(qulonglong description);
    Q_INVOKABLE bool renameGroup(qulonglong description, const QString &text);
    Q_INVOKABLE bool removeGroup(qulonglong description);
    Q_INVOKABLE bool selectGroup(qulonglong description);
    Q_INVOKABLE bool addLinesToGroup(qulonglong description);
    Q_INVOKABLE bool copyGroup(qulonglong description);
    Q_INVOKABLE QString groupTitle(qulonglong description) const;
    Q_INVOKABLE bool canConvertFolds() const;
    Q_INVOKABLE bool convertFoldsToGroups();
    // key: "start", "end", "style", "actor", "effect" or "layer"; text keys use
    // the locale's collation.
    Q_INVOKABLE bool sortLines(const QString &key, bool selectedOnly);
    Q_INVOKABLE bool copyLines();
    Q_INVOKABLE bool cutLines();
    Q_INVOKABLE bool pasteLines();
    // {label, bit, checked (as last chosen)}; copy and paste offer different lists.
    Q_INVOKABLE QVariantList columnChoices(bool paste);
    // shownOnly: only those the filter shows.
    Q_INVOKABLE int selectedLineCount(bool shownOnly = false) const;
    // The style step from the active Line: {from, fromNumber, id, number}; no id at either end.
    // Through the picked Lines when several are picked, else every shown Line, in Grid order.
    Q_INVOKABLE QVariantMap styleStep(int direction) const;
    // columns: bits OR'ed; the choice is remembered.
    // tagNames: the comma list of the NamedTags bit ("\blur, \3c").
    Q_INVOKABLE bool copyColumns(int columns, const QString &tagNames = {});
    Q_INVOKABLE bool pasteColumns(int columns, const QString &tagNames = {});
    Q_INVOKABLE QString columnTagNames() const;
    void setChangeActiveOnSelection(bool on) { m_settings->set("grid.changeActiveOnSelection", on); }

    Q_PROPERTY(hikari::ui::SettingsStore *settings READ settingsStore CONSTANT)
    ui::SettingsStore *settingsStore() const { return m_settings.get(); }
    // The subtitles the video overlay was given last (the draft while editing live).
    const std::vector<std::byte> &videoScript() const { return activeMedia().videoScript; }
    application::AudioCacheSettings audioSettings() const { return m_audioSettings(); }
    // {values (by setting id), languages, dictionaries, catalogs, styles, warnings}.
    // Opening fixes an FFMS2 seeking value outside 0-3 to 2 and loads the conversion
    // catalog.
    Q_INVOKABLE QVariantMap openSettingsDialog();
    // {looking} while the system's output devices are first listed, then {labels, index}: the output device
    // choices and the stored one, as Settings' audio.outputDevice values index them. audioOutputsChanged says
    // when to ask again.
    Q_INVOKABLE QVariantMap audioOutputChoices();
    // Writes only controls whose value differs from the stored one. resetAll: every
    // setting but the appearance, hotkeys and recent files goes back to its default first.
    Q_INVOKABLE void applySettings(const QVariantMap &values, bool resetAll = false);
    // The controls' values as openSettingsDialog() gives them, after a change from outside the window.
    Q_INVOKABLE QVariantMap currentSettings();
    // Opens in the system's editor: "settings" (settings.toml), "hotkeys", "plugins" (plugins.json) or
    // "project" (the window's .hikari/project.toml), or "local" (project.local.toml).
    Q_INVOKABLE void openSettingsFile(int shellWindow, const QString &file);
    // Due after the first start; Finish, Skip setup, Close and Esc mark it done.
    Q_INVOKABLE bool gettingStartedDue() const;
    // As openSettingsDialog(), plus legacy: whether a HikariSub legacy installation was
    // found.
    Q_INVOKABLE QVariantMap openGettingStarted();
    // The values as the import's chosen rows would leave them; nothing is written.
    Q_INVOKABLE QVariantMap gettingStartedImported(const QVariantMap &values);
    // index: into the opening's languages; neither call saves anything.
    Q_INVOKABLE void previewLanguage(int index);
    Q_INVOKABLE void endLanguagePreview();
    // import: the chosen rows first (in effect at the next start), then the pages'
    // values over them. False, with nothing written, when the import cannot be staged.
    Q_INVOKABLE bool finishGettingStarted(const QVariantMap &values, bool import);
    Q_INVOKABLE void skipGettingStarted();
    // [start, end) pairs; dictionary: an index into the opening's list; none while on
    // is false.
    Q_INVOKABLE QVariantList sampleSpellingMarks(const QString &text, bool on, int dictionary);
    // renderer: an index into the opening's list. Returns a PNG data URL.
    Q_INVOKABLE QString sampleFrame(int renderer, int width, int height);
    // device: an index into the opening's list.
    Q_INVOKABLE void playTestSound(int device);
    // The controls' state at the defaults; nothing is stored until applySettings.
    Q_INVOKABLE QVariantMap resetSettings(const QVariantMap &values);
    // page: an OptionsPage id ("general", "appearance", ...); stored only by applySettings.
    Q_INVOKABLE QVariantMap resetSettingsPage(const QVariantMap &values, const QString &page);
    // The conversion catalog's Styles.
    Q_INVOKABLE QStringList settingsStyles() const;
    // Loads the catalog; returns {values, styles}.
    Q_INVOKABLE QVariantMap chooseSettingsCatalog(const QVariantMap &values, int index);
    // Native separators.
    Q_INVOKABLE QString settingsFolderPath(const QUrl &url) const;

    Q_INVOKABLE void openAudioFromVideo();
    // {path, label} rows; missing local files are pruned first.
    Q_INVOKABLE QVariantList recentAudio();
    // The video's folder, else the latest recent video's.
    Q_INVOKABLE QUrl audioDialogFolder() const;
    // {path, label} rows; missing local files are pruned first.
    Q_INVOKABLE QVariantList recentVideos();
    Q_INVOKABLE QVariantList recentKeyframes();
    Q_INVOKABLE QString openKeyframesFile(const QString &path);
    Q_INVOKABLE QUrl videoDialogFolder() const;
    // "*.mkv *.mp4 …": every video extension, for open-dialog filters.
    Q_INVOKABLE QString videoFilePatterns() const;
    Q_INVOKABLE QUrl keyframesDialogFolder() const;
    // Empty: loaded; else the message.
    Q_INVOKABLE QString openTimecodesFile(const QString &path);
    // Empty: saved; else the message.
    Q_INVOKABLE QString saveTimecodesFile(const QString &path);
    Q_INVOKABLE void closeTimecodes();
    Q_INVOKABLE QVariantList recentTimecodes();
    Q_INVOKABLE QUrl timecodesDialogFolder() const;
    // The current tab's loaded timecodes file; empty when none.
    QString timecodesFile() const;
    Q_INVOKABLE QVariantMap dummyVideoDefaults() const;
    // The error to log, else empty.
    Q_INVOKABLE QString openDummyVideo(const QVariantMap &values);
    Q_INVOKABLE bool nextVideoFile(bool next);
    // -1: a rate it refuses.
    Q_INVOKABLE int dummyVideoFrames(const QString &fps, int durationMs) const;
    // "" when it would open none.
    Q_INVOKABLE QString nextVideoFileName(bool next) const;
    // "" when the walk would open none.
    Q_INVOKABLE QString nextVideoFilePath(bool next) const;
    // Walks only while it still leads to expected; else false, nothing done.
    Q_INVOKABLE bool nextVideoFileIfStill(bool next, const QString &expected);
    // Centres the audio box on the video's time (0 without video); mark: the mark too.
    Q_INVOKABLE void setAudioFromVideo(bool mark);
    Q_INVOKABLE bool setTimeFromVideo(bool end);
    Q_INVOKABLE bool joinPreviousToAudioSelection();
    Q_INVOKABLE bool shiftFramesToVideo(bool byEnd, bool following);
    Q_INVOKABLE bool selectLineFromVideo();
    // Commits the Line editor's change first; acts only with
    // GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN on and a Document with a file.
    Q_INVOKABLE bool selectVisibleLineAfterFullScreen();
    // Pauses, selects the Line at the video's time (a Document with a file) and leaves
    // fullscreen.
    Q_INVOKABLE bool openEditorFromFullScreen();
    Q_INVOKABLE bool selectLinesVisibleOnVideo();
    Q_INVOKABLE bool snapToKeyframe(bool start);
    // Timing helpers on the selection; false (nothing done) without an exact timebase or when no Line changes.
    Q_INVOKABLE bool snapToAdjacentKeyframe(bool end, bool next);
    // Writes the audio from the earliest selected start to the latest selected
    // end as a mono 16-bit WAV; the problem, or empty when saved.
    Q_INVOKABLE QString saveSelectedAudio(const QUrl &file);
    Q_INVOKABLE bool canSaveSelectedAudio();
    Q_INVOKABLE bool snapToScene();
    // The amounts are audio.leadInValue / audio.leadOutValue.
    Q_INVOKABLE bool changeLead(bool end, bool add);
    Q_INVOKABLE bool nudgeEdge(bool end, int steps, bool shiftFollowing = false);
    Q_INVOKABLE bool extendNeighbour(bool next);
    // The Timing assistant's suggestion for the active Line, from the postprocessor rules:
    // {ok, line, index, count, style, text, startBefore, endBefore, start, end, startReason,
    // endReason, startFrames, endFrames, linked, linkedEndBefore, leadIn, leadOut, keyframes, windowStart,
    // windowEnd}; ok false with "problem".
    Q_INVOKABLE QVariantMap timingSuggestion(int shellWindow);
    // Applies the suggestion (startMs/endMs override it when >= 0) in one step, then makes
    // the next uncommented Line active.
    Q_INVOKABLE bool acceptTimingSuggestion(int shellWindow, int startMs = -1, int endMs = -1);
    Q_INVOKABLE bool skipTimingSuggestion(int shellWindow);
    Q_INVOKABLE bool centerTimesInFrames();
    Q_INVOKABLE bool commitAndAdvance();

    ui::ShellController &shell() const { return *activeViews().shell; }
    ui::LineEditorController &editor() const { return *activeViews().editor; }
    ui::TemplateEditorController &templateEditor() const { return *activeViews().templateEditor; }
    ui::NodeEffectsController &nodeEffects() const { return *activeViews().nodeEffects; }
    ui::VideoController &video() { return *activeMedia().video; }
    backends::QtGeneralPlayer &generalPlayer() { return *activeMedia().generalPlayer; }
    // The general player, or on Windows DirectShow when video.playbackPlayer is 1 (never
    // a fallback).
    application::GeneralPlayerPort &activePlayer() { return *activeMedia().video->session().generalPlayer(); }
    bool directShowPlayback() const;
#ifdef _WIN32
    backends::DirectShowPlayer *directShowPlayer() { return m_directShow.get(); } // tests
#endif
    // While DirectShow plays: its graph's filters in order, {name, enabled (has property
    // pages)}; empty otherwise.
    Q_INVOKABLE QVariantList playerFilters() const;
    // Modal, owned by item's window, at (x, y) in item.
    Q_INVOKABLE bool showPlayerFilterProperties(const QString &name, QObject *item, qreal x, qreal y);
    ui::AudioController &audio() { return *activeMedia().audio; }
    AutomationShell &automation() { return *m_automation; }
    // Runs node effects' Lua nodes in their own sandboxed helper, started on first use.
    application::LuaNodePort &luaNodes();
    application::shape::GlyphOutlinePort &glyphOutlines();
    AutomationHotkeysController &automationHotkeys() { return *m_automationHotkeys; }
    SettingsImportController &settingsImport() { return *m_settingsImport; }
    HotkeysController &hotkeys() { return *m_hotkeys; }
    UpdateChecker &updates() { return *m_updates; }
    Analytics &analytics() { return *m_analytics; }
    DiscordPresence &presence() { return *m_presence; }
    StarPrompt &starPrompt() { return *m_starPrompt; }
    AutomationResetNotice &automationReset() { return *m_automationReset; }
    CrashReports &crashReports() { return *m_crashReports; }
    WhatsNew &whatsNew() { return *m_whatsNew; }
    StyleManagerController &styleManager() { return *m_styleManager; }
    KanjiTimerController &kanjiTimer() const { return *activeViews().kanjiTimer; }
    AlignToVideoController &alignToVideo() { return *m_alignToVideo; }
    VideoAnalysisController &videoAnalysis() { return *m_videoAnalysis; }
    LyricsImportController &lyricsImport() { return *m_lyricsImport; }
    TextImportController &textImport() { return *m_textImport; }
    QcNotesController &qcNotes() { return *m_qcNotes; }
    ProblemsController &problemsList() { return *m_problemsList; }
    application::Problems &problems() { return m_problems; }
    FontCollectorController &fontCollector() { return *m_fontCollector; }
    FontCatalogsController &fontCatalogs() { return *m_fontCatalogs; }
    MatroskaController &matroska() { return *m_matroska; }
    backends::SubtitleRendererSelection &subtitleRenderer() { return m_renderer; }
    static QString subtitleRendererLabel(const std::string &name);
    static QString outputDeviceLabel(const application::OutputDeviceChoice &choice);
    application::OutputRoute audioRoute()
    {
        ensureAudioRoute();
        return m_audioRouting->route();
    }
    // {label, checked, id, name} entries, the stored choice checked; choosing one stores
    // it as Settings' OK does.
    Q_INVOKABLE QVariantList audioOutputMenu();
    Q_INVOKABLE void chooseAudioOutput(const QString &id, const QString &name);
    Q_PROPERTY(QString audioOutputName READ audioOutputName NOTIFY audioOutputChanged)
    QString audioOutputName() const;
    backends::AudioBoxPlayer &audioPlayer() { return *activeMedia().audioPlayer; }
    ui::LogController &log() { return *m_log; }
    Localisation &localisation() { return *m_localisation; }
    ui::TagButtonsController &tagButtons() { return *m_tagButtons; }
    ui::ColourPickerController &colourPicker() { return *m_colourPicker; }
    Q_INVOKABLE void colourPickerOpened();
    ui::WorkspaceLayoutController &workspaceLayout() { return *m_workspaceLayout; }
    ui::ShiftTimesController &shiftTimesSettings() { return *m_shiftTimes; }
    ui::GridFilterController &gridFilter() { return *m_gridFilter; }
    ui::VisualToolsController &visualTools() const { return *activeViews().visualTools; }
    ui::VideoViewController &videoView() const { return *activeViews().videoView; }
    ui::StatusBarController &statusBar() const { return *activeViews().statusBar; }
    ui::VideoFullscreenController &videoFullscreen() { return *activeViews().fullscreen; }
    application::DocumentFiles &files() { return *m_files; }
    application::Workspace &workspace() { return m_workspace; }
    Q_PROPERTY(hikari::app::ApiHost *apiHost READ apiHost CONSTANT)
    // The window the API and forwarded launches act on: the one last used, never a hidden first window.
    Q_PROPERTY(int lastUsedWindow READ lastUsedWindow NOTIFY lastUsedWindowChanged)
    // A tab is being dragged and dropped between windows, as on Wayland.
    Q_PROPERTY(bool tabDragging MEMBER m_tabDragging NOTIFY tabDraggingChanged)
    ApiHost *apiHost() const { return m_apiHost.get(); }
    AiFeatures *ai() const { return m_ai.get(); }
    AiSettings *aiSettings() const { return m_aiSettings.get(); }
    ReviewController *review() const { return m_review.get(); }
    AgentController *agent() const { return m_agent.get(); }
    SkillsSettings *skillsSettings() const { return m_skillsSettings.get(); }
    InlineAiController *inlineAi() const { return m_inlineAi.get(); }
    Q_PROPERTY(hikari::app::PluginManager *pluginManager READ pluginManager CONSTANT)
    PluginManager *pluginManager() const { return m_pluginManager.get(); }
    Q_PROPERTY(hikari::app::PluginMarketplace *pluginMarketplace READ pluginMarketplace CONSTANT)
    PluginMarketplace *pluginMarketplace() const { return m_pluginMarketplace.get(); }
    Q_PROPERTY(hikari::app::PluginRuntime *pluginRuntime READ pluginRuntime CONSTANT)
    PluginRuntime *pluginRuntime() const { return m_pluginRuntime.get(); }
    LanguageProviders *languageProviders() const { return m_languageProviders.get(); }
    LanguageServers *languageServers() const { return m_languageServers.get(); }
    QVariantMap qmlProperties(int shellWindow = 0);
    // A further shell window on the engine of the first (ADR 0025); MW2 gives it the user-facing moves.
    // Returns its id at once; Main is built in slices (MainIncubation), one window at a time, and `shown` runs
    // once it is on screen; activating it is the caller's choice. A window still building is not usable.
    int openShellWindow(QQmlEngine &engine, std::function<void(QQuickWindow &)> shown = {});
    // Before `engine` is destroyed: drops the windows still building and finishes, for a bounded time, what
    // the engine is still incubating (drainIncubation).
    void settleIncubation(QQmlEngine &engine);
    // Each shell window reports itself once loaded, so the Session can keep its geometry.
    Q_INVOKABLE void shellWindowLoaded(QQuickWindow *window);
    // The layout file keeps the active window's arrangement (ADR 0025).
    Q_INVOKABLE bool saveLayoutForQuit();
    Q_INVOKABLE void shellWindowClosed(int shellWindow);
    // Rows as reviewClose's for the window's own tabs; finishClose() approves its close (ADR 0025).
    Q_INVOKABLE QVariantList reviewCloseWindow(int shellWindow);
    Q_INVOKABLE bool closeApproved(int shellWindow) const { return m_quitApproved || m_closeApproved == shellWindow; }
    // Another shell window is open: closing this one closes only it, else it quits.
    Q_INVOKABLE bool otherShellWindowOpen(int shellWindow) const;
    // The first window closes for the user but stays the app-wide host (ADR 0025): its tabs close,
    // it and its floating panels hide, and it leaves the Session until a Session opens it again.
    Q_INVOKABLE void hideFirstWindow();
    bool firstWindowHidden() const { return m_firstWindowHidden; }
    int lastUsedWindow() const { return m_workspace.activeWindow(); }
    QQuickWindow *lastUsedShellWindow() const { return shellQuickWindow(lastUsedWindow()); }
    // The window's current tab becomes the editing target.
    Q_INVOKABLE void activateShellWindow(int shellWindow);
    // tabs, currentTab and home of one shell window; the properties are the active window's.
    Q_INVOKABLE QVariantList windowTabs(int shellWindow) const;
    // The shell window holding the tab; the active window for none.
    Q_INVOKABLE int windowOfTab(qulonglong document) const;
    Q_INVOKABLE int windowCurrentTab(int shellWindow) const;
    Q_INVOKABLE bool windowHome(int shellWindow) const;
    // The window's side bars as side_bars.h JSON: its Session's, else the ones changed last in any window;
    // empty on a first start of this version (ADR 0032).
    Q_INVOKABLE QString sideBars(int shellWindow) const;
    // Saved at once in the Session and as workspace.sideBars.
    Q_INVOKABLE void setSideBars(int shellWindow, const QString &json);
    // Waits for running writes and delivers their results.
    void waitForWrites();

    // Rows {id, label ("<step>*name" when modified, at most TAB_TEXT_MAX_CHARS
    // characters), title, current, tip}; the protected reference is not a tab.
    Q_PROPERTY(QVariantList tabs READ tabs NOTIFY tabsChanged)
    Q_PROPERTY(int currentTab READ currentTab NOTIFY tabsChanged)
    Q_PROPERTY(bool home READ home NOTIFY tabsChanged)
    // 0 nothing, 1 ask, 2 load at start.
    Q_PROPERTY(int sessionRestore READ sessionRestore WRITE setSessionRestore NOTIFY sessionRestoreChanged)
    // {row, tab, title, kind ("subtitles", "video", "audio", "keyframes"), path}.
    Q_PROPERTY(QVariantList unresolvedRestores READ unresolvedRestores NOTIFY unresolvedRestoresChanged)
    QVariantList tabs() const { return windowTabs(m_workspace.activeWindow()); }
    bool home() const { return windowHome(m_workspace.activeWindow()); }
    int currentTab() const { return windowCurrentTab(m_workspace.activeWindow()); }
    // A tab row's id; 0 without one.
    Q_INVOKABLE qulonglong editingDocument() const;
    int sessionRestore() const;
    void setSessionRestore(int value);
    QVariantList unresolvedRestores() const;
    // fromTabBar also writes the session.
    Q_INVOKABLE void addPage(bool fromTabBar = false);
    // step: +1 or -1, wrapping; nothing with fewer than two tabs.
    Q_INVOKABLE void changeTab(int step);
    Q_INVOKABLE void selectTab(int index);
    // Rows as reviewClose's; with none, finishClose() closes the tab.
    Q_INVOKABLE QVariantList reviewCloseTab(int index);
    // The tabs other than index, or only those to its right; index stays and is shown if the shown tab closes.
    Q_INVOKABLE QVariantList reviewCloseTabs(int index, bool toTheRight);
    // Empty file: the last session. Returns {ok, problem, rows}, rows as reviewClose's
    // for every open Document; ok without rows: finishClose() replaces the tabs. UNC
    // hosts not all in allowedHosts: {ok: false, network: [hosts]}.
    Q_INVOKABLE QVariantMap reviewSession(const QUrl &file = {}, const QStringList &allowedHosts = {});
    // "readonly", "failed", "exists" (a .kls name's file is there and not replace)
    // or "". Written as .hksession unless the name ends in .kls.
    Q_INVOKABLE QString saveSessionTo(const QUrl &file, bool replace = false);
    Q_INVOKABLE QUrl sessionFolder() const;
    // "load", "ask", "crash" (the last session was not written at close) or "".
    Q_INVOKABLE QString startupSession() const;
    Q_INVOKABLE void startupSessionDecided() { m_startupSessionPending = false; }
    // {names: each Document's file name, or its video's for a tab without subtitles}.
    Q_INVOKABLE QVariantMap lastSessionSummary() const;
    Q_INVOKABLE bool lastSessionCrashed() const;
    // "crash" (the last session did not end with "[Close session]", or autosaved work
    // was left), "ask" (On start: Ask) or "".
    Q_INVOKABLE QString startupOffer() const;
    // About the last session as it was at start: names as lastSessionSummary's, the
    // review as reviewSession's.
    Q_INVOKABLE QStringList startupOfferNames() const;
    Q_INVOKABLE QVariantMap reviewStartupSession();
    Q_INVOKABLE bool startedWithPaths() const { return m_startedWithPaths; }
    void setStartedWithPaths(bool paths) { m_startedWithPaths = paths; }
    // row: an unresolvedRestores row.
    Q_INVOKABLE bool retryRestore(int row);
    Q_INVOKABLE bool relinkRestore(int row, const QUrl &file);
    Q_INVOKABLE void removeRestore(int row);
    // Ignored after tabShown until scrollRestored(), so a model reset's transient 0
    // never overwrites the tab's scroll.
    Q_INVOKABLE void setTargetScroll(int row);
    Q_INVOKABLE void scrollRestored() { m_scrollRestoring = false; }
    // Writes the session with "[Close session]".
    Q_INVOKABLE void endSession();

    // index -1: not on a tab. {tabs: [{title, current}], save (the tab is modified),
    // folders: [{kind: "subtitles"|"video"|"audio"|"keyframes", path}]}.
    Q_INVOKABLE QVariantMap tabMenu(int index);
    // Tab index trades places with the first visible tab and is shown there.
    Q_INVOKABLE void chooseTab(int index, int firstVisible);
    // The two tabs trade places; endTabDrag writes the session once a drag swapped tabs.
    Q_INVOKABLE bool dragTab(int from, int to);
    Q_INVOKABLE void endTabDrag();
    // The tab moves to the shell window at `index` of its tabs (-1: last) with its undo history, selection, scroll,
    // media and arrangement; nothing is saved, reloaded or reviewed. A window left without tabs closes.
    Q_INVOKABLE bool moveTab(qulonglong document, int shellWindow, int index);
    // As moveTab, into a new window the size of the one it left: under `global` when `place`, else where
    // the window manager puts it.
    Q_INVOKABLE bool moveTabToNewWindow(qulonglong document, QPointF global, bool place);
    // A tab dragged off its bar and released at `global`: over a shell window's tab bar it moves there,
    // elsewhere over a shell window it stays, outside every window it gets a new window.
    Q_INVOKABLE void dropTab(qulonglong document, QPointF global);
    // [{window, title}]: the other open shell windows, named by their current tab.
    Q_INVOKABLE QVariantList otherWindows(int shellWindow) const;
    // 0: none.
    Q_INVOKABLE qulonglong tabDocument(int index) const;
    // Rows as reviewClose's for every tab; with none, finishClose() closes them all.
    Q_INVOKABLE QVariantList reviewCloseAll();
    // HikariSub legacy's autosaves, read only: [{name, versions: [{written, time (ISO),
    // file}]}]; filterLegacyAutosaves returns the indices of the names to show.
    Q_INVOKABLE QVariantList legacyAutosaves();
    Q_INVOKABLE QVariantList filterLegacyAutosaves(const QVariantList &files, const QString &query, bool allWords) const;
    // Opens a new unsaved copy; the file is not changed.
    Q_INVOKABLE bool openLegacyAutosave(const QString &file);

    // index -1: not on a tab. {enabled, canCompare, active, times, visible, selections,
    // selectionsEnabled, styles, chosenStyles, styleItems: [{name, checked}]}. Opening
    // adds the checked styles to the chosen ones again.
    Q_INVOKABLE QVariantMap openComparisonMenu(int index);
    // Flips SUBS_COMPARISON_TYPE's bit; returns the new value.
    Q_INVOKABLE int toggleComparisonBit(int bit);
    // Whether "Compare by selected styles" is now checked.
    Q_INVOKABLE bool toggleComparisonStyle(const QString &name, bool checked);
    Q_INVOKABLE bool compareWithTab(int index);
    // Also for a reference opened as no tab (openReference).
    Q_INVOKABLE bool compareWithReference();
    Q_INVOKABLE void turnOffComparison();
    const application::SubtitleComparison &comparison() const { return m_comparison; }

    // More than one tab and no reference shown.
    Q_INVOKABLE bool canShowPreview() const;
    Q_INVOKABLE bool showPreview();
    // One-way linked matching from the editing target's active Line.
    Q_INVOKABLE void setReferenceLinked(bool linked);
    // delta: -1 the previous, +1 the next linked candidate.
    Q_INVOKABLE bool stepReferenceMatch(int delta);
    // In the no-match state.
    Q_INVOKABLE bool showNearestReferenceLine();
    // The reference's Document stays open as a tab.
    Q_INVOKABLE void closeReference();
    // The reference's selection only, never its content.
    Q_INVOKABLE void selectReferenceLine(qulonglong id);
    Q_INVOKABLE void clickReferenceLine(qulonglong id, int modifiers);
    Q_INVOKABLE void extendReferenceSelection(int rows);
    Q_INVOKABLE void dragReferenceSelection(qulonglong id);
    Q_INVOKABLE void selectAllReferenceLines();
    Q_INVOKABLE bool copyReferenceLines();
    Q_INVOKABLE void refuseReferenceChange();
    // Every occurrence of the reference's active Line in each other Document: [{text, checked}].
    Q_INVOKABLE QVariantList referenceOccurrences();
    Q_INVOKABLE bool chooseReferenceOccurrence(int index);
    // The reference row paired with the editing Grid's shown row, or -1.
    Q_INVOKABLE int comparedReferenceRow(int row) const;
    QString lastSessionPath() const;
    // Writes last-session.json, or the .hksession path.
    bool saveLastSession(bool closing = false, const QString &path = {});
signals:
    void tabsChanged();
    void sessionRestoreChanged();
    void unresolvedRestoresChanged();
    // scroll: the tab's Grid scroll to show again.
    void tabShown(int scroll);
    void sessionRestored(int unresolved);
    void documentWritten(qulonglong document);
    // Also when cancelled: the write published nothing.
    void documentWriteFailed(qulonglong document);
    // An exportTo that answered pending: its result, as exportTo gives one.
    void pluginExportFinished(const QVariantMap &result);
    // A pending exportTo's Before export step has started; step counts from 1.
    void exportStepStarted(const QString &name, int step, int count);
    // {controls, columns} as AutomationDialogController gives them, or {problem}.
    void exportStepDialogReady(const QString &id, const QVariantMap &dialog);
    // A file a plugin read is ready to open in `shellWindow`: reviewOpen's result.
    void pluginOpenReviewed(int shellWindow, const QVariantMap &result);
    // A later start handed files over, about to open.
    void filesForwarded();
    void timecodesChanged();
    void encodingSuggestionChanged();
    void attachmentsChanged();
    void keyframesChanged();

private:
    struct WindowMedia;
    application::GridTagsMode gridTagsMode() const;
    std::optional<application::DocumentId> open(const QString &path, bool asReference = false);
    std::optional<application::DocumentId> publish(application::StagedOpen staged, const QString &path, bool asReference);
    static QString openProblem(const QString &path, const application::StageFailure &failure);
    QVariantMap continueOpen(application::StagedOpen staged, const QString &path, bool here);

    static QString formatText(const PluginRuntime::Format &format);
    static QString formatFilter(const PluginRuntime::Format &format);
    std::vector<PluginRuntime::Format> pluginFormats(bool imports) const;
    std::vector<std::string> pluginImportExtensions() const;
    // The plugin format of the file the Document is saved at; nullopt: HikariSub's own.
    std::optional<std::string> fileFormat(application::DocumentId document) const;
    // fileFormat, while its plugin runs and writes it.
    std::optional<PluginRuntime::Format> exportingFormat(application::DocumentId document) const;
    // As hikari.document.read gives it; only: these Lines alone.
    std::optional<api::Json> formatSnapshot(application::DocumentId document, const std::optional<std::set<core::LineId>> &only);
    // A format call's options: {frameRate, video, path}; frameRate < 1: the video's, else null.
    api::Json formatOptions(double frameRate, const QString &path) const;
    struct ExportWrite;
    QVariantMap writeExport(application::DocumentId target, const ExportWrite &write, const core::Document &document);
    QVariantMap exportAfterSteps(application::DocumentId target, std::shared_ptr<ExportWrite> write,
                                 const application::ExportRecipe &recipe, const core::Document &document);
    QVariantMap exportPluginFormat(application::DocumentId target, const PluginRuntime::Format &format, const QString &path,
                                   const QVariantMap &values);
    QVariantMap exportThroughPlugin(application::DocumentId document, const PluginRuntime::Format &format, const QString &path,
                                    const std::optional<std::set<core::LineId>> &lines, double frameRate);
    std::optional<application::DeferredBytes> pluginSaveBytes(application::DocumentId document,
                                                              const application::DestinationKey &destination);
    struct SaveTarget {
        QString path;
        bool toAss = false;
        std::string pluginFormat; // empty: HikariSub writes it
    };
    // Where a Save as to `path` with the dialog's `chosen` format writes, and how.
    SaveTarget saveTargetFor(application::DocumentId document, QString path, const QString &chosen) const;
    void useSaveTarget(const SaveTarget &target);
    // The running plugins' import formats for the file's extension, in install order; only: that format alone.
    std::vector<PluginRuntime::Format> importCandidates(const QString &path, const QString &only) const;
    static bool builtInExtension(const QString &path);
    // Tries each candidate in turn; the first that reads the file wins. firstProblem: what to show when none does.
    void importThroughPlugins(const QString &path, std::vector<PluginRuntime::Format> candidates, QString firstProblem,
                              std::function<void(std::expected<application::StagedOpen, QString>)> done);
    void openThroughPlugins(const QString &path, bool here, std::vector<PluginRuntime::Format> candidates, QString firstProblem);
    void openInTabThroughPlugins(const QString &path);
    void rememberRecent(const std::string &path, bool opened = true);
    void storeRecent();
    // MUST KILL: returns whether the Document changed since the video last showed it.
    bool showVideoSubtitles();
    std::optional<core::Document> layerPreviewDocument(const core::Document &doc,
                                                       const std::set<core::LineId> &selection) const;
    void recordFileTime(application::DocumentId document);
    application::EditSession *targetSession() const;
    std::optional<std::pair<core::LineRecord, std::size_t>> lineAtCursor(int role, int position) const;
    application::LineVisible shownLines() const;
    QString exportKey(application::DocumentId document) const;
    application::LineVisible actionLines(const application::EditSession &session) const;
    application::ShiftContext shiftContext(application::LegacyTimebase &timebase) const;
    application::ShiftTimesSettings shiftRunSettings(const QString &tool) const;
    void rememberColumns(bool paste, int columns, const QString &tagNames);
    void protectReference();
    void refreshViews();
    void wirePresence();
    void refreshPresence();
    std::optional<std::string> setKeyframesFromApi(const std::vector<std::int64_t> &frames,
                                                   const std::optional<std::string> &file);
    void showRowMarks(application::DocumentId document);
    ui::LineTableModel::RowMarks rowMarksOf(std::optional<application::DocumentId> document) const;
    void refreshVideo();
    void switchTabMedia(WindowMedia &media, std::optional<application::DocumentId> tab);
    bool changeResolution(int fromWidth, int fromHeight, int width, int height, bool resample, bool stretch,
                          bool adjustRotations, application::Edges edges = {}, const std::string &matrix = {},
                          std::optional<application::Resolution> layout = std::nullopt);
    application::visual::perspective::TextMeasure perspectiveMeasure() const;
    void applySubtitlesAt();
    bool subtitlesAtScreenSize() const;
    void renderEveryWindowAgain();
    void writeFinished(const application::WriteResult &result);
    void newDocument();
    void setupTabMenu(const Options &options);
    std::function<void(const QString &)> m_revealInFolder;
    QString m_legacyAutosaveDir;
    bool m_tabsSwapped = false;
    struct PendingOffer {
        application::AssociationOffer offer;
        std::uint64_t batch = 0;
    };
    std::map<std::uint64_t, PendingOffer> m_offers;
    std::uint64_t m_openBatch = 0;
    void offerAssociations(application::DocumentId document);
    void showAssociationOffer();
    void loadAssociations(application::DocumentId document, const application::AssociationLoad &load);
    application::TabMediaPaths tabMediaPaths(application::DocumentId document) const;
    QString tabVideo(application::DocumentId document) const;
    std::optional<application::DocumentId> documentOf(qulonglong id) const;
    QString m_videoAfterOpen;
    bool m_videoAfterOpenFullscreen = false;
    bool m_openFromVideo = false;
    void closeAllTabs();
    struct PendingFiles {
        std::vector<application::StagedOpen> subtitles;
        QStringList subtitlePaths;
        QStringList videos;
        int count = -1;
        bool reuseFirst = false;
    };
    std::optional<PendingFiles> m_pendingFiles;
    void applyFiles(PendingFiles files, bool skipFirst);
    bool openInNewTab(application::StagedOpen staged, const QString &path);
    bool targetUntouchedUntitled() const;
    PendingFiles stageFiles(const QStringList &files);
    bool targetUntouched() const;
    application::GridSelection gridSelection() const;
    bool applySelection(application::Selection next);
    void selectFoldedRunsWhole();

    std::unique_ptr<application::FileReadPort> m_reader;
    std::unique_ptr<backends::PlatformFilePort> m_port;
    std::unique_ptr<application::WriteCoordinator> m_writes;
    std::unique_ptr<application::DocumentFiles> m_files;
    application::Workspace m_workspace;
    backends::SubtitleRendererSelection m_renderer;
    struct WindowMedia {
        int window = 0;
        std::unique_ptr<backends::FfmsIndexedSource> videoHelper;
        std::unique_ptr<application::DummyVideoSource> videoSource;
        std::unique_ptr<ui::VideoController> video;
        std::unique_ptr<backends::QtGeneralPlayer> generalPlayer;
        std::unique_ptr<backends::FfmsIndexedSource> audioHelper;
        std::unique_ptr<ui::AudioController> audio;
        std::unique_ptr<backends::AudioBoxPlayer> audioPlayer;
        QList<QMetaObject::Connection> audioConnections;
        std::optional<application::DocumentId> videoDocument;
        std::optional<std::uint64_t> videoRevision;
        bool videoShowsDraft = false;
        std::vector<std::byte> videoScript;
        std::optional<std::pair<std::string, std::uint64_t>> editorTimebaseFor;
        std::optional<core::LineId> videoLine;
        bool keepVideoOnEnter = false;
        QString pendingKeyframes;
        std::optional<std::pair<QString, int>> pendingTabSeek;
        bool tabSeekQueued = false;
        QString keepTabAudio;
        bool enteringTabMedia = false;
        QString audioFollowedVideo;
        std::string pendingIndexHandoff;
        std::optional<std::tuple<std::uint64_t, std::uint64_t, std::uint64_t>> audioLine;
        std::optional<application::LegacyTimebase> audioTimebase;
        std::string audioTimebasePath;
        std::uint64_t audioTimebaseSerial = 0;
        std::vector<int> audioKeyframes;
        std::optional<int> audioWantsFrame;
        QString resolutionCheckedVideo;
        QString recentVideoSeen;
        application::VideoSession::State videoUsageState = application::VideoSession::State::Closed;
        application::AudioBox::State audioUsageState = application::AudioBox::State::Closed;
        QElapsedTimer videoOpenClock;
        QElapsedTimer audioOpenClock;
        bool videoFailureLogged = false;
        std::uint64_t playbackFailuresLogged = 0;
        std::vector<application::FontLease> videoFonts;
        bool videoShowsTemplate = false;
        std::optional<std::pair<std::int64_t, std::int64_t>> templateWindow;
    };
    std::unique_ptr<WindowMedia> m_mainMedia;
    WindowMedia &activeMedia() const { return media(m_workspace.activeWindow()); }
    WindowMedia &media(int shellWindow) const { return *views(shellWindow).media; }
    std::vector<WindowMedia *> allMedia();
    void makeVideo(WindowMedia &media);
    void makeAudio(WindowMedia &media);
    void trackOffers(WindowMedia &media);
    QString m_mediaHelper;
    bool m_playbackAudio = false;
    std::function<application::AudioOutputPort &()> m_sharedOutput;
    void wireMedia(WindowMedia &media);
    void releaseAudio(WindowMedia &media);
#ifdef _WIN32
    std::unique_ptr<backends::DirectShowPlayer> m_directShow; // W1, made when chosen
#endif
    WindowMedia *m_directShowMedia = nullptr;
    void choosePlayer();
    bool holdsDirectShow(const WindowMedia &media) const;
    void giveDirectShow(WindowMedia &media);
    void useOwnPlayer(WindowMedia &media);
    void takePlayback(WindowMedia &media);
    void stopMedia(WindowMedia &media);
    // MUST KILL: destruction order: members declared after it may keep a reference to it.
    std::unique_ptr<ui::SettingsStore> m_settings;
    std::unique_ptr<SettingsImportStore> m_importStore;
    std::unique_ptr<SettingsImportController> m_settingsImport;
    class FindHost;
    friend class FindHost;
    struct GrammarWalk;
    struct WindowViews {
        WindowViews();
        WindowViews(const WindowViews &) = delete;
        WindowViews &operator=(const WindowViews &) = delete;
        ~WindowViews();
        WindowMedia *media = nullptr;
        std::unique_ptr<ui::ShellController> shell;
        std::unique_ptr<ui::LineEditorController> editor;
        std::unique_ptr<ui::VisualToolsController> visualTools;
        std::unique_ptr<ui::VideoViewController> videoView;
        std::unique_ptr<ui::StatusBarController> statusBar;
        std::unique_ptr<ui::TemplateEditorController> templateEditor;
        std::unique_ptr<ui::NodeEffectsController> nodeEffects;
        std::unique_ptr<KanjiTimerController> kanjiTimer;
        std::unique_ptr<ui::VideoFullscreenController> fullscreen;
        std::unique_ptr<FindHost> findHost;
        std::unique_ptr<application::FindReplace> find;
        std::optional<application::DocumentId> findDocument;
        std::unique_ptr<application::SpellCheckWalk> spellWalk;
        std::optional<application::DocumentId> spellWalkDocument;
        std::unique_ptr<GrammarWalk> grammarWalk;
        std::unique_ptr<WindowSettings> settings;
        std::optional<application::DocumentId> editorDocument;
        std::uint64_t shownRevision = 0;
    };
    WindowViews m_mainViews;
    WindowViews &views(int shellWindow);
    const WindowViews &views(int shellWindow) const;
    WindowViews &activeViews() { return views(m_workspace.activeWindow()); }
    void watchPresence(WindowViews &v);
    const WindowViews &activeViews() const { return views(m_workspace.activeWindow()); }
    std::vector<WindowViews *> allViews();
    void makeViews(WindowViews &views, int shellWindow);
    void showLineEditorViewSettings(WindowViews &views);
    void makeTemplateEditor(WindowViews &views, int shellWindow);
    void makeNodeEffects(WindowViews &views, int shellWindow);
    void showPluginContent();
    void makeKanjiTimer(WindowViews &views, int shellWindow);
    void commitTemplates();
    void applyScriptInfoOnSave(application::DocumentId document);
    const application::Settings &documentSettings(application::DocumentId document) const;
    std::map<std::uint64_t, std::vector<std::u8string>> m_scriptInfoApproved;
    bool kanjiPending(application::DocumentId document);
    bool applyKanji(application::DocumentId document, application::EditSession &session);
    void refreshWindowViews(int shellWindow);
    void refreshInactiveViews(int shellWindow, int left);
    int m_viewsWindow = 0;
    application::EditSession *windowSession(int shellWindow) const;
    void settingChanged(const QString &id);
    QStringList m_dictionaryDirs;
    bool m_resettingSettings = false;
    bool m_selectLinesOpened = false;
    application::OptionsLists m_optionsLists;
    std::unique_ptr<AutomationShell> m_automation;
    QString m_luaHelper;
    std::unique_ptr<backends::LuaNodeHelper> m_luaNodes;
    std::unique_ptr<backends::LibassFontService> m_glyphFonts;
    std::unique_ptr<backends::FreetypeGlyphOutlines> m_glyphOutlines;
    std::optional<QVariantMap> m_layerPreview;
    std::map<core::LineId, std::u8string> m_interpolationPreview;
    std::unique_ptr<AutomationHotkeysController> m_automationHotkeys;
    // MUST KILL: must be declared after m_automationHotkeys, which it holds a reference to.
    std::unique_ptr<HotkeysController> m_hotkeys;
    std::unique_ptr<AiScripts> m_aiScripts;
    std::unique_ptr<AiKaraoke> m_aiKaraoke;
    std::unique_ptr<AiPlugins> m_aiPlugins;
    application::RowMarks m_rowMarks;
    application::Problems m_problems;
    ReadingProblems m_readingProblems{m_problems};
    EffectsProblems m_effectsProblems{m_problems};
    std::unique_ptr<backends::GitReader> m_git;
    std::unique_ptr<ApiHost> m_apiHost;
    std::unique_ptr<AiFeatures> m_ai;
    std::unique_ptr<AiMcp> m_aiMcp;
    std::unique_ptr<AiMcpServers> m_aiMcpServers;
    std::unique_ptr<AiSettings> m_aiSettings;
    std::unique_ptr<ReviewController> m_review;
    std::unique_ptr<AgentController> m_agent;
    std::unique_ptr<SkillsSettings> m_skillsSettings;
    std::unique_ptr<InlineAiController> m_inlineAi;
    std::unique_ptr<PluginSecrets> m_pluginSecrets;
    std::unique_ptr<PluginManager> m_pluginManager;
    std::unique_ptr<PluginMarketplace> m_pluginMarketplace;
    std::unique_ptr<PluginPrograms> m_pluginPrograms;
    std::unique_ptr<PluginRuntime> m_pluginRuntime;
    std::unique_ptr<LanguageProviders> m_languageProviders;
    std::unique_ptr<LanguageServers> m_languageServers;
    std::unique_ptr<UpdateChecker> m_updates;
    std::unique_ptr<Analytics> m_analytics;
    std::unique_ptr<CrashReports> m_crashReports;
    std::unique_ptr<DiscordPresence> m_presence;
    std::map<int, std::set<QString>> m_presenceGoing;
    int m_presenceNotes = 0;
    std::unique_ptr<StarPrompt> m_starPrompt;
    QString bundledScriptName(const QString &path) const;
    std::unique_ptr<WhatsNew> m_whatsNew;
    std::unique_ptr<AutomationResetNotice> m_automationReset;
    std::unique_ptr<StyleManagerController> m_styleManager;
    std::unique_ptr<FontCollectorController> m_fontCollector;
    std::unique_ptr<AlignToVideoController> m_alignToVideo;
    std::unique_ptr<VideoAnalysisController> m_videoAnalysis;
    std::unique_ptr<LyricsImportController> m_lyricsImport;
    std::unique_ptr<TextImportController> m_textImport;
    QString m_readingDictionary;
    std::unique_ptr<QcNotesController> m_qcNotes;
    std::unique_ptr<ProblemsController> m_problemsList;
    std::unique_ptr<QTemporaryDir> m_fontCatalogTemp;
    std::unique_ptr<FontCatalogsController> m_fontCatalogs;
    std::unique_ptr<MatroskaController> m_matroska;
    std::map<std::uint64_t, QString> m_importPaths;
    // Files opened or saved through a plugin's format, by absolute path: the format id.
    std::map<std::string, std::string> m_fileFormats;
    std::set<std::uint64_t> m_lyricsImports;
    std::optional<application::DocumentId> m_matroskaTarget;
    std::uint64_t m_matroskaRevision = 0;
    QString m_matroskaVideo;
    QString m_matroskaRequested;
    std::optional<core::LineId> m_matroskaDraftLine;
    std::optional<std::u8string> m_matroskaDraft;
    std::uint64_t m_matroskaReloads = 0;
    std::uint64_t m_reloads = 0;
    bool m_matroskaFromHome = false;
    void applyMatroska(application::MatroskaLoaded loaded, bool newTab);
    QString targetVideoPath() const;
    std::unique_ptr<ui::LogController> m_log;
    std::unique_ptr<ui::TagButtonsController> m_tagButtons;
    std::unique_ptr<ui::ColourPickerController> m_colourPicker;
    std::unique_ptr<ui::WorkspaceLayoutController> m_workspaceLayout;
    struct ShellWindow {
        std::unique_ptr<WindowMedia> media;
        std::unique_ptr<WindowViews> views;
        std::unique_ptr<ui::WorkspaceLayoutController> layout;
        QPointer<QQuickWindow> window;
        bool closing = false;
        QQmlEngine *engine = nullptr;
        std::unique_ptr<MainIncubation> incubation;
        std::function<void(QQuickWindow &)> shown;
    };
    std::map<int, ShellWindow> m_shellWindows;
    int m_nextShellWindow = 1;
    QPointer<QQuickWindow> m_firstWindow;
    // MUST KILL: ~Application saves the Session again after the QQuickWindows are gone
    std::map<int, application::SessionWindow> m_windowPlaces;
    QQuickWindow *shellQuickWindow(int shellWindow) const;
    std::deque<int> m_buildingShellWindows;
    void buildNextShellWindow();
    void shellWindowBuilt(int shellWindow);
    void shellWindowFailed(int shellWindow);
    void stopBuildingShellWindow(int shellWindow);
    std::vector<int> sessionWindows() const;
    application::SessionWindow sessionWindow(int shellWindow);
    void placeShellWindow(QQuickWindow &window, const application::SessionWindow &saved);
    bool eventFilter(QObject *watched, QEvent *event) override;
    static std::optional<int> shellWindowOf(const QWindow *window);
    void closeShellWindowDocuments(int shellWindow);
    void forgetShellWindow(int shellWindow);
    std::optional<int> otherUsableWindow(int besides) const;
    void leaveShellWindow(int shellWindow);
    void showFirstWindow();
    void noteLastUsedWindow();
    void noteCrashWindows();
    ui::WorkspaceLayoutController &layoutOf(int shellWindow);
    ui::WorkspaceLayoutController &layoutFor(application::DocumentId document);
    std::vector<ui::WorkspaceLayoutController *> layouts();
    std::unique_ptr<ui::ShiftTimesController> m_shiftTimes;
    std::unique_ptr<ui::ExportRecipes> m_exportRecipes;
    std::unique_ptr<LuaExportFilters> m_luaExportFilters;
    std::map<std::uint64_t, std::string> m_exportFiltersToSave;
    application::StopExportSteps m_stopExport;
    std::map<QString, application::DialogRequest> m_exportStepDialogs;
    int m_selectOptions = 0;
    std::optional<core::ConversionOptions> assConversionOptions() const;
    std::optional<core::ConversionResult> convertedToAss(const application::EditSession &session) const;
    bool convertToAss(application::DocumentId document);
    bool m_askVideoProperties = false;
    void checkResolution();
    std::optional<QVariantMap> resolutionQuestion() const;
    bool missingLayoutAsks() const;
    void checkVideoMatrix();
    void checkLayoutResolution();
    QStringList m_selectRecent;
    void destroyDialogs();
    void resetAllSettings();
    bool m_findOpened = false;
    void createFindReplace(WindowViews &views, int shellWindow);
    void setFindRecent(WindowViews &views);
    application::FindReplace &finder() const { return *activeViews().find; }
    QString m_replaceBackup;
    std::function<int(int, const QString &)> m_findQuestionHandler;
    int m_findQuestionId = 0;
    std::map<int, std::function<void(application::FindAnswer)>> m_findAnswers;
    std::function<void(bool)> m_findOpenDone;
    void endFindOpen(bool opened);
    void saveFindRecent(int shellWindow, const application::FindReplaceSettings &window);
    void findFinished(int shellWindow);
    std::unique_ptr<ui::GridFilterController> m_gridFilter;
    application::SubtitleComparison m_comparison;
    std::map<std::uint64_t, std::uint64_t> m_comparedRevisions;
    bool m_partialFilter = false;
    application::ComparedDocument comparedDocument(application::DocumentId id) const;
    bool comparePair(application::DocumentId first, application::DocumentId second);
    void recompare();
    void refreshComparison();
    bool m_referenceLinked = false;
    application::LinkedMatch m_linkedMatch;
    std::optional<std::pair<std::uint64_t, std::uint64_t>> m_linkedFrom;
    std::optional<std::uint64_t> m_linkedReference;
    std::vector<std::pair<application::DocumentId, application::Occurrence>> m_occurrenceMenu;
    void followEditingLine(bool force = false);
    void seekLinkedReference();
    void showReferenceRow(std::size_t row);
    void publishReferenceNavigation();
    std::optional<application::DocumentId> comparedPartner() const;
    application::GridSelection referenceGridSelection() const;
    void applyReferenceSelection(application::Selection next);
    struct OriginalColumnsEntry {
        std::uint64_t generation = 0;
        application::OriginalColumns columns;
    };
    std::map<std::uint64_t, OriginalColumnsEntry> m_originalColumns;
    std::set<std::uint64_t> m_translationDeclined;
    application::OriginalColumns &originalColumns(application::DocumentId document);
    bool showOriginal(application::DocumentId document);
    void setUpTranslationControls();
    std::vector<std::byte> rendererScript(const core::Document &document) const;
    // The same leases while the fonts stay: the renderers keep the fonts they added.
    struct AttachedFontsEntry {
        std::uint64_t generation = 0;
        core::AttachedFontsKey key;
        std::vector<application::FontLease> leases;
    };
    std::map<std::uint64_t, AttachedFontsEntry> m_attachedFonts;
    std::vector<application::FontLease> attachedFontLeases(std::optional<application::DocumentId> document);
    std::vector<application::FontLease> subtitleFonts(std::optional<application::DocumentId> document);
    std::vector<application::FontLease> projectFonts(std::optional<application::DocumentId> document) const;
    struct ProjectFonts {
        std::vector<QString> folders;
        std::vector<application::FontLease> fonts;
    };
    std::map<int, ProjectFonts> m_projectFonts;
    void loadProjectFonts(int shellWindow);
    std::map<int, std::optional<plugins::ProjectPlugins>> windowPlugins() const;
    void projectScriptsAndPluginsChanged();
    void subtitleFontsChanged();
    void glyphFontsChanged();
    bool setVideoFonts(std::optional<application::DocumentId> document);
    void holdMeasuredFonts();
    std::vector<std::pair<std::shared_ptr<const std::vector<std::byte>>, std::vector<std::string>>> m_leasedFontNames;
    ui::GdiFontLeases m_gdiFonts;
    bool runFilter(const std::function<std::expected<void, application::CommandRefusal>(application::EditSession &)> &command);
    bool bringTabForward(application::DocumentId tab);
    bool attachFonts(application::DocumentId tab, const std::vector<AttachmentFile> &files);
    bool attach(core::AttachmentKind kind, const std::vector<AttachmentFile> &files, bool replaceSameName);
    std::uint64_t m_seenGroupBreaks = 0;
    std::unique_ptr<application::RecoveryStore> m_recovery;
    std::unique_ptr<application::RecoveryStore> m_earlierSaves;
    std::uint64_t m_earlierSaveWrites = 0;
    void keepEarlierSave(const application::DestinationKey &destination, std::vector<std::byte> previous);
    bool openRecovered(const application::RecoveryContent &content, const QString &titleFormat);
    std::unique_ptr<QLockFile> m_sessionLock;
    QString m_recoveryDir;
    QString m_sessionId;
    std::map<std::uint64_t, QTimer *> m_autosaveTimers;
    std::optional<int> m_autosaveIntervalOverrideMs;
    ui::FileWriteQueue m_recoveryWrites;
    void scheduleAutosave(std::optional<application::DocumentId> document = std::nullopt);
    bool autosave(application::DocumentId document, bool now);
    void discardRecovery(application::DocumentId document);
    std::string recoveryKey(application::DocumentId document) const;
    void reportGroupBreak();
    struct LineChangeOrigin {
        bool gridClick = false;
        bool autoPlay = false;
    };
    std::optional<LineChangeOrigin> m_lineChangeOrigin;
    bool m_holdVideoRefresh = false;
    QTimer *m_editRefresh = nullptr;
    std::optional<core::LineId> m_leftEditedLine;
    void trackVideoFollow(WindowMedia &media);
    std::vector<core::LineId> linesVisibleOnVideo(application::EditSession &session, const application::ShownLine &shown);
    void refreshFrameMarks();
    void followActiveLine(bool rowChanged, bool edited, std::optional<core::LineId> left);
    void followEditOn(const application::FollowedLine &line);
    void followShownLine(bool rowChanged, LineChangeOrigin origin);
    void followGridPress(std::optional<core::LineId> before, core::LineId line, int modifiers, bool endColumn,
                         bool doubleClick);
    void applyVideoFollow(const application::VideoFollow &follow);
    application::VideoState videoState() const;
    std::optional<application::FollowedLine> followedLine() const;
    std::optional<application::FollowedLine> followedLine(core::LineId line) const;
    struct Closing {
        application::DocumentId document;
        bool save = false;
        std::uint64_t revision = 0;
        std::optional<application::PermitId> permit;
    };
    QString m_closeThen;
    std::vector<Closing> m_closing;
    int m_quitReviews = 0;
    bool m_quitApproved = false;
    std::optional<int> m_closingWindow;
    std::optional<int> m_closeApproved;
    bool m_firstWindowHidden = false;
    bool m_servicesAwaitMainWindow = false;
    QList<QPointer<QWindow>> m_hiddenFloating;
    int m_lastUsedWindow = 0;
    std::optional<application::StagedOpen> m_pendingOpen;
    QString m_pendingOpenPath;
    application::RecentFiles m_recent;
    std::unique_ptr<ProjectWindows> m_projects;
    application::Session sessionOf(std::optional<int> shellWindow);
    void keepProjectTabs(int shellWindow);
    void closeProject(int shellWindow);
    std::optional<int> m_projectClosing;
    bool windowEmpty(int shellWindow) const;
    std::optional<int> openWindowBeside(int shellWindow);
    void offerProjectFor(application::DocumentId document, const QString &path);
    bool projectTrusted(const QString &root) const;
    void applyWindowProject(int shellWindow);
    QString projectFontFolder(int shellWindow) const;
    std::optional<std::filesystem::path> honyaFolderOf(application::DocumentId document) const;
    application::Settings &windowSettings(int shellWindow);
    const application::Settings &windowSettings(int shellWindow) const;
    QString m_settingsFile;
    QString m_userFolder;
    void reportUserFolder(const UserFolder::MoveReport &moved, const UserFolder::SeedReport &seeded);
    void reportSettingsFiles();
    void noteRemovedRules();
    void convertListFiles();
    void applyProjectTierFiles(int shellWindow, const QString &root);
    std::map<std::uint64_t, QDateTime> m_fileTimes;
    std::set<std::uint64_t> m_removedNoticed;
    mutable std::map<std::uint64_t, std::optional<std::string>> m_encodingSuggestions;
    int m_copyColumns = 0;
    int m_pasteColumns = 0;
    application::SpellChecker *spellChecker() { return spellChecker(m_workspace.activeWindow()); }
    application::SpellChecker *spellChecker(int shellWindow);
    application::SpellChecker *startedSpellChecker(int shellWindow);
    application::SpellChecker *anySpellChecker() const;
    void userWordsChanged(const application::SpellChecker *by);
    void projectWordsChanged(const std::filesystem::path &file, const application::SpellChecker *by);
    QString projectDictionary(int shellWindow) const;
    void restartSpellChecker();
    void spellingRefresh();
    std::optional<std::u16string> editorRaw(int role) const;
    void syncBuiltInProblems();
    std::optional<std::u16string> windowLineRaw(int shellWindow, int role) const;
    QVariantMap spellCheckState(int shellWindow, bool changed, const QString &problem = {});
    bool spellingTurnedOff(int shellWindow) const;
    std::optional<QVariantMap> restartStaleSpellCheck(application::EditSession &session, const QVariantMap &options);
    void showSpellCheckWord(int shellWindow);
    struct SpellSlot {
        std::unique_ptr<application::SpellChecker> checker;
        // MUST KILL: set on first use even with spelling off; turning spelling on doesn't reset it.
        bool started = false;
        bool failed = false;
    };
    // By dictionary language and Project folder; windows on both the same share a checker.
    std::map<QString, SpellSlot> m_spellCheckers;
    std::vector<std::filesystem::path> m_spellingFolders;
    std::vector<application::PluginDictionary> m_pluginDictionaries;
    bool m_pluginDictionariesRead = false;
    bool m_spellingWaitsForPlugins = false;
    void readPluginDictionaries();
    SpellSlot *spellSlot(const QString &language, const QString &projectRoot = {});
    // MUST KILL: the editor keeps the toggle's value after a failed start unless the Project sets it
    bool editorSpellingOn() const;
    application::SpellingText m_spellingText;
    application::SpellingBackendLoader m_spellingLoader;
    std::unique_ptr<application::SpellChecker> m_sampleChecker;
    QString m_sampleCheckerLanguage;
    bool m_sampleCheckerReady = false;
    std::unique_ptr<backends::SubtitleRendererSelection> m_sampleRenderer;
    int m_testSounds = 0;
    // MUST KILL: the Line editor's own switch, apart from the editor.spellchecker setting.
    bool m_spellingOn = true;
    QString m_dictionaryDir;
    QString m_bundledDictionaryDir;
    struct GrammarCheck {
        std::u16string raw;
        core::grammar::CheckedText text;
        QList<backends::GrammarFinding> findings;
        core::SubtitleFormat format = core::SubtitleFormat::Ass;
    };
    struct GrammarWalk {
        struct Finding {
            std::size_t line;
            backends::GrammarFinding finding;
            bool handled = false;
        };
        application::DocumentId document;
        int window = 0;
        bool translation = false;
        std::vector<core::LineId> lines;
        std::map<std::size_t, GrammarCheck> checks;
        absl::flat_hash_map<std::uint64_t, const core::LineRecord *> rows;
        const core::Document *rowsOf = nullptr;
        std::uint64_t rowsRevision = 0;
        bool pumpQueued = false;
        std::deque<std::size_t> queue;
        std::map<quint64, std::size_t> pending;
        std::map<std::size_t, QList<backends::GrammarFinding>> arrived;
        std::size_t checked = 0;
        std::vector<Finding> findings;
        std::optional<std::size_t> current;
        bool cancelled = false;
        QString problem;
    };
    void setUpGrammar(const Options &options);
    backends::HarperClient *grammarClient();
    QJsonObject grammarSettings() const;
    void applyGrammarSettings();
    void grammarWalkSettingsChanged(GrammarWalk &walk, const QJsonObject &before, const QJsonObject &after);
    void scheduleGrammar();
    void checkEditorGrammar();
    void grammarChecked(quint64 ticket, const QList<backends::GrammarFinding> &findings);
    void grammarFailed(const QString &message);
    void syncGrammarWords();
    void recheckGrammar();
    const GrammarCheck *editorGrammarCheck(int role) const;
    core::SubtitleFormat editorFormat() const;
    std::optional<std::pair<int, int>> fieldSpan(int role, const core::grammar::CheckedText &text, int start,
                                                  int end) const;
    const backends::GrammarFinding *editorGrammarFinding(int role, int position) const;
    GrammarWalk *grammarWalkOf(int shellWindow);
    std::vector<GrammarWalk *> grammarWalks();
    void pumpGrammarWalk(int shellWindow);
    static const core::LineRecord *grammarWalkLine(GrammarWalk &walk, const application::EditSession &session,
                                                   std::size_t index);
    static void nextGrammarFinding(GrammarWalk &walk);
    void showGrammarFinding(int shellWindow);
    bool grammarWalkStale(int shellWindow);
    void stopGrammarWalk(GrammarWalk &walk);
    QVariantMap grammarWalkProblem(const QString &problem);
    QString m_harperProgram;
    QString m_grammarDir;
    std::unique_ptr<QTemporaryDir> m_grammarTemp;
    std::unique_ptr<backends::HarperClient> m_harper;
    QTimer *m_grammarDelay = nullptr;
    quint64 m_grammarTicket = 0;
    int m_grammarRole = 0;
    GrammarCheck m_grammarPending;
    std::optional<GrammarCheck> m_grammarEditor;
    int m_grammarEditorRole = 0;
    bool m_grammarFailed = false;
    bool m_grammarApplyPending = false;
    QString m_grammarWords;
    QStringList m_grammarOwnWords;
    application::RecentFiles m_recentAudio;
    void releaseReadIndexHandoff(WindowMedia &media);
    std::function<application::AudioCacheSettings()> m_audioSettings;
    QString m_indexDir;
    std::unique_ptr<application::AudioOutputPort> m_audioOutput;
    std::string m_audioOutputHostApi;
    std::unique_ptr<application::AudioDevicesPort> m_audioDevices;
    // Made on the first media open, playback or device list: listing devices loads Qt Multimedia's backend.
    std::unique_ptr<application::AudioOutputRouting> m_audioRouting;
    void ensureAudioRoute();
    void routeAudio(const application::OutputRoute &route, bool move);
    void noticeAudioRoute(const application::OutputRoute &before, const application::OutputRoute &after);
    void noticeOnsets();
    application::OutputRoute m_noticedRoute;
    void syncAudioWithVideo(WindowMedia &media);
    static QString dummyVideoAudio(const QString &videoPath);
    static bool isVideoAudio(const QString &audio, const QString &videoPath);
    void showVideoAtAudio(WindowMedia &media, int ms);
    void refreshAudio();
    void followVideoInAudio(WindowMedia &media);
    void trackVideoSources(WindowMedia &media);
    void logVideoFailure(WindowMedia &media);
    void logPlaybackFailure(WindowMedia &media);
    void rememberRecentVideo(const QString &path);
    void rememberRecentKeyframes(const QString &path);
    QVariantList recentRows(application::RecentFiles &list, const char *setting);
    bool keyframesWithoutVideo(const QString &path, QString &problem);
    application::RecentFiles m_recentVideo;
    application::RecentFiles m_recentKeyframes;
    application::RecentFiles m_recentTimecodes;
    void rememberRecentTimecodes(const QString &path);
    std::expected<application::Timecodes, QString> readTimecodes(const QString &path) const;
    bool reloadTarget(const application::ToUtf8 &toUtf8, const QString &title);
    void showTabTimecodes(WindowMedia &media, std::optional<application::DocumentId> document);
    QString tabTimecodes(std::optional<application::DocumentId> document) const;
    application::NextFileWalker m_nextFile{[](char32_t c) { return QChar::toLower(c); }};
    std::optional<application::NextFileStep> nextVideoStep(application::NextFileWalker &walker, bool next) const;
    void rememberRecentAudio(const QString &path);
    void trimAudioCache();
    QString indexFile(const QString &path, int track) const;
    bool m_audioCommitting = false;
    bool commitAudioTimes(const application::AudioCommitRequest &request);
    void addAppearance(QVariantMap &values) const;
    void setAudioActive(int key);
    void seekVideoFromAudio(int ms);
    struct TabMedia {
        QString video;
        int position = 0;
        QString audio;
        QString keyframes;
        QString timecodes;
        std::optional<application::AegisubFrameTimes> frameTimes;
        bool timecodesDropped = false;
        bool keyframesDropped = false;
        bool timecodesListFrames = false;
        int scroll = 0;
        bool audioFromVideo = false;
        QString openedAudio;
        bool videoDropped = false;
        bool audioDropped = false;
        std::optional<int> fileFrame;
        std::optional<double> fileAspect; // width / height
    };
    struct UnresolvedRestore {
        application::DocumentId document;
        QString kind;
        QString path;
        int active = 0;
        int position = 0;
        bool layout = false;
    };
    struct PendingSession {
        std::vector<application::SessionTab> tabs;
        std::optional<std::size_t> activeTab;
        std::vector<std::optional<application::StagedOpen>> staged;
        std::vector<std::pair<QDateTime, qint64>> stamps;
        std::vector<application::SessionWindow> windows;
        std::optional<int> intoWindow;
    };
    PendingSession stageSession(application::Session session);
    std::map<std::uint64_t, TabMedia> m_tabMedia;
    void loadTabTimecodes(TabMedia &media, const QString &path, const application::Timecodes &timecodes);
    void warnShortTimecodes(TabMedia &media);
    std::vector<application::ProjectGarbageEdit> mediaFileGarbage(application::DocumentId document,
                                                                   const application::DestinationKey &destination) const;
    std::vector<UnresolvedRestore> m_unresolved;
    std::optional<PendingSession> m_pendingSession;
    std::vector<application::DocumentId> m_closingTabs;
    std::optional<application::DocumentId> m_tabAfterClose;
    std::optional<application::DocumentId> m_closeTarget;
    bool m_scrollRestoring = false;
    bool m_tabDragging = false;
    bool m_startedWithPaths = false;
    std::optional<application::Session> m_startSession;
    bool m_lastSessionWritable = true;
    bool m_sessionHadTabs = false;
    void rememberStartSession();
    void convertLastSession();
    std::optional<application::Session> loadLastSession();
    static QStringList sessionNames(const std::optional<application::Session> &session);
    QVariantMap reviewSessionRead(std::optional<application::Session> session, const QString &problem = {});
    // MUST KILL: mutable so the const startupSession() can mark itself pending.
    mutable bool m_startupSessionPending = false;
    int m_tabTextMax = 40;
    void leaveTabMedia(WindowMedia &media, std::optional<application::DocumentId> document);
    void enterTabMedia(WindowMedia &own, std::optional<application::DocumentId> previous, std::optional<application::DocumentId> document);
    int videoPosition(const WindowMedia &media) const;
    void closeDocument(application::DocumentId document);
    void replaceTarget(application::DocumentId replacement, bool keepMedia = false);
    void applySession();
    void forgetTab(application::DocumentId document);
    void selectRow(application::DocumentId document, int row);
    bool keepTabAudio(WindowMedia &media, const QString &videoPath);
    void trackTabMedia(WindowMedia &media);
    int targetVideoPosition() const;
    std::map<int, application::DocumentId> m_layoutDocuments;
    void showTabArrangement(int shellWindow);
    bool movableTab(application::DocumentId document) const;
    bool usableShellWindow(int shellWindow) const;
    void carryTabArrangement(application::DocumentId document, int from, int to);
    void closeEmptiedWindow(int shellWindow);
    void registerTabArrangements();
    void replaceTabArrangement(application::DocumentId old, application::DocumentId replacement,
                               ui::WorkspaceLayoutController::TabStart start);
    ui::WorkspaceLayoutController::TabStart tabStart(application::DocumentId document) const;
    void setUpFileArrangements();
    std::optional<QByteArray> fileArrangement(application::DocumentId document, bool report = false);
    void takeFileArrangement(application::DocumentId document);
    void openIntoTabArrangement(application::DocumentId old, application::DocumentId replacement);

    std::unique_ptr<Localisation> m_localisation;
    QString m_untitledTitle;
    QFont m_startFont;
    void startLocalisation();
    void switchLanguage();
    void languageSwitched();
    void applyProgramFont();
};

}
