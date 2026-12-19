#include "mpv_bridge.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>

#ifdef __APPLE__
#include <CoreFoundation/CoreFoundation.h>
#endif

typedef mpv_handle *(*fn_mpv_create)(void);
typedef int (*fn_mpv_initialize)(mpv_handle *);
typedef void (*fn_mpv_terminate_destroy)(mpv_handle *);
typedef void (*fn_mpv_wakeup)(mpv_handle *);
typedef mpv_event *(*fn_mpv_wait_event)(mpv_handle *, double);
typedef void (*fn_mpv_free)(void *);
typedef const char *(*fn_mpv_error_string)(int);
typedef int (*fn_mpv_set_option)(mpv_handle *, const char *, mpv_format, void *);
typedef int (*fn_mpv_set_option_string)(mpv_handle *, const char *, const char *);
typedef int (*fn_mpv_set_property_async)(mpv_handle *, uint64_t, const char *, mpv_format, void *);
typedef int (*fn_mpv_get_property)(mpv_handle *, const char *, mpv_format, void *);
typedef char *(*fn_mpv_get_property_string)(mpv_handle *, const char *);
typedef int (*fn_mpv_observe_property)(mpv_handle *, uint64_t, const char *, mpv_format);
typedef int (*fn_mpv_command)(mpv_handle *, const char **);
typedef int (*fn_mpv_command_async)(mpv_handle *, uint64_t, const char **);
typedef int (*fn_mpv_render_context_create)(mpv_render_context **, mpv_handle *, mpv_render_param *);
typedef void (*fn_mpv_render_context_set_update_callback)(mpv_render_context *, mpv_render_update_fn, void *);
typedef uint64_t (*fn_mpv_render_context_update)(mpv_render_context *);
typedef int (*fn_mpv_render_context_render)(mpv_render_context *, mpv_render_param *);
typedef void (*fn_mpv_render_context_report_swap)(mpv_render_context *);
typedef void (*fn_mpv_render_context_free)(mpv_render_context *);

static pthread_mutex_t g_load_mutex = PTHREAD_MUTEX_INITIALIZER;
static void *g_lib = NULL;
static fn_mpv_create p_create = NULL;
static fn_mpv_initialize p_initialize = NULL;
static fn_mpv_terminate_destroy p_terminate_destroy = NULL;
static fn_mpv_wakeup p_wakeup = NULL;
static fn_mpv_wait_event p_wait_event = NULL;
static fn_mpv_free p_free = NULL;
static fn_mpv_error_string p_error_string = NULL;
static fn_mpv_set_option p_set_option = NULL;
static fn_mpv_set_option_string p_set_option_string = NULL;
static fn_mpv_set_property_async p_set_property_async = NULL;
static fn_mpv_get_property p_get_property = NULL;
static fn_mpv_get_property_string p_get_property_string = NULL;
static fn_mpv_observe_property p_observe_property = NULL;
static fn_mpv_command p_command = NULL;
static fn_mpv_command_async p_command_async = NULL;
static fn_mpv_render_context_create p_render_create = NULL;
static fn_mpv_render_context_set_update_callback p_render_set_cb = NULL;
static fn_mpv_render_context_update p_render_update = NULL;
static fn_mpv_render_context_render p_render_render = NULL;
static fn_mpv_render_context_report_swap p_render_report_swap = NULL;
static fn_mpv_render_context_free p_render_free = NULL;

static void *gl_get_proc_address(void *ctx, const char *name) {
    (void)ctx;
#ifdef __APPLE__
    static pthread_mutex_t gl_mutex = PTHREAD_MUTEX_INITIALIZER;
    static CFBundleRef gl_bundle = NULL;
    pthread_mutex_lock(&gl_mutex);
    if (!gl_bundle) {
        CFURLRef url = CFURLCreateWithFileSystemPath(
            kCFAllocatorDefault,
            CFSTR("/System/Library/Frameworks/OpenGL.framework"),
            kCFURLPOSIXPathStyle,
            true
        );
        if (url) {
            gl_bundle = CFBundleCreate(kCFAllocatorDefault, url);
            CFRelease(url);
        }
    }
    CFBundleRef bundle = gl_bundle;
    pthread_mutex_unlock(&gl_mutex);
    if (!bundle || !name) return NULL;
    CFStringRef sym_name = CFStringCreateWithCString(kCFAllocatorDefault, name, kCFStringEncodingASCII);
    if (!sym_name) return NULL;
    void *sym = CFBundleGetFunctionPointerForName(bundle, sym_name);
    CFRelease(sym_name);
    return sym;
#else
    (void)name;
    return NULL;
#endif
}

