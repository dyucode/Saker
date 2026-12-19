#ifndef SAKER_MPV_BRIDGE_H
#define SAKER_MPV_BRIDGE_H

#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct mpv_handle mpv_handle;
typedef struct mpv_render_context mpv_render_context;

typedef enum mpv_format {
    MPV_FORMAT_NONE = 0,
    MPV_FORMAT_STRING = 1,
    MPV_FORMAT_OSD_STRING = 2,
    MPV_FORMAT_FLAG = 3,
    MPV_FORMAT_INT64 = 4,
    MPV_FORMAT_DOUBLE = 5
} mpv_format;

typedef enum mpv_event_id {
    MPV_EVENT_NONE = 0,
    MPV_EVENT_SHUTDOWN = 1,
    MPV_EVENT_START_FILE = 6,
    MPV_EVENT_END_FILE = 7,
    MPV_EVENT_FILE_LOADED = 8,
    MPV_EVENT_VIDEO_RECONFIG = 17,
    MPV_EVENT_SEEK = 20,
    MPV_EVENT_PLAYBACK_RESTART = 21,
    MPV_EVENT_PROPERTY_CHANGE = 22
} mpv_event_id;

typedef struct mpv_event_property {
    const char *name;
    mpv_format format;
    void *data;
} mpv_event_property;

typedef struct mpv_event_end_file {
    int reason;
    int error;
    int64_t playlist_entry_id;
    int64_t playlist_insert_id;
    int playlist_insert_num_entries;
} mpv_event_end_file;

typedef struct mpv_event {
    mpv_event_id event_id;
    int error;
    uint64_t reply_userdata;
    void *data;
} mpv_event;

// mpv/render.h & mpv/render_gl.h ABI constants
typedef enum mpv_render_param_type {
    MPV_RENDER_PARAM_INVALID = 0,
    MPV_RENDER_PARAM_API_TYPE = 1,
    MPV_RENDER_PARAM_OPENGL_INIT_PARAMS = 2,
    MPV_RENDER_PARAM_OPENGL_FBO = 3,
    MPV_RENDER_PARAM_FLIP_Y = 4,
    MPV_RENDER_PARAM_DEPTH = 5,
    MPV_RENDER_PARAM_ICC_PROFILE = 6,
    MPV_RENDER_PARAM_AMBIENT_LIGHT = 7,
    MPV_RENDER_PARAM_X11_DISPLAY = 8,
    MPV_RENDER_PARAM_WL_DISPLAY = 9,
    MPV_RENDER_PARAM_ADVANCED_CONTROL = 10,
    MPV_RENDER_PARAM_NEXT_FRAME_INFO = 11,
    MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME = 12,
    MPV_RENDER_PARAM_SKIP_RENDERING = 13
} mpv_render_param_type;

typedef struct mpv_render_param {
    mpv_render_param_type type;
    void *data;
} mpv_render_param;

typedef struct mpv_opengl_init_params {
    void *(*get_proc_address)(void *ctx, const char *name);
    void *get_proc_address_ctx;
} mpv_opengl_init_params;

typedef struct mpv_opengl_fbo {
    int fbo;
    int w;
    int h;
    int internal_format;
} mpv_opengl_fbo;

typedef void (*mpv_render_update_fn)(void *cb_ctx);

#define MPV_RENDER_UPDATE_FRAME 1

// Dynamic loader (resolves @executable_path/../Frameworks/libmpv.2.dylib, Homebrew, etc.)
bool saker_mpv_load(const char *preferred_path, char *err_buf, size_t err_buf_len);
bool saker_mpv_is_loaded(void);

mpv_handle *saker_mpv_create(void);
int saker_mpv_initialize(mpv_handle *ctx);
void saker_mpv_terminate_destroy(mpv_handle *ctx);
void saker_mpv_wakeup(mpv_handle *ctx);
mpv_event *saker_mpv_wait_event(mpv_handle *ctx, double timeout);
void saker_mpv_free(void *data);
const char *saker_mpv_error_string(int error);

int saker_mpv_set_option_string(mpv_handle *ctx, const char *name, const char *data);
int saker_mpv_set_option_int64(mpv_handle *ctx, const char *name, int64_t value);
int saker_mpv_set_property_string_async(mpv_handle *ctx, const char *name, const char *data);
int saker_mpv_set_property_double_async(mpv_handle *ctx, const char *name, double value);
int saker_mpv_set_property_int64_async(mpv_handle *ctx, const char *name, int64_t value);
int saker_mpv_set_property_flag_async(mpv_handle *ctx, const char *name, int value);

char *saker_mpv_get_property_string(mpv_handle *ctx, const char *name);
int saker_mpv_get_property_double(mpv_handle *ctx, const char *name, double *out_val);
int saker_mpv_get_property_int64(mpv_handle *ctx, const char *name, int64_t *out_val);
int saker_mpv_get_property_flag(mpv_handle *ctx, const char *name, int *out_val);
int saker_mpv_observe_property(mpv_handle *ctx, uint64_t userdata, const char *name, mpv_format format);

int saker_mpv_command(mpv_handle *ctx, const char **args);
int saker_mpv_command_async(mpv_handle *ctx, uint64_t userdata, const char **args);

// OpenGL Render Context helpers (IINA CAOpenGLLayer architecture)
int saker_mpv_render_context_create_gl(mpv_render_context **out_res, mpv_handle *mpv);
void saker_mpv_render_context_set_update_callback(mpv_render_context *ctx, mpv_render_update_fn cb, void *cb_ctx);
uint64_t saker_mpv_render_context_update(mpv_render_context *ctx);
int saker_mpv_render_context_render_gl(mpv_render_context *ctx, int fbo, int width, int height, bool flip_y);
void saker_mpv_render_context_report_swap(mpv_render_context *ctx);
void saker_mpv_render_context_free(mpv_render_context *ctx);

#ifdef __cplusplus
}
#endif

#endif
