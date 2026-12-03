#pragma once

#include "automation_services_qt.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/node_effects.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/settings.h"

#include <QObject>
#include <QPointer>
#include <QSize>
#include <QStringList>
#include <QTimer>
#include <QUrl>
#include <QVariantList>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

#include <cstdint>
#include <expected>
#include <filesystem>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

namespace hikari::ui {

class TemplateEditorController;

// The node-effects mode of one shell window: the current Document's graph Lines, the canvas's
// graph, its preview on one karaoke Line, and Apply.
class NodeEffectsController : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the application composition")
    Q_PROPERTY(bool shown READ shown WRITE setShown NOTIFY changed)
    Q_PROPERTY(bool available READ available NOTIFY changed)
    Q_PROPERTY(bool editable READ editable NOTIFY changed)
    Q_PROPERTY(QVariantList graphs READ graphs NOTIFY changed)
    Q_PROPERTY(qulonglong current READ current WRITE setCurrent NOTIFY changed)
    Q_PROPERTY(bool hasGraph READ hasGraph NOTIFY changed)
    Q_PROPERTY(QString name READ name NOTIFY changed)
    Q_PROPERTY(QString style READ style NOTIFY changed)
    Q_PROPERTY(bool allStyles READ allStyles NOTIFY changed)
    Q_PROPERTY(bool typesetting READ typesetting NOTIFY changed)
    Q_PROPERTY(QVariantList typesettingPresets READ typesettingPresets NOTIFY textsChanged)
    Q_PROPERTY(qint64 seed READ seed NOTIFY graphChanged)
    Q_PROPERTY(QStringList styles READ styles NOTIFY changed)
    Q_PROPERTY(QString unreadable READ unreadable NOTIFY changed)
    Q_PROPERTY(bool newerFormat READ newerFormat NOTIFY changed)
    Q_PROPERTY(QStringList path READ path NOTIFY graphChanged)
    Q_PROPERTY(QVariantList nodes READ nodes NOTIFY graphChanged)
    Q_PROPERTY(QVariantList wires READ wires NOTIFY graphChanged)
    Q_PROPERTY(QVariantList frames READ frames NOTIFY graphChanged)
    Q_PROPERTY(QVariantList problems READ problems NOTIFY graphChanged)
    Q_PROPERTY(QStringList selection READ selection WRITE setSelection NOTIFY selectionChanged)
    Q_PROPERTY(QString selected READ selected NOTIFY selectionChanged)
    // Whether the clipboard holds graph JSON with nodes in it.
    Q_PROPERTY(bool canPaste READ canPaste NOTIFY clipboardChanged)
    Q_PROPERTY(QVariantMap inspector READ inspector NOTIFY inspectorChanged)
    Q_PROPERTY(QVariantList catalogue READ catalogue CONSTANT)
    Q_PROPERTY(QVariantList recent READ recent NOTIFY recentChanged)
    Q_PROPERTY(QVariantList presets READ presets NOTIFY textsChanged)
    // [{tier: "project" | "user", graphs: [names]}]: the Project's first, only while the window has one.
    Q_PROPERTY(QVariantList library READ library NOTIFY libraryChanged)
    Q_PROPERTY(bool hasProjectLibrary READ hasProjectLibrary NOTIFY libraryChanged)
    // [{tier, name, plugin}] for the Add popup: the library's graphs, then plugins' (tier "plugin", name its file).
    Q_PROPERTY(QVariantList snippets READ snippets NOTIFY libraryChanged)
    // [{name: the plugin's, graphs: [{title, file}]}], one per plugin with graphs, in plugin order.
    Q_PROPERTY(QVariantList pluginLibrary READ pluginLibrary NOTIFY libraryChanged)
    // Every Line the graph can run on, in Document order, each with `chosen`.
    Q_PROPERTY(QVariantList sources READ sources NOTIFY changed)
    Q_PROPERTY(int chosenCount READ chosenCount NOTIFY changed)
    // The file's references to chosen Lines that matched no Line, until the choice changes.
    Q_PROPERTY(int chosenNotFound READ chosenNotFound NOTIFY changed)
    Q_PROPERTY(bool canUseGridSelection READ canUseGridSelection NOTIFY changed)
    Q_PROPERTY(qulonglong source READ source WRITE setSource NOTIFY changed)
    Q_PROPERTY(QVariantList sourceSelection READ sourceSelection WRITE setSourceSelection NOTIFY changed)
    Q_PROPERTY(int sourceNumber READ sourceNumber NOTIFY changed)
    Q_PROPERTY(int sourceStartMs READ sourceStartMs NOTIFY changed)
    Q_PROPERTY(int sourceEndMs READ sourceEndMs NOTIFY changed)
    Q_PROPERTY(QVariantList previewLines READ previewLines NOTIFY previewChanged)
    Q_PROPERTY(bool previewKept READ previewKept NOTIFY previewChanged)
    Q_PROPERTY(double previewMs READ previewMs NOTIFY previewChanged)
    Q_PROPERTY(bool previewOnVideo READ previewOnVideo WRITE setPreviewOnVideo NOTIFY changed)
    Q_PROPERTY(bool videoPreview READ videoPreview NOTIFY previewChanged)
    Q_PROPERTY(bool comparingSource READ comparingSource WRITE setComparingSource NOTIFY compareChanged)
    // Why the video shows no new preview: "noSource", "problems", "untrusted", or empty.
    Q_PROPERTY(QString previewBlocked READ previewBlocked NOTIFY previewChanged)
    // The PlayRes Apply writes into a file that has none; empty when the file has one.
    Q_PROPERTY(QSize previewResolution READ previewResolution NOTIFY previewChanged)
    Q_PROPERTY(bool hasLua READ hasLua NOTIFY graphChanged)
    Q_PROPERTY(QStringList luaNodes READ luaNodes NOTIFY graphChanged)
    Q_PROPERTY(bool trusted READ trusted NOTIFY changed)
    Q_PROPERTY(bool canApply READ canApply NOTIFY changed)
    Q_PROPERTY(bool canApplySelected READ canApplySelected NOTIFY changed)
    Q_PROPERTY(QVariantMap lastApply READ lastApply NOTIFY changed)
    Q_PROPERTY(QVariantMap applying READ applying NOTIFY applyingChanged)
    Q_PROPERTY(bool exportKaraOK READ exportKaraOK NOTIFY exportFormatChanged)
    Q_PROPERTY(QString exportNotice READ exportNotice NOTIFY exportNoticeChanged)
    // The Node panel's form for the selection: one node, or several of one type.
    Q_PROPERTY(QVariantMap form READ form NOTIFY inspectorChanged)
    // The Point field the next click on the video sets, or empty.
    Q_PROPERTY(QString pickingPoint READ pickingPoint NOTIFY pickingPointChanged)

public:
    using SessionSource = std::function<application::EditSession *()>;
    using LuaNodesSource = std::function<application::LuaNodePort *()>;
    using GlyphsSource = std::function<application::shape::GlyphOutlinePort *()>;
    using AudioSource = std::function<std::optional<const application::DisplayAudio *>()>;
    using VideoFpsSource = std::function<double()>;

