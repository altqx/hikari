#pragma once

/* The C seam to FFmpeg's decoders for playback, optionally on the graphics card. The rules of media_c.h apply. */

#include <stddef.h>
#include <stdint.h>

typedef struct hk_playback hk_playback;

enum {
    HK_PLAYBACK_SOFTWARE = 0,
    HK_PLAYBACK_NVDEC = 1,
    HK_PLAYBACK_VAAPI = 2,
    HK_PLAYBACK_D3D11VA = 3,
};

typedef struct hk_playback_frame {
    int64_t pts;
    int32_t width;
    int32_t height;
    int32_t format_kind;
    int32_t reserved;
} hk_playback_frame;

typedef struct hk_playback_plane {
    uint8_t *data;
    size_t len;
    int64_t stride;
} hk_playback_plane;

/* node: the VA-API render node, empty for the default device. */
hk_playback *hk_playback_open(const uint8_t *path, size_t path_len, int32_t stream, int32_t device,
                              const uint8_t *node, size_t node_len, char *error, size_t error_len);
void hk_playback_close(hk_playback *playback);

/* Continues at a keyframe at or before pts, in the stream's time base. */
int32_t hk_playback_seek(hk_playback *playback, int64_t pts, char *error, size_t error_len);

/* 1: out describes the next picture; 0: the end of the stream; -1: failed. */
int32_t hk_playback_next(hk_playback *playback, hk_playback_frame *out, char *error, size_t error_len);

/* Copies the picture of the last hk_playback_next into three caller-owned planes; unused ones have len 0. */
int32_t hk_playback_copy(hk_playback *playback, const hk_playback_plane *planes, char *error, size_t error_len);
