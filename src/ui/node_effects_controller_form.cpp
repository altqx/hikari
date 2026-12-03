#include "node_catalogue_text.h"
#include "node_effects_controller.h"
#include "node_field_values.h"

#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/application/node_tags.h"

#include <QCoreApplication>
#include <QRegularExpression>

#include <algorithm>
#include <cmath>

namespace hikari::ui {

using application::FieldKind;
using application::FieldSpec;
using application::GraphNode;
using application::NodeGraph;
using json::Json;

namespace {

std::vector<const GraphNode *> chosenNodes(const NodeGraph &graph, const QStringList &selection)
{
    std::vector<const GraphNode *> out;
    for (const QString &id : selection) {
        const auto it = std::ranges::find(graph.nodes, id.toStdString(), &GraphNode::id);
        if (it != graph.nodes.end())
            out.push_back(&*it);
    }
    return out;
}

bool oneType(const std::vector<const GraphNode *> &nodes)
{
    return !nodes.empty() && std::ranges::all_of(nodes, [&](const GraphNode *n) { return n->type == nodes.front()->type; });
}

const FieldSpec *fieldOf(const std::vector<const GraphNode *> &nodes, const QString &field)
{
    const application::NodeSpec *spec = oneType(nodes) ? application::nodeSpec(nodes.front()->type) : nullptr;
    return spec ? application::fieldSpec(*spec, field.toStdString()) : nullptr;
}

bool sameValue(const Json &a, const Json &b)
{
    return a.isNumber() && b.isNumber() ? a.asNumber() == b.asNumber() : a == b;
}

bool changedOn(const GraphNode &node, const FieldSpec &f)
{
    const Json *stored = node.fields.isObject() ? node.fields.find(f.name) : nullptr;
    return stored && !stored->isNull() && (f.fallback.isNull() || !sameValue(*stored, f.fallback));
}

struct Range {
    std::optional<double> minimum, maximum;
};

Range rangeOf(const FieldSpec &f)
{
    if (f.kind == FieldKind::Alpha)
        return {0, 255};
    return {f.minimum, f.maximum};
}

QString atLeast(double minimum)
{
    //: A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
    return QCoreApplication::translate("HikariSub.NodeEffects", "At least %1").arg(minimum);
}

QString atMost(double maximum)
{
    //: A field's range in the Node panel, and the refusal of a larger value: "At most 400"
    return QCoreApplication::translate("HikariSub.NodeEffects", "At most %1").arg(maximum);
}

QString rangeText(const Range &r)
{
    if (r.minimum && r.maximum)
        return QStringLiteral("%1 – %2").arg(*r.minimum).arg(*r.maximum);
    if (r.minimum)
        return atLeast(*r.minimum);
    if (r.maximum)
        return atMost(*r.maximum);
    return {};
}

QString outOfRange(const Range &r, double v)
{
    const bool below = r.minimum && v < *r.minimum, above = r.maximum && v > *r.maximum;
    if (!below && !above)
        return {};
    if (r.minimum && r.maximum)
        //: A refused value in the Node panel: "Between 10 and 400"
        return QCoreApplication::translate("HikariSub.NodeEffects", "Between %1 and %2").arg(*r.minimum).arg(*r.maximum);
    return r.minimum ? atLeast(*r.minimum) : atMost(*r.maximum);
}

constexpr const char *kUnits[] = {
    //: A unit after a number in the Node panel: pixels
    QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "px"),
    //: A unit after a karaoke time in the Node panel: centiseconds
    QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "cs"),
};

QString unitText(std::string_view unit)
{
    if (std::ranges::find(kUnits, unit) != std::end(kUnits))
        return QCoreApplication::translate("HikariSub.NodeEffects", std::string(unit).c_str());
    return QString::fromUtf8(unit.data(), int(unit.size()));
}

QString unitOf(const FieldSpec &f)
{
    if (f.kind == FieldKind::Time)
        //: The unit after a time in the Node panel: milliseconds
        return QCoreApplication::translate("HikariSub.NodeEffects", "ms");
    return unitText(f.unit);
}