    explicit NodeEffectsController(QObject *parent = nullptr);
    ~NodeEffectsController() override;

    void setSessionSource(SessionSource source);
    // The Template editor holds the one Lua trust choice for the active Document.
    void shareTrustWith(TemplateEditorController *editor);
    // Called only when a graph with a Lua node runs, so the helper starts then.
    void setLuaNodes(LuaNodesSource source);
    void setAudio(AudioSource source) { m_audio = std::move(source); }
    void setVideoFps(VideoFpsSource source);
    void videoFpsChanged();
    void setGlyphs(GlyphsSource source) { m_glyphs = std::move(source); }
    using UrlOpener = std::function<bool(const QUrl &url)>;
    void setUrlOpener(UrlOpener open) { m_openUrl = std::move(open); }
    void setLibraryFolder(std::filesystem::path folder);
    void setSettings(application::Settings *settings);
    void setEditable(bool editable);
    void setMeasure(application::TextMeasurePort *measure);
    void setCompareClock(std::function<qint64()> clock) { m_compareClock = std::move(clock); }
    void setDelays(int previewMs, int commitMs);
    void refresh();
    void retranslate();

    // The Document as Apply would leave it for the current source Line, or nothing.
    std::optional<core::Document> videoDocument(const core::Document &doc) const;

