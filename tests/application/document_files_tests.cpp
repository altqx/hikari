#include "hikari/application/document_files.h"
#include "hikari/application/karaoke_templates.h"

#include <gtest/gtest.h>

#include <cstring>
#include <map>
#include <span>

using namespace hikari;
using namespace hikari::application;

namespace {

std::vector<std::byte> bytesOf(std::string_view s)
{
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

std::string text(std::span<const std::byte> b)
{
    return std::string(reinterpret_cast<const char *>(b.data()), b.size());
}

const std::string kAss = "[Script Info]\nTitle: t\n[Events]\n"
                         "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                         "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
                         "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n";

std::string savedWithActiveLine(std::string ass, std::string_view row)
{
    const std::string line = "Active Line: " + std::string(row) + "\n";
    ass.replace(ass.find("Title: t\n"), 9, "Title: t\n" + line + "\n[Aegisub Project Garbage]\n" + line + "\n");
    return ass;
}

struct Disk : FileReadPort {
    std::map<std::string, std::vector<std::byte>> files;
    std::expected<std::vector<std::byte>, ReadError> read(const DestinationKey &d) override
    {
        if (d.value == "/denied.ass")
            return std::unexpected(ReadError::AccessDenied);
        const auto it = files.find(d.value);
        if (it == files.end())
            return std::unexpected(ReadError::NotFound);
        return it->second;
    }
};

struct Writer : FilePort {
    struct Started {
        PermitId permit;
        DestinationKey destination;
        std::vector<std::byte> bytes;
    };
    std::vector<Started> started;
    void startWrite(PermitId permit, const DestinationKey &destination, std::vector<std::byte> bytes) override
    {
        started.push_back({permit, destination, std::move(bytes)});
    }
    void requestCancel(PermitId) override {}
};

class Files : public ::testing::Test {
protected:
    Disk disk;
    Writer writer;
    DocumentFiles *files = nullptr;
    WriteCoordinator writes{writer, [this](const WriteResult &r) { files->onWriteResult(r); }};
    DocumentFiles service{disk, writes};

    void SetUp() override
    {
        files = &service;
        disk.files["/a.ass"] = bytesOf(kAss);
    }
    DocumentId open(const std::string &path)
    {
        auto staged = service.stageOpen({path});
        EXPECT_TRUE(staged);
        auto id = service.activate(std::move(*staged));
        EXPECT_TRUE(id);
        return *id;
    }
    core::LineId line(DocumentId doc, std::size_t i) { return service.session(doc)->document().lines().at(i)->id; }
    void finish(WriteOutcome outcome)
    {
        const auto &w = writer.started.back();
        if (outcome == WriteOutcome::Written || outcome == WriteOutcome::DurabilityUncertain)
            disk.files[w.destination.value] = w.bytes;
        writes.complete(w.permit, outcome);
    }
};

}

TEST_F(Files, OpenEditSaveReopen)
{
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    EXPECT_FALSE(s.isDirty());
    ASSERT_TRUE(s.editDraftText(line(doc, 0), u8"edited"));
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_FALSE(s.draftLine());
    ASSERT_TRUE(service.startSave(*plan));
    EXPECT_TRUE(s.isDirty());
    finish(WriteOutcome::Written);
    EXPECT_FALSE(s.isDirty());
    EXPECT_EQ(service.lastSave(doc)->outcome, WriteOutcome::Written);

    std::string expected = kAss;
    expected.replace(expected.find(",one"), 4, ",edited");
    expected = savedWithActiveLine(expected, "0");
    EXPECT_EQ(text(disk.files["/a.ass"]), expected);
    ASSERT_TRUE(service.close(doc));
    const auto again = open("/a.ass");
    EXPECT_EQ(service.session(again)->document().lines()[0]->text, u8"edited");
}

TEST_F(Files, ADeferredSaveWritesTheBytesWhenTheyComeAndKnowsThemAfterwards)
{
    const auto doc = open("/a.ass");
    std::optional<BytesReady> ready;
    service.setDeferredEncoder([&](DocumentId id, const DestinationKey &destination) -> std::optional<DeferredBytes> {
        if (id != doc || destination.value != "/a.stl")
            return std::nullopt;
        return [&](BytesReady r) { ready = std::move(r); };
    });
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"edited"));
    auto plan = service.prepareSave(doc, DestinationKey{"/a.stl"});
    ASSERT_TRUE(plan);
    EXPECT_TRUE(plan->deferred);
    ASSERT_TRUE(service.startSave(std::move(*plan)));
    ASSERT_TRUE(ready);
    EXPECT_TRUE(writer.started.empty());
    (*ready)(bytesOf("STL"));
    ASSERT_EQ(writer.started.size(), 1u);
    EXPECT_EQ(text(writer.started[0].bytes), "STL");
    finish(WriteOutcome::Written);
    EXPECT_FALSE(service.session(doc)->isDirty());
    EXPECT_EQ(service.destination(doc)->value, "/a.stl");

    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"again"));
    plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    ASSERT_TRUE(service.startSave(std::move(*plan))) << "the file on disk is the bytes the plugin gave";
}

