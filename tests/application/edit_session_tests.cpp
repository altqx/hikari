#include "hikari/application/edit_session.h"
#include "hikari/core/ass_load.h"

#include <gtest/gtest.h>

#include <cstring>
#include <format>
#include <string_view>
#include <utility>
#include <variant>

using namespace hikari;
using namespace hikari::application;

namespace {

core::Document load(std::string_view text)
{
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

constexpr std::string_view kThreeLines = "[Events]\n"
                                         "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
                                         "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n"
                                         "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";

std::u8string textOf(const EditSession &s, core::LineId id)
{
    for (const auto *l : s.document().lines())
        if (l->id == id)
            return l->text;
    return u8"<missing>";
}

struct SessionTest : ::testing::Test {
    EditSession session{load(kThreeLines)};
    core::LineId l1{1}, l2{2}, l3{3};

    Command setText(core::LineId line, std::u8string text)
    {
        return Command{"Set text", session.revision(), {line},
                       [line, text](core::Document &d) { return d.setLineText(line, text); }};
    }
};

}

TEST_F(SessionTest, StartsCleanWithNoHistory)
{
    EXPECT_FALSE(session.isDirty());
    EXPECT_FALSE(session.canUndo());
    EXPECT_EQ(session.historySize(), 1u);
}

TEST_F(SessionTest, DraftIsOneAndCommitsOnLeave)
{
    ASSERT_TRUE(session.editDraftText(l1, u8"one!"));
    EXPECT_TRUE(session.isDirty());
    EXPECT_EQ(textOf(session, l1), u8"one");
    ASSERT_TRUE(session.editDraftText(l2, u8"two!"));
    EXPECT_EQ(textOf(session, l1), u8"one!");
    EXPECT_EQ(session.draftLine(), l2);
    session.navigateTo(l3);
    EXPECT_EQ(textOf(session, l2), u8"two!");
    EXPECT_FALSE(session.draftLine());
    EXPECT_EQ(session.historySize(), 3u);
}

TEST_F(SessionTest, DiscardLeavesContentAndHistory)
{
    session.editDraftText(l1, u8"nope");
    session.discardDraft();
    EXPECT_EQ(textOf(session, l1), u8"one");
    EXPECT_EQ(session.historySize(), 1u);
    EXPECT_FALSE(session.isDirty());
}

TEST_F(SessionTest, UnchangedDraftAddsNoStep)
{
    session.editDraftText(l1, u8"one");
    EXPECT_FALSE(session.commitDraft());
    EXPECT_EQ(session.historySize(), 1u);
}

TEST_F(SessionTest, VersionChangesWithEveryDraftDocumentOrHistoryChangeButNotTheSelection)
{
    auto changes = [&, version = session.version()](auto &&step) mutable {
        step();
        return std::exchange(version, session.version()) != session.version();
    };
    EXPECT_TRUE(changes([&] { session.editDraftText(l1, u8"one!"); }));
    EXPECT_TRUE(changes([&] { session.discardDraft(); }));
    EXPECT_TRUE(changes([&] { session.editDraftText(l1, u8"one!"); }));
    EXPECT_TRUE(changes([&] { ASSERT_TRUE(session.commitDraft()); }));
    EXPECT_FALSE(changes([&] { session.setSelection({l2, {l2}}); }));
    const ContentId base = session.contentId();
    EXPECT_TRUE(changes([&] { ASSERT_TRUE(session.run(setText(l2, u8"a"))); }));
    EXPECT_TRUE(changes([&] { ASSERT_TRUE(session.run(setText(l3, u8"b"))); }));
    const auto revision = session.revision();
    EXPECT_TRUE(changes([&] { ASSERT_TRUE(session.foldSteps(base, session.contentId(), "Both")); }));
    EXPECT_TRUE(changes([&] { session.amendScriptInfo(u8"Title", u8"t"); }));
    EXPECT_EQ(session.revision(), revision);
    EXPECT_TRUE(changes([&] { ASSERT_TRUE(session.undo()); }));
    EXPECT_TRUE(changes([&] { ASSERT_TRUE(session.redo()); }));
}

TEST_F(SessionTest, CommandOverDraftCommitsDraftFirstAsItsOwnStep)
{
    session.editDraftText(l2, u8"typed");
    ASSERT_TRUE(session.run(Command{"Upper", session.revision() + 1, {l2}, [&](core::Document &d) {
        return d.setLineText(l2, u8"TYPED");
    }}));
    EXPECT_EQ(textOf(session, l2), u8"TYPED");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(textOf(session, l2), u8"typed");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(textOf(session, l2), u8"two");
}

TEST_F(SessionTest, RejectedCommandChangesNothing)
{
    session.setSelection({l1, {l1, l3}});
    const auto before = session.document().lines().size();
    const auto content = session.contentId();
    const auto history = session.historySize();
    const bool dirty = session.isDirty();
    auto bad = Command{"Reject", session.revision(), {l1}, [](core::Document &d) {
        d.setLineText(core::LineId{1}, u8"half-applied");
        return false;
    }};
    EXPECT_EQ(session.run(bad).error(), CommandRefusal::Invalid);
    EXPECT_EQ(textOf(session, l1), u8"one");
    EXPECT_EQ(session.document().lines().size(), before);
    EXPECT_EQ(session.contentId(), content);
    EXPECT_EQ(session.historySize(), history);
    EXPECT_EQ(session.isDirty(), dirty);
    EXPECT_EQ(session.selection(), (Selection{l1, {l1, l3}}));
}

TEST_F(SessionTest, StaleAndMissingTargetsAreRejected)
{
    auto stale = setText(l1, u8"x");
    stale.expectedRevision += 1;
    EXPECT_EQ(session.run(stale).error(), CommandRefusal::StaleRevision);
    EXPECT_EQ(session.run(setText(core::LineId{99}, u8"x")).error(), CommandRefusal::UnknownLine);
    EXPECT_EQ(session.historySize(), 1u);
}

TEST_F(SessionTest, UndoRestoresContentAndSelection)
{
    session.setSelection({l2, {l2}});
    ASSERT_TRUE(session.run(setText(l2, u8"changed")));
    session.setSelection({l3, {l3}});
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(textOf(session, l2), u8"two");
    EXPECT_EQ(session.selection(), (Selection{l2, {l2}}));
    ASSERT_TRUE(session.redo());
    EXPECT_EQ(textOf(session, l2), u8"changed");
}

TEST_F(SessionTest, UndoWithPendingDraftCommitsItSoRedoRestoresIt)
{
    session.editDraftText(l1, u8"draft");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(textOf(session, l1), u8"one");
    ASSERT_TRUE(session.redo());
    EXPECT_EQ(textOf(session, l1), u8"draft");
}

TEST_F(SessionTest, SaveCommitsTheDraftAndUndoToSavePointIsClean)
{
    session.editDraftText(l1, u8"saved text");
    const auto snapshot = session.prepareSave();
    EXPECT_FALSE(session.draftLine());
    EXPECT_EQ(snapshot->document.lines()[0]->text, u8"saved text");
    session.markSaved(snapshot->content);
    EXPECT_FALSE(session.isDirty());
    ASSERT_TRUE(session.run(setText(l2, u8"after save")));
    EXPECT_TRUE(session.isDirty());
    ASSERT_TRUE(session.undo());
    EXPECT_FALSE(session.isDirty());
}

TEST_F(SessionTest, EditsDuringAnInFlightWriteStayDirty)
{
    const auto snapshot = session.prepareSave();
    ASSERT_TRUE(session.run(setText(l3, u8"typed while writing")));
    session.markSaved(snapshot->content);
    EXPECT_TRUE(session.isDirty());
    ASSERT_TRUE(session.undo());
    EXPECT_FALSE(session.isDirty());
}

TEST_F(SessionTest, BranchingAwayFromTheSavePointStaysDirty)
{
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    session.markSaved(session.prepareSave()->content);
    ASSERT_TRUE(session.undo());
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    EXPECT_TRUE(session.isDirty());
    EXPECT_FALSE(session.canRedo());
}

TEST_F(SessionTest, HistoryKeepsFiveHundredStepsAndTheSavedIdentity)
{
    session.markSaved(session.prepareSave()->content);
    for (int i = 0; i < 600; ++i)
        ASSERT_TRUE(session.run(setText(l1, std::u8string(u8"v") + static_cast<char8_t>(u8'a' + i % 26) +
                                            static_cast<char8_t>(u8'a' + i / 26))));
    EXPECT_EQ(session.historySize(), EditSession::kHistoryCapacity);
    int undone = 0;
    while (session.undo())
        ++undone;
    EXPECT_EQ(undone, 499);
    EXPECT_TRUE(session.isDirty());
}

TEST(EditSessionProtected, ReferenceRefusesEdits)
{
    EditSession reference(load(kThreeLines), /*protectedReference=*/true);
    EXPECT_FALSE(reference.editDraftText(core::LineId{1}, u8"x"));
    EXPECT_EQ(reference.run(Command{"x", 0, {core::LineId{1}}, [](core::Document &) { return true; }}).error(),
              CommandRefusal::Protected);
}

TEST(EditSessionProtected, ProtectionFollowsTheReference)
{
    EditSession tab(load(kThreeLines));
    const auto setX = [&] {
        return tab.run(Command{"x", tab.revision(), {core::LineId{1}}, [](core::Document &d) {
                                   return d.editLine(core::LineId{1}, [](core::LineRecord &l) { l.text = u8"x"; });
                               }});
    };
    ASSERT_TRUE(setX());
    ASSERT_TRUE(tab.undo());
    tab.setProtected(true);
    EXPECT_EQ(setX().error(), CommandRefusal::Protected);
    EXPECT_FALSE(tab.redo());
    EXPECT_FALSE(tab.goTo(1));
    EXPECT_FALSE(tab.editDraftText(core::LineId{1}, u8"y"));
    EXPECT_EQ(tab.historySize(), 2u);
    tab.setProtected(false);
    EXPECT_TRUE(tab.redo());
    EXPECT_TRUE(tab.undo());
}

TEST_F(SessionTest, FieldDraftsCommitTogetherAsOneStep)
{
    ASSERT_TRUE(session.editDraftText(l1, u8"one!"));
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.end = core::DocumentTime(2'500'000), .marginLeft = 12}));
    EXPECT_EQ(session.draftRecord()->text, u8"one!");
    ASSERT_TRUE(session.navigateTo(l2));
    EXPECT_EQ(session.historySize(), 2u);
    const auto *line = session.document().lines()[0];
    EXPECT_EQ(line->end.value, core::DocumentTime(2'500'000));
    EXPECT_EQ(line->marginLeft.value, 12);
    EXPECT_TRUE(line->edited);
}

