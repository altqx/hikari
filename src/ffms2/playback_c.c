#include "playback_c.h"

#include "media_c.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/pixdesc.h>

struct hk_playback {
    AVFormatContext *format;
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame;
    enum AVPixelFormat hardware;
    int32_t stream;
    int draining;
};

static void explain(char *error, size_t error_len, const char *what, int code)
{
    char reason[AV_ERROR_MAX_STRING_SIZE] = "";
    if (code < 0)
        av_strerror(code, reason, sizeof reason);
    snprintf(error, error_len, code < 0 ? "%s: %s" : "%s", what, reason);
}

static char *copy_string(const uint8_t *bytes, size_t len)
{
    char *text = malloc(len + 1);
    if (text) {
        memcpy(text, bytes, len);
        text[len] = '\0';
    }
    return text;
}

static enum AVHWDeviceType device_type(int32_t device)
{
    switch (device) {
    case HK_PLAYBACK_NVDEC: return AV_HWDEVICE_TYPE_CUDA;
    case HK_PLAYBACK_VAAPI: return AV_HWDEVICE_TYPE_VAAPI;
    case HK_PLAYBACK_D3D11VA: return AV_HWDEVICE_TYPE_D3D11VA;
    default: return AV_HWDEVICE_TYPE_NONE;
    }
}

/* Only codecs whose standard defines every output bit: any decoder then shows the same picture as FFMS2. */
static int output_is_defined(enum AVCodecID id)
{
    return id == AV_CODEC_ID_H264 || id == AV_CODEC_ID_HEVC || id == AV_CODEC_ID_VP9 || id == AV_CODEC_ID_AV1;
}

static const AVCodec *find_hardware_decoder(enum AVCodecID id, enum AVHWDeviceType type, enum AVPixelFormat *pixels)
{
    void *position = NULL;
    const AVCodec *codec;
    while ((codec = av_codec_iterate(&position))) {
        if (codec->id != id || !av_codec_is_decoder(codec))
            continue;
        const AVCodecHWConfig *config;
        for (int i = 0; (config = avcodec_get_hw_config(codec, i)); ++i) {
            if (config->device_type == type && (config->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX)) {
                *pixels = config->pix_fmt;
                return codec;
            }
        }
    }
    return NULL;
}

static enum AVPixelFormat choose_hardware(AVCodecContext *codec, const enum AVPixelFormat *offered)
{
    const hk_playback *playback = codec->opaque;
    for (; *offered != AV_PIX_FMT_NONE; ++offered)
        if (*offered == playback->hardware)
            return *offered;
    return AV_PIX_FMT_NONE;
}

static int open_file(hk_playback *playback, const char *path, char *error, size_t error_len)
{
    int code = avformat_open_input(&playback->format, path, NULL, NULL);
    if (code >= 0)
        code = avformat_find_stream_info(playback->format, NULL);
    if (code < 0) {
        explain(error, error_len, "the file could not be opened", code);
        return code;
    }
    if (playback->stream < 0 || playback->stream >= (int32_t)playback->format->nb_streams) {
        explain(error, error_len, "the file has no such track", 0);
        return -1;
    }
    for (unsigned i = 0; i < playback->format->nb_streams; ++i)
        playback->format->streams[i]->discard = (int32_t)i == playback->stream ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
    return 0;
}