TEST_F(Files, ADeferredSaveWithoutBytesFailsAsAWriteWould)
{
    const auto doc = open("/a.ass");
    std::vector<WriteOutcome> reported;
    WriteCoordinator watched{writer, [&](const WriteResult &r) {
                                 reported.push_back(r.outcome);
                                 files->onWriteResult(r);
                             }};
    DocumentFiles other{disk, watched};
    files = &other;
    auto staged = other.stageOpen({"/a.ass"});
    ASSERT_TRUE(staged);
    const DocumentId id = *other.activate(std::move(*staged));
    other.setDeferredEncoder([](DocumentId, const DestinationKey &) -> std::optional<DeferredBytes> {
        return [](BytesReady r) { r(std::nullopt); };
    });
    ASSERT_TRUE(other.session(id)->editDraftText(other.session(id)->document().lines().at(0)->id, u8"edited"));
    auto plan = other.prepareSave(id);
    ASSERT_TRUE(plan);
    ASSERT_TRUE(other.startSave(std::move(*plan)));
    EXPECT_EQ(reported, std::vector<WriteOutcome>{WriteOutcome::Failed});
    EXPECT_EQ(other.lastSave(id)->outcome, WriteOutcome::Failed);
    EXPECT_TRUE(other.session(id)->isDirty());
    EXPECT_TRUE(writer.started.empty());
    (void)doc;
}

TEST_F(Files, ADocumentBuiltFromAFileKnowsTheFilesOwnBytes)
{
    disk.files["/a.stl"] = bytesOf("STL bytes");
    auto staged = service.stageOpen({"/a.ass"});
    ASSERT_TRUE(staged);
    staged->destination = {"/a.stl"};
    staged->fileBytes = bytesOf("STL bytes");
    const DocumentId doc = *service.activate(std::move(*staged));
    service.setDeferredEncoder([](DocumentId, const DestinationKey &) -> std::optional<DeferredBytes> {
        return [](BytesReady r) { r(bytesOf("STL 2")); };
    });
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"edited"));
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_TRUE(service.startSave(std::move(*plan)));
}

TEST_F(Files, FailedOpensKeepExistingWork)
{
    const auto doc = open("/a.ass");
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"work"));
    EXPECT_EQ(service.stageOpen({"/missing.ass"}).error().reason, OpenError::NotFound);
    EXPECT_EQ(service.stageOpen({"/denied.ass"}).error().reason, OpenError::AccessDenied);
    disk.files["/empty.ass"] = {};
    EXPECT_EQ(service.stageOpen({"/empty.ass"}).error().reason, OpenError::InvalidFormat);
    EXPECT_EQ(service.session(doc)->draftText(), u8"work");
}

TEST_F(Files, LyricsOpenAsUntitledImports)
{
    disk.files["/song.lrc"] = bytesOf("[00:01.00]<00:01.00>Twin<00:01.50>kle<00:02.00>\n");
    auto staged = service.stageOpen({"/song.lrc"});
    ASSERT_TRUE(staged);
    EXPECT_TRUE(staged->imported);
    const auto doc = service.activate(std::move(*staged));
    ASSERT_TRUE(doc);
    EXPECT_TRUE(service.destination(*doc)->value.empty());
    EXPECT_TRUE(service.session(*doc)->isDirty());
    ASSERT_EQ(service.session(*doc)->document().lines().size(), 1u);
    EXPECT_EQ(service.session(*doc)->document().lines()[0]->text, u8"{\\k50}Twin{\\k50}kle");
    EXPECT_EQ(service.prepareSave(*doc).error(), SaveRefusal::NoDestination);
    ASSERT_TRUE(service.prepareSave(*doc, DestinationKey{"/song.ass"}));
}

TEST_F(Files, MalformedLyricsSayWhereAndChangeNothing)
{
    const auto doc = open("/a.ass");
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"work"));
    disk.files["/bad.ttml"] = bytesOf("<tt>\n<body>\n<p>no time</p>\n</body>\n</tt>\n");
    const auto failed = service.stageOpen({"/bad.ttml"});
    ASSERT_FALSE(failed);
    EXPECT_EQ(failed.error().reason, OpenError::MalformedLyrics);
    EXPECT_EQ(failed.error().lyrics, (core::LyricsProblem{core::LyricsProblem::Kind::MissingTime, 3, u8"no time"}));
    EXPECT_EQ(service.session(doc)->draftText(), u8"work");
}

