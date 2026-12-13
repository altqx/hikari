#include "media_c.h"

#include <ffms.h>

#include <libavformat/avformat.h>
#include <libavutil/channel_layout.h>
#include <libavutil/pixdesc.h>
#include <libavutil/pixfmt.h>
#include <libswresample/swresample.h>

#include <limits.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <unistd.h>
#endif

_Static_assert((int)HK_MEDIA_TRACK_VIDEO == (int)FFMS_TYPE_VIDEO, "track type");
_Static_assert((int)HK_MEDIA_TRACK_AUDIO == (int)FFMS_TYPE_AUDIO, "track type");
_Static_assert((int)HK_MEDIA_TRACK_SUBTITLE == (int)FFMS_TYPE_SUBTITLE, "track type");
_Static_assert((int)HK_MEDIA_TRACK_ATTACHMENT == (int)FFMS_TYPE_ATTACHMENT, "track type");
_Static_assert((int)HK_MEDIA_DELAY_NO_SHIFT == (int)FFMS_DELAY_NO_SHIFT, "delay mode");
_Static_assert((int)HK_MEDIA_DELAY_FIRST_VIDEO_TRACK == (int)FFMS_DELAY_FIRST_VIDEO_TRACK, "delay mode");
_Static_assert((int)HK_MEDIA_SAMPLE_S16 == (int)FFMS_FMT_S16, "sample format");

_Static_assert(sizeof(hk_media_video_properties) == 48, "layout");
_Static_assert(offsetof(hk_media_video_properties, fps_num) == 0, "layout");
_Static_assert(offsetof(hk_media_video_properties, fps_den) == 8, "layout");
_Static_assert(offsetof(hk_media_video_properties, time_base_num) == 16, "layout");
_Static_assert(offsetof(hk_media_video_properties, time_base_den) == 24, "layout");
_Static_assert(offsetof(hk_media_video_properties, frames) == 32, "layout");
_Static_assert(offsetof(hk_media_video_properties, sar_num) == 36, "layout");
_Static_assert(offsetof(hk_media_video_properties, sar_den) == 40, "layout");
_Static_assert(offsetof(hk_media_video_properties, reserved) == 44, "layout");

_Static_assert(sizeof(hk_media_frame) == 56, "layout");
_Static_assert(offsetof(hk_media_frame, data) == 0, "layout");
_Static_assert(offsetof(hk_media_frame, stride) == 8, "layout");
_Static_assert(offsetof(hk_media_frame, width) == 16, "layout");
_Static_assert(offsetof(hk_media_frame, height) == 20, "layout");
_Static_assert(offsetof(hk_media_frame, encoded_width) == 24, "layout");
_Static_assert(offsetof(hk_media_frame, encoded_height) == 28, "layout");
_Static_assert(offsetof(hk_media_frame, encoded_pixel_format) == 32, "layout");
_Static_assert(offsetof(hk_media_frame, color_space) == 36, "layout");
_Static_assert(offsetof(hk_media_frame, color_range) == 40, "layout");
_Static_assert(offsetof(hk_media_frame, primaries) == 44, "layout");
_Static_assert(offsetof(hk_media_frame, transfer) == 48, "layout");
_Static_assert(offsetof(hk_media_frame, reserved) == 52, "layout");

_Static_assert(sizeof(hk_media_planar_frame) == 104, "layout");
_Static_assert(offsetof(hk_media_planar_frame, data) == 0, "layout");
_Static_assert(offsetof(hk_media_planar_frame, stride) == 32, "layout");
_Static_assert(offsetof(hk_media_planar_frame, width) == 48, "layout");
_Static_assert(offsetof(hk_media_planar_frame, height) == 52, "layout");
_Static_assert(offsetof(hk_media_planar_frame, encoded_width) == 56, "layout");
_Static_assert(offsetof(hk_media_planar_frame, encoded_height) == 60, "layout");
_Static_assert(offsetof(hk_media_planar_frame, pixel_format) == 64, "layout");
_Static_assert(offsetof(hk_media_planar_frame, encoded_pixel_format) == 68, "layout");
_Static_assert(offsetof(hk_media_planar_frame, color_space) == 72, "layout");
_Static_assert(offsetof(hk_media_planar_frame, color_range) == 76, "layout");
_Static_assert(offsetof(hk_media_planar_frame, primaries) == 80, "layout");
_Static_assert(offsetof(hk_media_planar_frame, transfer) == 84, "layout");
_Static_assert(offsetof(hk_media_planar_frame, bit_depth) == 88, "layout");
_Static_assert(offsetof(hk_media_planar_frame, chroma_shift_x) == 92, "layout");
_Static_assert(offsetof(hk_media_planar_frame, chroma_shift_y) == 96, "layout");
_Static_assert(offsetof(hk_media_planar_frame, format_kind) == 100, "layout");