QString tagKindName(application::TagValueKind kind)
{
    using enum application::TagValueKind;
    switch (kind) {
    case Number: return QStringLiteral("Number");
    case Integer: return QStringLiteral("Integer");
    case Alpha: return QStringLiteral("Alpha");
    case Colour: return QStringLiteral("Colour");
    case Point: return QStringLiteral("Point");
    case Clip: return QStringLiteral("Clip");
    case Font: return QStringLiteral("Font");
    case Style: return QStringLiteral("Style");
    case Raw: return QStringLiteral("Text");
    case Fade7: return QStringLiteral("Fade7");
    }
    return QStringLiteral("Number");
}

const application::TagSpec *activeTagSpec(const std::vector<const GraphNode *> &nodes)
{
    if (!oneType(nodes) || nodes.front()->type != "tags.tag")
        return nullptr;
    const Json first = application::nodeField(*nodes.front(), "tag");
    if (!first.isString())
        return nullptr;
    for (const GraphNode *n : nodes)
        if (application::nodeField(*n, "tag") != first)
            return nullptr;
    return application::nodeTagSpec(first.asString());
}

bool tagUsesField(const application::TagSpec &spec, std::string_view name)
{
    if (name == "tag")
        return true;
    using enum application::TagValueKind;
    switch (spec.kind) {
    case Number:
    case Integer:
        return name == "value";
    case Alpha:
        return name == "alpha";
    case Colour:
        return name == "colour";
    case Point:
        return name == "point";
    case Clip:
        return name == "point" || name == "point2" || name == "drawing";
    case Font:
    case Style:
    case Raw:
        return name == "text";
    case Fade7:
        return name == "fade";
    }
    return false;
}

QVariantMap metaForTag(const application::TagSpec &spec)
{
    const Range range{spec.minimum, spec.maximum};
    return {{QStringLiteral("tag"), QString::fromUtf8(spec.name.data(), int(spec.name.size()))},
            {QStringLiteral("kind"), tagKindName(spec.kind)},
            {QStringLiteral("value"), node_fields::variantOf(application::nodeTagDefaultValue(spec.name))},
            {QStringLiteral("unit"), unitText(spec.unit)},
            {QStringLiteral("minimum"), range.minimum ? QVariant(*range.minimum) : QVariant()},
            {QStringLiteral("maximum"), range.maximum ? QVariant(*range.maximum) : QVariant()},
            {QStringLiteral("range"), rangeText(range)},
            {QStringLiteral("mono"), spec.kind == application::TagValueKind::Raw},
            {QStringLiteral("portType"), QString::fromUtf8(application::portTypeName(application::nodeTagPortType(spec.name)))}};
}

QVariantMap wireEnd(const std::optional<application::GraphEnd> &from)
{
    if (!from)
        return {{QStringLiteral("from"), QString()}};
    const QString node = QString::fromStdString(from->node), port = QString::fromStdString(from->port);
    return {{QStringLiteral("from"), QStringLiteral("%1 › %2").arg(node, port)},
            {QStringLiteral("fromNode"), node},
            {QStringLiteral("fromPort"), port}};
}

std::optional<application::GraphEnd> feedOf(const NodeGraph &graph, const std::string &node, const std::string &port)
{
    for (const application::GraphWire &w : graph.wires)
        if (w.to.node == node && w.to.port == port)
            return w.from;
    return std::nullopt;
}

