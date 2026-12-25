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

/* Bit-exact codecs match FFMS2 everywhere; MPEG-4 Part 2 is verified on NVDEC only. */
static int output_is_defined(enum AVCodecID id)
{
    return id == AV_CODEC_ID_H264 || id == AV_CODEC_ID_HEVC || id == AV_CODEC_ID_VP9 || id == AV_CODEC_ID_AV1;
}

static int codec_allowed(enum AVCodecID id, int32_t device)
{
    return output_is_defined(id) || (id == AV_CODEC_ID_MPEG4 && device == HK_PLAYBACK_NVDEC);
}

typedef struct mpeg4_bits {
    const uint8_t *data;
    size_t len;
    size_t bit_pos;
} mpeg4_bits;

static int mpeg4_read_bits(mpeg4_bits *br, unsigned count, uint32_t *out)
{
    if (count > 32 || count > br->len * 8 - br->bit_pos)
        return 0;
    uint32_t value = 0;
    for (unsigned i = 0; i < count; ++i) {
        const size_t pos = br->bit_pos++;
        value = (value << 1) | ((br->data[pos >> 3] >> (7 - (pos & 7))) & 1u);
    }
    *out = value;
    return 1;
}

static int mpeg4_skip_bits(mpeg4_bits *br, size_t count)
{
    if (count > br->len * 8 - br->bit_pos)
        return 0;
    br->bit_pos += count;
    return 1;
}

static int mpeg4_dimensions_supported(int width, int height)
{
    if (width <= 0 || height <= 0)
        return 1;
    if (width < 48 || height < 16 || width > 2048 || height > 2048)
        return 0;
    const int64_t mb_w = ((int64_t)width + 15) / 16;
    const int64_t mb_h = ((int64_t)height + 15) / 16;
    return mb_w * mb_h <= 8192;
}