TEST_F(Files, DecodedKrcAndQrcOpenAsUntitledImports)
{
    disk.files["/song.krc"] = bytesOf("[ti:x]\n[1000,1000]<0,500,0>Twin<500,500,0>kle\n");
    disk.files["/song.qrc"] = bytesOf("[1000,1000]Twin(1000,500)kle(1500,500)\n");
    for (const char *path : {"/song.krc", "/song.qrc"}) {
        auto staged = service.stageOpen({path});
        ASSERT_TRUE(staged) << path;
        const auto doc = service.activate(std::move(*staged));
        ASSERT_TRUE(doc);
        EXPECT_EQ(service.session(*doc)->document().lines()[0]->text, u8"{\\k50}Twin{\\k50}kle") << path;
    }
}

TEST_F(Files, EncryptedLyricsAreRefused)
{
    disk.files["/song.krc"] = bytesOf(std::string_view("krc1\x01\x02\x00\x80", 8));
    const auto failed = service.stageOpen({"/song.krc"});
    ASSERT_FALSE(failed);
    EXPECT_EQ(failed.error().reason, OpenError::MalformedLyrics);
    EXPECT_EQ(failed.error().lyrics->kind, core::LyricsProblem::Kind::Encrypted);
}

TEST_F(Files, LyricsGoThroughTheDecoder)
{
    std::vector<std::byte> seen;
    service.setLyricsDecoder([&seen](std::span<const std::byte> bytes) -> std::optional<std::vector<std::byte>> {
        seen.assign(bytes.begin(), bytes.end());
        if (bytes.size() == 1)
            return std::nullopt;
        return bytesOf("[00:01.00]decoded\n");
    });
    disk.files["/song.lrc"] = bytesOf("\xB8\xE8");
    auto staged = service.stageOpen({"/song.lrc"});
    ASSERT_TRUE(staged);
    EXPECT_EQ(seen, bytesOf("\xB8\xE8"));
    EXPECT_EQ(staged->load.document.lines()[0]->text, u8"decoded");
    disk.files["/bad.lrc"] = bytesOf("\xFF");
    const auto failed = service.stageOpen({"/bad.lrc"});
    ASSERT_FALSE(failed);
    EXPECT_EQ(failed.error().lyrics->kind, core::LyricsProblem::Kind::NotUtf8);
}

TEST_F(Files, YouTubeTimedTextOpensAsAnUntitledImport)
{
    disk.files["/clip.ytt"] = bytesOf(R"(<timedtext format="3"><body><p t="1000" d="2000">Hello <s t="500">there</s></p></body></timedtext>)");
    auto staged = service.stageOpen({"/clip.ytt"});
    ASSERT_TRUE(staged);
    EXPECT_TRUE(staged->imported);
    const auto doc = service.activate(std::move(*staged));
    ASSERT_TRUE(doc);
    EXPECT_TRUE(service.destination(*doc)->value.empty());
    EXPECT_TRUE(service.session(*doc)->isDirty());
    ASSERT_EQ(service.session(*doc)->document().lines().size(), 1u);
    EXPECT_EQ(service.session(*doc)->document().lines()[0]->style, u8"YTPlainBox");
    EXPECT_EQ(service.session(*doc)->document().lines()[0]->text,
              u8"{\\c&HFFFFFF&\\1a&H0&\\3c&H080808&\\3a&H3F&\\k50}Hello {\\k150}there");
}

TEST_F(Files, RefusedYouTubeTimedTextSaysWhyAndChangesNothing)
{
    const auto doc = open("/a.ass");
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"work"));
    disk.files["/bad.srv3"] = bytesOf("<timedtext><body><p>x</s></body></timedtext>");
    const auto failed = service.stageOpen({"/bad.srv3"});
    ASSERT_FALSE(failed);
    EXPECT_EQ(failed.error().reason, OpenError::MalformedSrv3);
    ASSERT_TRUE(failed.error().srv3);
    EXPECT_TRUE(failed.error().srv3->starts_with("The 'p' start tag does not match the end tag of 's'.")) << *failed.error().srv3;
    EXPECT_EQ(service.session(doc)->draftText(), u8"work");
}

