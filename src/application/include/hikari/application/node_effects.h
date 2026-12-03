#pragma once

#include "hikari/application/audio_display.h"
#include "hikari/application/automation_services.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/problems.h"
#include "hikari/application/resample.h"
#include "hikari/application/shape_kernel.h"
#include "hikari/core/document.h"

#include <atomic>
#include <cstdint>
#include <expected>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <variant>
#include <vector>

namespace hikari::application {

struct NodeColour {
    int r = 0, g = 0, b = 0;
    friend bool operator==(const NodeColour &, const NodeColour &) = default;
};
struct NodePoint {
    double x = 0, y = 0;
    friend bool operator==(const NodePoint &, const NodePoint &) = default;
};
// Override tags without braces, e.g. "\an5\pos(1,2)".
struct NodeTags {
    std::string text;
    friend bool operator==(const NodeTags &, const NodeTags &) = default;
};
struct NodeDrawing {
    std::string commands;
    int scale = 1;
    friend bool operator==(const NodeDrawing &, const NodeDrawing &) = default;
};
// Number, Time and Alpha are doubles.
using NodeValue = std::variant<double, bool, std::string, NodeColour, NodePoint, NodeTags, NodeDrawing>;

// Rounds a generated time in ms once to centiseconds (whole multiples of 10 ms), truncating towards zero.
std::int64_t toCentisecondsMs(double ms);

class LuaNodePort;
// Checks that a tags.move `path_expression` compiles in the node Lua helper without running it.
std::optional<std::string> checkMovePathExpression(LuaNodePort *lua, std::string_view expression);

// Runs a Lua node's code in the automation helper, once per Line for all its rows.
class LuaNodePort {
public:
    virtual ~LuaNodePort() = default;
    struct Call {
        std::string node;
        std::string code;
        std::vector<PortSpec> inputs, outputs;
        std::vector<std::vector<NodeValue>> rows; // one value per input, per row
    };
    struct Failure {
        std::string message;
        // The helper was stopped or lost: the rest of the run stops and writes nothing.
        bool stopsRun = false;
    };
    // One value per output, per row; or what went wrong.
    virtual std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &call) = 0;
};

// Generated Lines of one Emit for one karaoke Line, kept across runs while neither changes.
class NodeEffectCache {
public:
    NodeEffectCache();
    ~NodeEffectCache();
    NodeEffectCache(const NodeEffectCache &) = delete;
    NodeEffectCache &operator=(const NodeEffectCache &) = delete;
    void clear();
    std::size_t size() const;

    struct Store;
    Store &store() { return *m_store; }

private:
    std::unique_ptr<Store> m_store;
};

// What each node's outputs gave for the first unit they were read for, on the first karaoke Line
// run, keyed by node id ("group/inner" inside a group) and then port.
struct NodeValueTrace {
    std::map<std::string, std::map<std::string, NodeValue>> values;
};

// Counts the source Lines a run has finished. Setting `stop` ends the run early, and it applies nothing.
struct NodeEffectProgress {
    std::atomic<std::size_t> done = 0, total = 0;
    std::atomic<bool> stop = false;
};

struct NodeEffectOptions {
    TextMeasurePort *measure = nullptr;
    // The video's size: karaskel corrects widths when its aspect differs from the script's.
    std::optional<Resolution> video;
    // The user trusts the Document's Lua; without it a graph with a Lua node writes nothing.
    bool trustLua = false;
    LuaNodePort *lua = nullptr;
    // As MacroMediaPort::peakAudio gives it: nullopt without audio, null while it opens.
    std::optional<const DisplayAudio *> audio;
    // Fonts for Text to drawing; without them it gives an empty drawing and a problem.
    shape::GlyphOutlinePort *glyphs = nullptr;
    // Only these karaoke Lines; all of them when unset.
    std::optional<std::set<core::LineId>> sources;
    NodeEffectCache *cache = nullptr;
    // EditSession::isNewDocument: places follow karaOK until a mode line or a template or code Line decides.
    bool newDocument = false;
    unsigned threads = 0; // 0: one per hardware thread
    // Filled by a run that evaluates; cached Lines are not evaluated, so pass no cache with it.
    NodeValueTrace *trace = nullptr;
    NodeEffectProgress *progress = nullptr;
};

struct NodeEffectProblem {
    std::string node; // empty: the graph as a whole
    std::optional<core::LineId> line;
    std::string message;
    ProblemSeverity severity = ProblemSeverity::Error;
    friend bool operator==(const NodeEffectProblem &, const NodeEffectProblem &) = default;
};

struct EmitReport {
    std::string node;
    std::size_t generated = 0;
    double seconds = 0;
};