QVariantMap fieldRow(const NodeGraph &graph, const std::vector<const GraphNode *> &nodes, const FieldSpec &f,
                     const QStringList &styleNames = {})
{
    const Json first = application::nodeField(*nodes.front(), f.name);
    const bool mixed = std::ranges::any_of(nodes, [&](const GraphNode *n) {
        return !sameValue(application::nodeField(*n, f.name), first);
    });
    QStringList choices, choiceTitles;
    bool hasChoiceTitles = false;
    for (const std::string &c : f.choices) {
        choices << QString::fromStdString(c);
        const QString title = choiceTitle(nodes.front()->type, f.name, c);
        hasChoiceTitles = hasChoiceTitles || !title.isEmpty();
        choiceTitles << title;
    }
    Range range = rangeOf(f);
    QString kind = node_fields::kindName(f.kind);
    QString unit = unitOf(f);
    bool mono = (nodes.front()->type == "drawings.shape" && f.name == "shape") ||
                (nodes.front()->type == "tags.tag" && (f.name == "tag" || f.name == "drawing"));
    if (const application::TagSpec *ts = activeTagSpec(nodes)) {
        if (f.name == "value" &&
            (ts->kind == application::TagValueKind::Number || ts->kind == application::TagValueKind::Integer)) {
            kind = tagKindName(ts->kind);
            unit = unitText(ts->unit);
            range = {ts->minimum, ts->maximum};
        } else if (f.name == "text") {
            if (ts->kind == application::TagValueKind::Font) {
                kind = QStringLiteral("Font");
            } else if (ts->kind == application::TagValueKind::Style) {
                kind = QStringLiteral("Style");
                choices = styleNames;
                hasChoiceTitles = false;
            } else if (ts->kind == application::TagValueKind::Raw) {
                mono = true;
            }
        } else if (f.name == "fade") {
            kind = QStringLiteral("Fade7");
        }
    }
    const bool isCode = (nodes.front()->type == "lua.code" && f.name == "code") ||
                        (nodes.front()->type == "tags.move" && f.name == "path_expression");
    QVariantMap row{{QStringLiteral("name"), QString::fromStdString(f.name)},
                    {QStringLiteral("kind"), kind},
                    {QStringLiteral("value"), mixed ? QVariant() : node_fields::variantOf(first)},
                    {QStringLiteral("mixed"), mixed},
                    {QStringLiteral("choices"), choices},
                    {QStringLiteral("minimum"), range.minimum ? QVariant(*range.minimum) : QVariant()},
                    {QStringLiteral("maximum"), range.maximum ? QVariant(*range.maximum) : QVariant()},
                    {QStringLiteral("range"), rangeText(range)},
                    {QStringLiteral("unit"), unit},
                    {QStringLiteral("mono"), mono},
                    {QStringLiteral("code"), isCode},
                    {QStringLiteral("changed"), std::ranges::any_of(nodes, [&](const GraphNode *n) { return changedOn(*n, f); })},
                    {QStringLiteral("summary"), nodeFieldSummary(nodes.front()->type, f.name)}};
    if (nodes.front()->type == "tags.move" && f.name == "path")
        row.insert(QStringLiteral("placeholder"), nodeFieldSummary(nodes.front()->type, f.name));
    if (nodes.front()->type == "tags.move" && f.name == "path_expression")
        //: Placeholder in Move's optional Lua path expression field
        row.insert(QStringLiteral("placeholder"),
                   QCoreApplication::translate("HikariSub.NodeEffects", "Lua, e.g. u.x + t * 80, u.y"));
    if (nodes.front()->type == "tags.tags" && f.name == "tags") {
        row.insert(QStringLiteral("kind"), QStringLiteral("TagList"));
        QStringList tagChoices;
        for (const std::string &name : application::nodeTagNames())
            tagChoices << QString::fromStdString(name);
        row.insert(QStringLiteral("choices"), tagChoices);
        row.insert(QStringLiteral("styles"), styleNames);
        QVariantList tagRows;
        if (!mixed && first.isArray()) {
            for (const Json &entry : first.asArray()) {
                if (!entry.isObject())
                    continue;
                const Json *t = entry.find("tag");
                const std::string tagName = t && t->isString() ? t->asString() : std::string("an");
                const application::TagSpec *ts = application::nodeTagSpec(tagName);
                QVariantMap item = ts ? metaForTag(*ts) : QVariantMap{{QStringLiteral("tag"), QString::fromStdString(tagName)}};
                if (const Json *v = entry.find("value"))
                    item.insert(QStringLiteral("value"), node_fields::variantOf(*v));
                const Json *inp = entry.find("input");
                const bool asInput = inp && inp->isBool() && inp->asBool();
                item.insert(QStringLiteral("input"), asInput);
                if (nodes.size() == 1 && asInput)
                    item.insert(wireEnd(feedOf(graph, nodes.front()->id, tagName)));
                else
                    item.insert(QStringLiteral("from"), QString());
                tagRows << item;
            }
        }
        row.insert(QStringLiteral("rows"), tagRows);
    }
    if (hasChoiceTitles)
        row.insert(QStringLiteral("choiceTitles"), choiceTitles);
    if (nodes.size() == 1)
        row.insert(wireEnd(feedOf(graph, nodes.front()->id, f.name)));
    return row;
}