_Static_assert(sizeof(hk_media_pixel_format) == 24, "layout");
_Static_assert(offsetof(hk_media_pixel_format, components) == 0, "layout");
_Static_assert(offsetof(hk_media_pixel_format, chroma_shift_x) == 4, "layout");
_Static_assert(offsetof(hk_media_pixel_format, chroma_shift_y) == 8, "layout");
_Static_assert(offsetof(hk_media_pixel_format, bit_depth) == 12, "layout");
_Static_assert(offsetof(hk_media_pixel_format, found) == 16, "layout");
_Static_assert(offsetof(hk_media_pixel_format, rgb) == 17, "layout");
_Static_assert(offsetof(hk_media_pixel_format, reserved) == 18, "layout");

_Static_assert(sizeof(hk_media_audio_properties) == 40, "layout");
_Static_assert(offsetof(hk_media_audio_properties, channel_layout) == 0, "layout");
_Static_assert(offsetof(hk_media_audio_properties, sample_count) == 8, "layout");
_Static_assert(offsetof(hk_media_audio_properties, origin_us) == 16, "layout");
_Static_assert(offsetof(hk_media_audio_properties, sample_format) == 24, "layout");
_Static_assert(offsetof(hk_media_audio_properties, sample_rate) == 28, "layout");
_Static_assert(offsetof(hk_media_audio_properties, bits_per_sample) == 32, "layout");
_Static_assert(offsetof(hk_media_audio_properties, channels) == 36, "layout");

enum { PATH_MAX_BYTES = 1 << 15 };

/* A NUL-terminated copy, or NULL for an empty, oversized or NUL-holding path. Freed by the caller. */
static char *terminated(const uint8_t *bytes, size_t len)
{
    if (len == 0 || len > PATH_MAX_BYTES || memchr(bytes, 0, len))
        return NULL;
    char *copy = malloc(len + 1);
    if (!copy)
        return NULL;
    memcpy(copy, bytes, len);
    copy[len] = 0;
    return copy;
}

static void set_error(char *error, size_t error_len, const char *text)
{
    if (!error || error_len == 0)
        return;
    const size_t len = strnlen(text, error_len - 1);
    memcpy(error, text, len);
    error[len] = 0;
}

static FFMS_ErrorInfo error_info(char *error, size_t error_len)
{
    if (error && error_len > 0)
        error[0] = 0;
    FFMS_ErrorInfo info = {FFMS_ERROR_SUCCESS, FFMS_ERROR_SUCCESS, error_len > INT_MAX ? INT_MAX : (int)error_len,
                           error};
    return info;
}

static int64_t copy_text(const char *text, uint8_t *out, size_t capacity)
{
    if (!text)
        return -1;
    const size_t len = strlen(text);
    memcpy(out, text, len < capacity ? len : capacity);
    return (int64_t)len;
}

void hk_media_init(void)
{
    FFMS_Init(0, 0);
}

hk_media_indexer *hk_media_indexer_open(const uint8_t *path, size_t path_len, char *error, size_t error_len)
{
    char *file = terminated(path, path_len);
    FFMS_ErrorInfo info = error_info(error, error_len);
    FFMS_Indexer *indexer = FFMS_CreateIndexer(file ? file : "", &info);
    free(file);
    return indexer;
}

void hk_media_indexer_cancel(hk_media_indexer *indexer)
{
    FFMS_CancelIndexing(indexer);
}

int32_t hk_media_indexer_track_count(hk_media_indexer *indexer)
{
    return FFMS_GetNumTracksI(indexer);
}

int32_t hk_media_indexer_track_type(hk_media_indexer *indexer, int32_t track)
{
    if (track < 0 || track >= FFMS_GetNumTracksI(indexer))
        return -1;
    return FFMS_GetTrackTypeI(indexer, track);
}