TEST_F(Files, ReloadIsStagedAndRejectedWhenStale)
{
    const auto doc = open("/a.ass");
    std::string changed = kAss;
    changed.replace(changed.find(",two"), 4, ",TWO");
    disk.files["/a.ass"] = bytesOf(changed);

    auto cancelled = service.stageReload(doc);
    ASSERT_TRUE(cancelled);
    EXPECT_EQ(service.session(doc)->document().lines()[1]->text, u8"two");

    auto staged = service.stageReload(doc);
    ASSERT_TRUE(staged);
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"newer"));
    ASSERT_TRUE(service.session(doc)->commitDraft());
    EXPECT_EQ(service.activate(std::move(*staged)).error(), OpenError::StaleTarget);
    EXPECT_EQ(service.session(doc)->document().lines()[0]->text, u8"newer");

    auto fresh = service.stageReload(doc);
    ASSERT_TRUE(fresh);
    const auto generation = service.generation(doc);
    ASSERT_TRUE(service.activate(std::move(*fresh)));
    EXPECT_EQ(service.generation(doc), generation + 1);
    EXPECT_EQ(service.session(doc)->document().lines()[1]->text, u8"TWO");
    EXPECT_FALSE(service.session(doc)->isDirty());
}

TEST_F(Files, AReloadThroughAnEncodingStartsModifiedAndSavesUtf8)
{
    std::string latin = kAss;
    latin.replace(latin.find(",one"), 4, ",caf\xE9");
    disk.files["/a.ass"] = bytesOf(latin);
    const auto doc = open("/a.ass");
    const ToUtf8 latin1 = [](std::span<const std::byte> in) -> std::optional<std::vector<std::byte>> {
        std::vector<std::byte> out;
        for (const std::byte b : in) {
            if (b == std::byte{0xFF})
                return std::nullopt;
            if (b == std::byte{0xE9}) {
                out.push_back(std::byte{0xC3});
                out.push_back(std::byte{0xA9});
            } else {
                out.push_back(b);
            }
        }
        return out;
    };
    const auto generation = service.generation(doc);
    auto staged = service.stageReload(doc, latin1);
    ASSERT_TRUE(staged);
    ASSERT_TRUE(service.activate(std::move(*staged)));
    EXPECT_EQ(service.generation(doc), generation + 1);
    EXPECT_EQ(service.session(doc)->document().lines()[0]->text, u8"café");
    EXPECT_TRUE(service.session(doc)->isDirty());
    EXPECT_EQ(text(disk.files["/a.ass"]), latin);

    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    ASSERT_TRUE(service.startSave(*plan));
    finish(WriteOutcome::Written);
    EXPECT_NE(text(disk.files["/a.ass"]).find(",café\n"), std::string::npos);
    EXPECT_FALSE(service.session(doc)->isDirty());

    disk.files["/a.ass"].push_back(std::byte{0xFF});
    EXPECT_EQ(service.stageReload(doc, latin1).error().reason, OpenError::NotInEncoding);
    EXPECT_EQ(service.session(doc)->document().lines()[0]->text, u8"café");
}

TEST_F(Files, StalePlansAreRejected)
{
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    ASSERT_TRUE(s.editDraftText(line(doc, 0), u8"x"));
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    ASSERT_TRUE(s.editDraftText(line(doc, 0), u8"y"));
    ASSERT_TRUE(s.commitDraft());
    EXPECT_EQ(service.startSave(*plan).error(), SaveRefusal::StalePlan);
    EXPECT_TRUE(writer.started.empty());
}

TEST_F(Files, FailedAndCancelledWritesLeaveWorkUnsaved)
{
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    for (const auto outcome : {WriteOutcome::Failed, WriteOutcome::Cancelled}) {
        ASSERT_TRUE(s.editDraftText(line(doc, 0), u8"unsaved"));
        auto plan = service.prepareSave(doc);
        ASSERT_TRUE(service.startSave(*plan));
        finish(outcome);
        EXPECT_TRUE(s.isDirty());
        EXPECT_EQ(service.lastSave(doc)->outcome, outcome);
        EXPECT_EQ(text(disk.files["/a.ass"]), kAss);
        EXPECT_EQ(s.document().lines()[0]->text, u8"unsaved");
    }
}

TEST_F(Files, ExternalChangesNeedAnExplicitOverwrite)
{
    const auto doc = open("/a.ass");
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"mine"));
    disk.files["/a.ass"] = bytesOf(kAss + "Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,theirs\n");
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_EQ(service.startSave(*plan).error(), SaveRefusal::ExternalChange);
    EXPECT_TRUE(writer.started.empty());
    disk.files.erase("/a.ass");
    EXPECT_EQ(service.startSave(*plan).error(), SaveRefusal::ExternalChange);
    ASSERT_TRUE(service.startSave(*plan, true));
    finish(WriteOutcome::Written);
    EXPECT_FALSE(service.session(doc)->isDirty());
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 1), u8"next"));
    EXPECT_TRUE(service.startSave(*service.prepareSave(doc)));
}