#define LOAD_SYM(var, name) do { \
    var = dlsym(lib, name); \
    if (!var) { \
        if (err_buf && err_buf_len > 0) snprintf(err_buf, err_buf_len, "Missing symbol: %s", name); \
        dlclose(lib); \
        pthread_mutex_unlock(&g_load_mutex); \
        return false; \
    } \
} while (0)

bool saker_mpv_load(const char *preferred_path, char *err_buf, size_t err_buf_len) {
    pthread_mutex_lock(&g_load_mutex);
    if (g_lib) {
        pthread_mutex_unlock(&g_load_mutex);
        return true;
    }

    const char *candidates[6] = {
        preferred_path,
        "@executable_path/../Frameworks/libmpv.2.dylib",
        "/opt/homebrew/lib/libmpv.2.dylib",
        "/usr/local/lib/libmpv.2.dylib",
        "libmpv.2.dylib",
        "libmpv.dylib"
    };

    void *lib = NULL;
    const char *last_err = "unknown error";
    for (int i = 0; i < 6; i++) {
        if (!candidates[i] || candidates[i][0] == '\0') continue;
        lib = dlopen(candidates[i], RTLD_NOW | RTLD_LOCAL);
        if (lib) break;
        const char *e = dlerror();
        if (e) last_err = e;
    }

    if (!lib) {
        if (err_buf && err_buf_len > 0) {
            snprintf(err_buf, err_buf_len, "Failed to load libmpv.2.dylib: %s", last_err);
        }
        pthread_mutex_unlock(&g_load_mutex);
        return false;
    }

    LOAD_SYM(p_create, "mpv_create");
    LOAD_SYM(p_initialize, "mpv_initialize");
    LOAD_SYM(p_terminate_destroy, "mpv_terminate_destroy");
    LOAD_SYM(p_wakeup, "mpv_wakeup");
    LOAD_SYM(p_wait_event, "mpv_wait_event");
    LOAD_SYM(p_free, "mpv_free");
    LOAD_SYM(p_error_string, "mpv_error_string");
    LOAD_SYM(p_set_option, "mpv_set_option");
    LOAD_SYM(p_set_option_string, "mpv_set_option_string");
    LOAD_SYM(p_set_property_async, "mpv_set_property_async");
    LOAD_SYM(p_get_property, "mpv_get_property");
    LOAD_SYM(p_get_property_string, "mpv_get_property_string");
    LOAD_SYM(p_observe_property, "mpv_observe_property");
    LOAD_SYM(p_command, "mpv_command");
    LOAD_SYM(p_command_async, "mpv_command_async");
    LOAD_SYM(p_render_create, "mpv_render_context_create");
    LOAD_SYM(p_render_set_cb, "mpv_render_context_set_update_callback");
    LOAD_SYM(p_render_update, "mpv_render_context_update");
    LOAD_SYM(p_render_render, "mpv_render_context_render");
    LOAD_SYM(p_render_report_swap, "mpv_render_context_report_swap");
    LOAD_SYM(p_render_free, "mpv_render_context_free");

    g_lib = lib;
    pthread_mutex_unlock(&g_load_mutex);
    return true;
}

bool saker_mpv_is_loaded(void) { return g_lib != NULL; }
mpv_handle *saker_mpv_create(void) { return p_create ? p_create() : NULL; }
int saker_mpv_initialize(mpv_handle *ctx) { return p_initialize ? p_initialize(ctx) : -1; }
void saker_mpv_terminate_destroy(mpv_handle *ctx) { if (p_terminate_destroy && ctx) p_terminate_destroy(ctx); }
void saker_mpv_wakeup(mpv_handle *ctx) { if (p_wakeup && ctx) p_wakeup(ctx); }
mpv_event *saker_mpv_wait_event(mpv_handle *ctx, double timeout) { return p_wait_event ? p_wait_event(ctx, timeout) : NULL; }
void saker_mpv_free(void *data) { if (p_free && data) p_free(data); }
const char *saker_mpv_error_string(int error) { return p_error_string ? p_error_string(error) : "unloaded"; }