TEST_F(SessionTest, InvalidDraftsAreBlockedByDefault)
{
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.end = core::DocumentTime(500'000)}));
    EXPECT_EQ(session.draftProblem(), DraftProblem::EndBeforeStart);
    EXPECT_FALSE(session.commitDraft());
    EXPECT_FALSE(session.navigateTo(l2));
    EXPECT_FALSE(session.editDraftText(l2, u8"x"));
    EXPECT_EQ(session.selection().active, l1);
    EXPECT_EQ(session.prepareSave().error(), DraftProblem::EndBeforeStart);
    EXPECT_EQ(session.run(setText(l1, u8"cmd")).error(), CommandRefusal::InvalidDraft);
    EXPECT_FALSE(session.undo());
    EXPECT_EQ(session.historySize(), 1u);
    ASSERT_TRUE(session.draftLine());
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.end = core::DocumentTime(1'500'000)}));
    EXPECT_FALSE(session.draftProblem());
    EXPECT_TRUE(session.navigateTo(l2));

    ASSERT_TRUE(session.editDraft(l2, DraftChange{.marginVertical = 10'000}));
    EXPECT_EQ(session.draftProblem(), DraftProblem::MarginOutOfRange);
    EXPECT_FALSE(session.commitDraft());
    session.discardDraft();
    EXPECT_TRUE(session.navigateTo(l3));
}

TEST_F(SessionTest, LegacyPreferenceCommitsAndCorrectsOnLeave)
{
    session.setInvalidCommitPolicy(InvalidCommitPolicy::Legacy);
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.end = core::DocumentTime(500'000), .marginRight = -5}));
    ASSERT_TRUE(session.commitDraft());
    EXPECT_EQ(session.document().lines()[0]->end.value, core::DocumentTime(500'000));
    EXPECT_EQ(session.document().lines()[0]->marginRight.value, 0);
    ASSERT_TRUE(session.editDraft(l2, DraftChange{.end = core::DocumentTime(1'000'000)}));
    ASSERT_TRUE(session.navigateTo(l3));
    EXPECT_EQ(session.document().lines()[1]->end.value, core::DocumentTime(3'000'000));
}

TEST_F(SessionTest, HistoryListsStepsWithTheirActiveLine)
{
    session.setSelection(Selection{l2, {l2}});
    ASSERT_TRUE(session.run(setText(l2, u8"two!")));
    session.setSelection(Selection{l3, {l3}});
    ASSERT_TRUE(session.run(setText(l3, u8"three!")));
    const auto h = session.history();
    ASSERT_EQ(h.size(), 3u);
    EXPECT_EQ(h[0].name, "Open");
    EXPECT_EQ(h[1].name, "Set text");
    EXPECT_EQ(h[1].active, l2);
    EXPECT_EQ(h[1].activeRow, 2u);
    EXPECT_EQ(h[2].activeRow, 3u);
    EXPECT_EQ(session.historyCursor(), 2u);
}

TEST_F(SessionTest, GoToJumpsLikeARunOfUndoOrRedo)
{
    session.setSelection(Selection{l1, {l1}});
    ASSERT_TRUE(session.run(setText(l1, u8"one!")));
    session.setSelection(Selection{l2, {l2}});
    ASSERT_TRUE(session.run(setText(l2, u8"two!")));
    ASSERT_TRUE(session.goTo(0));
    EXPECT_EQ(textOf(session, l1), u8"one");
    EXPECT_EQ(textOf(session, l2), u8"two");
    EXPECT_EQ(session.selection().active, l1);
    EXPECT_TRUE(session.canRedo());
    ASSERT_TRUE(session.goTo(2));
    EXPECT_EQ(textOf(session, l2), u8"two!");
    EXPECT_EQ(session.selection().active, l2);
    EXPECT_FALSE(session.goTo(3));
    session.setReadOnly(true);
    EXPECT_FALSE(session.goTo(0));
}

TEST_F(SessionTest, GoToCommitsAPendingDraftFirst)
{
    ASSERT_TRUE(session.run(setText(l1, u8"one!")));
    session.setSelection(Selection{l2, {l2}});
    ASSERT_TRUE(session.editDraftText(l2, u8"typed"));
    ASSERT_TRUE(session.goTo(0));
    EXPECT_FALSE(session.draftLine());
    ASSERT_EQ(session.history().size(), 3u);
    EXPECT_EQ(textOf(session, l2), u8"two");
    ASSERT_TRUE(session.goTo(2));
    EXPECT_EQ(textOf(session, l2), u8"typed");
}

TEST_F(SessionTest, TheSavedStepIsKnownWhileItIsInHistory)
{
    EXPECT_EQ(session.savedStep(), 0u);
    ASSERT_TRUE(session.run(setText(l1, u8"one!")));
    auto save = session.prepareSave();
    ASSERT_TRUE(save);
    session.markSaved(save->content);
    ASSERT_TRUE(session.run(setText(l1, u8"one!!")));
    EXPECT_EQ(session.savedStep(), 1u);
    ASSERT_TRUE(session.goTo(*session.savedStep()));
    EXPECT_EQ(textOf(session, l1), u8"one!");
    EXPECT_FALSE(session.isDirty());
    ASSERT_TRUE(session.goTo(0));
    ASSERT_TRUE(session.run(setText(l1, u8"other")));
    EXPECT_FALSE(session.savedStep());
}

TEST_F(SessionTest, HistoryKeepsItsCapacityAndConsistentSteps)
{
    for (int i = 0; i < 520; ++i)
        ASSERT_TRUE(session.run(setText(l1, u8"v" + std::u8string(1, char8_t('a' + i % 26)) +
                                                std::u8string(reinterpret_cast<const char8_t *>(std::to_string(i).c_str())))));
    const auto h = session.history();
    EXPECT_EQ(h.size(), EditSession::kHistoryCapacity);
    EXPECT_EQ(session.historyCursor(), h.size() - 1);
    ASSERT_TRUE(session.goTo(0));
    ASSERT_TRUE(session.goTo(h.size() - 1));
    EXPECT_EQ(textOf(session, l1), u8"v" + std::u8string(1, char8_t('a' + 519 % 26)) + u8"519");
}

TEST_F(SessionTest, MetadataFieldsRoundTripThroughTheDraft)
{
    ASSERT_TRUE(session.editDraft(l2, DraftChange{.comment = true, .layer = 3, .style = u8"Sign",
                                                  .actor = u8"Ann", .effect = u8"Banner;0"}));
    const auto *two = session.document().lines()[1];
    EXPECT_FALSE(two->comment);
    ASSERT_TRUE(session.commitDraft());
    two = session.document().lines()[1];
    EXPECT_TRUE(two->comment);
    EXPECT_EQ(two->layer.value, 3);
    EXPECT_EQ(two->style, u8"Sign");
    EXPECT_EQ(two->actor, u8"Ann");
    EXPECT_EQ(two->effect, u8"Banner;0");
    EXPECT_EQ(session.historySize(), 2u);
    ASSERT_TRUE(session.undo());
    two = session.document().lines()[1];
    EXPECT_FALSE(two->comment);
    EXPECT_EQ(two->layer.value, 0);
    EXPECT_EQ(two->style, u8"Default");
    EXPECT_TRUE(two->actor.empty());
    EXPECT_TRUE(two->effect.empty());
    ASSERT_TRUE(session.editDraft(l2, DraftChange{.style = u8"Default", .actor = u8""}));
    EXPECT_FALSE(session.commitDraft());
}

TEST_F(SessionTest, MetadataDraftsWaitBehindAnInvalidTime)
{
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.end = core::DocumentTime(500'000), .actor = u8"Ann"}));
    EXPECT_FALSE(session.commitDraft());
    EXPECT_TRUE(session.draftLine());
    EXPECT_TRUE(session.document().lines()[0]->actor.empty());
    session.setInvalidCommitPolicy(InvalidCommitPolicy::Legacy);
    ASSERT_TRUE(session.commitDraft());
    EXPECT_EQ(session.document().lines()[0]->actor, u8"Ann");
}

TEST_F(SessionTest, CommitToSelectedCopiesTheModifiedCellsToEverySelectedLine)
{
    Selection selection;
    selection.active = l1;
    selection.selected = {l1, l3};
    session.setSelection(selection);
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.style = u8"Sign", .actor = u8"Ann"}));
    ASSERT_TRUE(session.commitDraftToSelected());
    const auto lines = session.document().lines();
    EXPECT_EQ(lines[0]->style, u8"Sign");
    EXPECT_EQ(lines[2]->style, u8"Sign");
    EXPECT_EQ(lines[2]->actor, u8"Ann");
    EXPECT_EQ(lines[1]->style, u8"Default");
    EXPECT_EQ(lines[2]->text, u8"three");
    EXPECT_EQ(session.historySize(), 2u);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.document().lines()[2]->style, u8"Default");

    ASSERT_TRUE(session.editDraft(l1, DraftChange{.layer = 0}));
    session.setSelection(selection);
    EXPECT_FALSE(session.commitDraftToSelected());
    ASSERT_TRUE(session.editDraft(l3, DraftChange{.layer = 4}));
    ASSERT_TRUE(session.commitDraft());
    session.setSelection(selection);
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.layer = 0}));
    session.setSelection(selection);
    ASSERT_TRUE(session.commitDraftToSelected());
    EXPECT_EQ(session.document().lines()[2]->layer.value, 0);
}