    bool shown() const { return m_shown; }
    void setShown(bool shown);
    bool available() const { return session() != nullptr; }
    bool editable() const { return m_editable; }
    QVariantList graphs() const;
    qulonglong current() const { return m_current ? m_current->value : 0; }
    void setCurrent(qulonglong id);
    bool hasGraph() const { return m_graph.has_value(); }
    QString name() const;
    QString style() const;
    bool allStyles() const { return m_graph && m_graph->allStyles; }
    bool typesetting() const { return m_graph && m_graph->target == application::GraphTarget::Lines; }
    static QVariantList typesettingPresets();
    // The Lines a typesetting graph runs on, from the Grid's selection; a graph's own Lines stand
    // for their source. Shows the Document's first typesetting graph when the current one isn't.
    void setTargetLines(std::set<core::LineId> lines);
    qint64 seed() const { return m_graph ? m_graph->seed : 0; }
    QStringList styles() const;
    QString unreadable() const { return m_unreadable; }
    bool newerFormat() const { return m_newerFormat; }
    QStringList path() const;
    QVariantList nodes() const;
    QVariantList wires() const;
    QVariantList frames() const;
    QVariantList problems() const;
    QStringList selection() const { return m_selection; }
    void setSelection(const QStringList &nodes);
    QString selected() const { return m_selection.isEmpty() ? QString() : m_selection.front(); }
    QVariantMap inspector() const;
    static QVariantList catalogue();
    QVariantList recent() const;
    static QVariantList presets();
    // The window's Project folder; empty when it has none.
    void setProjectFolder(const std::filesystem::path &project);
    QVariantList library() const;
    bool hasProjectLibrary() const { return !m_projectFolder.empty(); }
    QVariantList snippets() const;
    static QVariantList pluginLibrary();
    void pluginContentChanged() { emit libraryChanged(); }
    QVariantList sources() const;
    qulonglong source() const { return m_source ? m_source->value : 0; }
    void setSource(qulonglong id);
    QVariantList sourceSelection() const;
    void setSourceSelection(const QVariantList &ids);
    int sourceNumber() const;
    int sourceStartMs() const;
    int sourceEndMs() const;
    QVariantList previewLines() const;
    bool previewKept() const { return m_previewKept && trusted(); }
    double previewMs() const { return m_previewSeconds * 1000; }
    bool previewOnVideo() const { return m_previewOnVideo; }
    void setPreviewOnVideo(bool on);
    bool videoPreview() const;
    bool comparingSource() const { return m_comparingSource; }
    void setComparingSource(bool on);
    Q_INVOKABLE void compareKeyPressed(bool autoRepeat = false);
    Q_INVOKABLE void compareKeyReleased(bool autoRepeat = false);
    Q_INVOKABLE void cancelCompareHold();
    Q_INVOKABLE void videoTimeChanged(qint64 ms);
    QString previewBlocked() const;
    QSize previewResolution() const;
    Q_INVOKABLE void setScriptResolution();
    bool hasLua() const;
    bool hasPluginNodes() const;
    bool drawsText() const;
    bool trusted() const;
    bool canApply() const;
    bool canApplySelected() const;
    int chosenCount() const { return int(m_sources.size()); }
    int chosenNotFound() const;
    bool canUseGridSelection() const;
    // Ticks or unticks Lines in Source lines, as part of the next "Edit graph" step.
    Q_INVOKABLE void setChosen(const QVariantList &lines, bool chosen);
    // Ticks every Line of the Style; every Line when it is empty.
    Q_INVOKABLE void chooseStyle(const QString &style);
    Q_INVOKABLE void clearChosen();
    // Ticks the Lines that were selected in the Grid when the mode opened.
    Q_INVOKABLE void useGridSelection();
    // A Karaoke graph on every karaoke Line, ticked or not.
    Q_INVOKABLE bool applyToEvery();
    Q_INVOKABLE bool applyAt(int ms);
    QVariantMap lastApply() const { return m_lastApply; }
    // While Apply runs: {done, total} source Lines, total 0 until the run has counted them. Empty otherwise.
    QVariantMap applying() const;
    // Ends the run; nothing is applied.
    Q_INVOKABLE void stopApplying();
    // Runs again on the Lines of an Apply the file changed under.
    Q_INVOKABLE bool applyAgain();