int64_t hk_media_indexer_text(hk_media_indexer *indexer, int32_t track, int32_t which, uint8_t *out, size_t capacity)
{
    if (track < 0 || track >= FFMS_GetNumTracksI(indexer))
        return -1;
    switch (which) {
    case 0:
        return copy_text(FFMS_GetTrackName(indexer, track), out, capacity);
    case 1:
        return copy_text(FFMS_GetTrackLanguage(indexer, track), out, capacity);
    case 2:
        return copy_text(FFMS_GetCodecNameI(indexer, track), out, capacity);
    case 3:
        return copy_text(FFMS_GetSubtitleFormat(indexer, track), out, capacity);
    case 4:
        return copy_text(FFMS_GetSubtitleExtradata(indexer, track), out, capacity);
    default:
        return -1;
    }
}

void hk_media_indexer_index_audio(hk_media_indexer *indexer, int32_t track)
{
    if (track == HK_MEDIA_EVERY_AUDIO_TRACK)
        FFMS_TrackTypeIndexSettings(indexer, FFMS_TYPE_AUDIO, 1, 0);
    else if (track >= 0 && track < FFMS_GetNumTracksI(indexer) && FFMS_GetTrackTypeI(indexer, track) == FFMS_TYPE_AUDIO)
        FFMS_TrackIndexSettings(indexer, track, 1, 0);
}

typedef struct progress_relay {
    hk_media_progress_fn progress;
    void *context;
} progress_relay;

static int FFMS_CC relay_progress(int64_t current, int64_t total, void *opaque)
{
    const progress_relay *relay = opaque;
    return relay->progress(relay->context, current, total) != 0 ? 1 : 0;
}

hk_media_index *hk_media_indexer_index(hk_media_indexer *indexer, uint8_t ignore_errors, hk_media_progress_fn progress,
                                       void *context, char *error, size_t error_len)
{
    progress_relay relay = {progress, context};
    if (progress)
        FFMS_SetProgressCallback(indexer, relay_progress, &relay);
    FFMS_ErrorInfo info = error_info(error, error_len);
    return FFMS_DoIndexing2(indexer, ignore_errors ? FFMS_IEH_IGNORE : FFMS_IEH_ABORT, &info);
}

int32_t hk_media_indexer_attachment(hk_media_indexer *indexer, int32_t track, hk_media_attachment_fn each,
                                    void *context)
{
    if (track < 0 || track >= FFMS_GetNumTracksI(indexer))
        return 1;
    FFMS_Attachment *attachment = FFMS_GetAttachment(indexer, track);
    if (!attachment)
        return 1;
    const char *filename = attachment->Filename ? attachment->Filename : "";
    const char *mimetype = attachment->Mimetype ? attachment->Mimetype : "";
    const size_t data_len = attachment->Data && attachment->DataSize > 0 ? (size_t)attachment->DataSize : 0;
    each(context, (const uint8_t *)filename, strlen(filename), attachment->Filename ? 1 : 0, (const uint8_t *)mimetype,
         strlen(mimetype), data_len ? attachment->Data : (const uint8_t *)"", data_len);
    FFMS_FreeAttachment(&attachment);
    return 0;
}

hk_media_index *hk_media_index_read(const uint8_t *path, size_t path_len, char *error, size_t error_len)
{
    char *file = terminated(path, path_len);
    if (!file) {
        set_error(error, error_len, "invalid index path");
        return NULL;
    }
    FFMS_ErrorInfo info = error_info(error, error_len);
    FFMS_Index *index = FFMS_ReadIndex(file, &info);
    free(file);
    return index;
}

int32_t hk_media_index_belongs_to(hk_media_index *index, const uint8_t *source, size_t source_len, char *error,
                                  size_t error_len)
{
    char *file = terminated(source, source_len);
    if (!file) {
        set_error(error, error_len, "invalid source path");
        return 1;
    }
    FFMS_ErrorInfo info = error_info(error, error_len);
    const int result = FFMS_IndexBelongsToFile(index, file, &info);
    free(file);
    return result;
}

int32_t hk_media_index_write(hk_media_index *index, const uint8_t *path, size_t path_len, char *error,
                             size_t error_len)
{
    char *file = terminated(path, path_len);
    if (!file) {
        set_error(error, error_len, "invalid index path");
        return 1;
    }
    FFMS_ErrorInfo info = error_info(error, error_len);
    const int result = FFMS_WriteIndex(file, index, &info);
    free(file);
    return result;
}

