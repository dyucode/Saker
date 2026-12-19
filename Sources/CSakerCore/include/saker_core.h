#ifndef SAKER_CORE_FFI_H
#define SAKER_CORE_FFI_H

#include <stdbool.h>
#include <stddef.h>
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
    uint32_t device_rate;
    uint32_t channels;
    uint32_t bits_per_sample;
    uint64_t underruns;
    bool exclusive_active;
    bool bit_exact;
    bool backend_auhal;
    uint64_t track_generation;
    uint8_t codec[32];
    uint8_t current_path[512];
    uint8_t track_title[256];
    uint8_t track_artist[256];
    uint8_t track_album[256];
    uint8_t lyric_line[256];
    uint8_t lyric_translation[256];
} SakerCoreAudioSnapshot;

typedef struct SakerCorePeqState {
    bool enabled;
    float preamp_db;
    float band_freqs[10];
    float band_gains[10];
    uint8_t preset_name[64];
} SakerCorePeqState;

typedef struct SakerCoreCueTrack {
    uint32_t number;
    double start_secs;
    uint8_t title[128];
    uint8_t performer[128];
} SakerCoreCueTrack;

typedef struct SakerCoreCueSheet {
    uint8_t album_title[128];
    uint8_t album_performer[128];
    uint8_t audio_path[4096];
    uint32_t track_count;
    SakerCoreCueTrack tracks[64];
} SakerCoreCueSheet;

typedef struct SakerCoreVisualizerSnapshot {
    float bands[24];
    float vu_left;
    float vu_right;
} SakerCoreVisualizerSnapshot;

typedef struct SakerCoreLyricLine {
    double time_secs;
    uint8_t text[256];
    uint8_t translation[256];
} SakerCoreLyricLine;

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
void saker_core_audio_queue_next(RustAudioEngine *engine, const char *path);
void saker_core_audio_clear_next(RustAudioEngine *engine);
void saker_core_audio_stop(RustAudioEngine *engine);
void saker_core_audio_set_paused(RustAudioEngine *engine, bool paused);
void saker_core_audio_seek(RustAudioEngine *engine, double secs);
void saker_core_audio_set_volume(RustAudioEngine *engine, float volume);
void saker_core_audio_set_muted(RustAudioEngine *engine, bool muted);
void saker_core_audio_set_speed(RustAudioEngine *engine, float speed);
void saker_core_audio_set_peq_preset(RustAudioEngine *engine, uint8_t preset_id);
void saker_core_audio_set_peq_band(RustAudioEngine *engine, uint32_t band_idx, float gain_db);
bool saker_core_audio_load_autoeq_file(
    RustAudioEngine *engine,
    const char *path,
    uint8_t *out_name,
    size_t out_name_cap
);
bool saker_core_audio_get_peq_state(RustAudioEngine *engine, SakerCorePeqState *out);
void saker_core_audio_set_crossfeed(RustAudioEngine *engine, bool enabled);
void saker_core_audio_set_exclusive(RustAudioEngine *engine, bool enabled);
void saker_core_audio_set_replaygain_mode(RustAudioEngine *engine, uint8_t mode);
uint8_t saker_core_audio_get_replaygain_mode(RustAudioEngine *engine);
void saker_core_audio_set_visualizer_enabled(RustAudioEngine *engine, bool enabled);
bool saker_core_audio_get_visualizer(RustAudioEngine *engine, SakerCoreVisualizerSnapshot *out);
bool saker_core_audio_get_snapshot(RustAudioEngine *engine, SakerCoreAudioSnapshot *out);
uint32_t saker_core_audio_get_lyrics_count(RustAudioEngine *engine);
bool saker_core_audio_get_lyric_line(RustAudioEngine *engine, uint32_t index, SakerCoreLyricLine *out);

bool saker_core_parse_cue_file(const char *path, SakerCoreCueSheet *out);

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