TEST_F(Files, ANewDocumentIsKaraOKButSavesNoModeLine)
{
    const auto doc = service.createNew();
    EditSession &s = *service.session(doc);
    EXPECT_TRUE(s.isNewDocument());
    EXPECT_EQ(karaoke_templates::documentMode(s), karaoke_templates::Mode::KaraOK);
    EXPECT_FALSE(service.session(open("/a.ass"))->isNewDocument());
    ASSERT_TRUE(s.editDraftText(s.document().lines().at(0)->id, u8"words"));
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc, DestinationKey{"/new.ass"})));
    finish(WriteOutcome::Written);
    EXPECT_EQ(text(disk.files["/new.ass"]).find("Karaoke Templater"), std::string::npos);
}

TEST_F(Files, ANewDocumentStartsWithTheNewFileStyles)
{
    std::optional<NewFileStyles> styles;
    service.setNewFileStyles([&] { return styles; });
    const auto made = [&] {
        const auto &document = service.session(service.createNew())->document();
        std::vector<std::u8string> out{document.scriptInfo(u8"Last Style Storage").value_or(u8""),
                                       document.lines().at(0)->style};
        for (const auto &style : core::decodeStyles(document))
            out.push_back(style.name + u8"," + style.fontname);
        return out;
    };
    using Names = std::vector<std::u8string>;
    EXPECT_EQ(made(), (Names{u8"Default", u8"Default", u8"Default,Garamond"}));
    const auto style = [](std::u8string_view line) { return core::legacy::decodeStyle(line, false); };
    styles = NewFileStyles{u8"House", {style(u8"Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1"),
                                       style(u8"Style: Default,Verdana,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1")}};
    EXPECT_EQ(made(), (Names{u8"House", u8"Default", u8"Sign,Arial", u8"Default,Verdana"}));
    styles->styles.pop_back();
    EXPECT_EQ(made(), (Names{u8"House", u8"Sign", u8"Sign,Arial"}));
    const auto doc = service.createNew();
    EXPECT_FALSE(service.session(doc)->isDirty());
    EXPECT_TRUE(service.session(doc)->isNewDocument());
    styles->styles.clear();
    EXPECT_EQ(made(), (Names{u8"Default", u8"Default", u8"Default,Garamond"}));
}

TEST_F(Files, AnAcceptedExternalChangeIsWrittenOver)
{
    const auto doc = open("/a.ass");
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"mine"));
    disk.files["/a.ass"] = bytesOf(kAss + "Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,theirs\n");
    EXPECT_EQ(service.startSave(*service.prepareSave(doc)).error(), SaveRefusal::ExternalChange);
    ASSERT_TRUE(service.acceptExternalChange(doc));
    disk.files["/a.ass"] = bytesOf(kAss + "Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,again\n");
    EXPECT_EQ(service.startSave(*service.prepareSave(doc)).error(), SaveRefusal::ExternalChange);
    ASSERT_TRUE(service.acceptExternalChange(doc));
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Written);
    EXPECT_FALSE(service.session(doc)->isDirty());
    EXPECT_FALSE(service.acceptExternalChange(service.createNew()));
    disk.files.erase("/a.ass");
    EXPECT_FALSE(service.acceptExternalChange(doc));
}

TEST_F(Files, EditsDuringAWriteStayUnsaved)
{
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    ASSERT_TRUE(s.editDraftText(line(doc, 0), u8"saved"));
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    ASSERT_TRUE(s.editDraftText(line(doc, 1), u8"later"));
    ASSERT_TRUE(s.commitDraft());
    finish(WriteOutcome::Written);
    EXPECT_TRUE(s.isDirty());
    EXPECT_EQ(s.document().lines()[1]->text, u8"later");
    ASSERT_TRUE(s.undo());
    EXPECT_FALSE(s.isDirty());
}

TEST_F(Files, SaveAsMovesTheAssociationOnlyAfterSuccess)
{
    const auto doc = open("/a.ass");
    auto failed = service.prepareSave(doc, DestinationKey{"/b.ass"});
    ASSERT_TRUE(service.startSave(*failed));
    finish(WriteOutcome::Failed);
    EXPECT_EQ(service.destination(doc)->value, "/a.ass");
    EXPECT_EQ(writes.association(doc)->value, "/a.ass");

    auto plan = service.prepareSave(doc, DestinationKey{"/b.ass"});
    ASSERT_TRUE(service.startSave(*plan));
    EXPECT_EQ(service.destination(doc)->value, "/a.ass");
    finish(WriteOutcome::Written);
    EXPECT_EQ(service.destination(doc)->value, "/b.ass");
    EXPECT_EQ(writes.association(doc)->value, "/b.ass");
}