TEST_F(SessionTest, CommitToSelectedKeepsTheOthersTranslationsWhenCarried)
{
    Selection selection;
    selection.active = l1;
    selection.selected = {l1, l3};
    session.setSelection(selection);
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.text = u8"new", .translation = u8"nowy", .translationCarried = true}));
    std::vector<core::LineId> companions;
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, [&](const core::LineRecord &before, core::LineRecord &after) {
        companions.push_back(before.id);
        after.translation = before.translation + u8"!";
    }));
    auto lines = session.document().lines();
    EXPECT_EQ(lines[0]->translation, u8"nowy");
    EXPECT_EQ(lines[2]->text, u8"new");
    EXPECT_EQ(lines[2]->translation, u8"!");
    EXPECT_EQ(companions, std::vector<core::LineId>{l3});

    session.setSelection(selection);
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.translation = u8"typed"}));
    ASSERT_TRUE(session.editDraft(l1, DraftChange{.text = u8"newer", .translation = u8"typed2", .translationCarried = true}));
    ASSERT_TRUE(session.commitDraftToSelected());
    lines = session.document().lines();
    EXPECT_EQ(lines[2]->translation, u8"typed2");
}

TEST_F(SessionTest, CommitToSelectedWithOneLineIsAnOrdinaryCommit)
{
    ASSERT_TRUE(session.editDraft(l2, DraftChange{.comment = true}));
    ASSERT_TRUE(session.commitDraftToSelected());
    EXPECT_TRUE(session.document().lines()[1]->comment);
    EXPECT_FALSE(session.document().lines()[0]->comment);
}

