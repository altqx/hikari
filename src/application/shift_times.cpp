#include "hikari/application/shift_times.h"

#include "hikari/application/center_times.h"

#include "hikari/core/text_projection.h"

#include <absl/container/flat_hash_set.h>

#include <algorithm>
#include <climits>
#include <cmath>
#include <cstdlib>
#include <set>
#include <string>

namespace hikari::application {

namespace legacy {

std::u8string changeTagTimes(std::u8string_view text8, int start, int end)
{
    std::u16string text = core::toUtf16(text8);
    // A value runs to the next '\' or '}', so \t's stops before its inner tags.
    struct Found {
        std::u16string name;
        std::size_t valueStart;
        std::u16string value;
    };
    std::vector<Found> found;
    bool block = false;
    for (std::size_t i = 0; i < text.size(); ++i) {
        const char16_t c = text[i];
        if (c == u'{')
            block = true;
        else if (c == u'}')
            block = false;
        else if (block && c == u'\\') {
            std::size_t end_ = i + 1;
            while (end_ < text.size() && text[end_] != u'\\' && text[end_] != u'}')
                ++end_;
            std::u16string tag = text.substr(i + 1, end_ - i - 1);
            if (!tag.empty() && tag.back() == u')')
                tag.pop_back();
            for (const std::u16string name : {std::u16string(u"move"), std::u16string(u"t"), std::u16string(u"fad")}) {
                if (tag.size() > name.size() && tag.starts_with(name) && tag[name.size()] == u'(') {
                    std::u16string value = tag.substr(name.size() + 1);
                    const auto close = value.find(u')');
                    if (close != std::u16string::npos)
                        value = value.substr(0, close);
                    found.push_back({name, i + 1 + name.size() + 1, value});
                    break;
                }
            }
            i = end_ - 1;
        }
    }
    long mismatch = 0;
    for (const auto &f : found) {
        struct Token {
            std::size_t pos, len;
        };
        std::vector<Token> tokens;
        for (std::size_t p = 0; p < f.value.size();) {
            const auto comma = std::min(f.value.find(u',', p), f.value.size());
            if (comma > p)
                tokens.push_back({p, comma - p});
            p = comma + 1;
        }
        const std::size_t first = f.name == u"move" ? 4 : 0;
        const std::size_t needed = f.name == u"move" ? 5 : f.name == u"t" ? 2 : 1;
        if (tokens.size() < needed || tokens.size() < first + 2)
            continue;
        auto atoi16 = [&](const Token &t) {
            std::string s;
            for (std::size_t k = 0; k < t.len; ++k)
                s += static_cast<char>(f.value[t.pos + k] < 0x80 ? f.value[t.pos + k] : '?');
            return std::atoi(s.c_str());
        };
        const Token &a = tokens[first], &b = tokens[first + 1];
        const int t1 = std::max(0, atoi16(a) + start), t2 = std::max(0, atoi16(b) + end);
        const std::u16string replacement = core::toUtf16(std::u8string(
            reinterpret_cast<const char8_t *>((std::to_string(t1) + "," + std::to_string(t2)).c_str())));
        const long at = static_cast<long>(f.valueStart + a.pos) - mismatch;
        const std::size_t total = a.len + b.len + 1;
        if (at < 0 || static_cast<std::size_t>(at) + total > text.size())
            continue;
        text.replace(static_cast<std::size_t>(at), total, replacement);
        mismatch += static_cast<long>(total) - static_cast<long>(replacement.size());
    }
    return core::toUtf8(text);
}

}

namespace {

constexpr std::int64_t kUsPerMs = 1000;

int msOf(core::DocumentTime t)
{
    return static_cast<int>(t.microseconds() / kUsPerMs);
}

int zeroIt(int ms)
{
    return (ms / 10) * 10;
}

std::size_t utf16Length(std::u8string_view s)
{
    std::size_t units = 0;
    for (std::size_t i = 0; i < s.size();) {
        const auto c = static_cast<unsigned char>(s[i]);
        char32_t cp;
        std::size_t n;
        if (c < 0x80) {
            cp = c;
            n = 1;
        } else if ((c >> 5) == 0x6) {
            cp = c & 0x1F;
            n = 2;
        } else if ((c >> 4) == 0xE) {
            cp = c & 0x0F;
            n = 3;
        } else {
            cp = c & 0x07;
            n = 4;
        }
        for (std::size_t k = 1; k < n && i + k < s.size(); ++k)
            cp = (cp << 6) | (static_cast<unsigned char>(s[i + k]) & 0x3F);
        i += n;
        units += cp >= 0x10000 ? 2 : 1;
    }
    return units;
}

absl::flat_hash_set<std::u8string_view> splitStyles(std::u8string_view styles)
{
    absl::flat_hash_set<std::u8string_view> out;
    std::size_t pos = 0;
    while (true) {
        const std::size_t comma = styles.find(u8',', pos);
        if (comma == std::u8string_view::npos) {
            out.insert(styles.substr(pos));
            break;
        }
        out.insert(styles.substr(pos, comma - pos));
        pos = comma + 1;
    }
    return out;
}

void pickEndInSortedRange(std::vector<int>::const_iterator first, std::vector<int>::const_iterator last, int minKey,
                          int target, int &endResult)
{
    const auto valid = std::upper_bound(first, last, minKey);
    if (valid == last)
        return;
    auto consider = [&](int key) {
        if (endResult < key && (endResult == -1 || std::abs(endResult - target) > std::abs(key - target)))
            endResult = key;
    };
    const auto above = std::upper_bound(valid, last, target);
    if (above != valid)
        consider(*(above - 1));
    if (above != last)
        consider(*above);
}

void snapSortedKeyframes(const std::vector<int> &keyStarts, int oldStart, int oldEnd, const ShiftTimesSettings &s,
                         int &curStart, int &curEnd, int &startMods, int &endMods, unsigned &rules,
                         int &startResult, int &endResult)
{
    const int curStartBefore = curStart;
    const int startRange = curStart - s.keyframeBeforeStart;
    const int startRange1 = oldStart + s.keyframeAfterStart;
    bool hitOldStart = false;
    if (startRange <= startRange1) {
        const auto lo = std::lower_bound(keyStarts.begin(), keyStarts.end(), startRange);
        const auto hi = std::upper_bound(lo, keyStarts.end(), startRange1);
        if (lo != hi) {
            if (oldStart >= startRange && oldStart <= startRange1 && std::binary_search(lo, hi, oldStart)) {
                hitOldStart = true;
                curStart = oldStart;
                --startMods;
                rules &= ~unsigned(LeadIn);
                if (oldStart < INT_MAX)
                    startResult = oldStart;
            } else if (*lo < INT_MAX) {
                startResult = *lo;
            }
        }
    }

    const int endRange = oldEnd - s.keyframeBeforeEnd;
    const int endRange1 = curEnd + s.keyframeAfterEnd;
    if (endRange <= endRange1) {
        const auto elo = std::lower_bound(keyStarts.begin(), keyStarts.end(), endRange);
        const auto ehi = std::upper_bound(elo, keyStarts.end(), endRange1);
        if (elo != ehi) {
            if (oldEnd >= endRange && oldEnd <= endRange1 && std::binary_search(elo, ehi, oldEnd)) {
                curEnd = oldEnd;
                --endMods;
                rules &= ~unsigned(LeadOut);
                const int startAtEnd = (hitOldStart && oldEnd >= oldStart) ? oldStart : curStartBefore;
                if (oldEnd > startAtEnd && oldEnd > -1)
                    endResult = oldEnd;
            } else if (!hitOldStart || curStartBefore == curStart) {
                pickEndInSortedRange(elo, ehi, curStart, curEnd, endResult);
            } else {
                const auto split = std::lower_bound(elo, ehi, oldStart);
                pickEndInSortedRange(elo, split, curStartBefore, curEnd, endResult);
                pickEndInSortedRange(split, ehi, curStart, curEnd, endResult);
            }
        }
    }
}

std::optional<double> microDvdFps(const core::Document &d)
{
    if (d.format() != core::SubtitleFormat::MicroDvd)
        return std::nullopt;
    if (!d.frameRate())
        return 0.0;
    const auto &fps = d.frameRate()->framesPerSecond();
    return static_cast<double>(fps.numerator()) / static_cast<double>(fps.denominator());
}

struct Shifted {
    core::LineId id;
    int start, end;
    std::u8string text;
    bool textChanged = false;
    std::size_t textLength = 0; // UTF-16 units
    bool marked = false;
    std::size_t row = 0;
    int startBefore = 0, endBefore = 0;
    unsigned rules = 0;
};

std::pair<int, int> frameOffsets(const LegacyTimebase &timebase, int start, int end)
{
    return {timebase.msAt(timebase.frameAt(start)) - start, timebase.msAt(timebase.frameAt(end)) - end};
}

void centerShifted(Shifted &l, const LegacyTimebase &timebase, int whichTimes, bool tagTimes)
{
    const int start = whichTimes != 2 ? centeredTime(timebase, l.start) : l.start;
    const int end = whichTimes != 1 ? centeredTime(timebase, l.end) : l.end;
    if (start == l.start && end == l.end)
        return;
    if (tagTimes) {
        const auto before = frameOffsets(timebase, l.start, l.end);
        const auto after = frameOffsets(timebase, start, end);
        const auto text = legacy::changeTagTimes(l.text, after.first - before.first, after.second - before.second);
        l.textChanged = l.textChanged || text != l.text;
        l.text = text;
    }
    l.start = start;
    l.end = end;
    l.marked = true;
}

}

std::expected<ShiftPlan, ShiftFailure> planShift(const EditSession &session, const ShiftTimesSettings &s,
                                                 const ShiftContext &context, const LineVisible &visible)
{
    using Fail = ShiftFailure;
    const auto &doc = session.document();
    const LegacyTimebase empty;
    const LegacyTimebase &timebase = context.timebase ? *context.timebase : empty;
    const bool exact = timebase.exact();
    if (s.byFrames && !exact)
        return std::unexpected(Fail{ShiftProblem::NoExactTimebase});
    const auto fps = microDvdFps(doc);
    if (fps && *fps <= 0)
        return std::unexpected(Fail{CommandRefusal::Invalid});
    int pp = s.postprocessor;
    if (pp) {
        if (doc.format() == core::SubtitleFormat::TMPlayer || pp < 16)
            pp = 0;
        else if ((pp & 8) && !exact)
            pp ^= 8;
    }
    int time = s.byFrames ? 0 : s.timeMs;
    int frame = s.byFrames ? s.frames : 0;
    const int whichLines = std::max(0, s.whichLines);
    int whichTimes = std::max(0, s.whichTimes);
    if (s.styles.empty() && whichLines == 5)
        return std::unexpected(Fail{ShiftProblem::NoStylesChosen});
    const std::u8string styles = whichLines == 5 ? u8"," + s.styles + u8"," : std::u8string{};
    const auto styleSet = whichLines == 5 ? splitStyles(s.styles) : absl::flat_hash_set<std::u8string_view>{};
    if (!s.forward) {
        time = -time;
        frame = -frame;
    }
    if (doc.format() == core::SubtitleFormat::TMPlayer)
        whichTimes = 1;
    const auto lines = doc.lines();
    std::optional<std::size_t> firstSelection;
    if (whichLines != 0) {
        for (std::size_t i = 0; i < lines.size() && !firstSelection; ++i)
            if (session.selection().selected.contains(lines[i]->id))
                firstSelection = i;
        if (!firstSelection)
            return std::unexpected(Fail{ShiftProblem::NoLinesSelected});
    }
    const core::LineRecord *marked = session.selection().active ? doc.line(*session.selection().active) : nullptr;
    if (!marked && !lines.empty())
        marked = lines.front();
    const int difftime = marked ? (s.fromStartTime ? msOf(marked->start.value) : msOf(marked->end.value)) : 0;
    if (s.moveToVideoTime && context.videoFrame) {
        if (s.byFrames) {
            frame += *context.videoFrame - timebase.frameAt(difftime);
        } else if (const auto at = s.fromStartTime ? context.videoFrameStartMs : context.videoFrameEndMs) {
            int added = *at - difftime;
            if (added < 0)
                added -= 10;
            time += zeroIt(added);
        }
    } else if (s.moveToAudioTime && context.audioMarkMs) {
        if (s.byFrames) {
            frame += timebase.frameAt(*context.audioMarkMs - difftime);
        } else {
            int added = *context.audioMarkMs - difftime;
            if (added < 0)
                added -= 10;
            time += zeroIt(added);
        }
    }
    const int firsttime = firstSelection ? msOf(lines[*firstSelection]->start.value) : 0;
    int correctEndTimes = s.correctEndTimes;
    if (pp) {
        time = 0;
        frame = 0;
        whichTimes = 0;
        correctEndTimes = 0;
    }
    const int amount = s.byFrames ? frame : time;
    if (pp > 16 && !exact)
        return std::unexpected(Fail{ShiftProblem::NoExactTimebase});
    auto startEndDelay = [&](int start, int end) {
        if (timebase.empty())
            return std::pair{0, 0};
        return frameOffsets(timebase, start, end);
    };
    std::vector<Shifted> shifted;
    if (whichLines == 0 && !visible)
        shifted.reserve(lines.size());
    auto styleChosen = [&](const std::u8string &style) {
        if (style.find(u8',') == std::u8string::npos)
            return styleSet.contains(style);
        return styles.find(u8"," + style + u8",") != std::u8string::npos;
    };
    for (std::size_t i = 0; i < lines.size(); ++i) {
        const auto *line = lines[i];
        if (visible && !visible(line->id))
            continue;
        const bool chosen = whichLines == 0 || (whichLines == 1 && session.selection().selected.contains(line->id)) ||
                            (whichLines == 3 && firsttime <= msOf(line->start.value)) ||
                            (whichLines == 2 && firstSelection && i >= *firstSelection) ||
                            (whichLines == 4 && firsttime >= msOf(line->start.value)) ||
                            (whichLines == 5 && styleChosen(line->style));
        if (!chosen)
            continue;
        Shifted l{line->id, msOf(line->start.value), msOf(line->end.value),
                  s.tagTimes ? (line->translation.empty() ? line->text : line->translation) : std::u8string{}};
        if (correctEndTimes > 1)
            l.textLength = utf16Length(line->text);
        l.row = i;
        l.startBefore = l.start;
        l.endBefore = l.end;
        std::pair<int, int> before{0, 0};
        int duration = 0;
        if (s.tagTimes)
            before = startEndDelay(l.start, l.end);
        if (time != 0) {
            if (whichTimes != 2)
                l.start = std::max(0, l.start + time);
            if (whichTimes != 1)
                l.end = std::max(0, l.end + time);
            l.marked = true;
        } else if (frame != 0) {
            l.marked = true;
            if (whichTimes == 0)
                duration = l.end - l.start;
            if (whichTimes != 2)
                l.start = std::max(0, zeroIt(timebase.startTimeFor(timebase.frameAt(l.start) + frame)));
            if (whichTimes != 1)
                l.end = std::max(0, zeroIt(timebase.startTimeFor(timebase.frameAt(l.end) + frame)));
        }
        if (s.tagTimes) {
            auto after = startEndDelay(l.start, l.end);
            if (s.byFrames)
                after.second += (l.end - l.start) - duration;
            const auto text = legacy::changeTagTimes(l.text, after.first - before.first, after.second - before.second);
            l.textChanged = text != l.text;
            l.text = text;
        }
        shifted.push_back(std::move(l));
    }
    ShiftOutcome outcome;
    if (correctEndTimes > 0) {
        if (!exact) {
            outcome.endCorrectionSkipped = true;
        } else {
            std::vector<Shifted *> order;
            for (auto &l : shifted)
                order.push_back(&l);
            std::stable_sort(order.begin(), order.end(), [](const Shifted *a, const Shifted *b) {
                return a->start != b->start ? a->start < b->start : a->end < b->end;
            });
            for (std::size_t k = 0; k + 1 < order.size(); ++k) {
                Shifted &cur = *order[k];
                const Shifted &next = *order[k + 1];
                const bool endGreater = cur.end > next.start || cur.end == next.end || k == 0;
                if (correctEndTimes > 1) {
                    if (endGreater)
                        continue;
                    int newEnd = s.timePerCharacter * static_cast<int>(cur.textLength);
                    if (newEnd < 1000)
                        newEnd = 1000;
                    cur.end = std::max(0, newEnd + cur.start);
                    cur.marked = true;
                }
                if (cur.end > next.start) {
                    cur.end = next.start;
                    cur.marked = true;
                }
            }
        }
    }
    if (s.centerTimes && !pp) {
        if (!exact)
            outcome.centeringSkipped = true;
        else
            for (auto &l : shifted)
                centerShifted(l, timebase, whichTimes, s.tagTimes);
    }
    if (pp > 16) {
        std::vector<Shifted *> order;
        order.reserve(shifted.size());
        for (auto &l : shifted)
            order.push_back(&l);
        std::stable_sort(order.begin(), order.end(), [](const Shifted *a, const Shifted *b) {
            return a->start != b->start ? a->start < b->start : a->end < b->end;
        });
        std::vector<int> keyStarts;
        keyStarts.reserve(context.keyframes.size());
        for (const int kf : context.keyframes)
            keyStarts.push_back(zeroIt(timebase.startTimeFor(kf)));
        const bool sortedKeys =
            std::is_sorted(keyStarts.begin(), keyStarts.end()) && (keyStarts.empty() || keyStarts.front() >= 0);
        int newstarttime = -1;
        bool isPreviousEndGreater = false, isEndGreater = false, previousIsKeyFrame = true, isPreviousEndEdited = false;
        for (std::size_t k = 0; k < order.size(); ++k) {
            Shifted &cur = *order[k];
            // MUST KILL: `it` is the next Line for the first, the previous Line after
            Shifted *it = k + 1 < order.size() ? order[k + 1] : &cur;
            if (k + 1 < order.size())
                isEndGreater = cur.end > it->start || cur.end == it->end || k == 0;
            bool foundStartKeyframe = false, foundEndKeyframe = false;
            const int oldStart = cur.start, oldEnd = cur.end;
            int startMods = 0, endMods = 0, previousEnd = 0;
            if (k != 0) {
                it = order[k - 1];
                previousEnd = it->end;
            }
            if (pp & 1) {
                cur.start = std::max(0, cur.start - s.leadIn);
                ++startMods;
                cur.rules |= LeadIn;
            }
            if (pp & 2) {
                cur.end = std::max(0, cur.end + s.leadOut);
                ++endMods;
                cur.rules |= LeadOut;
            }
            if (pp & 8) {
                int startResult = INT_MAX, endResult = -1;
                if (sortedKeys) {
                    snapSortedKeyframes(keyStarts, oldStart, oldEnd, s, cur.start, cur.end, startMods, endMods,
                                        cur.rules, startResult, endResult);
                } else {
                    int startRange = cur.start - s.keyframeBeforeStart, startRange1 = oldStart + s.keyframeAfterStart;
                    int endRange = oldEnd - s.keyframeBeforeEnd, endRange1 = cur.end + s.keyframeAfterEnd;
                    for (const int key : keyStarts) {
                        if (key >= startRange && key <= startRange1) {
                            if (oldStart == key) {
                                startRange = startRange1 = -1;
                                startResult = INT_MAX;
                                cur.start = oldStart;
                                --startMods;
                                cur.rules &= ~unsigned(LeadIn);
                            }
                            if (startResult > key &&
                                (startResult == INT_MAX ||
                                 std::abs(startResult - cur.start) > std::abs(key - cur.start)))
                                startResult = key;
                        }
                        if (key >= endRange && key <= endRange1) {
                            if (oldEnd == key) {
                                endRange = endRange1 = -1;
                                endResult = -1;
                                cur.end = oldEnd;
                                --endMods;
                                cur.rules &= ~unsigned(LeadOut);
                            }
                            if (endResult < key && key > cur.start &&
                                (endResult == -1 || std::abs(endResult - cur.end) > std::abs(key - cur.end)))
                                endResult = key;
                        }
                    }
                }
                if (startResult != INT_MAX) {
                    const int checkEnd = endResult != -1 ? endResult : cur.end;
                    if (cur.start != startResult && checkEnd - startResult > 600) {
                        cur.start = startResult;
                        ++startMods;
                        cur.rules = (cur.rules & ~unsigned(LeadIn)) | SnappedStart;
                    }
                    foundStartKeyframe = true;
                }
                if (endResult != -1) {
                    if (cur.end != endResult && endResult - cur.start > 600) {
                        cur.end = endResult;
                        ++endMods;
                        cur.rules = (cur.rules & ~unsigned(LeadOut)) | SnappedEnd;
                    }
                    foundEndKeyframe = true;
                }
                if (cur.start < previousEnd && !isPreviousEndGreater && previousEnd < oldEnd && isPreviousEndEdited) {
                    it->end = cur.start;
                    it->rules |= SnappedEnd;
                }
            }
            if (pp & 4) {
                const int cdiff = s.thresholdEnd + s.thresholdStart;
                const int tdiff = cur.start - it->end;
                newstarttime = -1;
                const bool gap = tdiff <= cdiff && tdiff > 0;
                const bool overlap = tdiff < 0 && -tdiff <= s.maxOverlap;
                const unsigned rule = gap ? GapClosed : OverlapClosed;
                if ((gap || overlap) && !previousIsKeyFrame) {
                    const int coeff =
                        cdiff > 0 ? static_cast<int>((static_cast<float>(tdiff) / static_cast<float>(cdiff)) *
                                                     static_cast<float>(s.thresholdEnd))
                                  : tdiff / 2;
                    it->end = std::max(0, it->end + zeroIt(coeff));
                    newstarttime = it->end;
                    it->marked = true;
                    it->rules |= rule;
                }
                if (!foundStartKeyframe && newstarttime != -1) {
                    cur.start = std::max(0, newstarttime);
                    newstarttime = -1;
                    ++startMods;
                    cur.rules |= rule;
                }
            }
            if (startMods > 0 || endMods > 0)
                cur.marked = true;
            previousIsKeyFrame = foundEndKeyframe;
            isPreviousEndGreater = isEndGreater;
            isPreviousEndEdited = endMods > 0;
        }
    }
    ShiftPlan plan;
    plan.amount = amount;
    plan.outcome = outcome;
    plan.lines.reserve(shifted.size());
    for (auto &l : shifted)
        plan.lines.push_back(ShiftedLine{l.id, l.row, l.startBefore, l.endBefore, l.start, l.end, std::move(l.text),
                                         l.textChanged, l.marked, l.rules});
    return plan;
}

std::expected<ShiftOutcome, ShiftFailure> shiftTimes(EditSession &session, const ShiftTimesSettings &s,
                                                     const ShiftContext &context, const LineVisible &visible,
                                                     const std::string &stepName)
{
    const auto plan = planShift(session, s, context, visible);
    if (!plan)
        return std::unexpected(plan.error());
    const auto fps = microDvdFps(session.document());
    const auto &shifted = plan->lines;
    std::set<core::LineId> touched;
    for (const auto &l : shifted)
        touched.insert(l.id);
    const auto ran = session.run(Command{stepName, session.revision(), touched, [&](core::Document &d) {
        for (const auto &l : shifted)
            if (!d.editLine(l.id, [&](core::LineRecord &r) {
                    auto set = [&](core::TimeField &field, std::optional<std::int64_t> &frameField, int ms) {
                        field.value = core::DocumentTime(std::int64_t{ms} * kUsPerMs);
                        if (fps)
                            frameField = static_cast<std::int64_t>(
                                std::ceil(static_cast<float>(ms) * (static_cast<float>(*fps) / 1000.f)));
                    };
                    set(r.start, r.startFrame, l.start);
                    set(r.end, r.endFrame, l.end);
                    if (l.textChanged)
                        (r.translation.empty() ? r.text : r.translation) = l.text;
                }, l.marked ? core::ChangeMark::Changed : core::ChangeMark::Kept))
                return false;
        return true;
    }});
    if (!ran)
        return std::unexpected(ShiftFailure{ran.error()});
    return plan->outcome;
}

std::string shiftProfileText(const std::string &name, const ShiftTimesSettings &s)
{
    auto flag = [](bool b) { return b ? std::string("1") : std::string("0"); };
    // Profiles on disk carry the audio flag under a second "MoveToVideoTime" label.
    return name + ": Time: " + std::to_string(s.timeMs) + " Forward: " + flag(s.forward) + " Frames: " + flag(s.byFrames) +
           " MoveTagTimes: " + flag(s.tagTimes) + " MoveToStartTimes: " + flag(s.fromStartTime) +
           " MoveToVideoTime: " + flag(s.moveToVideoTime) + " MoveToVideoTime: " + flag(s.moveToAudioTime) +
           " WhichLines: " + std::to_string(s.whichLines) + " StylesText: " + std::string(s.styles.begin(), s.styles.end()) +
           " WhichTimes: " + std::to_string(s.whichTimes) + " EndTimeCorrection: " + std::to_string(s.correctEndTimes);
}

std::string shiftProfileName(const std::string &text)
{
    return text.substr(0, text.find(':'));
}

ShiftTimesSettings applyShiftProfile(const std::string &text, ShiftTimesSettings s)
{
    const auto colon = text.find(':');
    std::string rest = colon == std::string::npos ? std::string() : text.substr(colon + 1);
    if (!rest.empty())
        rest.erase(0, 1);
    std::vector<std::string> tokens;
    for (std::size_t p = 0;;) {
        const auto space = rest.find(' ', p);
        tokens.push_back(rest.substr(p, space == std::string::npos ? std::string::npos : space - p));
        if (space == std::string::npos)
            break;
        p = space + 1;
    }
    std::size_t k = 1;
    auto next = [&]() -> std::optional<std::string> {
        if (k >= tokens.size())
            return std::nullopt;
        std::string v = tokens[k];
        k += 2;
        return v;
    };
    if (auto v = next())
        s.timeMs = std::atoi(v->c_str());
    if (auto v = next())
        s.forward = *v == "1";
    if (auto v = next())
        s.byFrames = *v == "1";
    if (auto v = next())
        s.tagTimes = *v == "1";
    if (auto v = next())
        s.fromStartTime = *v == "1";
    if (auto v = next())
        s.moveToVideoTime = *v == "1";
    if (auto v = next())
        s.moveToAudioTime = *v == "1";
    if (auto v = next())
        s.whichLines = std::atoi(v->c_str());
    if (auto v = next())
        s.styles = std::u8string(v->begin(), v->end());
    if (auto v = next())
        s.whichTimes = std::atoi(v->c_str());
    if (auto v = next())
        s.correctEndTimes = std::atoi(v->c_str());
    return s;
}

}
