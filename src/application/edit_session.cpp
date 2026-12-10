#include "hikari/application/edit_session.h"

#include "hikari/core/document_core.h"
#include "hikari/core/line_groups.h"

#include <absl/container/node_hash_map.h>
#include <boost/dynamic_bitset.hpp>

#include <algorithm>
#include <atomic>

namespace hikari::application {

namespace bridge = hikari::rust::document;

namespace {

::rust::Slice<const std::uint8_t> bytes(std::string_view text)
{
    return {reinterpret_cast<const std::uint8_t *>(text.data()), text.size()};
}

::rust::Slice<const std::uint8_t> bytes(std::u8string_view text)
{
    return {reinterpret_cast<const std::uint8_t *>(text.data()), text.size()};
}

bridge::SelectionData selectionOut(const Selection &selection)
{
    const auto id = [](const std::optional<core::LineId> &line) { return line ? line->value : 0; };
    bridge::SelectionData out{id(selection.active), {}, id(selection.anchor), id(selection.extent)};
    out.selected.reserve(selection.selected.size());
    for (const auto line : selection.selected)
        out.selected.push_back(line.value);
    return out;
}

Selection selectionIn(const bridge::SelectionData &data)
{
    const auto id = [](std::uint64_t value) { return value ? std::optional(core::LineId{value}) : std::nullopt; };
    Selection out{id(data.active), {}, id(data.anchor), id(data.extent)};
    for (const auto value : data.selected)
        out.selected.insert(out.selected.end(), core::LineId{value});
    return out;
}

bool hasLine(const core::Document &document, core::LineId id)
{
    return document.line(id) != nullptr;
}

bool hasLines(const core::Document &document, const std::set<core::LineId> &ids)
{
    return std::ranges::all_of(ids, [&](core::LineId id) { return document.line(id) != nullptr; });
}

const core::LineRecord *findLine(const core::Document &document, core::LineId id)
{
    return document.line(id);
}

void merge(DraftChange &into, const DraftChange &change)
{
    if (change.text)
        into.text = change.text;
    if (change.translation) {
        into.translationCarried = change.restoresProvenance
                                      ? change.translationCarried
                                      : change.translationCarried && (!into.translation || into.translationCarried);
        into.translation = change.translation;
    }
    if (change.start)
        into.start = change.start;
    if (change.end)
        into.end = change.end;
    if (change.marginLeft)
        into.marginLeft = change.marginLeft;
    if (change.marginRight)
        into.marginRight = change.marginRight;
    if (change.marginVertical)
        into.marginVertical = change.marginVertical;
    if (change.comment)
        into.comment = change.comment;
    if (change.layer)
        into.layer = change.layer;
    if (change.style)
        into.style = change.style;
    if (change.actor)
        into.actor = change.actor;
    if (change.effect)
        into.effect = change.effect;
    if (change.startFrame)
        into.startFrame = change.startFrame;
    if (change.endFrame)
        into.endFrame = change.endFrame;
    if (change.extra)
        into.extra = change.extra;
}

// Fields `change` gives a new value are no longer kept to the draft's Line.
void unmark(DraftChange &own, const DraftChange &change, const DraftChange &before)
{
    if (change.text && change.text != before.text)
        own.text.reset();
    if (change.translation && change.translation != before.translation)
        own.translation.reset();
    if (change.start && change.start != before.start)
        own.start.reset();
    if (change.end && change.end != before.end)
        own.end.reset();
    if (change.marginLeft && change.marginLeft != before.marginLeft)
        own.marginLeft.reset();
    if (change.marginRight && change.marginRight != before.marginRight)
        own.marginRight.reset();
    if (change.marginVertical && change.marginVertical != before.marginVertical)
        own.marginVertical.reset();
    if (change.comment && change.comment != before.comment)
        own.comment.reset();
    if (change.layer && change.layer != before.layer)
        own.layer.reset();
    if (change.style && change.style != before.style)
        own.style.reset();
    if (change.actor && change.actor != before.actor)
        own.actor.reset();
    if (change.effect && change.effect != before.effect)
        own.effect.reset();
    if (change.startFrame && change.startFrame != before.startFrame)
        own.startFrame.reset();
    if (change.endFrame && change.endFrame != before.endFrame)
        own.endFrame.reset();
    if (change.extra && change.extra != before.extra)
        own.extra.reset();
}

void apply(core::LineRecord &line, const DraftChange &change)
{
    if (change.text)
        line.text = *change.text;
    if (change.translation)
        line.translation = *change.translation;
    if (change.start)
        line.start.value = *change.start;
    if (change.end)
        line.end.value = *change.end;
    if (change.marginLeft)
        line.marginLeft.value = *change.marginLeft;
    if (change.marginRight)
        line.marginRight.value = *change.marginRight;
    if (change.marginVertical)
        line.marginVertical.value = *change.marginVertical;
    if (change.comment)
        line.comment = *change.comment;
    if (change.layer)
        line.layer.value = *change.layer;
    if (change.style)
        line.style = *change.style;
    if (change.actor)
        line.actor = *change.actor;
    if (change.effect)
        line.effect = *change.effect;
    if (change.startFrame)
        line.startFrame = *change.startFrame;
    if (change.endFrame)
        line.endFrame = *change.endFrame;
    if (change.extra)
        line.extra = *change.extra;
}

bool sameFields(const core::LineRecord &a, const core::LineRecord &b)
{
    return a.text == b.text && a.translation == b.translation && a.start.value == b.start.value && a.end.value == b.end.value &&
           a.marginLeft.value == b.marginLeft.value && a.marginRight.value == b.marginRight.value &&
           a.marginVertical.value == b.marginVertical.value && a.comment == b.comment &&
           a.layer.value == b.layer.value && a.style == b.style && a.actor == b.actor && a.effect == b.effect &&
           a.startFrame == b.startFrame && a.endFrame == b.endFrame && a.extra == b.extra;
}

constexpr std::int64_t kMarginMax = 9999;

std::optional<DraftProblem> problemOf(const core::LineRecord &line)
{
    for (auto m : {line.marginLeft.value, line.marginRight.value, line.marginVertical.value})
        if (m < 0 || m > kMarginMax)
            return DraftProblem::MarginOutOfRange;
    if (line.end.value < line.start.value)
        return DraftProblem::EndBeforeStart;
    return std::nullopt;
}

}

bool sameLineFields(const core::LineRecord &a, const core::LineRecord &b)
{
    return sameFields(a, b);
}

struct EditSession::History {
    ::rust::Box<bridge::HistoryCore> core;
    mutable absl::node_hash_map<std::uint64_t, core::Document> documents;