QString sharedLabel(const std::vector<const GraphNode *> &nodes, const std::string &field)
{
    const std::string_view first = application::inputLabel(*nodes.front(), field);
    const bool same = std::ranges::all_of(nodes, [&](const GraphNode *n) { return application::inputLabel(*n, field) == first; });
    return QString::fromUtf8(same ? first : std::string_view(field));
}

QString sharedNote(const std::vector<const GraphNode *> &nodes, const std::string &field)
{
    if (nodes.front()->type != "math.calculate" || field != "op")
        return {};
    const Json op = application::nodeField(*nodes.front(), "op");
    const bool same = std::ranges::all_of(nodes, [&](const GraphNode *n) { return sameValue(application::nodeField(*n, "op"), op); });
    return same && op.isString() ? calculateNote(op.asString()) : QString();
}

QVariantList wiredRows(const NodeGraph &graph, const GraphNode &node, const application::NodeSpec &spec)
{
    QVariantList out;
    const auto ports = application::nodePorts(node);
    if (!ports)
        return out;
    for (const application::PortSpec &p : ports->inputs) {
        if (application::fieldSpec(spec, p.name))
            continue;
        if (node.type == "tags.tags" && p.name != "before")
            continue;
        QVariantMap row = wireEnd(feedOf(graph, node.id, p.name));
        row.insert(QStringLiteral("name"), QString::fromStdString(p.name));
        row.insert(QStringLiteral("type"), QString::fromStdString(std::string(application::portTypeName(p.type))));
        out << row;
    }
    return out;
}

QString refusalOf(const std::vector<const GraphNode *> &nodes, const FieldSpec *f, const QVariant &value)
{
    if (!f)
        return {};
    if (const application::TagSpec *ts = activeTagSpec(nodes)) {
        if (f->name == "value" &&
            (ts->kind == application::TagValueKind::Number || ts->kind == application::TagValueKind::Integer)) {
            const Json j = node_fields::fieldJson(f, value);
            if (!j.isNumber())
                return QCoreApplication::translate("HikariSub.NodeEffects", "Enter a number");
            if (ts->kind == application::TagValueKind::Integer && j.asNumber() != std::floor(j.asNumber()))
                return QCoreApplication::translate("HikariSub.NodeEffects", "Enter a whole number");
            return outOfRange({ts->minimum, ts->maximum}, j.asNumber());
        }
        if (f->name == "fade") {
            const Json j = node_fields::fieldJson(f, value);
            if (application::nodeTagValueProblem(*ts, j))
                return QCoreApplication::translate("HikariSub.NodeEffects", "Enter alpha values 0–255 and times in ms");
            return {};
        }
    }
    const Json j = node_fields::fieldJson(f, value);
    if (node_fields::numericKind(f->kind))
        return j.isNumber() ? outOfRange(rangeOf(*f), j.asNumber()) : QCoreApplication::translate("HikariSub.NodeEffects", "Enter a number");
    if (f->kind == FieldKind::Point) {
        const bool numbers = j.isArray() && j.asArray().size() == 2 &&
                             std::ranges::all_of(j.asArray(), [](const Json &e) { return e.isNumber(); });
        return numbers ? QString() : QCoreApplication::translate("HikariSub.NodeEffects", "Enter X and Y as numbers");
    }
    if (f->kind == FieldKind::Colour) {
        const QString text = value.toString();
        static const QRegularExpression hex(QStringLiteral("^#[0-9A-Fa-f]{6}$"));
        return hex.match(text).hasMatch() ? QString() : QCoreApplication::translate("HikariSub.NodeEffects", "Enter a colour as #RRGGBB");
    }
    if (oneType(nodes) && nodes.front()->type == "tags.move" && f->name == "path") {
        const QString text = value.toString();
        if (!text.trimmed().isEmpty() && !application::parseMovePath(text.toStdString()))
            //: A refused path list in the Node panel's Move node
            return QCoreApplication::translate("HikariSub.NodeEffects", "Enter at least two points as x1, y1, x2, y2…");
        return {};
    }
    return {};
}

}