static int open_codec(hk_playback *playback, int32_t device, const char *node, char *error, size_t error_len)
{
    const AVCodecParameters *parameters = playback->format->streams[playback->stream]->codecpar;
    const enum AVHWDeviceType type = device_type(device);
    if (!output_is_defined(parameters->codec_id)) {
        explain(error, error_len, "its codec does not define the exact picture", 0);
        return -1;
    }
    const AVCodec *decoder = type == AV_HWDEVICE_TYPE_NONE
        ? avcodec_find_decoder(parameters->codec_id)
        : find_hardware_decoder(parameters->codec_id, type, &playback->hardware);
    if (!decoder) {
        explain(error, error_len, "this build has no such decoder", 0);
        return -1;
    }
    playback->codec = avcodec_alloc_context3(decoder);
    if (!playback->codec)
        return AVERROR(ENOMEM);
    int code = avcodec_parameters_to_context(playback->codec, parameters);
    playback->codec->pkt_timebase = playback->format->streams[playback->stream]->time_base;
    playback->codec->opaque = playback;
    if (code >= 0 && type != AV_HWDEVICE_TYPE_NONE) {
        code = av_hwdevice_ctx_create(&playback->codec->hw_device_ctx, type, node, NULL, 0);
        if (code < 0) {
            explain(error, error_len, "the graphics card's decoder could not be opened", code);
            return code;
        }
        playback->codec->get_format = choose_hardware;
        playback->codec->thread_count = 1;
    }
    if (code >= 0)
        code = avcodec_open2(playback->codec, decoder, NULL);
    if (code < 0)
        explain(error, error_len, "the decoder could not be opened", code);
    return code;
}

hk_playback *hk_playback_open(const uint8_t *path, size_t path_len, int32_t stream, int32_t device,
                              const uint8_t *node, size_t node_len, char *error, size_t error_len)
{
    hk_playback *playback = calloc(1, sizeof *playback);
    char *file = copy_string(path, path_len);
    char *node_name = node_len ? copy_string(node, node_len) : NULL;
    int ready = 0;
    if (playback && file && (node_name || !node_len)) {
        playback->hardware = AV_PIX_FMT_NONE;
        playback->stream = stream;
        playback->packet = av_packet_alloc();
        playback->frame = av_frame_alloc();
        ready = playback->packet && playback->frame && open_file(playback, file, error, error_len) >= 0 &&
            open_codec(playback, device, node_name, error, error_len) >= 0;
    }
    free(file);
    free(node_name);
    if (!ready) {
        hk_playback_close(playback);
        return NULL;
    }
    return playback;
}

void hk_playback_close(hk_playback *playback)
{
    if (!playback)
        return;
    av_frame_free(&playback->frame);
    av_packet_free(&playback->packet);
    avcodec_free_context(&playback->codec);
    avformat_close_input(&playback->format);
    free(playback);
}

int32_t hk_playback_seek(hk_playback *playback, int64_t pts, char *error, size_t error_len)
{
    const int code = av_seek_frame(playback->format, playback->stream, pts, AVSEEK_FLAG_BACKWARD);
    if (code < 0) {
        explain(error, error_len, "the file could not be searched", code);
        return -1;
    }
    avcodec_flush_buffers(playback->codec);
    playback->draining = 0;
    return 0;
}

static int feed(hk_playback *playback)
{
    int code;
    do {
        av_packet_unref(playback->packet);
        code = av_read_frame(playback->format, playback->packet);
    } while (code >= 0 && playback->packet->stream_index != playback->stream);
    if (code == AVERROR_EOF) {
        playback->draining = 1;
        return avcodec_send_packet(playback->codec, NULL);
    }
    if (code < 0)
        return code;
    code = playback->packet->flags & AV_PKT_FLAG_CORRUPT ? AVERROR_INVALIDDATA
                                                         : avcodec_send_packet(playback->codec, playback->packet);
    av_packet_unref(playback->packet);
    return code;
}

static int32_t picture_kind(enum AVPixelFormat format)
{
    switch (format) {
    case AV_PIX_FMT_NV12: return HK_MEDIA_PIX_NV12;
    case AV_PIX_FMT_P010LE: return HK_MEDIA_PIX_P010;
    case AV_PIX_FMT_YUV420P: return HK_MEDIA_PIX_YUV420P8;
    case AV_PIX_FMT_YUV420P10LE: return HK_MEDIA_PIX_YUV420P10;
    default: return HK_MEDIA_PIX_OTHER;
    }
}