static int mpeg4_check_vol(const uint8_t *vol, size_t vol_len, char *error, size_t error_len)
{
    mpeg4_bits br = { .data = vol, .len = vol_len > 1024 ? 1024 : vol_len, .bit_pos = 0 };
    uint32_t bit = 0, verid = 1, value = 0;
    if (!mpeg4_skip_bits(&br, 9) || !mpeg4_read_bits(&br, 1, &bit))
        return 0;
    if (bit) {
        if (!mpeg4_read_bits(&br, 4, &verid) || !mpeg4_skip_bits(&br, 3))
            return 0;
    }
    if (!mpeg4_read_bits(&br, 4, &value))
        return 0;
    if (value == 0xFu && !mpeg4_skip_bits(&br, 16))
        return 0;
    if (!mpeg4_read_bits(&br, 1, &bit))
        return 0;
    if (bit) {
        uint32_t chroma = 0, vbv = 0;
        if (!mpeg4_read_bits(&br, 2, &chroma) || !mpeg4_skip_bits(&br, 1) || !mpeg4_read_bits(&br, 1, &vbv))
            return 0;
        if (chroma != 1u) {
            explain(error, error_len, "MPEG-4 non-4:2:0 chroma is not supported on the graphics card", 0);
            return -1;
        }
        if (vbv && !mpeg4_skip_bits(&br, 79))
            return 0;
    }
    uint32_t shape = 0;
    if (!mpeg4_read_bits(&br, 2, &shape))
        return 0;
    if (shape != 0u) {
        explain(error, error_len, "MPEG-4 non-rectangular shape is not supported on the graphics card", 0);
        return -1;
    }
    uint32_t marker1 = 0, time_inc_res = 0, marker2 = 0, fixed_rate = 0;
    if (!mpeg4_read_bits(&br, 1, &marker1) || !mpeg4_read_bits(&br, 16, &time_inc_res) ||
        !mpeg4_read_bits(&br, 1, &marker2) || !mpeg4_read_bits(&br, 1, &fixed_rate))
        return 0;
    if (!marker1 || !marker2 || time_inc_res == 0u)
        return 0;
    if (fixed_rate) {
        uint32_t v = time_inc_res - 1u;
        unsigned bits = 0;
        while (v) {
            v >>= 1;
            ++bits;
        }
        if (!mpeg4_skip_bits(&br, bits ? bits : 1u))
            return 0;
    }
    uint32_t m_w1 = 0, width = 0, m_w2 = 0, height = 0, m_h = 0;
    if (!mpeg4_read_bits(&br, 1, &m_w1) || !mpeg4_read_bits(&br, 13, &width) || !mpeg4_read_bits(&br, 1, &m_w2) ||
        !mpeg4_read_bits(&br, 13, &height) || !mpeg4_read_bits(&br, 1, &m_h))
        return 0;
    if (!m_w1 || !m_w2 || !m_h || width == 0u || height == 0u)
        return 0;
    if (!mpeg4_dimensions_supported((int)width, (int)height)) {
        explain(error, error_len, "MPEG-4 dimensions exceed the graphics card's limit", 0);
        return -1;
    }
    uint32_t sprite_enable = 0;
    if (!mpeg4_skip_bits(&br, 2) || !mpeg4_read_bits(&br, verid == 1u ? 1u : 2u, &sprite_enable))
        return 0;
    if (sprite_enable == 1u || sprite_enable == 3u) {
        explain(error, error_len, "MPEG-4 sprite coding is not supported on the graphics card", 0);
        return -1;
    }
    if (sprite_enable == 2u) {
        uint32_t warp_points = 0, brightness = 0;
        if (!mpeg4_read_bits(&br, 6, &warp_points) || !mpeg4_skip_bits(&br, 2) ||
            !mpeg4_read_bits(&br, 1, &brightness))
            return 0;
        if (warp_points > 1u || brightness != 0u) {
            explain(error, error_len, "MPEG-4 GMC is not supported on the graphics card", 0);
            return -1;
        }
    }
    uint32_t not_8_bit = 0;
    if (!mpeg4_read_bits(&br, 1, &not_8_bit))
        return 0;
    if (not_8_bit) {
        uint32_t bpp = 0;
        if (!mpeg4_skip_bits(&br, 4) || !mpeg4_read_bits(&br, 4, &bpp))
            return 0;
        if (bpp != 8u) {
            explain(error, error_len, "MPEG-4 bit depths above 8-bit are not supported on the graphics card", 0);
            return -1;
        }
    }
    uint32_t quant_type = 0;
    if (!mpeg4_read_bits(&br, 1, &quant_type))
        return 0;
    if (quant_type) {
        for (int matrix = 0; matrix < 2; ++matrix) {
            uint32_t load = 0;
            if (!mpeg4_read_bits(&br, 1, &load))
                return 0;
            if (load) {
                for (int i = 0; i < 64; ++i) {
                    if (!mpeg4_read_bits(&br, 8, &value))
                        return 0;
                    if (value == 0u)
                        break;
                }
            }
        }
    }
    if (verid != 1u && !mpeg4_skip_bits(&br, 1))
        return 0;
    uint32_t complexity_disable = 0;
    if (!mpeg4_read_bits(&br, 1, &complexity_disable))
        return 0;
    if (!complexity_disable) {
        uint32_t method = 0, m1 = 0, m2 = 0;
        if (!mpeg4_read_bits(&br, 2, &method))
            return 0;
        if (method > 1u) {
            explain(error, error_len, "MPEG-4 complexity estimation is not supported on the graphics card", 0);
            return -1;
        }
        if (!mpeg4_read_bits(&br, 1, &bit) || (!bit && !mpeg4_skip_bits(&br, 6)))
            return 0;
        if (!mpeg4_read_bits(&br, 1, &bit) || (!bit && !mpeg4_skip_bits(&br, 4)))
            return 0;
        if (!mpeg4_read_bits(&br, 1, &m1) || !m1)
            return 0;
        if (!mpeg4_read_bits(&br, 1, &bit) || (!bit && !mpeg4_skip_bits(&br, 4)))
            return 0;
        if (!mpeg4_read_bits(&br, 1, &bit) || (!bit && !mpeg4_skip_bits(&br, 6)))
            return 0;
        if (!mpeg4_read_bits(&br, 1, &m2) || !m2)
            return 0;
        if (method == 1u && (!mpeg4_read_bits(&br, 1, &bit) || (!bit && !mpeg4_skip_bits(&br, 2))))
            return 0;
    }
    uint32_t data_partitioned = 0;
    if (!mpeg4_skip_bits(&br, 1) || !mpeg4_read_bits(&br, 1, &data_partitioned))
        return 0;
    if (data_partitioned) {
        explain(error, error_len, "MPEG-4 data partitioning is not supported on the graphics card", 0);
        return -1;
    }
    return 0;
}