QVariantMap NodeEffectsController::form() const
{
    const std::optional<NodeGraph> v = view();
    const std::vector<const GraphNode *> nodes = v ? chosenNodes(*v, m_selection) : std::vector<const GraphNode *>{};
    if (nodes.empty())
        return {};
    QStringList ids;
    for (const GraphNode *n : nodes)
        ids << QString::fromStdString(n->id);
    const bool same = oneType(nodes);
    const std::string &type = nodes.front()->type;
    QVariantMap out{{QStringLiteral("ids"), ids},
                    {QStringLiteral("count"), int(nodes.size())},
                    {QStringLiteral("oneType"), same},
                    {QStringLiteral("type"), QString::fromStdString(type)},
                    {QStringLiteral("title"), nodeTitle(type)}};
    const application::NodeSpec *spec = same ? application::nodeSpec(type) : nullptr;
    if (!spec)
        return out;
    QVariantList fields;
    const QStringList styleNames = styles();
    const application::TagSpec *tagSpec = activeTagSpec(nodes);
    for (const FieldSpec &f : spec->fields) {
        if (f.kind == FieldKind::Ports || f.kind == FieldKind::Graph)
            continue;
        if (nodes.size() > 1 && (f.kind == FieldKind::List || (type == "lua.code" && f.name == "code") ||
                                 (type == "tags.move" && f.name == "path_expression")))
            continue;
        if (type == "tags.tag") {
            if (!tagSpec && f.name != "tag")
                continue;
            if (tagSpec && !tagUsesField(*tagSpec, f.name))
                continue;
        }
        if (std::ranges::none_of(nodes, [&](const GraphNode *n) { return application::readsInput(*n, f.name); }))
            continue;
        QVariantMap row = fieldRow(*v, nodes, f, styleNames);
        if (nodes.size() == 1 && type == "tags.move" && f.name == "path_expression" &&
            application::isLuaNode(*nodes.front()) && m_luaNodes) {
            const std::string expr = application::nodeField(*nodes.front(), "path_expression").asString();
            if (!m_checkedMoveExpr || m_checkedMoveExpr->first != expr)
                m_checkedMoveExpr = std::pair{expr, application::checkMovePathExpression(m_luaNodes(), expr)};
            if (m_checkedMoveExpr->second)
                row.insert(QStringLiteral("problem"), QString::fromStdString(*m_checkedMoveExpr->second));
        }
        if (const QString label = sharedLabel(nodes, f.name); label != row.value(QStringLiteral("name")).toString())
            row.insert(QStringLiteral("label"), label);
        if (const QString note = sharedNote(nodes, f.name); !note.isEmpty())
            row.insert(QStringLiteral("note"), note);
        if (type == "audio.peaks" && f.name == "smoothing" && !row.value(QStringLiteral("mixed")).toBool()) {
            const double fps = m_videoFps ? m_videoFps() : 0.0;
            const QVariant val = row.value(QStringLiteral("value"));
            if (fps > 0.0 && val.isValid() && !val.isNull()) {
                const int frames = static_cast<int>(std::llround(val.toDouble() * fps / 1000.0));
                //: Approximate smoothing window in video frames beside Audio peaks' Smoothing field: "≈ 2 frames"
                row.insert(QStringLiteral("suffix"),
                           QCoreApplication::translate("HikariSub.NodeEffects", "≈ %n frame(s)", "", frames));
            }
        }
        fields << row;
    }
    out.insert(QStringLiteral("fields"), fields);
    if (nodes.size() == 1)
        out.insert(QStringLiteral("wired"), wiredRows(*v, *nodes.front(), *spec));
    return out;
}

QVariantMap NodeEffectsController::shownFieldRow(const NodeGraph &graph, const GraphNode &node, const FieldSpec &field)
{
    return fieldRow(graph, {&node}, field);
}

QString NodeEffectsController::fieldRefusal(const QString &field, const QVariant &value) const
{
    const std::optional<NodeGraph> v = view();
    const std::vector<const GraphNode *> nodes = v ? chosenNodes(*v, m_selection) : std::vector<const GraphNode *>{};
    return refusalOf(nodes, fieldOf(nodes, field), value);
}

QString NodeEffectsController::nodeFieldRefusal(const QString &node, const QString &field, const QVariant &value) const
{
    const std::optional<NodeGraph> v = view();
    const std::vector<const GraphNode *> nodes = v ? chosenNodes(*v, {node}) : std::vector<const GraphNode *>{};
    return refusalOf(nodes, fieldOf(nodes, field), value);
}