    // Canvas edits, each merged into one "Edit graph" step with those that follow within the commit delay.
    Q_INVOKABLE QString addNode(const QString &type, double x, double y, const QString &fromNode = {},
                                const QString &fromPort = {});
    Q_INVOKABLE void moveNode(const QString &node, double x, double y);
    Q_INVOKABLE void removeSelected();
    Q_INVOKABLE void removeNode(const QString &node);
    // Why the wire can't be drawn, or empty when it can; drawing it replaces the input's wire.
    Q_INVOKABLE QString wireProblem(const QString &fromNode, const QString &fromPort, const QString &toNode,
                                    const QString &toPort) const;
    Q_INVOKABLE QString connectPorts(const QString &fromNode, const QString &fromPort, const QString &toNode,
                                     const QString &toPort);
    Q_INVOKABLE void disconnectInput(const QString &node, const QString &port);
    // Puts a new node into the wire, as one "Edit graph" step: the wire's source feeds its first
    // input that fits and its first output that fits feeds the wire's end. Its id, or empty when
    // nothing fits.
    Q_INVOKABLE QString insertNodeOnWire(const QString &type, double x, double y, const QString &fromNode,
                                         const QString &fromPort, const QString &toNode, const QString &toPort);
    // insertNodeOnWire for a node already in the graph, which keeps its other wires.
    Q_INVOKABLE bool putNodeOnWire(const QString &node, const QString &fromNode, const QString &fromPort,
                                   const QString &toNode, const QString &toPort);
    Q_INVOKABLE bool fitsOnWire(const QString &node, const QString &fromNode, const QString &fromPort,
                                const QString &toNode, const QString &toPort) const;
    Q_INVOKABLE void disconnectAll(const QString &node);
    // {node, port, title, type} for each port a wire to or from this one can reach: outputs for an
    // input, inputs for an output.
    Q_INVOKABLE QVariantList connectChoices(const QString &node, const QString &port, bool input) const;
    Q_INVOKABLE void resetField(const QString &node, const QString &field);
    Q_INVOKABLE QString nodeGuideUrl(const QString &type) const;
    Q_INVOKABLE bool openNodeGuide(const QString &type) const;
    Q_INVOKABLE bool openTrustGuide() const;
    QStringList luaNodes() const;
    Q_INVOKABLE void disconnectOutput(const QString &node, const QString &port);
    // The clipboard holds the selection and the wires between its nodes as graph JSON.
    Q_INVOKABLE bool copySelection();
    Q_INVOKABLE bool cutSelection();
    // Adds the clipboard's nodes with their top left at (x, y) and selects them; their ids.
    Q_INVOKABLE QStringList paste(double x, double y);
    // Copies of the selection, 20 units down and right and wired as the originals; their ids.
    Q_INVOKABLE QStringList duplicateSelection();
    Q_INVOKABLE void moveNodes(const QStringList &nodes, double dx, double dy);
    Q_INVOKABLE void setBypassed(const QStringList &nodes, bool bypass);
    Q_INVOKABLE void setCollapsed(const QStringList &nodes, bool collapsed);
    Q_INVOKABLE void setShown(const QString &node, const QString &input, bool shown);
    Q_INVOKABLE void addFrame(double x, double y, double width, double height, const QString &title);
    Q_INVOKABLE void moveFrame(int frame, double dx, double dy);
    Q_INVOKABLE void reshapeFrame(int frame, double x, double y, double width, double height);
    Q_INVOKABLE void renameFrame(int frame, const QString &title);
    Q_INVOKABLE void deleteFrame(int frame);
    Q_INVOKABLE QStringList nodesInFrame(int frame) const;
    Q_INVOKABLE void addReroute(const QString &toNode, const QString &toPort, int index, double x, double y);
    Q_INVOKABLE void moveReroute(const QString &toNode, const QString &toPort, int index, double x, double y);
    Q_INVOKABLE void deleteReroute(const QString &toNode, const QString &toPort, int index);
    bool canPaste() const;
    // The catalogue's node types with an input a `portType` output can feed.
    Q_INVOKABLE QStringList nodeTypesTaking(const QString &portType) const;
    Q_INVOKABLE void setField(const QString &node, const QString &field, const QVariant &value);
    Q_INVOKABLE bool renameNode(const QString &from, const QString &to);
    Q_INVOKABLE bool groupSelection();
    Q_INVOKABLE bool enterGroup(const QString &node);
    Q_INVOKABLE bool leaveGroup();
    Q_INVOKABLE void setSeed(qint64 seed);
    Q_INVOKABLE void newSeed();
    Q_INVOKABLE void setStyle(const QString &style);
    Q_INVOKABLE void setAllStyles(bool all);
    Q_INVOKABLE void commit();

