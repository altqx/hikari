#include <ass/ass.h>
#include <stdarg.h>

#if !defined(LIBASS_HAS_TRACK_EVENTS_MODIFIED) || !defined(LIBASS_HAS_TRACK_SPLICE_EVENTS) \
    || !defined(LIBASS_HAS_FRAME_ATLAS) || !defined(LIBASS_HAS_ATLAS_DIRTY_REGIONS) \
    || !defined(LIBASS_HAS_FONT_DIAGNOSTICS) || !defined(LIBASS_HAS_FRAME_DISPATCH) \
    || !defined(LIBASS_HAS_FRAME_THREADS) || !defined(LIBASS_HAS_ADD_FONT_REF)
#error "libass is not the altqx fork (ports/libass); a distribution libass cannot be used"
#endif

_Static_assert(LIBASS_VERSION >= 0x01705050,
               "altqx libass fork is older than the pinned 0x01705050");

static void hikari_libass_silent_msg_cb(int level, const char *fmt, va_list args, void *data)
{
    (void)level;
    (void)fmt;
    (void)args;
    (void)data;
}

void hikari_libass_silence_logs(ASS_Library *lib)
{
    ass_set_message_cb(lib, hikari_libass_silent_msg_cb, (void *)0);
}