void hk_media_index_free(hk_media_index *index)
{
    FFMS_DestroyIndex(index);
}

int32_t hk_media_index_track_count(hk_media_index *index)
{
    return FFMS_GetNumTracks(index);
}

int32_t hk_media_index_track_type(hk_media_index *index, int32_t track)
{
    if (track < 0 || track >= FFMS_GetNumTracks(index))
        return -1;
    return FFMS_GetTrackType(FFMS_GetTrackFromIndex(index, track));
}

int32_t hk_media_index_first_track(hk_media_index *index, int32_t type)
{
    char text[256];
    FFMS_ErrorInfo info = error_info(text, sizeof text);
    const int track = FFMS_GetFirstTrackOfType(index, type, &info);
    return track < 0 ? -1 : track;
}

hk_media_video *hk_media_video_open(const uint8_t *path, size_t path_len, int32_t track, hk_media_index *index,
                                    int32_t threads, char *error, size_t error_len)
{
    char *file = terminated(path, path_len);
    if (!file) {
        set_error(error, error_len, "invalid source path");
        return NULL;
    }
    FFMS_ErrorInfo info = error_info(error, error_len);
    FFMS_VideoSource *video = FFMS_CreateVideoSource(file, track, index, threads, FFMS_SEEK_NORMAL, &info);
    free(file);
    return video;
}

void hk_media_video_free(hk_media_video *video)
{
    FFMS_DestroyVideoSource(video);
}

void hk_media_video_read_properties(hk_media_video *video, hk_media_video_properties *out)
{
    const FFMS_VideoProperties *props = FFMS_GetVideoProperties(video);
    const FFMS_TrackTimeBase *base = FFMS_GetTimeBase(FFMS_GetTrackFromVideo(video));
    memset(out, 0, sizeof *out);
    out->fps_num = props->FPSNumerator;
    out->fps_den = props->FPSDenominator;
    out->time_base_num = base->Num;
    out->time_base_den = base->Den;
    out->frames = props->NumFrames;
    out->sar_num = props->SARNum;
    out->sar_den = props->SARDen;
}

int32_t hk_media_video_frame_info(hk_media_video *video, int32_t frame, int64_t *pts, uint8_t *keyframe)
{
    FFMS_Track *track = FFMS_GetTrackFromVideo(video);
    if (frame < 0 || frame >= FFMS_GetNumFrames(track))
        return 1;
    const FFMS_FrameInfo *info = FFMS_GetFrameInfo(track, frame);
    *pts = info->PTS;
    *keyframe = info->KeyFrame ? 1 : 0;
    return 0;
}

int32_t hk_media_video_frame(hk_media_video *video, int32_t frame, hk_media_frame *out, char *error, size_t error_len)
{
    FFMS_ErrorInfo info = error_info(error, error_len);
    const FFMS_Frame *f = FFMS_GetFrame(video, frame, &info);
    if (!f)
        return 1;
    memset(out, 0, sizeof *out);
    out->data = f->Data[0];
    out->stride = f->Linesize[0];
    out->width = f->ScaledWidth > 0 ? f->ScaledWidth : f->EncodedWidth;
    out->height = f->ScaledHeight > 0 ? f->ScaledHeight : f->EncodedHeight;
    out->encoded_width = f->EncodedWidth;
    out->encoded_height = f->EncodedHeight;
    out->encoded_pixel_format = f->EncodedPixelFormat;
    out->color_space = f->ColorSpace;
    out->color_range = f->ColorRange;
    out->primaries = f->ColorPrimaries;
    out->transfer = f->TransferCharateristics;
    return 0;
}

static int32_t classify_pixel_format(int32_t fmt)
{
    switch ((enum AVPixelFormat)fmt) {
    case AV_PIX_FMT_BGRA: return HK_MEDIA_PIX_BGRA8;
    case AV_PIX_FMT_YUV420P:
    case AV_PIX_FMT_YUVJ420P: return HK_MEDIA_PIX_YUV420P8;
    case AV_PIX_FMT_NV12: return HK_MEDIA_PIX_NV12;
    case AV_PIX_FMT_NV21: return HK_MEDIA_PIX_NV21;
    case AV_PIX_FMT_P010LE: return HK_MEDIA_PIX_P010;
    case AV_PIX_FMT_P016LE: return HK_MEDIA_PIX_P016;
    case AV_PIX_FMT_YUV420P10LE: return HK_MEDIA_PIX_YUV420P10;
    case AV_PIX_FMT_YUV422P:
    case AV_PIX_FMT_YUVJ422P: return HK_MEDIA_PIX_YUV422P8;
    case AV_PIX_FMT_YUV444P:
    case AV_PIX_FMT_YUVJ444P: return HK_MEDIA_PIX_YUV444P8;
    default: return HK_MEDIA_PIX_OTHER;
    }
}