TEST_F(SessionTest, AmendingTheNewestStepReplacesItInPlace)
{
    session.editDraftText(l1, u8"o");
    ASSERT_TRUE(session.commitDraftToSelected());
    const auto first = session.contentId();
    session.editDraftText(l1, u8"on");
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, {}, first));
    EXPECT_NE(session.contentId(), first);
    session.editDraftText(l1, u8"one!");
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, {}, session.contentId()));
    EXPECT_EQ(textOf(session, l1), u8"one!");
    EXPECT_EQ(session.historySize(), 2u);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(textOf(session, l1), u8"one");
    EXPECT_FALSE(session.canUndo());
    ASSERT_TRUE(session.redo());
    EXPECT_EQ(textOf(session, l1), u8"one!");
}

TEST_F(SessionTest, AmendingAStepThatIsNoLongerNewestAddsOne)
{
    session.editDraftText(l1, u8"one!");
    ASSERT_TRUE(session.commitDraftToSelected());
    const auto typed = session.contentId();
    ASSERT_TRUE(session.run(setText(l2, u8"two!")));
    session.editDraftText(l1, u8"one!!");
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, {}, typed));
    EXPECT_EQ(session.historySize(), 4u);

    ASSERT_TRUE(session.undo());
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.contentId(), typed);
    session.editDraftText(l1, u8"one?");
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, {}, typed));
    EXPECT_EQ(session.historySize(), 3u);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(textOf(session, l1), u8"one!");
}

