#ifndef SAKER_CORE_FFI_H
#define SAKER_CORE_FFI_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RustAudioEngine RustAudioEngine;

typedef struct SakerCoreAudioSnapshot {
    bool active;
    bool paused;
    bool eof;
    double position;
    double duration;
    uint32_t sample_rate;
    uint32_t channels;
    uint8_t codec[32];
    uint8_t lyric_line[256];
    uint8_t lyric_translation[256];
} SakerCoreAudioSnapshot;

typedef struct SakerCoreSubAutoFit {
    double scale;
    int32_t pos;
    int32_t margin_y;
} SakerCoreSubAutoFit;

const char *saker_core_version(void);
bool saker_core_supports_audio_path(const char *path);

RustAudioEngine *saker_core_audio_create(void);
void saker_core_audio_destroy(RustAudioEngine *engine);
void saker_core_audio_load(RustAudioEngine *engine, const char *path, double start_secs);
void saker_core_audio_stop(RustAudioEngine *engine);
void saker_core_audio_set_paused(RustAudioEngine *engine, bool paused);
void saker_core_audio_seek(RustAudioEngine *engine, double secs);
void saker_core_audio_set_volume(RustAudioEngine *engine, float volume);
void saker_core_audio_set_muted(RustAudioEngine *engine, bool muted);
void saker_core_audio_set_speed(RustAudioEngine *engine, float speed);
void saker_core_audio_set_peq_preset(RustAudioEngine *engine, uint8_t preset_id);
void saker_core_audio_set_crossfeed(RustAudioEngine *engine, bool enabled);
bool saker_core_audio_get_snapshot(RustAudioEngine *engine, SakerCoreAudioSnapshot *out);

SakerCoreSubAutoFit saker_core_compute_sub_autofit(
    double win_w,
    double win_h,
    int32_t vid_w,
    int32_t vid_h,
    bool is_bitmap_sub
);

#ifdef __cplusplus
}
#endif

#endif