static enum AVPixelFormat memory_format(const AVFrame *frame)
{
    if (!frame->hw_frames_ctx)
        return frame->format;
    return ((const AVHWFramesContext *)frame->hw_frames_ctx->data)->sw_format;
}

int32_t hk_playback_next(hk_playback *playback, hk_playback_frame *out, char *error, size_t error_len)
{
    AVFrame *frame = playback->frame;
    int code;
    while ((code = avcodec_receive_frame(playback->codec, frame)) == AVERROR(EAGAIN) && !playback->draining) {
        code = feed(playback);
        if (code < 0) {
            explain(error, error_len, "a picture could not be decoded", code);
            return -1;
        }
    }
    if (code == AVERROR_EOF)
        return 0;
    if (code < 0) {
        explain(error, error_len, "a picture could not be decoded", code);
        return -1;
    }
    if (playback->hardware != AV_PIX_FMT_NONE && frame->format != playback->hardware) {
        explain(error, error_len, "the graphics card can't decode this file", 0);
        return -1;
    }
    if (frame->decode_error_flags || (frame->flags & AV_FRAME_FLAG_CORRUPT)) {
        explain(error, error_len, "the file is damaged", 0);
        return -1;
    }
    if (frame->crop_left || frame->crop_top) {
        explain(error, error_len, "its pictures are cropped on the left or top", 0);
        return -1;
    }
    *out = (hk_playback_frame){
        .pts = frame->pts != AV_NOPTS_VALUE ? frame->pts : frame->pkt_dts,
        .width = frame->width,
        .height = frame->height,
        .format_kind = picture_kind(memory_format(frame)),
    };
    return 1;
}

static void keep(void *opaque, uint8_t *data)
{
    (void)opaque;
    (void)data;
}

int32_t hk_playback_copy(hk_playback *playback, const hk_playback_plane *planes, char *error, size_t error_len)
{
    const AVFrame *picture = playback->frame;
    const enum AVPixelFormat format = memory_format(picture);
    const AVPixFmtDescriptor *layout = av_pix_fmt_desc_get(format);
    const int count = av_pix_fmt_count_planes(format);
    if (!layout || count < 1 || count > 3) {
        explain(error, error_len, "the picture has an unknown layout", 0);
        return -1;
    }
    AVFrame *copy = av_frame_alloc();
    if (!copy)
        return -1;
    copy->format = format;
    copy->width = picture->width;
    copy->height = picture->height;
    int code = 0;
    for (int i = 0; i < count && code >= 0; ++i) {
        const int rows = i ? AV_CEIL_RSHIFT(picture->height, layout->log2_chroma_h) : picture->height;
        const int row = av_image_get_linesize(format, picture->width, i);
        /* CUDA copies whole strides, everything else only the pixels of the last row. */
        const size_t last_row = picture->format == AV_PIX_FMT_CUDA ? (size_t)planes[i].stride : (size_t)row;
        if (row <= 0 || rows < 1 || planes[i].stride < row || planes[i].stride > INT32_MAX ||
            planes[i].len < last_row || (planes[i].len - last_row) / (size_t)planes[i].stride < (size_t)rows - 1) {
            code = AVERROR(EINVAL);
            break;
        }
        copy->data[i] = planes[i].data;
        copy->linesize[i] = (int)planes[i].stride;
        copy->buf[i] = av_buffer_create(planes[i].data, planes[i].len, keep, NULL, 0);
        if (!copy->buf[i])
            code = AVERROR(ENOMEM);
    }
    if (code >= 0)
        code = picture->hw_frames_ctx ? av_hwframe_transfer_data(copy, picture, 0) : av_frame_copy(copy, picture);
    av_frame_free(&copy);
    if (code < 0) {
        explain(error, error_len, "a picture could not be read back", code);
        return -1;
    }
    return 0;
}