TEST_F(SessionTest, AmendingTheSavedStepMakesTheDocumentDirty)
{
    session.editDraftText(l1, u8"one!");
    ASSERT_TRUE(session.commitDraftToSelected());
    const auto snapshot = session.prepareSave();
    ASSERT_TRUE(snapshot);
    session.markSaved(snapshot->content);
    ASSERT_FALSE(session.isDirty());
    session.editDraftText(l1, u8"one!!");
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, {}, snapshot->content));
    EXPECT_EQ(session.historySize(), 2u);
    EXPECT_TRUE(session.isDirty());
    EXPECT_FALSE(session.savedStep());
}

TEST_F(SessionTest, FoldedStepsUndoAsOneNamedStep)
{
    ASSERT_TRUE(session.run(setText(l1, u8"user")));
    const ContentId base = session.contentId();
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    ASSERT_TRUE(session.run(setText(l2, u8"b")));
    ASSERT_TRUE(session.run(setText(l3, u8"c")));
    const ContentId last = session.contentId();
    ASSERT_TRUE(session.foldSteps(base, last, "Chains: Clean up"));
    EXPECT_EQ(session.historySize(), 3u);
    EXPECT_EQ(session.history().back().name, "Chains: Clean up");
    EXPECT_EQ(session.contentId(), last);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.contentId(), base);
    EXPECT_EQ(textOf(session, l1), u8"user");
    EXPECT_EQ(textOf(session, l2), u8"two");
    ASSERT_TRUE(session.redo());
    EXPECT_EQ(textOf(session, l3), u8"c");
}