QVariantMap NodeEffectsController::tagFieldMeta(const QString &tag) const
{
    const application::TagSpec *spec = application::nodeTagSpec(tag.toStdString());
    return spec ? metaForTag(*spec) : QVariantMap{};
}

bool NodeEffectsController::setSelectedField(const QString &field, const QVariant &value)
{
    const std::optional<NodeGraph> v = view();
    const std::vector<const GraphNode *> nodes = v ? chosenNodes(*v, m_selection) : std::vector<const GraphNode *>{};
    const FieldSpec *f = fieldOf(nodes, field);
    if (!f || !fieldRefusal(field, value).isEmpty())
        return false;
    Json j = node_fields::fieldJson(f, value);
    if (const application::TagSpec *ts = activeTagSpec(nodes);
        ts && f->name == "value" && ts->kind == application::TagValueKind::Integer && j.isNumber())
        j = Json(static_cast<std::int64_t>(std::llround(j.asNumber())));
    if (std::ranges::all_of(nodes, [&](const GraphNode *n) {
            const Json *had = n->fields.isObject() ? n->fields.find(f->name) : nullptr;
            return had && *had == j;
        }))
        return true;
    std::vector<std::string> ids;
    for (const GraphNode *n : nodes)
        ids.push_back(n->id);
    NodeGraph next = application::withFieldOnNodes(*v, ids, f->name, j);
    if (nodes.front()->type == "tags.tags" && f->name == "tags") {
        for (const std::string &id : ids) {
            const auto it = std::ranges::find(next.nodes, id, &GraphNode::id);
            if (it == next.nodes.end())
                continue;
            const auto ports = application::nodePorts(*it);
            if (!ports)
                return false;
            std::erase_if(next.wires, [&](const application::GraphWire &w) {
                return w.to.node == id &&
                       std::ranges::none_of(ports->inputs, [&](const application::PortSpec &p) { return p.name == w.to.port; });
            });
        }
    }
    editView(std::move(next));
    return true;
}

void NodeEffectsController::resetSelectedField(const QString &field)
{
    const std::optional<NodeGraph> v = view();
    const std::vector<const GraphNode *> nodes = v ? chosenNodes(*v, m_selection) : std::vector<const GraphNode *>{};
    const FieldSpec *f = fieldOf(nodes, field);
    if (!f || std::ranges::none_of(nodes, [&](const GraphNode *n) { return n->fields.find(f->name) != nullptr; }))
        return;
    std::vector<std::string> ids;
    for (const GraphNode *n : nodes)
        ids.push_back(n->id);
    editView(application::withFieldOnNodes(*v, ids, f->name, std::nullopt));
}

QString NodeEffectsController::nodeNameRefusal(const QString &from, const QString &to) const
{
    if (from == to)
        return {};
    if (to.isEmpty())
        return QCoreApplication::translate("HikariSub.NodeEffects", "Enter a name");
    if (!application::isNodeId(to.toStdString()))
        return QCoreApplication::translate("HikariSub.NodeEffects", "Use only letters, digits, _ and -");
    const std::optional<NodeGraph> v = view();
    if (v && std::ranges::any_of(v->nodes, [&](const GraphNode &n) { return n.id == to.toStdString(); }))
        //: A refused node name: “fade” is the name another node has
        return QCoreApplication::translate("HikariSub.NodeEffects", "Another node is called “%1”.").arg(to);
    return {};
}

void NodeEffectsController::pickPoint(const QString &field)
{
    const std::optional<NodeGraph> v = view();
    const FieldSpec *f = v ? fieldOf(chosenNodes(*v, m_selection), field) : nullptr;
    const QString next = f && f->kind == FieldKind::Point && m_editable ? field : QString();
    if (std::exchange(m_pickingPoint, next) != next)
        emit pickingPointChanged();
}

bool NodeEffectsController::pointPicked(double x, double y)
{
    const QString field = m_pickingPoint;
    cancelPick();
    if (field.isEmpty() || !setSelectedField(field, QVariantList{x, y}))
        return false;
    commit();
    return true;
}

void NodeEffectsController::cancelPick()
{
    if (!std::exchange(m_pickingPoint, QString()).isEmpty())
        emit pickingPointChanged();
}

}