int32_t hk_media_video_planar_frame(hk_media_video *video, int32_t frame, hk_media_planar_frame *out, char *error,
                                    size_t error_len)
{
    FFMS_ErrorInfo info = error_info(error, error_len);
    const FFMS_Frame *f = FFMS_GetFrame(video, frame, &info);
    if (!f)
        return 1;
    memset(out, 0, sizeof *out);
    for (int i = 0; i < 4; ++i) {
        out->data[i] = f->Data[i];
        out->stride[i] = f->Linesize[i];
    }
    out->width = f->ScaledWidth > 0 ? f->ScaledWidth : f->EncodedWidth;
    out->height = f->ScaledHeight > 0 ? f->ScaledHeight : f->EncodedHeight;
    out->encoded_width = f->EncodedWidth;
    out->encoded_height = f->EncodedHeight;
    out->encoded_pixel_format = f->EncodedPixelFormat;
    out->pixel_format = f->ConvertedPixelFormat >= 0 ? f->ConvertedPixelFormat : f->EncodedPixelFormat;
    out->color_space = f->ColorSpace;
    out->color_range = f->ColorRange;
    out->primaries = f->ColorPrimaries;
    out->transfer = f->TransferCharateristics;
    const AVPixFmtDescriptor *desc = av_pix_fmt_desc_get((enum AVPixelFormat)out->pixel_format);
    if (desc) {
        out->bit_depth = desc->comp[0].depth;
        out->chroma_shift_x = desc->log2_chroma_w;
        out->chroma_shift_y = desc->log2_chroma_h;
    }
    out->format_kind = classify_pixel_format(out->pixel_format);
    return 0;
}

int32_t hk_media_video_output_bgra(hk_media_video *video, int32_t width, int32_t height, char *error, size_t error_len)
{
    const int formats[] = {AV_PIX_FMT_BGRA, -1};
    FFMS_ErrorInfo info = error_info(error, error_len);
    return FFMS_SetOutputFormatV2(video, formats, width, height, FFMS_RESIZER_BICUBIC, &info) != 0 ? 1 : 0;
}

int32_t hk_media_video_output_planar(hk_media_video *video, int32_t width, int32_t height, char *error,
                                     size_t error_len)
{
    const int formats[] = {
        AV_PIX_FMT_YUV420P,   AV_PIX_FMT_NV12,    AV_PIX_FMT_P010LE, AV_PIX_FMT_YUV420P10LE,
        AV_PIX_FMT_YUV422P,   AV_PIX_FMT_YUV444P, AV_PIX_FMT_BGRA,   -1,
    };
    FFMS_ErrorInfo info = error_info(error, error_len);
    return FFMS_SetOutputFormatV2(video, formats, width, height, FFMS_RESIZER_BICUBIC, &info) != 0 ? 1 : 0;
}

void hk_media_video_reset_output_format(hk_media_video *video)
{
    FFMS_ResetOutputFormatV(video);
}

int32_t hk_media_video_input_matrix(hk_media_video *video, int32_t color_space, int32_t color_range, char *error,
                                    size_t error_len)
{
    FFMS_ErrorInfo info = error_info(error, error_len);
    return FFMS_SetInputFormatV(video, color_space, color_range, FFMS_GetPixFmt(""), &info) != 0 ? 1 : 0;
}

int64_t hk_media_pixel_format_describe(int32_t format, hk_media_pixel_format *out, uint8_t *name, size_t capacity)
{
    memset(out, 0, sizeof *out);
    const AVPixFmtDescriptor *descriptor = av_pix_fmt_desc_get((enum AVPixelFormat)format);
    if (!descriptor)
        return -1;
    out->found = 1;
    out->rgb = (descriptor->flags & AV_PIX_FMT_FLAG_RGB) != 0 ? 1 : 0;
    out->components = descriptor->nb_components;
    out->chroma_shift_x = descriptor->log2_chroma_w;
    out->chroma_shift_y = descriptor->log2_chroma_h;
    out->bit_depth = descriptor->comp[0].depth;
    return copy_text(descriptor->name, name, capacity);
}

