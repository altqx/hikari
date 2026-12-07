// Each frame shows its index as a 4x4 barcode of large blocks, which survives MPEG-4 quantization.

extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/imgutils.h>
#include <libavutil/log.h>
#include <libavutil/dict.h>
#include <libavutil/mem.h>
#include <libavutil/opt.h>
}

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>

#include "mkv_fixture.h"

namespace {

int kWidth = 320, kHeight = 240;
constexpr int kBlocks = 4;

void drawIndex(AVFrame *f, int index)
{
    if (f->format == AV_PIX_FMT_YUV420P10LE) {
        for (int y = 0; y < kHeight; ++y)
            for (int x = 0; x < kWidth; ++x) {
                const int bit = (y * kBlocks / kHeight) * kBlocks + (x * kBlocks / kWidth);
                reinterpret_cast<std::uint16_t *>(f->data[0] + y * f->linesize[0])[x] =
                    static_cast<std::uint16_t>((index >> bit) & 1 ? 940 : 64);
            }
        for (int p = 1; p < 3; ++p)
            for (int y = 0; y < kHeight / 2; ++y)
                for (int x = 0; x < kWidth / 2; ++x)
                    reinterpret_cast<std::uint16_t *>(f->data[p] + y * f->linesize[p])[x] = 512;
        return;
    }
    for (int y = 0; y < kHeight; ++y)
        for (int x = 0; x < kWidth; ++x) {
            const int bit = (y * kBlocks / kHeight) * kBlocks + (x * kBlocks / kWidth);
            f->data[0][y * f->linesize[0] + x] = static_cast<std::uint8_t>((index >> bit) & 1 ? 235 : 16);
        }
    for (int p = 1; p < 3; ++p)
        for (int y = 0; y < kHeight / 2; ++y)
            std::memset(f->data[p] + y * f->linesize[p], 128, kWidth / 2);
}

// Y'CbCr per quadrant (TL, TR, BL, BR), in 8-bit code values of the tagged range.
constexpr int kColorPatches[4][3] = {{180, 60, 200}, {81, 90, 240}, {145, 54, 34}, {41, 240, 110}};

void drawColor(AVFrame *f)
{
    for (int y = 0; y < kHeight; ++y)
        for (int x = 0; x < kWidth; ++x)
            f->data[0][y * f->linesize[0] + x] = std::uint8_t(kColorPatches[(y >= kHeight / 2) * 2 + (x >= kWidth / 2)][0]);
    for (int p = 1; p < 3; ++p)
        for (int y = 0; y < kHeight / 2; ++y)
            for (int x = 0; x < kWidth / 2; ++x)
                f->data[p][y * f->linesize[p] + x] =
                    std::uint8_t(kColorPatches[(y >= kHeight / 4) * 2 + (x >= kWidth / 4)][p]);
}

// A white box on black on frames kKeyFirst to kKeyLast only.
constexpr int kKeyFirst = 10, kKeyLast = 21;

void drawKeyPoint(AVFrame *f, int index)
{
    const bool shown = index >= kKeyFirst && index <= kKeyLast;
    for (int y = 0; y < kHeight; ++y)
        for (int x = 0; x < kWidth; ++x)
            f->data[0][y * f->linesize[0] + x] =
                shown && x >= 96 && x < 224 && y >= 64 && y < 176 ? std::uint8_t{235} : std::uint8_t{16};
    for (int p = 1; p < 3; ++p)
        for (int y = 0; y < kHeight / 2; ++y)
            std::memset(f->data[p] + y * f->linesize[p], 128, kWidth / 2);
}

// A grey box over black that fades in over frames 4 to 9, is fully shown on 9 to 29 and fades
// out over 30 to 35.
constexpr int kFadeInFrom = 4, kFadeInTo = 9, kFadeOutFrom = 30, kFadeOutTo = 35;

void drawSweep(AVFrame *f, int index)
{
    for (int y = 0; y < kHeight; ++y)
        for (int x = 0; x < kWidth; ++x)
            f->data[0][y * f->linesize[0] + x] = static_cast<std::uint8_t>(((x + 5 * index) ^ (y + 3 * index)) & 0xff);
    for (int p = 1; p < 3; ++p)
        for (int y = 0; y < kHeight / 2; ++y)
            for (int x = 0; x < kWidth / 2; ++x)
                f->data[p][y * f->linesize[p] + x] = static_cast<std::uint8_t>((x * p + y + index) & 0xff);
}

void drawFade(AVFrame *f, int index)
{
    double shown = 1;
    if (index < kFadeInTo)
        shown = std::max(0.0, static_cast<double>(index - kFadeInFrom + 1) / (kFadeInTo - kFadeInFrom + 1));
    else if (index >= kFadeOutFrom)
        shown = std::max(0.0, 1.0 - static_cast<double>(index - kFadeOutFrom + 1) / (kFadeOutTo - kFadeOutFrom + 1));
    const auto box = static_cast<std::uint8_t>(16 + std::lround(shown * 180));
    for (int y = 0; y < kHeight; ++y)
        for (int x = 0; x < kWidth; ++x)
            f->data[0][y * f->linesize[0] + x] = x >= 96 && x < 224 && y >= 64 && y < 176 ? box : std::uint8_t{16};
    for (int p = 1; p < 3; ++p)
        for (int y = 0; y < kHeight / 2; ++y)
            std::memset(f->data[p] + y * f->linesize[p], 128, kWidth / 2);
}

std::int16_t audioOnlySample(std::int64_t i)
{
    return static_cast<std::int16_t>(((i * 37) % 65536) - 32768);
}

int fail(const char *what)
{
    std::fprintf(stderr, "media_fixture: %s\n", what);
    return 1;
}

int writeAudioOnly(const std::string &out)
{
    AVFormatContext *fmt = nullptr;
    if (avformat_alloc_output_context2(&fmt, nullptr, "matroska", out.c_str()) < 0)
        return fail("output context");
    const AVCodec *acodec = avcodec_find_encoder(AV_CODEC_ID_PCM_S16LE);
    AVCodecContext *aenc = avcodec_alloc_context3(acodec);
    aenc->sample_rate = 48000;
    aenc->sample_fmt = AV_SAMPLE_FMT_S16;
    av_channel_layout_default(&aenc->ch_layout, 2);
    aenc->time_base = AVRational{1, 48000};
    if (avcodec_open2(aenc, acodec, nullptr) < 0)
        return fail("audio encoder");
    AVStream *as = avformat_new_stream(fmt, nullptr);
    avcodec_parameters_from_context(as->codecpar, aenc);
    as->time_base = aenc->time_base;
    if (avio_open(&fmt->pb, out.c_str(), AVIO_FLAG_WRITE) < 0 || avformat_write_header(fmt, nullptr) < 0)
        return fail("open output");
    AVPacket *pkt = av_packet_alloc();
    AVFrame *a = av_frame_alloc();
    a->format = aenc->sample_fmt;
    av_channel_layout_copy(&a->ch_layout, &aenc->ch_layout);
    a->sample_rate = 48000;
    a->nb_samples = 1024;
    av_frame_get_buffer(a, 0);
    auto drain = [&](AVFrame *f) {
        if (avcodec_send_frame(aenc, f) < 0)
            return false;
        while (avcodec_receive_packet(aenc, pkt) == 0) {
            av_packet_rescale_ts(pkt, aenc->time_base, as->time_base);
            pkt->stream_index = as->index;
            av_interleaved_write_frame(fmt, pkt);
        }
        return true;
    };
    for (std::int64_t s = 0; s < 96000; s += 1024) {
        av_frame_make_writable(a);
        auto *samples = reinterpret_cast<std::int16_t *>(a->data[0]);
        for (int k = 0; k < 1024; ++k) {
            const std::int16_t v = audioOnlySample(s + k);
            samples[2 * k] = v;
            samples[2 * k + 1] = static_cast<std::int16_t>(v / 2);
        }
        a->pts = s;
        if (!drain(a))
            return fail("encode audio");
    }
    drain(nullptr);
    av_write_trailer(fmt);
    avio_closep(&fmt->pb);
    av_frame_free(&a);
    av_packet_free(&pkt);
    avcodec_free_context(&aenc);
    avformat_free_context(fmt);
    return 0;
}

int writeTimedSubtitles(const std::string &out, const std::string &kind)
{
    const char *container = nullptr;
    AVCodecID codec = AV_CODEC_ID_MOV_TEXT;
    AVRational timeBase{1, 90000};
    const std::vector<mkvfixture::TimedPacket> *packets = nullptr;
    AVDictionary *options = nullptr;
    if (kind == "subs-mp4") {
        container = "mp4";
        timeBase = AVRational{1, 600};
        packets = &mkvfixture::kMp4Packets;
    } else if (kind == "subs-mov") {
        container = "mov";
        packets = &mkvfixture::kMovPackets;
    } else {
        container = "mpegts";
        codec = AV_CODEC_ID_DVB_TELETEXT;
        packets = &mkvfixture::kTsPackets;
        av_dict_set(&options, "mpegts_copyts", "1", 0);
    }
    AVFormatContext *fmt = nullptr;
    if (avformat_alloc_output_context2(&fmt, nullptr, container, out.c_str()) < 0)
        return fail("output context");
    AVStream *st = avformat_new_stream(fmt, nullptr);
    st->codecpar->codec_type = AVMEDIA_TYPE_SUBTITLE;
    st->codecpar->codec_id = codec;
    st->time_base = timeBase;
    if (avio_open(&fmt->pb, out.c_str(), AVIO_FLAG_WRITE) < 0 || avformat_write_header(fmt, &options) < 0)
        return fail("open output");
    av_dict_free(&options);
    if (av_cmp_q(st->time_base, timeBase) != 0)
        return fail("the muxer changed the subtitle time base");
    for (const auto &p : *packets) {
        AVPacket *pkt = av_packet_alloc();
        if (av_new_packet(pkt, static_cast<int>(p.data.size())) < 0)
            return fail("packet");
        std::memcpy(pkt->data, p.data.data(), p.data.size());
        pkt->pts = pkt->dts = p.start;
        pkt->duration = p.duration;
        pkt->flags = AV_PKT_FLAG_KEY;
        pkt->stream_index = st->index;
        if (av_interleaved_write_frame(fmt, pkt) < 0)
            return fail("write subtitle");
        av_packet_free(&pkt);
    }
    if (av_write_trailer(fmt) < 0)
        return fail("trailer");
    avio_closep(&fmt->pb);
    avformat_free_context(fmt);
    return 0;
}

}