    Q_INVOKABLE bool newGraph();
    Q_INVOKABLE bool addPreset(int index);
    Q_INVOKABLE bool addTypesettingGraph(int index);
    Q_INVOKABLE bool addFromLibrary(const QString &tier, const QString &name);
    // `file` as pluginLibrary gives it; refused once the plugin's graph is gone.
    Q_INVOKABLE bool addFromPlugin(const QString &file);
    Q_INVOKABLE bool libraryHolds(const QString &tier, const QString &name) const;
    // Replaces an entry of the graph's name.
    Q_INVOKABLE bool saveToLibrary(const QString &tier);
    Q_INVOKABLE QString libraryNameProblem(const QString &tier, const QString &from, const QString &to) const;
    Q_INVOKABLE bool renameInLibrary(const QString &tier, const QString &from, const QString &to);
    Q_INVOKABLE bool removeFromLibrary(const QString &tier, const QString &name);
    // Into the other tier; refused when it has that name.
    Q_INVOKABLE bool moveInLibrary(const QString &tier, const QString &name);
    // A snippet's nodes as one group at (x, y), in the graph on the canvas; its id, or empty.
    Q_INVOKABLE QString addSnippet(const QString &tier, const QString &name, double x, double y);
    Q_INVOKABLE int snippetNodeCount(const QString &tier, const QString &name) const;
    // Node type → its first input a `portType` output feeds.
    Q_INVOKABLE QVariantMap inputsTaking(const QString &portType) const;
    // Node type → its first output that can feed `toNode`'s `toPort`.
    Q_INVOKABLE QVariantMap outputsFeeding(const QString &toNode, const QString &toPort) const;
    Q_INVOKABLE QString graphNameProblem(const QString &name) const;
    Q_INVOKABLE bool renameGraph(const QString &name);
    Q_INVOKABLE bool duplicateGraph();
    Q_INVOKABLE bool deleteGraph();
    // Inserts the graph's template Lines after it; when it has no template form, the nodes that block it.
    bool exportKaraOK() const;
    QString exportNotice() const { return m_exportNotice; }
    Q_INVOKABLE void dismissExportNotice();
    // karaOK template syntax, or Aegisub 3.2.2's; remembered for the next export.
    Q_INVOKABLE QVariantList exportAsTemplate(bool karaOK);
    Q_INVOKABLE bool apply(bool selectedOnly);
    Q_INVOKABLE void trustDocument();