hk_media_audio *hk_media_audio_open(const uint8_t *path, size_t path_len, int32_t track, hk_media_index *index,
                                    int32_t delay_mode, char *error, size_t error_len)
{
    char *file = terminated(path, path_len);
    if (!file) {
        set_error(error, error_len, "invalid source path");
        return NULL;
    }
    FFMS_ErrorInfo info = error_info(error, error_len);
    FFMS_AudioSource *audio = FFMS_CreateAudioSource(file, track, index, delay_mode, &info);
    free(file);
    return audio;
}

void hk_media_audio_free(hk_media_audio *audio)
{
    FFMS_DestroyAudioSource(audio);
}

void hk_media_audio_read_properties(hk_media_audio *audio, hk_media_audio_properties *out)
{
    const FFMS_AudioProperties *a = FFMS_GetAudioProperties(audio);
    memset(out, 0, sizeof *out);
    out->channel_layout = a->ChannelLayout;
    out->sample_count = a->NumSamples;
    out->origin_us = (int64_t)(a->FirstTime * 1000000.0 + (a->FirstTime < 0 ? -0.5 : 0.5));
    out->sample_format = a->SampleFormat;
    out->sample_rate = a->SampleRate;
    out->bits_per_sample = a->BitsPerSample;
    out->channels = a->Channels;
}

int32_t hk_media_audio_output_display(hk_media_audio *audio, int64_t *channel_layout, char *error, size_t error_len)
{
    const int stereo = FFMS_GetAudioProperties(audio)->Channels > 1;
    FFMS_ResampleOptions *options = FFMS_CreateResampleOptions(audio);
    if (!options) {
        set_error(error, error_len, "cannot make resample options");
        return 1;
    }
    options->ChannelLayout = stereo ? (FFMS_CH_FRONT_LEFT | FFMS_CH_FRONT_RIGHT) : FFMS_CH_FRONT_CENTER;
    options->SampleFormat = FFMS_FMT_S16;
    *channel_layout = options->ChannelLayout;
    FFMS_ErrorInfo info = error_info(error, error_len);
    const int converted = FFMS_SetOutputFormatA(audio, options, &info);
    FFMS_DestroyResampleOptions(options);
    return converted != 0 ? 1 : 0;
}

int32_t hk_media_audio_read(hk_media_audio *audio, uint8_t *out, int64_t start, int64_t count, char *error,
                            size_t error_len)
{
    FFMS_ErrorInfo info = error_info(error, error_len);
    return FFMS_GetAudio(audio, out, start, count, &info) != 0 ? 1 : 0;
}

static enum AVSampleFormat av_sample_format(int32_t ffms)
{
    switch (ffms) {
    case FFMS_FMT_U8:
        return AV_SAMPLE_FMT_U8;
    case FFMS_FMT_S16:
        return AV_SAMPLE_FMT_S16;
    case FFMS_FMT_S32:
        return AV_SAMPLE_FMT_S32;
    case FFMS_FMT_FLT:
        return AV_SAMPLE_FMT_FLT;
    case FFMS_FMT_DBL:
        return AV_SAMPLE_FMT_DBL;
    default:
        return AV_SAMPLE_FMT_NONE;
    }
}

hk_media_resampler *hk_media_resampler_open(int64_t in_channel_layout, int32_t in_channels, int32_t in_sample_format,
                                            int32_t in_rate, int32_t out_channels, int32_t out_rate)
{
    AVChannelLayout in_layout = {0}, out_layout = {0};
    if (in_channel_layout == 0 || av_channel_layout_from_mask(&in_layout, (uint64_t)in_channel_layout) < 0 ||
        in_layout.nb_channels != in_channels) {
        av_channel_layout_uninit(&in_layout);
        av_channel_layout_default(&in_layout, in_channels);
    }
    av_channel_layout_default(&out_layout, out_channels);
    SwrContext *swr = NULL;
    const int rc = swr_alloc_set_opts2(&swr, &out_layout, AV_SAMPLE_FMT_FLT, out_rate, &in_layout,
                                       av_sample_format(in_sample_format), in_rate, 0, NULL);
    av_channel_layout_uninit(&in_layout);
    av_channel_layout_uninit(&out_layout);
    if (rc < 0 || swr_init(swr) < 0) {
        swr_free(&swr);
        return NULL;
    }
    return swr;
}