TEST_F(Files, APublishedSaveReportsTheFileItReplaced)
{
    std::vector<std::pair<std::string, std::string>> replaced;
    service.setSavedOver([&](const DestinationKey &destination, std::vector<std::byte> previous) {
        replaced.emplace_back(destination.value, text(previous));
    });
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    ASSERT_TRUE(s.editDraftText(line(doc, 0), u8"failed"));
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Failed);
    EXPECT_TRUE(replaced.empty());

    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Written);
    ASSERT_EQ(replaced.size(), 1u);
    EXPECT_EQ(replaced[0], std::pair(std::string("/a.ass"), kAss));

    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Written);
    EXPECT_EQ(replaced.size(), 1u);

    ASSERT_TRUE(service.startSave(*service.prepareSave(doc, DestinationKey{"/new.ass"})));
    finish(WriteOutcome::Written);
    EXPECT_EQ(replaced.size(), 1u);

    disk.files["/b.ass"] = bytesOf("theirs");
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc, DestinationKey{"/b.ass"})));
    finish(WriteOutcome::DurabilityUncertain);
    ASSERT_EQ(replaced.size(), 2u);
    EXPECT_EQ(replaced[1], std::pair(std::string("/b.ass"), std::string("theirs")));
}

TEST_F(Files, SaveAsOntoAnotherOpenDocumentIsBlocked)
{
    disk.files["/b.ass"] = bytesOf(kAss);
    const auto a = open("/a.ass");
    open("/b.ass");
    auto plan = service.prepareSave(a, DestinationKey{"/b.ass"});
    ASSERT_TRUE(plan);
    EXPECT_EQ(service.startSave(*plan).error(), SaveRefusal::Collision);
}

TEST_F(Files, LateResultsDoNotPublish)
{
    const auto doc = open("/a.ass");
    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"x"));
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    auto staged = service.stageReload(doc);
    ASSERT_TRUE(staged);
    ASSERT_TRUE(service.activate(std::move(*staged)));
    const auto content = service.session(doc)->contentId();
    finish(WriteOutcome::Written);
    EXPECT_EQ(service.session(doc)->contentId(), content);
    EXPECT_FALSE(service.lastSave(doc));

    ASSERT_TRUE(service.session(doc)->editDraftText(line(doc, 0), u8"y"));
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc), true));
    ASSERT_TRUE(service.close(doc));
    finish(WriteOutcome::Written);
    EXPECT_FALSE(service.session(doc));
}

TEST_F(Files, ReaderDispatchFollowsTheLegacyLoader)
{
    disk.files["/cues.ass"] = bytesOf("1\n00:00:01,000 --> 00:00:02,000\nHello\n");
    disk.files["/events.txt"] = bytesOf("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n");
    EXPECT_EQ(service.session(open("/cues.ass"))->document().format(), core::SubtitleFormat::Srt);
    EXPECT_EQ(service.session(open("/events.txt"))->document().format(), core::SubtitleFormat::Ass);
}

TEST_F(Files, SaveWritesTheActiveLineIntoTheFileAndTheDocument)
{
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    s.setSelection(Selection{line(doc, 1), {line(doc, 1)}, line(doc, 1), {}});
    const auto steps = s.historySize();
    const auto revision = s.revision();
    const auto content = s.contentId();

    auto failed = service.prepareSave(doc);
    ASSERT_TRUE(failed);
    EXPECT_EQ(failed->activeLine, std::optional<std::u8string>(u8"1"));
    ASSERT_TRUE(service.startSave(*failed));
    EXPECT_FALSE(s.document().scriptInfo(kActiveLineKey));
    finish(WriteOutcome::Failed);
    EXPECT_FALSE(s.document().scriptInfo(kActiveLineKey));
    EXPECT_EQ(text(disk.files["/a.ass"]), kAss);

    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    ASSERT_TRUE(service.startSave(*plan));
    finish(WriteOutcome::Written);
    EXPECT_EQ(text(disk.files["/a.ass"]), savedWithActiveLine(kAss, "1"));
    EXPECT_EQ(s.document().scriptInfo(kActiveLineKey), std::optional<std::u8string>(u8"1"));
    EXPECT_EQ(s.historySize(), steps);
    EXPECT_EQ(s.revision(), revision);
    EXPECT_EQ(s.contentId(), content);
    EXPECT_FALSE(s.isDirty());

    s.setSelection(Selection{line(doc, 0), {line(doc, 0)}, line(doc, 0), {}});
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Written);
    EXPECT_EQ(text(disk.files["/a.ass"]), savedWithActiveLine(kAss, "0"));
    EXPECT_EQ(s.document().scriptInfo(kActiveLineKey), std::optional<std::u8string>(u8"0"));
    EXPECT_FALSE(s.isDirty());

    disk.files["/c.ass"] = bytesOf("[Script Info]\nActive Line: 1\nTitle: t\n[Events]\n"
                                   "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                                   "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n");
    const auto c = open("/c.ass");
    ASSERT_TRUE(service.startSave(*service.prepareSave(c)));
    finish(WriteOutcome::Written);
    EXPECT_TRUE(text(disk.files["/c.ass"]).starts_with(
            "[Script Info]\nActive Line: 0\nTitle: t\n\n[Aegisub Project Garbage]\nActive Line: 0\n\n[Events]"))
            << text(disk.files["/c.ass"]);
}