struct NodeEffectRun {
    std::u8string name;
    bool ran = false; // false: invalid, Lua not trusted or its helper stopped; applying it changes nothing
    bool complete = true; // every karaoke Line was run, not only some
    bool typesetting = false; // the graph targets Lines: each source's Lines go right after it
    // The karaoke Lines run, in Document order, and which of them got Lines.
    std::vector<core::LineId> sources;
    std::set<core::LineId> applied;
    // In the order they go into the Document; generatedFrom names the source.
    std::vector<core::LineRecord> lines;
    // Furigana Styles the Lines use that the Document lacks, as fields, Name first.
    std::vector<std::vector<std::u8string>> styles;
    std::vector<NodeEffectProblem> problems;
    std::vector<EmitReport> emits;
    // Set when the Document has no PlayRes: the size the Lines were laid out at, which Apply writes with them.
    std::optional<Resolution> resolution;
    double seconds = 0;
    bool ok() const { return problems.empty(); }
    bool hasErrors() const
    {
        for (const NodeEffectProblem &p : problems)
            if (p.severity == ProblemSeverity::Error)
                return true;
        return false;
    }
};

// A Line a typesetting graph may run on: not a graph, template, code or generated Line.
bool isTypesettingSource(const core::LineRecord &line);

// The Lines the graph can run on, in Document order.
std::vector<const core::LineRecord *> graphCandidates(const core::Document &document, std::u8string_view style,
                                                      const NodeGraph &graph);

// What the graph Line keeps: a Lines graph's chosen Lines, or the karaoke Lines a Karaoke graph leaves out.
// A Lines graph without `sources` chose the Lines it was applied to.
struct GraphChoice {
    std::set<core::LineId> lines;
    std::size_t missing = 0;
};
GraphChoice storedChoice(const core::Document &document, std::u8string_view name, std::u8string_view style,
                         const NodeGraph &graph);

// The Lines a run on the stored choice takes; nullopt when that is every candidate.
std::optional<std::set<core::LineId>> chosenSources(const core::Document &document, std::u8string_view name,
                                                    std::u8string_view style, const NodeGraph &graph);

// The karaoke Lines (the templater's: a Dialogue without Effect, or any Line whose Effect says
// karaoke) of `style`, or of every Style with allStyles. A graph that fails validation, or holds
// a Lua node the user does not trust, writes nothing and says why.
NodeEffectRun runNodeEffect(const core::Document &document, std::u8string_view name, std::u8string_view style,
                            const NodeGraph &graph, const NodeEffectOptions &options);

// Runs the Document's graph Line `graphLine`.
std::expected<NodeEffectRun, GraphProblem> runDocumentGraph(const core::Document &document, core::LineId graphLine,
                                                            const NodeEffectOptions &options);

// Replaces the graph's earlier Lines (all of them, or for a partial run those of its sources)
// with the run's, where the first of them stood or else at the end, and turns each source that
// got Lines into a Comment with Effect "karaoke". Lines of other graphs and of the templater stay.
// A file read back has no generatedFrom marks: `owners` (from a complete run) matches them.
// A typesetting run puts each source's Lines right after it and comments the source, keeping its
// Effect; a source's earlier Lines are those it generated or, read back, the graph's Lines right after it.
bool applyNodeEffect(core::Document &document, const NodeEffectRun &run, const NodeEffectRun *owners = nullptr);

// As one undo step named "Apply node effect".
std::expected<void, CommandRefusal> applyNodeEffect(EditSession &session, const NodeEffectRun &run,
                                                    const NodeEffectRun *owners = nullptr);

// One Comment Line of a karaoke template; it takes the graph's Style.
struct TemplateLine {
    int layer = 0;
    std::u8string effect, text;
    friend bool operator==(const TemplateLine &, const TemplateLine &) = default;
};

// The template language an export writes: karaOK's, or Karaoke Templater 2.1.7's (Aegisub 3.2.2).
enum class TemplateFormat { KaraOK, Stock };

struct TemplateExportResult {
    int lines = 0;
    bool hasBuild = false;
};

// The graph `name` as `template` Lines that give its Lines through the karaoke templater in `format`'s
// mode, in the engine's order; or each node that has no template form, and why.
std::expected<std::vector<TemplateLine>, std::vector<NodeEffectProblem>>
exportTemplateLines(const NodeGraph &graph, std::u8string_view name, TemplateFormat format = TemplateFormat::Stock,
                    bool trustLua = false);

// Inserts the graph Line's template Lines after it, as one undo step "Export as template lines". A karaOK
// export also sets the Document's mode line to karaOK.
std::expected<TemplateExportResult, std::vector<NodeEffectProblem>>
exportTemplateLines(EditSession &session, core::LineId graphLine, TemplateFormat format = TemplateFormat::Stock,
                    bool trustLua = false);

}