void hk_media_resampler_free(hk_media_resampler *resampler)
{
    swr_free(&resampler);
}

int32_t hk_media_resampler_convert(hk_media_resampler *resampler, float *out, int32_t out_frames, const uint8_t *in,
                                   int32_t in_frames)
{
    uint8_t *dst = (uint8_t *)out;
    return swr_convert(resampler, &dst, out_frames, in ? &in : NULL, in ? in_frames : 0);
}

int32_t hk_media_chapters(const uint8_t *path, size_t path_len, hk_media_chapter_fn each, void *context)
{
    char *file = terminated(path, path_len);
    if (!file)
        return 1;
    AVFormatContext *fmt = NULL;
    const int opened = avformat_open_input(&fmt, file, NULL, NULL);
    free(file);
    if (opened < 0)
        return 1;
    const AVRational us = {1, 1000000};
    for (unsigned i = 0; i < fmt->nb_chapters; ++i) {
        const AVChapter *chapter = fmt->chapters[i];
        const AVDictionaryEntry *title = av_dict_get(chapter->metadata, "title", NULL, 0);
        const char *text = title ? title->value : "";
        if (each(context, av_rescale_q(chapter->start, chapter->time_base, us),
                 av_rescale_q(chapter->end, chapter->time_base, us), (const uint8_t *)text, strlen(text)) != 0)
            break;
    }
    avformat_close_input(&fmt);
    return 0;
}

int32_t hk_media_subtitles(const uint8_t *path, size_t path_len, int32_t track, hk_media_subtitle_fn each,
                           void *context)
{
    char *file = terminated(path, path_len);
    if (!file)
        return 1;
    AVFormatContext *fmt = NULL;
    const int opened = avformat_open_input(&fmt, file, NULL, NULL);
    free(file);
    if (opened != 0)
        return 1;
    if (avformat_find_stream_info(fmt, NULL) < 0 || track < 0 || track >= (int)fmt->nb_streams) {
        avformat_close_input(&fmt);
        return 1;
    }
    for (unsigned i = 0; i < fmt->nb_streams; ++i)
        fmt->streams[i]->discard = (int)i == track ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
    const AVStream *stream = fmt->streams[track];
    const AVRational ms = {1, 1000};
    const int64_t total = av_rescale_q_rnd(stream->duration, stream->time_base, ms,
                                           (enum AVRounding)(AV_ROUND_NEAR_INF | AV_ROUND_PASS_MINMAX));
    AVPacket *packet = av_packet_alloc();
    if (!packet) {
        avformat_close_input(&fmt);
        return 1;
    }
    while (av_read_frame(fmt, packet) >= 0) {
        int stop = 0;
        if (packet->stream_index == track && packet->size >= 2) {
            int64_t start = packet->pts != AV_NOPTS_VALUE ? packet->pts : packet->dts;
            if (start == AV_NOPTS_VALUE)
                start = 0;
            int64_t duration = packet->duration;
            if (duration < 0 || (start > 0 && duration > INT64_MAX - start))
                duration = 0;
            const int64_t start_ms = av_rescale_q(start, stream->time_base, ms);
            const int64_t end_ms = av_rescale_q(start + duration, stream->time_base, ms);
            const size_t len = strnlen((const char *)packet->data, (size_t)packet->size);
            stop = each(context, start_ms, end_ms - start_ms, total, packet->data, len) != 0;
        }
        av_packet_unref(packet);
        if (stop)
            break;
    }
    av_packet_free(&packet);
    avformat_close_input(&fmt);
    return 0;
}

#ifdef _WIN32
void *hk_media_protect_stdout_handle(void)
{
    fflush(stdout);
    _setmode(_fileno(stdin), _O_BINARY);
    HANDLE orig = GetStdHandle(STD_OUTPUT_HANDLE);
    HANDLE dup_h = INVALID_HANDLE_VALUE;
    if (!DuplicateHandle(GetCurrentProcess(), orig, GetCurrentProcess(), &dup_h, 0, FALSE, DUPLICATE_SAME_ACCESS))
        return NULL;
    _dup2(2, 1);
    SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
    return dup_h;
}
#else
int32_t hk_media_protect_stdout(void)
{
    fflush(stdout);
    int fd = dup(1);
    if (fd >= 0)
        (void)dup2(2, 1);
    return (int32_t)fd;
}
#endif