TEST_F(Files, OnlyAssSavesWriteTheActiveLine)
{
    disk.files["/a.srt"] = bytesOf("1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n");
    const auto doc = open("/a.srt");
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_FALSE(plan->activeLine);
    EXPECT_EQ(text(plan->bytes).find("Active Line"), std::string::npos);
}

TEST_F(Files, SaveWritesTheLayoutIntoTheHikariSection)
{
    std::map<std::uint64_t, std::u8string> layouts;
    service.setLayoutSource([&](DocumentId d) -> std::optional<std::u8string> {
        const auto it = layouts.find(d.value);
        return it == layouts.end() ? std::nullopt : std::optional(it->second);
    });
    const auto doc = open("/a.ass");
    EditSession &s = *service.session(doc);
    layouts[doc.value] = u8"QUJD";
    EXPECT_FALSE(s.isDirty());
    const auto steps = s.historySize();
    const auto content = s.contentId();

    auto failed = service.prepareSave(doc);
    ASSERT_TRUE(failed);
    EXPECT_EQ(failed->layout, std::optional<std::u8string>(u8"QUJD"));
    ASSERT_TRUE(service.startSave(*failed));
    finish(WriteOutcome::Failed);
    EXPECT_FALSE(s.document().hikariProperty(kLayoutKey));

    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Written);
    const std::string expected = savedWithActiveLine(kAss, "0");
    EXPECT_EQ(text(disk.files["/a.ass"]), expected + "\n[Hikari]\nLayout=QUJD\n");
    EXPECT_EQ(s.document().hikariProperty(kLayoutKey), std::optional<std::u8string>(u8"QUJD"));
    EXPECT_EQ(s.historySize(), steps);
    EXPECT_EQ(s.contentId(), content);
    EXPECT_FALSE(s.isDirty());

    layouts[doc.value] = u8"TEFTVA==";
    ASSERT_TRUE(service.startSave(*service.prepareSave(doc)));
    finish(WriteOutcome::Written);
    EXPECT_EQ(text(disk.files["/a.ass"]), expected + "\n[Hikari]\nLayout=TEFTVA==\n");
    layouts.erase(doc.value);
    auto kept = service.prepareSave(doc);
    ASSERT_TRUE(kept);
    EXPECT_FALSE(kept->layout);
    EXPECT_EQ(text(kept->bytes), expected + "\n[Hikari]\nLayout=TEFTVA==\n");

    ASSERT_TRUE(service.close(doc));
    EXPECT_EQ(service.session(open("/a.ass"))->document().hikariProperty(kLayoutKey),
              std::optional<std::u8string>(u8"TEFTVA=="));
}

TEST_F(Files, OnlyAssSavesWriteTheLayout)
{
    bool asked = false;
    service.setLayoutSource([&](DocumentId) -> std::optional<std::u8string> {
        asked = true;
        return u8"QUJD";
    });
    disk.files["/a.srt"] = bytesOf("1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n");
    const auto doc = open("/a.srt");
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_FALSE(asked);
    EXPECT_FALSE(plan->layout);
    EXPECT_EQ(text(plan->bytes), "1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n");
}

TEST_F(Files, AnAssSaveNamesTheHikariSubThatWroteIt)
{
    service.setGeneratorVersion(u8"0.1.0-beta.6");
    const auto doc = open("/a.ass");
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_TRUE(text(plan->bytes).starts_with(
            "[Script Info]\n; Script generated by HikariSub v0.1.0-beta.6\n; https://hikarisub.org/\nTitle: t\n"))
            << text(plan->bytes);
    ASSERT_TRUE(service.startSave(*plan));
    finish(WriteOutcome::Written);
    EXPECT_FALSE(service.session(doc)->isDirty());
    EXPECT_EQ(text(service.session(doc)->document().source().bytes), kAss);

    disk.files["/srt.srt"] = bytesOf("1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n");
    plan = service.prepareSave(open("/srt.srt"));
    ASSERT_TRUE(plan);
    EXPECT_EQ(text(plan->bytes).find("HikariSub"), std::string::npos);
}

