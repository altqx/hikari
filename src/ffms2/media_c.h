#pragma once

/* The C seam between hikari-ffms2-bridge and FFMS2, libavformat and libswresample. Rust never reads a library
 * struct: values cross as fixed-width integers, pointer and length, opaque handles or the flat structs below, whose
 * layout both sides assert. Paths and names are UTF-8 bytes, not NUL-terminated. Each call that can fail takes a
 * caller-owned buffer for the library's error text and returns non-zero or NULL on failure. */

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FFMS_Indexer hk_media_indexer;
typedef struct FFMS_Index hk_media_index;
typedef struct FFMS_VideoSource hk_media_video;
typedef struct FFMS_AudioSource hk_media_audio;
typedef struct SwrContext hk_media_resampler;

enum {
    HK_MEDIA_TRACK_VIDEO = 0,
    HK_MEDIA_TRACK_AUDIO = 1,
    HK_MEDIA_TRACK_SUBTITLE = 3,
    HK_MEDIA_TRACK_ATTACHMENT = 4,
    HK_MEDIA_EVERY_AUDIO_TRACK = -2,
    HK_MEDIA_DELAY_NO_SHIFT = -3,
    HK_MEDIA_DELAY_FIRST_VIDEO_TRACK = -1,
    HK_MEDIA_SAMPLE_S16 = 1,
    HK_MEDIA_PIX_OTHER = 0,
    HK_MEDIA_PIX_BGRA8 = 1,
    HK_MEDIA_PIX_YUV420P8 = 2,
    HK_MEDIA_PIX_NV12 = 3,
    HK_MEDIA_PIX_NV21 = 4,
    HK_MEDIA_PIX_P010 = 5,
    HK_MEDIA_PIX_P016 = 6,
    HK_MEDIA_PIX_YUV420P10 = 7,
    HK_MEDIA_PIX_YUV422P8 = 8,
    HK_MEDIA_PIX_YUV444P8 = 9,
};

typedef struct hk_media_video_properties {
    int64_t fps_num;
    int64_t fps_den;
    int64_t time_base_num;
    int64_t time_base_den;
    int32_t frames;
    int32_t sar_num;
    int32_t sar_den;
    int32_t reserved;
} hk_media_video_properties;

typedef struct hk_media_frame {
    const uint8_t *data;
    int64_t stride;
    int32_t width;
    int32_t height;
    int32_t encoded_width;
    int32_t encoded_height;
    int32_t encoded_pixel_format;
    int32_t color_space;
    int32_t color_range;
    int32_t primaries;
    int32_t transfer;
    int32_t reserved;
} hk_media_frame;

typedef struct hk_media_planar_frame {
    const uint8_t *data[4];
    int32_t stride[4];
    int32_t width;
    int32_t height;
    int32_t encoded_width;
    int32_t encoded_height;
    int32_t pixel_format;
    int32_t encoded_pixel_format;
    int32_t color_space;
    int32_t color_range;
    int32_t primaries;
    int32_t transfer;
    int32_t bit_depth;
    int32_t chroma_shift_x;
    int32_t chroma_shift_y;
    int32_t format_kind;
} hk_media_planar_frame;

typedef struct hk_media_pixel_format {
    int32_t components;
    int32_t chroma_shift_x;
    int32_t chroma_shift_y;
    int32_t bit_depth;
    uint8_t found;
    uint8_t rgb;
    uint8_t reserved[6];
} hk_media_pixel_format;

typedef struct hk_media_audio_properties {
    int64_t channel_layout;
    int64_t sample_count;
    int64_t origin_us;
    int32_t sample_format;
    int32_t sample_rate;
    int32_t bits_per_sample;
    int32_t channels;
} hk_media_audio_properties;

/* Each callback's non-zero return stops the operation. */
typedef int32_t (*hk_media_progress_fn)(void *context, int64_t done, int64_t total);
typedef int32_t (*hk_media_attachment_fn)(void *context, const uint8_t *filename, size_t filename_len,
                                          uint8_t has_filename, const uint8_t *mimetype, size_t mimetype_len,
                                          const uint8_t *data, size_t data_len);
typedef int32_t (*hk_media_chapter_fn)(void *context, int64_t start_us, int64_t end_us, const uint8_t *title,
                                       size_t title_len);
typedef int32_t (*hk_media_subtitle_fn)(void *context, int64_t start_ms, int64_t duration_ms, int64_t total_ms,
                                        const uint8_t *line, size_t line_len);

void hk_media_init(void);

hk_media_indexer *hk_media_indexer_open(const uint8_t *path, size_t path_len, char *error, size_t error_len);
void hk_media_indexer_cancel(hk_media_indexer *indexer);
int32_t hk_media_indexer_track_count(hk_media_indexer *indexer);
int32_t hk_media_indexer_track_type(hk_media_indexer *indexer, int32_t track);
/* Which text: 0 name, 1 language, 2 codec name, 3 subtitle format, 4 subtitle extradata. Copies up to capacity
 * bytes into out and returns the text's whole length, or -1 when FFMS2 has none. */