    const core::Document &at(std::size_t step) const
    {
        const std::uint64_t content = bridge::history_content(*core, step);
        auto it = documents.find(content);
        if (it == documents.end())
            it = documents
                     .emplace(content, core::DocumentCoreAccess::adopt(
                                           bridge::clone_document(bridge::history_document(*core, step))))
                     .first;
        return it->second;
    }

    void refresh(std::uint64_t from, std::uint64_t to)
    {
        auto node = documents.extract(from);
        if (node.empty())
            return;
        node.key() = to;
        node.mapped() = core::DocumentCoreAccess::adopt(
            bridge::clone_document(bridge::history_document(*core, bridge::history_cursor(*core))));
        documents.insert(std::move(node));
    }

    void prune()
    {
        absl::erase_if(documents, [&](const auto &entry) { return bridge::history_index_of(*core, entry.first) < 0; });
        const std::uint64_t current = bridge::history_content(*core, bridge::history_cursor(*core));
        for (const auto &[content, document] : documents)
            if (content != current)
                core::DocumentCoreAccess::dropCaches(document);
    }
};

EditSession::EditSession(core::Document document, bool protectedReference) : m_protected(protectedReference)
{
    static std::atomic<std::uint64_t> nextSerial{1};
    m_serial = nextSerial++;
    m_history = std::make_unique<History>(
        History{bridge::new_history(core::DocumentCoreAccess::take(std::move(document)), bytes("Open")), {}});
    m_saved = contentId();
}

EditSession::~EditSession() = default;
EditSession::EditSession(EditSession &&) noexcept = default;
EditSession &EditSession::operator=(EditSession &&) noexcept = default;

const core::Document &EditSession::document() const
{
    return m_history->at(historyCursor());
}

ContentId EditSession::contentId() const
{
    return ContentId{bridge::history_content(*m_history->core, historyCursor())};
}

std::size_t EditSession::historySize() const
{
    return bridge::history_len(*m_history->core);
}

std::size_t EditSession::droppedSteps() const
{
    return bridge::history_dropped(*m_history->core);
}

const core::Document &EditSession::stepDocument(std::size_t step) const
{
    return m_history->at(step);
}

std::size_t EditSession::historyCursor() const
{
    return bridge::history_cursor(*m_history->core);
}

void EditSession::setSelection(Selection selection)
{
    m_selection = std::move(selection);
}

bool EditSession::navigateTo(core::LineId line)
{
    if (m_draft && m_draft->line != line && draftProblem() && m_policy == InvalidCommitPolicy::Block)
        return false;
    if (m_draft && m_draft->line != line)
        commit(true);
    m_selection.active = line;
    return true;
}

bool EditSession::editDraft(core::LineId line, const DraftChange &change)
{
    if (m_protected || m_readOnly || !hasLine(document(), line))
        return false;
    if (m_draft && m_draft->line != line) {
        if (draftProblem() && m_policy == InvalidCommitPolicy::Block)
            return false;
        commit(true);
    }
    if (!m_draft)
        m_draft = Draft{line, {}};
    const DraftChange before = m_draft->change;
    ++m_version;
    merge(m_draft->change, change);
    unmark(m_draft->own, change, before);
    m_selection.active = line;
    return true;
}

bool EditSession::editDraftText(core::LineId line, std::u8string text)
{
    return editDraft(line, DraftChange{.text = std::move(text)});
}

std::optional<core::LineId> EditSession::draftLine() const
{
    return m_draft ? std::optional(m_draft->line) : std::nullopt;
}

std::optional<std::u8string> EditSession::draftText() const
{
    if (!m_draft)
        return std::nullopt;
    if (m_draft->change.text)
        return m_draft->change.text;
    const auto *line = findLine(document(), m_draft->line);
    return line ? std::optional(line->text) : std::nullopt;
}

std::optional<core::LineRecord> EditSession::draftRecord() const
{
    if (!m_draft)
        return std::nullopt;
    const auto *line = findLine(document(), m_draft->line);
    if (!line)
        return std::nullopt;
    core::LineRecord record = *line;
    apply(record, m_draft->change);
    return record;
}

std::optional<DraftProblem> EditSession::draftProblem() const
{
    const auto record = draftRecord();
    return record ? problemOf(*record) : std::nullopt;
}

void EditSession::pushState(core::Document document, std::string name, std::optional<ContentId> amending)
{
    const ContentId before = contentId();
    const bool amends = amending && *amending == before && historyCursor() > 0 && historyCursor() + 1 == historySize();
    bridge::history_push(*m_history->core, core::DocumentCoreAccess::take(std::move(document)), bytes(name),
                         selectionOut(m_selection), amending ? amending->value : 0);
    if (amends)
        m_history->refresh(before.value, contentId().value);
    m_history->prune();
    ++m_revision;
    ++m_version;
}

bool EditSession::commitDraft()
{
    return commit(false);
}

bool EditSession::commitDraftAs(std::string name)
{
    return commit(false, std::move(name));
}

bool EditSession::commit(bool leaving, std::string name, std::optional<ContentId> amending)
{
    if (!m_draft)
        return false;
    auto record = draftRecord();
    if (!record) {
        m_draft.reset();
        ++m_version;
        return false;
    }
    if (problemOf(*record)) {
        if (m_policy == InvalidCommitPolicy::Block)
            return false;
        record->marginLeft.value = std::clamp<std::int64_t>(record->marginLeft.value, 0, kMarginMax);
        record->marginRight.value = std::clamp<std::int64_t>(record->marginRight.value, 0, kMarginMax);
        record->marginVertical.value = std::clamp<std::int64_t>(record->marginVertical.value, 0, kMarginMax);
        if (leaving && record->end.value < record->start.value)
            record->end.value = record->start.value;
    }
    const core::LineId id = m_draft->line;
    m_draft.reset();
    ++m_version;
    const auto *current = findLine(document(), id);
    if (sameFields(*current, *record))
        return false;
    core::Document next = document();
    next.editLine(id, [&](core::LineRecord &line) {
        line.text = record->text;
        line.translation = record->translation;
        line.start.value = record->start.value;
        line.end.value = record->end.value;
        line.marginLeft.value = record->marginLeft.value;
        line.marginRight.value = record->marginRight.value;
        line.marginVertical.value = record->marginVertical.value;
        line.comment = record->comment;
        line.layer.value = record->layer.value;
        line.style = record->style;
        line.actor = record->actor;
        line.effect = record->effect;
        line.startFrame = record->startFrame;
        line.endFrame = record->endFrame;
        line.extra = record->extra;
    });
    pushState(std::move(next), std::move(name), amending);
    return true;
}

bool EditSession::commitDraftToSelected(std::string name, bool leaving, const Companion &companion,
                                        std::optional<ContentId> amending)
{
    if (!m_draft)
        return false;
    if (m_selection.selected.size() < 2)
        return commit(leaving, std::move(name), amending);
    auto record = draftRecord();
    if (!record) {
        m_draft.reset();
        ++m_version;
        return false;
    }
    if (problemOf(*record)) {
        if (m_policy == InvalidCommitPolicy::Block)
            return false;
        record->marginLeft.value = std::clamp<std::int64_t>(record->marginLeft.value, 0, kMarginMax);
        record->marginRight.value = std::clamp<std::int64_t>(record->marginRight.value, 0, kMarginMax);
        record->marginVertical.value = std::clamp<std::int64_t>(record->marginVertical.value, 0, kMarginMax);
    }
    // Every field the draft holds, even one back at its committed value.
    const DraftChange cells = m_draft->change;
    const DraftChange own = m_draft->own;
    const core::LineId edited = m_draft->line;
    m_draft.reset();
    ++m_version;
    core::Document next = document();
    bool changed = false;
    for (const auto *line : document().lines()) {
        if (!m_selection.selected.contains(line->id))
            continue;
        core::LineRecord updated = *line;
        const bool other = line->id != edited;
        if (cells.text && !(other && own.text))
            updated.text = record->text;
        if (cells.translation && !(other && (own.translation || cells.translationCarried)))
            updated.translation = record->translation;
        if (cells.start && !(other && own.start))
            updated.start.value = record->start.value;
        if (cells.end && !(other && own.end))
            updated.end.value = record->end.value;
        if (cells.marginLeft && !(other && own.marginLeft))
            updated.marginLeft.value = record->marginLeft.value;
        if (cells.marginRight && !(other && own.marginRight))
            updated.marginRight.value = record->marginRight.value;
        if (cells.marginVertical && !(other && own.marginVertical))
            updated.marginVertical.value = record->marginVertical.value;
        if (cells.comment && !(other && own.comment))
            updated.comment = record->comment;
        if (cells.layer && !(other && own.layer))
            updated.layer.value = record->layer.value;
        if (cells.style && !(other && own.style))
            updated.style = record->style;
        if (cells.actor && !(other && own.actor))
            updated.actor = record->actor;
        if (cells.effect && !(other && own.effect))
            updated.effect = record->effect;
        if (cells.startFrame && !(other && own.startFrame))
            updated.startFrame = record->startFrame;
        if (cells.endFrame && !(other && own.endFrame))
            updated.endFrame = record->endFrame;
        if (cells.extra && !other)
            updated.extra = record->extra;
        if (line->id != edited && companion &&
            (cells.translationCarried || (!cells.translation && (cells.text || cells.style))))
            companion(*line, updated);
        if (leaving && line->id == edited && m_policy == InvalidCommitPolicy::Legacy &&
            updated.end.value < updated.start.value)
            updated.end.value = updated.start.value;
        if (sameFields(*line, updated))
            continue;
        changed = true;
        next.editLine(line->id, [&](core::LineRecord &l) {
            l.text = updated.text;
            l.translation = updated.translation;
            l.start.value = updated.start.value;
            l.end.value = updated.end.value;
            l.marginLeft.value = updated.marginLeft.value;
            l.marginRight.value = updated.marginRight.value;
            l.marginVertical.value = updated.marginVertical.value;
            l.comment = updated.comment;
            l.layer.value = updated.layer.value;
            l.style = updated.style;
            l.actor = updated.actor;
            l.effect = updated.effect;
            l.startFrame = updated.startFrame;
            l.endFrame = updated.endFrame;
            l.extra = updated.extra;
        });
    }
    if (!changed)
        return false;
    pushState(std::move(next), std::move(name), amending);
    return true;
}

void EditSession::discardDraft()
{
    m_draft.reset();
    ++m_version;
}

void EditSession::keepDraftFieldsToItsLine(const DraftChange &fields)
{
    if (m_draft) {
        merge(m_draft->own, fields);
        ++m_version;
    }
}

std::expected<void, CommandRefusal> EditSession::run(const Command &command)
{
    if (m_protected)
        return std::unexpected(CommandRefusal::Protected);
    if (m_readOnly)
        return std::unexpected(CommandRefusal::ReadOnly);
    // An overlapping draft is committed first, as its own step; that step stays
    // even if the command is then rejected.
    if (m_draft && command.touches.contains(m_draft->line)) {
        if (draftProblem() && m_policy == InvalidCommitPolicy::Block)
            return std::unexpected(CommandRefusal::InvalidDraft);
        commitDraft();
    }
    if (command.expectedRevision != m_revision)
        return std::unexpected(CommandRefusal::StaleRevision);
    if (!hasLines(document(), command.touches))
        return std::unexpected(CommandRefusal::UnknownLine);
    core::Document working = document();
    if (!command.apply || !command.apply(working))
        return std::unexpected(CommandRefusal::Invalid);
    if (command.keepGroups) {
        m_lastGroupBreak = core::groupBreaks(document(), working);
        if (!m_lastGroupBreak.empty()) {
            ++m_groupBreakCount;
            return std::unexpected(CommandRefusal::GroupBreak);
        }
    }
    pushState(std::move(working), command.name);
    return {};
}

bool EditSession::canUndo() const
{
    return historyCursor() > 0 || m_draft.has_value();
}

bool EditSession::canRedo() const
{
    return historyCursor() + 1 < historySize();
}

bool EditSession::jumped(const bridge::JumpOut &jump)
{
    if (jump.kind == 0)
        return false;
    ++m_version;
    if (jump.kind == 2) {
        m_selection = selectionIn(jump.selection);
        ++m_revision;
    }
    return true;
}

bool EditSession::undo()
{
    if (m_protected || m_readOnly)
        return false;
    if (m_draft && draftProblem() && m_policy == InvalidCommitPolicy::Block)
        return false;
    commitDraft();
    return jumped(bridge::history_undo(*m_history->core));
}

bool EditSession::redo()
{
    if (m_protected || m_readOnly || m_draft || !canRedo())
        return false;
    return jumped(bridge::history_redo(*m_history->core));
}

bool EditSession::foldSteps(ContentId base, ContentId last, std::string name)
{
    const bool folded = bridge::history_fold(*m_history->core, base.value, last.value, bytes(name));
    m_history->prune();
    ++m_version;
    return folded;
}

std::vector<EditSession::HistoryStep> EditSession::history() const
{
    std::vector<HistoryStep> out;
    for (const auto &step : bridge::history_steps(*m_history->core))
        out.push_back(HistoryStep{std::string(step.name.begin(), step.name.end()),
                                  step.active ? std::optional(core::LineId{step.active}) : std::nullopt, step.active_row,
                                  ContentId{step.content}, step.touched_lines, step.touched_row});
    return out;
}

std::string EditSession::stepName(std::size_t step) const
{
    if (step >= historySize())
        return {};
    const auto info = bridge::history_step(*m_history->core, step);
    return std::string(info.name.begin(), info.name.end());
}

std::optional<std::size_t> EditSession::savedStep() const
{
    if (!m_saved)
        return std::nullopt;
    const std::int64_t step = bridge::history_index_of(*m_history->core, m_saved->value);
    return step < 0 ? std::nullopt : std::optional(static_cast<std::size_t>(step));
}

bool EditSession::goTo(std::size_t step)
{
    if (m_protected || m_readOnly)
        return false;
    if (m_draft) {
        if (draftProblem() && m_policy == InvalidCommitPolicy::Block)
            return false;
        commitDraft(); // may drop the redo steps, as any new step does
    }
    return jumped(bridge::history_go_to(*m_history->core, step));
}

std::expected<EditSession::SaveSnapshot, DraftProblem> EditSession::prepareSave()
{
    if (auto problem = draftProblem(); problem && m_policy == InvalidCommitPolicy::Block)
        return std::unexpected(*problem);
    commitDraft();
    auto &versions = m_preparedVersions[contentId().value];
    versions.clear();
    for (const auto *line : document().lines())
        if (line->changeVersion != 0)
            versions.push_back(line->changeVersion);
    return SaveSnapshot{document(), contentId(), m_revision};
}

void EditSession::markSaved(ContentId content)
{
    m_saved = content;
    if (const auto prepared = m_preparedVersions.find(content.value); prepared != m_preparedVersions.end()) {
        m_savedVersions.insert(prepared->second.begin(), prepared->second.end());
        m_preparedVersions.erase(prepared);
        return;
    }
    if (const std::int64_t step = bridge::history_index_of(*m_history->core, content.value); step >= 0)
        for (const auto *line : stepDocument(static_cast<std::size_t>(step)).lines())
            if (line->changeVersion != 0)
                m_savedVersions.insert(line->changeVersion);
}

int EditSession::changeState(const core::LineRecord &line) const
{
    if (line.changeVersion == 0)
        return 0;
    return m_savedVersions.contains(line.changeVersion) ? 2 : 1;
}

bool EditSession::amendScriptInfo(std::u8string_view key, std::u8string value)
{
    const bool changed = bridge::set_script_info(bridge::history_document_mut(*m_history->core), bytes(key), bytes(value));
    m_history->refresh(contentId().value, contentId().value);
    ++m_version;
    return changed;
}

bool EditSession::amendHikariProperty(std::u8string_view key, std::u8string value)
{
    const bool changed = bridge::set_hikari_property(bridge::history_document_mut(*m_history->core), bytes(key), bytes(value));
    m_history->refresh(contentId().value, contentId().value);
    ++m_version;
    return changed;
}

bool EditSession::amendProjectGarbage(std::u8string_view key, std::u8string value)
{
    const bool changed = bridge::set_project_garbage(bridge::history_document_mut(*m_history->core), bytes(key), bytes(value));
    m_history->refresh(contentId().value, contentId().value);
    ++m_version;
    return changed;
}

bool EditSession::isDirty() const
{
    return m_draft.has_value() || !m_saved || *m_saved != contentId();
}

}