static int mpeg4_check_bitstream(const uint8_t *data, size_t len, int check_vop, char *error, size_t error_len)
{
    if (!data || len < 5)
        return 0;
    size_t pos = 2;
    while (pos + 2 < len) {
        const uint8_t *hit = memchr(data + pos, 0x01, len - 2 - pos);
        if (!hit)
            break;
        pos = (size_t)(hit - data) + 1;
        if (hit[-1] != 0x00 || hit[-2] != 0x00)
            continue;
        const uint8_t code = hit[1];
        const uint8_t *payload = hit + 2;
        const size_t payload_len = len - (size_t)(payload - data);
        if (code == 0xB0) {
            if ((payload[0] & 0xF0u) == 0xE0u) {
                explain(error, error_len, "MPEG-4 Studio profile is not supported on the graphics card", 0);
                return -1;
            }
        } else if (code >= 0x20 && code <= 0x2F) {
            if (mpeg4_check_vol(payload, payload_len, error, error_len) < 0)
                return -1;
        } else if (check_vop && code == 0xB6) {
            if ((payload[0] >> 6) == 3u) {
                explain(error, error_len, "MPEG-4 S-VOP is not supported on the graphics card", 0);
                return -1;
            }
        }
    }
    return 0;
}

static int mpeg4_check_parameters(const AVCodecParameters *parameters, char *error, size_t error_len)
{
    if (parameters->profile == AV_PROFILE_MPEG4_SIMPLE_STUDIO) {
        explain(error, error_len, "MPEG-4 Studio profile is not supported on the graphics card", 0);
        return -1;
    }
    if (parameters->bits_per_raw_sample > 8) {
        explain(error, error_len, "MPEG-4 bit depths above 8-bit are not supported on the graphics card", 0);
        return -1;
    }
    if (parameters->format != AV_PIX_FMT_NONE && parameters->format != AV_PIX_FMT_YUV420P &&
        parameters->format != AV_PIX_FMT_YUVJ420P) {
        explain(error, error_len, "MPEG-4 non-4:2:0 chroma is not supported on the graphics card", 0);
        return -1;
    }
    if (!mpeg4_dimensions_supported(parameters->width, parameters->height)) {
        explain(error, error_len, "MPEG-4 dimensions exceed the graphics card's limit", 0);
        return -1;
    }
    if (parameters->extradata && parameters->extradata_size > 0)
        return mpeg4_check_bitstream(parameters->extradata, (size_t)parameters->extradata_size, 0, error, error_len);
    return 0;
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
    if (!codec_allowed(parameters->codec_id, device)) {
        explain(error, error_len, "its codec does not define the exact picture", 0);
        return -1;
    }
    if (parameters->codec_id == AV_CODEC_ID_MPEG4 && device == HK_PLAYBACK_NVDEC &&
        mpeg4_check_parameters(parameters, error, error_len) < 0)
        return -1;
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

static int feed(hk_playback *playback, char *error, size_t error_len)
{
    int code;
    do {
        av_packet_unref(playback->packet);
        code = av_read_frame(playback->format, playback->packet);
    } while (code >= 0 && playback->packet->stream_index != playback->stream);
    if (code == AVERROR_EOF) {
        playback->draining = 1;
        code = avcodec_send_packet(playback->codec, NULL);
        if (code < 0)
            explain(error, error_len, "a picture could not be decoded", code);
        return code;
    }
    if (code < 0) {
        explain(error, error_len, "a picture could not be decoded", code);
        return code;
    }
    if (playback->packet->flags & AV_PKT_FLAG_CORRUPT) {
        av_packet_unref(playback->packet);
        explain(error, error_len, "a picture could not be decoded", AVERROR_INVALIDDATA);
        return AVERROR_INVALIDDATA;
    }
    if (playback->codec->codec_id == AV_CODEC_ID_MPEG4 && playback->hardware != AV_PIX_FMT_NONE &&
        playback->packet->size > 0 &&
        mpeg4_check_bitstream(playback->packet->data, (size_t)playback->packet->size, 1, error, error_len) < 0) {
        av_packet_unref(playback->packet);
        return -1;
    }
    code = avcodec_send_packet(playback->codec, playback->packet);
    av_packet_unref(playback->packet);
    if (code < 0)
        explain(error, error_len, "a picture could not be decoded", code);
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
        if (feed(playback, error, error_len) < 0)
            return -1;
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
    if (playback->codec->codec_id == AV_CODEC_ID_MPEG4 && playback->hardware != AV_PIX_FMT_NONE &&
        frame->pict_type == AV_PICTURE_TYPE_S) {
        explain(error, error_len, "MPEG-4 S-VOP is not supported on the graphics card", 0);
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