    QVariantMap form() const;
    // Why the selected nodes refuse `value` for `field`, such as "Between 10 and 400", or empty.
    Q_INVOKABLE QString fieldRefusal(const QString &field, const QVariant &value) const;
    Q_INVOKABLE QString nodeFieldRefusal(const QString &node, const QString &field, const QVariant &value) const;
    Q_INVOKABLE QVariantMap tagFieldMeta(const QString &tag) const;
    // Sets the field on every selected node as one edit, unless fieldRefusal refuses it.
    Q_INVOKABLE bool setSelectedField(const QString &field, const QVariant &value);
    // Takes the field off every selected node, so each node's default applies.
    Q_INVOKABLE void resetSelectedField(const QString &field);
    Q_INVOKABLE QString nodeNameRefusal(const QString &from, const QString &to) const;
    QString pickingPoint() const { return m_pickingPoint; }
    // Pick on the video: the next pointPicked, in script coordinates, sets `field` on the selection.
    Q_INVOKABLE void pickPoint(const QString &field);
    Q_INVOKABLE bool pointPicked(double x, double y);
    Q_INVOKABLE void cancelPick();

signals:
    void changed();
    void graphChanged();
    void selectionChanged();
    void clipboardChanged();
    void inspectorChanged();
    void previewChanged();
    void compareChanged();
    void recentChanged();
    void exportFormatChanged();
    void exportNoticeChanged();
    void libraryChanged();
    void documentEdited();
    void videoChanged();
    void textsChanged();
    void pickingPointChanged();
    void applyingChanged();
    // A toast's text after deleting or saving; `undoable` when the edit's own Undo step takes it back.
    void confirmed(const QString &text, bool undoable);

private:
    application::EditSession *session() const;
    const core::Document *document() const;
    const application::DocumentGraph *currentGraph() const;
    std::optional<application::NodeGraph> view() const;
    void edit(const application::NodeGraph &root);
    void editView(const application::NodeGraph &view);
    void editViewIfChanged(const application::NodeGraph &from, const application::NodeGraph &to);
    static QVariantMap shownFieldRow(const application::NodeGraph &graph, const application::GraphNode &node,
                                     const application::FieldSpec &field);
    void watchClipboard();
    QStringList placed(application::NodeGraph view, const application::NodeGraph &clip, double x, double y);
    bool runGraphCommand(const std::function<bool(application::EditSession &)> &command);
    bool addLibraryGraph(const std::expected<application::NodeGraph, application::GraphProblem> &graph,
                         std::u8string_view title);
    // Empty for a tier the window doesn't have.
    std::filesystem::path libraryFolderOf(const QString &tier) const;
    std::expected<application::NodeGraph, application::GraphProblem> snippetGraph(const QString &tier,
                                                                                  const QString &name) const;
    QVariantMap problemRow(const std::string &node, const std::string &port, const std::string &message,
                           const QString &severity) const;
    void reload();
    std::optional<std::u8string> graphLineText() const;
    bool pendingOverwritten() const;
    void dropPending();
    std::optional<core::LineId> activeSource() const;
    bool followActiveLine();
    void updateSources();
    struct Choice {
        // A Lines graph's chosen Lines; a Karaoke graph's left-out Lines.
        std::set<core::LineId> lines;
        std::optional<std::u8string> graphText;
        std::size_t missing = 0;
    };
    std::vector<const core::LineRecord *> candidateLines() const;
    const Choice &resolvedChoice();
    void changeChoice(const std::function<void(std::set<core::LineId> &)> &change);
    application::NodeGraph withChoice(application::NodeGraph graph) const;
    bool canRun() const;
    bool hasRunErrors() const;
    bool applyOn(const std::set<core::LineId> &lines);
    struct ApplyJob {
        application::NodeEffectProgress run, owners;
        std::uint64_t session = 0, revision = 0;
        std::set<core::LineId> lines;
    };
    void finishApply(const ApplyJob &job, application::NodeEffectRun run,
                     std::optional<application::NodeEffectRun> owners);
    struct PreviewJob {
        application::NodeEffectProgress progress;
        std::uint64_t generation = 0;
    };
    void schedulePreview();
    void cancelPreview();
    void stopPreview();
    void runPreview();
    void finishPreview(const PreviewJob &job, application::NodeEffectRun run, application::NodeValueTrace trace);
    qint64 compareNowMs() const;
    application::NodeEffectOptions options() const;
    bool editKeepingTrust(const std::function<bool()> &edit);
    void addRecent(const QString &type);
    QString luaName() const;