int main(int argc, char **argv)
{
    if (argc != 3)
        return fail("usage: <out> <cfr|vfr|bframes|longgop|slowseek|long|longaudio|audio|audiodelay|audioonly|tracks|unknown|color601|color709|color709full|colorhd|colorhdr|yuv10|keypoint|fade|subs-mp4|subs-mov|subs-ts>");
    const std::string out = argv[1], kind = argv[2];
    av_log_set_level(AV_LOG_ERROR); // the encoders' clipping notes are noise in the build log
    if (kind == "audioonly")
        return writeAudioOnly(out);
    if (kind == "subs-mp4" || kind == "subs-mov" || kind == "subs-ts")
        return writeTimedSubtitles(out, kind);
    const bool delayed = kind == "audiodelay";
    const bool vfr = kind == "vfr" || kind == "dshow-vfr" || kind.ends_with("-vfr");
    // dshow-*: containers and codecs stock DirectShow plays.
    const char *container = "matroska";
    AVCodecID codecId = AV_CODEC_ID_MPEG4;
    const char *codecTag = nullptr;
    AVPixelFormat pixelFormat = AV_PIX_FMT_YUV420P;
    if (kind == "yuv10") {
        codecId = AV_CODEC_ID_FFV1;
        pixelFormat = AV_PIX_FMT_YUV420P10LE;
    } else if (kind == "dshow-cfr") {
        container = "avi";
        codecTag = "XVID";
    } else if (kind == "dshow-vfr") {
        container = "asf";
        codecId = AV_CODEC_ID_WMV2;
    } else if (kind == "dshow-mpg") {
        container = "mpeg";
        codecId = AV_CODEC_ID_MPEG1VIDEO;
    } else if (kind.starts_with("probe-")) {
        // probe-<avi|asf|mpeg>-<fmp4|m4s2|xvid|mp4s|div3|wmv2|mjpeg|mpeg1>[-vfr]
        const std::string rest = kind.substr(6);
        container = rest.starts_with("avi") ? "avi" : rest.starts_with("asf") ? "asf" : "mpeg";
        const std::string codec = rest.substr(rest.find('-') + 1);
        if (codec.starts_with("div3") || codec.starts_with("mp43"))
            codecId = AV_CODEC_ID_MSMPEG4V3;
        else if (codec.starts_with("wmv2"))
            codecId = AV_CODEC_ID_WMV2;
        else if (codec.starts_with("mjpeg")) {
            codecId = AV_CODEC_ID_MJPEG;
            pixelFormat = AV_PIX_FMT_YUVJ420P;
        } else if (codec.starts_with("mpeg1"))
            codecId = AV_CODEC_ID_MPEG1VIDEO;
        static std::string tag;
        if (codec.starts_with("m4s2"))
            tag = "M4S2";
        else if (codec.starts_with("xvid"))
            tag = "XVID";
        else if (codec.starts_with("mp4s"))
            tag = "MP4S";
        else if (codec.starts_with("mp43"))
            tag = "MP43";
        if (!tag.empty())
            codecTag = tag.c_str();
    }
    const bool tracks = kind == "tracks";
    const bool extract = kind == "mkvextract";
    const bool color = kind.starts_with("color");
    const bool keyPoint = kind == "keypoint";
    const bool fade = kind == "fade";
    const bool untagged = kind == "colorhd";
    const bool slowSeek = kind == "slowseek";
    if (slowSeek) {
        kWidth = 1920;
        kHeight = 1080;
    }
    if (untagged) {
        kWidth = 1280;
        kHeight = 720;
    }
    const bool huge = kind == "8k";
    if (huge) {
        kWidth = 7680;
        kHeight = 4320;
    }
    const bool longVideo = kind == "long";
    const bool longAudio = kind == "longaudio";
    if (longVideo || longAudio) {
        kWidth = 64;
        kHeight = 48;
    }
    const int frames = huge ? 3 : longVideo ? 24000 : longAudio ? 480 : kind == "longgop" ? 300
                     : slowSeek ? 600 : color ? 12 : 48;

    AVFormatContext *fmt = nullptr;
    if (avformat_alloc_output_context2(&fmt, nullptr, container, out.c_str()) < 0)
        return fail("output context");
    const AVCodec *codec = avcodec_find_encoder(codecId);
    if (!codec)
        return fail("no video encoder");
    AVCodecContext *enc = avcodec_alloc_context3(codec);
    enc->width = kWidth;
    enc->height = kHeight;
    enc->pix_fmt = pixelFormat;
    if (codecTag)
        enc->codec_tag = MKTAG(codecTag[0], codecTag[1], codecTag[2], codecTag[3]);
    enc->time_base = vfr ? AVRational{1, 1000} : AVRational{1001, 24000};
    enc->framerate = AVRational{24000, 1001};
    enc->gop_size = kind == "longgop" || slowSeek ? 600 : 12; // 600 is MPEG-4's largest interval
    if (codecId == AV_CODEC_ID_MPEG1VIDEO) // MPEG-1 has no 24000/1001 timebase in a stream
        enc->time_base = AVRational{1001, 24000};
    enc->max_b_frames = kind == "bframes" ? 2 : 0;
    enc->bit_rate = longVideo || longAudio ? 32'000 : 2'000'000;
    if (kind == "sar")
        enc->sample_aspect_ratio = AVRational{32, 27};
    if (untagged) {
        enc->bit_rate = 8'000'000; // flat patches survive quantization
    } else if (kind == "colorhdr") {
        enc->colorspace = AVCOL_SPC_BT2020_NCL;
        enc->color_primaries = AVCOL_PRI_BT2020;
        enc->color_trc = AVCOL_TRC_SMPTE2084;
        enc->color_range = AVCOL_RANGE_MPEG;
    } else if (color || keyPoint || fade) {
        enc->colorspace = kind == "color601" ? AVCOL_SPC_SMPTE170M : AVCOL_SPC_BT709;
        enc->color_primaries = kind == "color601" ? AVCOL_PRI_SMPTE170M : AVCOL_PRI_BT709;
        enc->color_trc = kind == "color601" ? AVCOL_TRC_SMPTE170M : AVCOL_TRC_BT709;
        enc->color_range = kind == "color709full" ? AVCOL_RANGE_JPEG : AVCOL_RANGE_MPEG;
        enc->bit_rate = 8'000'000; // flat patches survive quantization
    }
    if (fmt->oformat->flags & AVFMT_GLOBALHEADER)
        enc->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    if (avcodec_open2(enc, codec, nullptr) < 0)
        return fail("video encoder");
    AVStream *vs = avformat_new_stream(fmt, nullptr);
    avcodec_parameters_from_context(vs->codecpar, enc);
    vs->time_base = enc->time_base;
    if (codecTag)
        vs->codecpar->codec_tag = enc->codec_tag;
    vs->sample_aspect_ratio = enc->sample_aspect_ratio;

    AVCodecContext *aenc = nullptr;
    AVStream *as = nullptr, *as2 = nullptr, *ss = nullptr;
    if (kind == "audio" || longAudio || tracks || delayed) {
        const AVCodec *acodec = avcodec_find_encoder(AV_CODEC_ID_PCM_S16LE);
        aenc = avcodec_alloc_context3(acodec);
        aenc->sample_rate = 48000;
        aenc->sample_fmt = AV_SAMPLE_FMT_S16;
        av_channel_layout_default(&aenc->ch_layout, 2);
        aenc->time_base = AVRational{1, 48000};
        if (avcodec_open2(aenc, acodec, nullptr) < 0)
            return fail("audio encoder");
        as = avformat_new_stream(fmt, nullptr);
        avcodec_parameters_from_context(as->codecpar, aenc);
        as->time_base = aenc->time_base;
    }
    if (tracks) {
        av_dict_set(&as->metadata, "language", "eng", 0);
        av_dict_set(&as->metadata, "title", "Main", 0);
        as2 = avformat_new_stream(fmt, nullptr);
        avcodec_parameters_from_context(as2->codecpar, aenc);
        as2->time_base = aenc->time_base;
        av_dict_set(&as2->metadata, "language", "jpn", 0);
        av_dict_set(&as2->metadata, "title", "Commentary", 0);
        ss = avformat_new_stream(fmt, nullptr);
        ss->codecpar->codec_type = AVMEDIA_TYPE_SUBTITLE;
        ss->codecpar->codec_id = AV_CODEC_ID_SUBRIP;
        ss->time_base = AVRational{1, 1000};
        av_dict_set(&ss->metadata, "language", "eng", 0);
        fmt->chapters = static_cast<AVChapter **>(av_calloc(2, sizeof(AVChapter *)));
        fmt->nb_chapters = 2;
        for (int c = 0; c < 2; ++c) {
            auto *chapter = static_cast<AVChapter *>(av_mallocz(sizeof(AVChapter)));
            chapter->id = c + 1;
            chapter->time_base = AVRational{1, 1000};
            chapter->start = c * 1000;
            chapter->end = (c + 1) * 1000;
            av_dict_set(&chapter->metadata, "title", c == 0 ? "Opening" : "Second", 0);
            fmt->chapters[c] = chapter;
        }
    }
    AVStream *assTrack = nullptr, *srtTrack = nullptr;
    if (extract) {
        assTrack = avformat_new_stream(fmt, nullptr);
        assTrack->codecpar->codec_type = AVMEDIA_TYPE_SUBTITLE;
        assTrack->codecpar->codec_id = AV_CODEC_ID_ASS;
        const std::string &header = mkvfixture::kMkvExtractHeader;
        assTrack->codecpar->extradata = static_cast<std::uint8_t *>(av_mallocz(header.size() + AV_INPUT_BUFFER_PADDING_SIZE));
        std::memcpy(assTrack->codecpar->extradata, header.data(), header.size());
        assTrack->codecpar->extradata_size = int(header.size());
        assTrack->time_base = AVRational{1, 1000};
        av_dict_set(&assTrack->metadata, "language", "eng", 0);
        av_dict_set(&assTrack->metadata, "title", "Signs", 0);
        srtTrack = avformat_new_stream(fmt, nullptr);
        srtTrack->codecpar->codec_type = AVMEDIA_TYPE_SUBTITLE;
        srtTrack->codecpar->codec_id = AV_CODEC_ID_SUBRIP;
        srtTrack->time_base = AVRational{1, 1000};
        av_dict_set(&srtTrack->metadata, "language", "pol", 0);
        av_dict_set(&srtTrack->metadata, "title", "Full", 0);
        for (const auto &font : mkvfixture::mkvExtractFonts()) {
            AVStream *a = avformat_new_stream(fmt, nullptr);
            a->codecpar->codec_type = AVMEDIA_TYPE_ATTACHMENT;
            a->codecpar->codec_id = AV_CODEC_ID_TTF;
            a->codecpar->extradata = static_cast<std::uint8_t *>(av_mallocz(font.data.size() + AV_INPUT_BUFFER_PADDING_SIZE));
            std::memcpy(a->codecpar->extradata, font.data.data(), font.data.size());
            a->codecpar->extradata_size = int(font.data.size());
            av_dict_set(&a->metadata, "filename", font.filename.c_str(), 0);
            av_dict_set(&a->metadata, "mimetype", font.mimetype.c_str(), 0);
        }
    }
    AVDictionary *muxerOptions = nullptr;
    if (kind == "unknown")
        av_dict_set(&muxerOptions, "live", "1", 0); // no Duration element, no cues
    if (avio_open(&fmt->pb, out.c_str(), AVIO_FLAG_WRITE) < 0 || avformat_write_header(fmt, &muxerOptions) < 0)
        return fail("open output");
    av_dict_free(&muxerOptions);

    AVPacket *pkt = av_packet_alloc();
    auto drain = [&](AVCodecContext *c, AVStream *s, AVFrame *f) {
        if (avcodec_send_frame(c, f) < 0)
            return false;
        while (avcodec_receive_packet(c, pkt) == 0) {
            av_packet_rescale_ts(pkt, c->time_base, s->time_base);
            pkt->stream_index = s->index;
            av_interleaved_write_frame(fmt, pkt);
        }
        return true;
    };

    AVFrame *frame = av_frame_alloc();
    frame->format = enc->pix_fmt;
    frame->width = kWidth;
    frame->height = kHeight;
    av_frame_get_buffer(frame, 0);
    std::int64_t pts = 0;
    for (int i = 0; i < frames; ++i) {
        av_frame_make_writable(frame);
        if (color)
            drawColor(frame);
        else if (keyPoint)
            drawKeyPoint(frame, i);
        else if (fade)
            drawFade(frame, i);
        else if (slowSeek)
            drawSweep(frame, i);
        else
            drawIndex(frame, i);
        frame->pts = vfr ? pts : i;
        pts += 30 + 20 * (i % 3);
        if (!drain(enc, vs, frame))
            return fail("encode video");
    }
    drain(enc, vs, nullptr);

    if (aenc) {
        AVFrame *a = av_frame_alloc();
        a->format = aenc->sample_fmt;
        av_channel_layout_copy(&a->ch_layout, &aenc->ch_layout);
        a->sample_rate = 48000;
        a->nb_samples = 1024;
        av_frame_get_buffer(a, 0);
        const std::int64_t samplesTotal = longAudio ? std::int64_t{frames} * 2002 : 96000;
        for (std::int64_t s = 0; s < samplesTotal; s += 1024) {
            av_frame_make_writable(a);
            auto *samples = reinterpret_cast<std::int16_t *>(a->data[0]);
            for (int k = 0; k < 1024; ++k) {
                const auto v = static_cast<std::int16_t>((s + k) % 32768);
                samples[2 * k] = v;
                samples[2 * k + 1] = static_cast<std::int16_t>(-v);
            }
            a->pts = delayed ? s + 24000 : s;
            if (!drain(aenc, as, a))
                return fail("encode audio");
        }
        drain(aenc, as, nullptr);
        if (as2) {
            avcodec_free_context(&aenc);
            const AVCodec *acodec = avcodec_find_encoder(AV_CODEC_ID_PCM_S16LE);
            aenc = avcodec_alloc_context3(acodec);
            aenc->sample_rate = 48000;
            aenc->sample_fmt = AV_SAMPLE_FMT_S16;
            av_channel_layout_default(&aenc->ch_layout, 2);
            aenc->time_base = AVRational{1, 48000};
            avcodec_open2(aenc, acodec, nullptr);
            for (std::int64_t s = 0; s < 96000; s += 1024) {
                av_frame_make_writable(a);
                std::memset(a->data[0], 0, 1024 * 4);
                a->pts = s;
                if (!drain(aenc, as2, a))
                    return fail("encode second audio");
            }
            drain(aenc, as2, nullptr);
        }
        av_frame_free(&a);
        avcodec_free_context(&aenc);
    }
    if (ss) {
        const char cue[] = "Hello";
        AVPacket *sp = av_packet_alloc();
        av_new_packet(sp, sizeof cue - 1);
        std::memcpy(sp->data, cue, sizeof cue - 1);
        sp->pts = sp->dts = 500;
        sp->duration = 1000;
        sp->stream_index = ss->index;
        av_packet_rescale_ts(sp, AVRational{1, 1000}, ss->time_base);
        av_interleaved_write_frame(fmt, sp);
        av_packet_free(&sp);
    }
    if (extract) {
        const auto writeText = [&](AVStream *st, const mkvfixture::Packet &p) {
            AVPacket *sp = av_packet_alloc();
            av_new_packet(sp, int(p.data.size()));
            std::memcpy(sp->data, p.data.data(), p.data.size());
            sp->pts = sp->dts = p.start;
            sp->duration = p.duration;
            sp->stream_index = st->index;
            av_packet_rescale_ts(sp, AVRational{1, 1000}, st->time_base);
            av_interleaved_write_frame(fmt, sp);
            av_packet_free(&sp);
        };
        for (const auto &[track, p] : mkvfixture::mkvExtractPackets())
            writeText(track == 0 ? assTrack : srtTrack, p);
    }
    av_write_trailer(fmt);
    avio_closep(&fmt->pb);
    av_frame_free(&frame);
    av_packet_free(&pkt);
    avcodec_free_context(&enc);
    avformat_free_context(fmt);
    return 0;
}