TEST_F(SessionTest, FoldingOneStepOnlyNamesIt)
{
    const ContentId base = session.contentId();
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    ASSERT_TRUE(session.foldSteps(base, session.contentId(), "Chains: One"));
    EXPECT_EQ(session.historySize(), 2u);
    EXPECT_EQ(session.history().back().name, "Chains: One");
}

TEST_F(SessionTest, FoldingLeavesLaterStepsInPlace)
{
    const ContentId base = session.contentId();
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    ASSERT_TRUE(session.run(setText(l2, u8"b")));
    const ContentId last = session.contentId();
    ASSERT_TRUE(session.run(setText(l3, u8"user")));
    ASSERT_TRUE(session.foldSteps(base, last, "Chains: Two"));
    EXPECT_EQ(session.historySize(), 3u);
    EXPECT_EQ(session.historyCursor(), 2u);
    EXPECT_EQ(textOf(session, l3), u8"user");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.contentId(), last);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.contentId(), base);
}

TEST_F(SessionTest, StepsAreNotFoldedWhenTheCursorSitsInsideOrTheyLeftHistory)
{
    const ContentId base = session.contentId();
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    ASSERT_TRUE(session.run(setText(l2, u8"b")));
    const ContentId last = session.contentId();
    ASSERT_TRUE(session.undo());
    EXPECT_FALSE(session.foldSteps(base, last, "Chains: Inside"));
    EXPECT_EQ(session.historySize(), 3u);
    EXPECT_FALSE(session.foldSteps(last, base, "Chains: Backwards"));
    EXPECT_FALSE(session.foldSteps(base, base, "Chains: None"));
    ASSERT_TRUE(session.run(setText(l3, u8"branch")));
    EXPECT_FALSE(session.foldSteps(base, last, "Chains: Gone"));
}