    SessionSource m_sessionSource;
    QPointer<TemplateEditorController> m_trustOwner;
    LuaNodesSource m_luaNodes;
    mutable std::optional<std::pair<std::string, std::optional<std::string>>> m_checkedMoveExpr;
    AudioSource m_audio;
    GlyphsSource m_glyphs;
    UrlOpener m_openUrl;
    QtTextMeasurePort m_qtMeasure;
    application::TextMeasurePort *m_measure = &m_qtMeasure;
    application::Settings *m_settings = nullptr;
    std::filesystem::path m_libraryFolder;
    std::filesystem::path m_projectFolder;
    bool m_editable = false;
    bool m_shown = false;
    bool m_previewOnVideo = true;
    const application::EditSession *m_seenSession = nullptr;
    std::uint64_t m_seenRevision = 0;

    std::vector<application::DocumentGraph> m_graphs;
    std::optional<core::LineId> m_current;
    std::optional<application::NodeGraph> m_graph;
    bool m_pending = false;
    std::uint64_t m_pendingSession = 0;
    std::optional<std::u8string> m_pendingBase;
    std::vector<std::string> m_path;
    QString m_unreadable;
    bool m_newerFormat = false;
    QStringList m_selection;
    QStringList m_recent;

    std::vector<core::LineId> m_sources;
    std::optional<core::LineId> m_source;
    std::set<core::LineId> m_sourceSelection;
    std::set<core::LineId> m_targets;
    std::vector<core::LineId> m_candidates;
    std::map<core::LineId, Choice> m_choices;
    std::set<core::LineId> m_gridSelection;
    std::optional<core::LineId> m_seenActive;

    QTimer m_previewTimer, m_commitTimer;
    std::optional<application::NodeEffectRun> m_preview;
    application::NodeValueTrace m_trace;
    std::vector<application::NodeEffectProblem> m_runProblems;
    bool m_runFailed = false;
    bool m_previewKept = false;
    double m_previewSeconds = 0;
    application::NodeEffectCache m_cache;
    QVariantMap m_lastApply;
    std::set<core::LineId> m_droppedApply;
    QString m_pickingPoint;
    QString m_exportNotice;
    std::shared_ptr<ApplyJob> m_applying;
    QTimer m_applyingTick;
    std::jthread m_applyThread;
    std::shared_ptr<PreviewJob> m_previewJob;
    std::uint64_t m_previewGeneration = 0;
    bool m_previewPending = false;
    std::jthread m_previewThread;
    bool m_comparingSource = false;
    bool m_compareHeld = false;
    bool m_compareWasOn = false;
    qint64 m_comparePressedMs = 0;
    std::function<qint64()> m_compareClock;
    VideoFpsSource m_videoFps;
    double m_lastVideoFps = 0.0;
};

}