int saker_mpv_set_option_string(mpv_handle *ctx, const char *name, const char *data) {
    return p_set_option_string ? p_set_option_string(ctx, name, data) : -1;
}
int saker_mpv_set_option_int64(mpv_handle *ctx, const char *name, int64_t value) {
    return (p_set_option && ctx && name) ? p_set_option(ctx, name, MPV_FORMAT_INT64, &value) : -1;
}
int saker_mpv_set_property_string_async(mpv_handle *ctx, const char *name, const char *data) {
    if (!p_set_property_async || !ctx || !name || !data) return -1;
    const char *val = data;
    return p_set_property_async(ctx, 0, name, MPV_FORMAT_STRING, (void *)&val);
}
int saker_mpv_set_property_double_async(mpv_handle *ctx, const char *name, double value) {
    return (p_set_property_async && ctx && name) ? p_set_property_async(ctx, 0, name, MPV_FORMAT_DOUBLE, &value) : -1;
}
int saker_mpv_set_property_int64_async(mpv_handle *ctx, const char *name, int64_t value) {
    return (p_set_property_async && ctx && name) ? p_set_property_async(ctx, 0, name, MPV_FORMAT_INT64, &value) : -1;
}
int saker_mpv_set_property_flag_async(mpv_handle *ctx, const char *name, int value) {
    return (p_set_property_async && ctx && name) ? p_set_property_async(ctx, 0, name, MPV_FORMAT_FLAG, &value) : -1;
}

char *saker_mpv_get_property_string(mpv_handle *ctx, const char *name) {
    return p_get_property_string ? p_get_property_string(ctx, name) : NULL;
}
int saker_mpv_get_property_double(mpv_handle *ctx, const char *name, double *out_val) {
    return p_get_property ? p_get_property(ctx, name, MPV_FORMAT_DOUBLE, out_val) : -1;
}
int saker_mpv_get_property_int64(mpv_handle *ctx, const char *name, int64_t *out_val) {
    return p_get_property ? p_get_property(ctx, name, MPV_FORMAT_INT64, out_val) : -1;
}
int saker_mpv_get_property_flag(mpv_handle *ctx, const char *name, int *out_val) {
    return p_get_property ? p_get_property(ctx, name, MPV_FORMAT_FLAG, out_val) : -1;
}
int saker_mpv_observe_property(mpv_handle *ctx, uint64_t userdata, const char *name, mpv_format format) {
    return p_observe_property ? p_observe_property(ctx, userdata, name, format) : -1;
}

int saker_mpv_command(mpv_handle *ctx, const char **args) {
    return p_command ? p_command(ctx, args) : -1;
}
int saker_mpv_command_async(mpv_handle *ctx, uint64_t userdata, const char **args) {
    return p_command_async ? p_command_async(ctx, userdata, args) : -1;
}

int saker_mpv_render_context_create_gl(mpv_render_context **out_res, mpv_handle *mpv) {
    if (!p_render_create || !mpv) return -1;
    mpv_opengl_init_params gl_init = {
        .get_proc_address = gl_get_proc_address,
        .get_proc_address_ctx = NULL
    };
    int advanced = 1;
    mpv_render_param params[] = {
        { MPV_RENDER_PARAM_API_TYPE, (void *)"opengl" },
        { MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, &gl_init },
        { MPV_RENDER_PARAM_ADVANCED_CONTROL, &advanced },
        { MPV_RENDER_PARAM_INVALID, NULL }
    };
    return p_render_create(out_res, mpv, params);
}

void saker_mpv_render_context_set_update_callback(mpv_render_context *ctx, mpv_render_update_fn cb, void *cb_ctx) {
    if (p_render_set_cb && ctx) p_render_set_cb(ctx, cb, cb_ctx);
}

uint64_t saker_mpv_render_context_update(mpv_render_context *ctx) {
    return (p_render_update && ctx) ? p_render_update(ctx) : 0;
}

int saker_mpv_render_context_render_gl(mpv_render_context *ctx, int fbo, int width, int height, bool flip_y) {
    if (!p_render_render || !ctx) return -1;
    mpv_opengl_fbo mpfbo = {
        .fbo = fbo,
        .w = width,
        .h = height,
        .internal_format = 0
    };
    int flip = flip_y ? 1 : 0;
    int block = 0;
    mpv_render_param params[] = {
        { MPV_RENDER_PARAM_OPENGL_FBO, &mpfbo },
        { MPV_RENDER_PARAM_FLIP_Y, &flip },
        { MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, &block },
        { MPV_RENDER_PARAM_INVALID, NULL }
    };
    return p_render_render(ctx, params);
}

void saker_mpv_render_context_report_swap(mpv_render_context *ctx) {
    if (p_render_report_swap && ctx) p_render_report_swap(ctx);
}

void saker_mpv_render_context_free(mpv_render_context *ctx) {
    if (p_render_free && ctx) p_render_free(ctx);
}