TEST_F(SessionTest, AStepRecordsTheLinesItTouched)
{
    const auto lastTouched = [this] {
        const auto step = session.history().back();
        return std::pair{step.touchedLines, step.touchedRow};
    };
    EXPECT_EQ(session.history().front().touchedLines, 0u);
    ASSERT_TRUE(session.run(setText(l2, u8"two!")));
    EXPECT_EQ(lastTouched(), std::pair(1uz, 2uz));
    ASSERT_TRUE(session.run(Command{"Move", session.revision(), {l3}, [this](core::Document &d) { return d.moveLine(l3, l1); }}));
    EXPECT_EQ(lastTouched(), std::pair(1uz, 1uz));
    ASSERT_TRUE(session.run(Command{"Remove", session.revision(), {l1}, [this](core::Document &d) { return d.removeLine(l1); }}));
    EXPECT_EQ(lastTouched(), std::pair(1uz, 2uz));
    ASSERT_TRUE(session.run(Command{"Add", session.revision(), {l2}, [](core::Document &d) {
        return d.appendLine(core::LineRecord{}).has_value();
    }}));
    EXPECT_EQ(lastTouched(), std::pair(1uz, 3uz));
    ASSERT_TRUE(session.run(Command{"Shift", session.revision(), {l2, l3}, [](core::Document &d) {
        return d.editLines([](core::LineRecord &line) {
            line.start.value = core::DocumentTime(line.start.value.microseconds() + 1000);
            return true;
        }) > 0;
    }}));
    EXPECT_EQ(lastTouched(), std::pair(3uz, 0uz));
}