TEST_F(Files, ProjectGarbageKeysAreAddedInAegisubsOrderWithTheActiveLine)
{
    service.setProjectGarbageSource([](DocumentId, const DestinationKey &) {
        return std::vector<ProjectGarbageEdit>{{u8"Video Position", u8"12"}, {u8"Scroll Position", u8"3"},
                                               {u8"Video File", u8"v.mkv"}, {u8"Video AR Value", u8"1.777778"},
                                               {u8"Audio File", u8"a.wav"}, {u8"Video AR Mode", u8"4"}};
    });
    const auto doc = open("/a.ass");
    const auto second = line(doc, 1);
    service.session(doc)->setSelection(Selection{second, {second}, second, {}});
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    const std::string saved = text(plan->bytes);
    EXPECT_NE(saved.find("[Aegisub Project Garbage]\nAudio File: a.wav\nVideo File: v.mkv\nVideo AR Mode: 4\n"
                         "Video AR Value: 1.777778\nScroll Position: 3\nActive Line: 1\nVideo Position: 12\n"),
              std::string::npos)
            << saved;
    EXPECT_NE(saved.find("Title: t\nActive Line: 1\n"), std::string::npos) << saved;
    ASSERT_TRUE(service.startSave(*plan));
    finish(WriteOutcome::Written);
    EXPECT_EQ(service.session(doc)->document().projectGarbage(u8"Active Line"), u8"1");
    EXPECT_EQ(service.session(doc)->document().scriptInfo(u8"Active Line"), u8"1");
    EXPECT_FALSE(service.session(doc)->isDirty());
}

TEST(ProjectGarbage, TheAspectIsWrittenOnlyWhenItIsNotTheVideosOwn)
{
    EXPECT_EQ(aspectGarbage(16.0 / 9.0, 4.0 / 3.0),
              (std::vector<ProjectGarbageEdit>{{u8"Video AR Mode", u8"4"}, {u8"Video AR Value", u8"1.777778"}}));
    EXPECT_EQ(aspectGarbage(1.5, 1.5),
              (std::vector<ProjectGarbageEdit>{{u8"Video AR Mode", std::nullopt}, {u8"Video AR Value", std::nullopt}}));
    EXPECT_EQ(aegisubDecimal(0.75), u8"0.750000");
}

TEST_F(Files, SaveAppliesTheProjectGarbageEditsForItsDestination)
{
    std::vector<std::string> destinations;
    std::vector<ProjectGarbageEdit> edits{{u8"Timecodes File", u8"tc/a.txt"}};
    service.setProjectGarbageSource([&](DocumentId, const DestinationKey &destination) {
        destinations.push_back(destination.value);
        return edits;
    });
    const auto doc = open("/a.ass");
    auto plan = service.prepareSave(doc);
    ASSERT_TRUE(plan);
    EXPECT_NE(text(plan->bytes).find("\n[Aegisub Project Garbage]\nTimecodes File: tc/a.txt\n"), std::string::npos);
    ASSERT_TRUE(service.startSave(*plan));
    finish(WriteOutcome::Written);
    EXPECT_FALSE(service.session(doc)->document().projectGarbage(u8"Timecodes File"));

    ASSERT_TRUE(service.prepareSave(doc, DestinationKey{"/b/c.ass"}));
    EXPECT_EQ(destinations, (std::vector<std::string>{"/a.ass", "/b/c.ass"}));

    edits = {{u8"Timecodes File", std::nullopt}};
    disk.files["/g.ass"] =
        bytesOf(kAss + "\n[Aegisub Project Garbage]\nAudio File: a.wav\nTimecodes File: old.txt\n");
    plan = service.prepareSave(open("/g.ass"));
    ASSERT_TRUE(plan);
    EXPECT_NE(text(plan->bytes).find("[Aegisub Project Garbage]\nAudio File: a.wav\n"), std::string::npos);
    EXPECT_EQ(text(plan->bytes).find("Timecodes File"), std::string::npos);

    disk.files["/srt.srt"] = bytesOf("1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n");
    destinations.clear();
    edits = {{u8"Timecodes File", u8"x.txt"}};
    plan = service.prepareSave(open("/srt.srt"));
    ASSERT_TRUE(plan);
    EXPECT_TRUE(destinations.empty());
    EXPECT_EQ(text(plan->bytes), "1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n");
}
