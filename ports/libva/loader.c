#include <dlfcn.h>
#include <pthread.h>
#include <stddef.h>

#include <va/va.h>
#include <va/va_drm.h>
#include <va/va_str.h>
#include <va/va_vpp.h>

static pthread_once_t opened = PTHREAD_ONCE_INIT;
static void *libva;
static void *libva_drm;

static void open_system_libva(void)
{
    libva = dlopen("libva.so.2", RTLD_NOW | RTLD_LOCAL);
    if (libva)
        libva_drm = dlopen("libva-drm.so.2", RTLD_NOW | RTLD_LOCAL);
}

static void *find(void **library, const char *name)
{
    pthread_once(&opened, open_system_libva);
    return *library ? dlsym(*library, name) : NULL;
}

#define FORWARD_FROM(library, ret, name, params, args, missing)                    \
    ret name params                                                                \
    {                                                                              \
        __typeof__(&name) call = (__typeof__(&name))find(&library, #name);         \
        return call ? call args : (missing);                                       \
    }
#define FORWARD(ret, name, params, args, missing) FORWARD_FROM(libva, ret, name, params, args, missing)
#define STATUS(name, params, args) FORWARD(VAStatus, name, params, args, VA_STATUS_ERROR_UNIMPLEMENTED)

FORWARD_FROM(libva_drm, VADisplay, vaGetDisplayDRM, (int fd), (fd), NULL)

FORWARD(const char *, vaErrorStr, (VAStatus status), (status), "the system has no libva")
FORWARD(const char *, vaProfileStr, (VAProfile profile), (profile), "unknown")
FORWARD(const char *, vaEntrypointStr, (VAEntrypoint entrypoint), (entrypoint), "unknown")
FORWARD(const char *, vaQueryVendorString, (VADisplay dpy), (dpy), NULL)
FORWARD(VAMessageCallback, vaSetErrorCallback, (VADisplay dpy, VAMessageCallback callback, void *context), (dpy, callback, context), NULL)
FORWARD(VAMessageCallback, vaSetInfoCallback, (VADisplay dpy, VAMessageCallback callback, void *context), (dpy, callback, context), NULL)
FORWARD(int, vaMaxNumProfiles, (VADisplay dpy), (dpy), 0)
FORWARD(int, vaMaxNumEntrypoints, (VADisplay dpy), (dpy), 0)
FORWARD(int, vaMaxNumImageFormats, (VADisplay dpy), (dpy), 0)

STATUS(vaInitialize, (VADisplay dpy, int *major, int *minor), (dpy, major, minor))
STATUS(vaTerminate, (VADisplay dpy), (dpy))
STATUS(vaSetDriverName, (VADisplay dpy, char *name), (dpy, name))
STATUS(vaQueryConfigProfiles, (VADisplay dpy, VAProfile *profiles, int *count), (dpy, profiles, count))
STATUS(vaQueryConfigEntrypoints, (VADisplay dpy, VAProfile profile, VAEntrypoint *entrypoints, int *count), (dpy, profile, entrypoints, count))
STATUS(vaGetConfigAttributes, (VADisplay dpy, VAProfile profile, VAEntrypoint entrypoint, VAConfigAttrib *attributes, int count), (dpy, profile, entrypoint, attributes, count))
STATUS(vaCreateConfig, (VADisplay dpy, VAProfile profile, VAEntrypoint entrypoint, VAConfigAttrib *attributes, int count, VAConfigID *config), (dpy, profile, entrypoint, attributes, count, config))
STATUS(vaDestroyConfig, (VADisplay dpy, VAConfigID config), (dpy, config))
STATUS(vaQuerySurfaceAttributes, (VADisplay dpy, VAConfigID config, VASurfaceAttrib *attributes, unsigned int *count), (dpy, config, attributes, count))
STATUS(vaCreateSurfaces, (VADisplay dpy, unsigned int format, unsigned int width, unsigned int height, VASurfaceID *surfaces, unsigned int surface_count, VASurfaceAttrib *attributes, unsigned int attribute_count), (dpy, format, width, height, surfaces, surface_count, attributes, attribute_count))
STATUS(vaDestroySurfaces, (VADisplay dpy, VASurfaceID *surfaces, int count), (dpy, surfaces, count))
STATUS(vaCreateContext, (VADisplay dpy, VAConfigID config, int width, int height, int flag, VASurfaceID *targets, int count, VAContextID *context), (dpy, config, width, height, flag, targets, count, context))
STATUS(vaDestroyContext, (VADisplay dpy, VAContextID context), (dpy, context))
STATUS(vaCreateBuffer, (VADisplay dpy, VAContextID context, VABufferType type, unsigned int size, unsigned int count, void *data, VABufferID *buffer), (dpy, context, type, size, count, data, buffer))
STATUS(vaMapBuffer, (VADisplay dpy, VABufferID buffer, void **data), (dpy, buffer, data))
STATUS(vaUnmapBuffer, (VADisplay dpy, VABufferID buffer), (dpy, buffer))
STATUS(vaDestroyBuffer, (VADisplay dpy, VABufferID buffer), (dpy, buffer))
STATUS(vaSyncBuffer, (VADisplay dpy, VABufferID buffer, uint64_t timeout_ns), (dpy, buffer, timeout_ns))
STATUS(vaBeginPicture, (VADisplay dpy, VAContextID context, VASurfaceID target), (dpy, context, target))
STATUS(vaRenderPicture, (VADisplay dpy, VAContextID context, VABufferID *buffers, int count), (dpy, context, buffers, count))
STATUS(vaEndPicture, (VADisplay dpy, VAContextID context), (dpy, context))
STATUS(vaSyncSurface, (VADisplay dpy, VASurfaceID target), (dpy, target))
STATUS(vaQueryImageFormats, (VADisplay dpy, VAImageFormat *formats, int *count), (dpy, formats, count))
STATUS(vaCreateImage, (VADisplay dpy, VAImageFormat *format, int width, int height, VAImage *image), (dpy, format, width, height, image))
STATUS(vaDestroyImage, (VADisplay dpy, VAImageID image), (dpy, image))
STATUS(vaDeriveImage, (VADisplay dpy, VASurfaceID surface, VAImage *image), (dpy, surface, image))
STATUS(vaGetImage, (VADisplay dpy, VASurfaceID surface, int x, int y, unsigned int width, unsigned int height, VAImageID image), (dpy, surface, x, y, width, height, image))
STATUS(vaPutImage, (VADisplay dpy, VASurfaceID surface, VAImageID image, int src_x, int src_y, unsigned int src_width, unsigned int src_height, int dest_x, int dest_y, unsigned int dest_width, unsigned int dest_height), (dpy, surface, image, src_x, src_y, src_width, src_height, dest_x, dest_y, dest_width, dest_height))
STATUS(vaQueryVideoProcFilterCaps, (VADisplay dpy, VAContextID context, VAProcFilterType type, void *caps, unsigned int *count), (dpy, context, type, caps, count))
STATUS(vaQueryVideoProcPipelineCaps, (VADisplay dpy, VAContextID context, VABufferID *filters, unsigned int count, VAProcPipelineCaps *caps), (dpy, context, filters, count, caps))

/* libva before 2.21 has no vaMapBuffer2. */
VAStatus vaMapBuffer2(VADisplay dpy, VABufferID buffer, void **data, uint32_t flags)
{
    __typeof__(&vaMapBuffer2) call = (__typeof__(&vaMapBuffer2))find(&libva, "vaMapBuffer2");
    return call ? call(dpy, buffer, data, flags) : vaMapBuffer(dpy, buffer, data);
}