TEST_F(SessionTest, UndoAndRedoKeepWhatEachStepTouched)
{
    ASSERT_TRUE(session.run(setText(l3, u8"three!")));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.history()[1].touchedRow, 3u);
    ASSERT_TRUE(session.redo());
    EXPECT_EQ(session.history()[1].touchedRow, 3u);
}

TEST_F(SessionTest, AnAmendedStepCountsTheCombinedStep)
{
    session.setSelection(Selection{l1, {l1, l3}});
    ASSERT_TRUE(session.editDraftText(l1, u8"o"));
    ASSERT_TRUE(session.commitDraftToSelected());
    session.setSelection(Selection{l1, {l1}});
    ASSERT_TRUE(session.editDraftText(l1, u8"on"));
    ASSERT_TRUE(session.commitDraftToSelected("Edit Line", false, {}, session.contentId()));
    ASSERT_EQ(session.historySize(), 2u);
    EXPECT_EQ(session.history().back().touchedLines, 2u);
}

TEST_F(SessionTest, AFoldedStepCountsTheCombinedStep)
{
    const ContentId base = session.contentId();
    ASSERT_TRUE(session.run(setText(l1, u8"a")));
    ASSERT_TRUE(session.run(setText(l2, u8"b")));
    ASSERT_TRUE(session.run(setText(l3, u8"c")));
    ASSERT_TRUE(session.foldSteps(base, session.contentId(), "Chains: Clean up"));
    EXPECT_EQ(session.history().back().touchedLines, 3u);
    EXPECT_EQ(session.history().back().touchedRow, 0u);
}

TEST(EditSessionTouched, SortingCountsTheFewestLinesThatMoved)
{
    std::string events = "[Events]\n";
    for (int i = 0; i < 12; ++i) {
        const int second = i < 6 ? 20 + i : i - 6;
        events += std::format("Dialogue: 0,0:00:{:02}.00,0:00:{:02}.50,Default,,0,0,0,,{}\n", second, second, i);
    }
    EditSession session{load(events)};
    const auto lines = session.document().lines();
    std::vector<core::LineId> ids;
    for (const auto *line : lines)
        ids.push_back(line->id);
    ASSERT_TRUE(session.run(Command{"Sort", session.revision(), {ids.begin(), ids.end()}, [&](core::Document &d) {
        std::vector<std::variant<core::LineId, core::LineRecord>> order;
        for (std::size_t i = 0; i < 12; ++i)
            order.emplace_back(ids[(i + 6) % 12]);
        return d.arrangeLines(std::move(order));
    }}));
    EXPECT_EQ(session.document().lines().front()->id, ids[6]);
    EXPECT_EQ(session.history().back().touchedLines, 6u);
    EXPECT_EQ(session.history().back().touchedRow, 0u);
}

TEST(EditSessionHistory, StepNameMatchesHistoryWithoutCopying)
{
    EditSession session{load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n")};
    const core::LineId l1 = session.document().lines().front()->id;
    ASSERT_TRUE(session.editDraftText(l1, u8"two"));
    ASSERT_TRUE(session.commitDraftAs("First change"));
    ASSERT_TRUE(session.editDraftText(l1, u8"three"));
    ASSERT_TRUE(session.commitDraftAs("Second change"));
    const auto steps = session.history();
    ASSERT_EQ(steps.size(), 3u);
    for (std::size_t i = 0; i < steps.size(); ++i)
        EXPECT_EQ(session.stepName(i), steps[i].name);
    EXPECT_TRUE(session.stepName(steps.size()).empty());
}