int64_t hk_media_indexer_text(hk_media_indexer *indexer, int32_t track, int32_t which, uint8_t *out, size_t capacity);
/* HK_MEDIA_EVERY_AUDIO_TRACK, or one audio track; FFMS2 indexes no audio by default. */
void hk_media_indexer_index_audio(hk_media_indexer *indexer, int32_t track);
/* Consumes the indexer, whether it succeeds or not. */
hk_media_index *hk_media_indexer_index(hk_media_indexer *indexer, uint8_t ignore_errors, hk_media_progress_fn progress,
                                       void *context, char *error, size_t error_len);
/* Calls back once with the attachment, freed when the callback returns. Non-zero when the track has none. */
int32_t hk_media_indexer_attachment(hk_media_indexer *indexer, int32_t track, hk_media_attachment_fn each,
                                    void *context);

hk_media_index *hk_media_index_read(const uint8_t *path, size_t path_len, char *error, size_t error_len);
int32_t hk_media_index_belongs_to(hk_media_index *index, const uint8_t *source, size_t source_len, char *error,
                                  size_t error_len);
int32_t hk_media_index_write(hk_media_index *index, const uint8_t *path, size_t path_len, char *error,
                             size_t error_len);
void hk_media_index_free(hk_media_index *index);
int32_t hk_media_index_track_count(hk_media_index *index);
int32_t hk_media_index_track_type(hk_media_index *index, int32_t track);
/* -1 when the index has no track of that type. */
int32_t hk_media_index_first_track(hk_media_index *index, int32_t type);

hk_media_video *hk_media_video_open(const uint8_t *path, size_t path_len, int32_t track, hk_media_index *index,
                                    int32_t threads, char *error, size_t error_len);
void hk_media_video_free(hk_media_video *video);
void hk_media_video_read_properties(hk_media_video *video, hk_media_video_properties *out);
/* Non-zero for a frame number out of range. */
int32_t hk_media_video_frame_info(hk_media_video *video, int32_t frame, int64_t *pts, uint8_t *keyframe);
/* The frame's data stays valid until the next call on the same source. */
int32_t hk_media_video_frame(hk_media_video *video, int32_t frame, hk_media_frame *out, char *error, size_t error_len);
int32_t hk_media_video_planar_frame(hk_media_video *video, int32_t frame, hk_media_planar_frame *out, char *error,
                                    size_t error_len);
int32_t hk_media_video_output_bgra(hk_media_video *video, int32_t width, int32_t height, char *error, size_t error_len);
int32_t hk_media_video_output_planar(hk_media_video *video, int32_t width, int32_t height, char *error,
                                     size_t error_len);
void hk_media_video_reset_output_format(hk_media_video *video);
int32_t hk_media_video_input_matrix(hk_media_video *video, int32_t color_space, int32_t color_range, char *error,
                                    size_t error_len);
/* FFmpeg's description of a pixel format; copies its name like hk_media_indexer_text. */
int64_t hk_media_pixel_format_describe(int32_t format, hk_media_pixel_format *out, uint8_t *name, size_t capacity);

hk_media_audio *hk_media_audio_open(const uint8_t *path, size_t path_len, int32_t track, hk_media_index *index,
                                    int32_t delay_mode, char *error, size_t error_len);
void hk_media_audio_free(hk_media_audio *audio);
void hk_media_audio_read_properties(hk_media_audio *audio, hk_media_audio_properties *out);
/* S16, front left and right when the source has more than one channel, else front centre. */
int32_t hk_media_audio_output_display(hk_media_audio *audio, int64_t *channel_layout, char *error, size_t error_len);
int32_t hk_media_audio_read(hk_media_audio *audio, uint8_t *out, int64_t start, int64_t count, char *error,
                            size_t error_len);

/* Interleaved float output at out_rate and out_channels' default layout. NULL when swresample can't convert. */
hk_media_resampler *hk_media_resampler_open(int64_t in_channel_layout, int32_t in_channels, int32_t in_sample_format,
                                            int32_t in_rate, int32_t out_channels, int32_t out_rate);
void hk_media_resampler_free(hk_media_resampler *resampler);
/* Frames written, or negative on failure. A NULL input flushes. */
int32_t hk_media_resampler_convert(hk_media_resampler *resampler, float *out, int32_t out_frames, const uint8_t *in,
                                   int32_t in_frames);

/* Non-zero when libavformat can't open the file. */
int32_t hk_media_chapters(const uint8_t *path, size_t path_len, hk_media_chapter_fn each, void *context);
/* Every packet of the track from the file's start, up to the first NUL of each. Non-zero when the file can't be
 * opened or has no such stream. */
int32_t hk_media_subtitles(const uint8_t *path, size_t path_len, int32_t track, hk_media_subtitle_fn each,
                           void *context);

#ifdef _WIN32
void *hk_media_protect_stdout_handle(void);
#else
int32_t hk_media_protect_stdout(void);
#endif

#ifdef __cplusplus
}
#endif
