#include <ass/ass.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef LIBASS_HAS_FONT_DIAGNOSTICS
#error "libass is not the altqx fork: ass_set_font_diagnostics is missing (see ports/libass)"
#endif

typedef void (*hikari_font_msg_fn)(void *data, const char *msg, size_t len);

typedef struct hikari_font_msg_ctx {
    hikari_font_msg_fn cb;
    void *data;
} hikari_font_msg_ctx;

static void hikari_font_msg_trampoline(int level, const char *fmt, va_list args, void *raw)
{
    (void)level;
    hikari_font_msg_ctx *ctx = (hikari_font_msg_ctx *)raw;
    if (!ctx || !ctx->cb)
        return;
    char buf[512];
    int n = vsnprintf(buf, sizeof(buf), fmt, args);
    if (n <= 0)
        return;
    size_t len = (size_t)n < sizeof(buf) ? (size_t)n : sizeof(buf) - 1;
    ctx->cb(ctx->data, buf, len);
}

void hikari_font_set_message_cb(ASS_Library *lib, hikari_font_msg_ctx *ctx)
{
    ass_set_message_cb(lib, ctx ? hikari_font_msg_trampoline : NULL, ctx);
}

int hikari_font_track_event_count(const ASS_Track *track)
{
    return track ? track->n_events : 0;
}

int64_t hikari_font_track_event_midpoint(const ASS_Track *track, int index)
{
    if (!track || index < 0 || index >= track->n_events)
        return 0;
    return (int64_t)track->events[index].Start + (int64_t)track->events[index].Duration / 2;
}

void hikari_font_render_frame_rgba(ASS_Renderer *renderer, ASS_Track *track, int64_t pts_ms,
                                   unsigned char *rgba, int width, int height)
{
    if (!rgba || width <= 0 || height <= 0)
        return;
    memset(rgba, 0, (size_t)width * (size_t)height * 4u);
    if (!renderer || !track)
        return;
    int changed = 0;
    ASS_Image *image = ass_render_frame(renderer, track, (long long)pts_ms, &changed);
    for (; image; image = image->next) {
        unsigned r = image->color >> 24;
        unsigned g = (image->color >> 16) & 0xffu;
        unsigned b = (image->color >> 8) & 0xffu;
        unsigned opacity = 255u - (image->color & 0xffu);
        for (int y = 0; y < image->h; ++y) {
            int dy = image->dst_y + y;
            if (dy < 0 || dy >= height)
                continue;
            for (int x = 0; x < image->w; ++x) {
                int dx = image->dst_x + x;
                if (dx < 0 || dx >= width)
                    continue;
                unsigned a = (unsigned)image->bitmap[y * image->stride + x] * opacity / 255u;
                unsigned char *p = &rgba[((size_t)dy * (size_t)width + (size_t)dx) * 4u];
                p[0] = (unsigned char)((r * a + (unsigned)p[0] * (255u - a)) / 255u);
                p[1] = (unsigned char)((g * a + (unsigned)p[1] * (255u - a)) / 255u);
                p[2] = (unsigned char)((b * a + (unsigned)p[2] * (255u - a)) / 255u);
                p[3] = (unsigned char)(a + (unsigned)p[3] * (255u - a) / 255u);
            }
        }
    }
}
