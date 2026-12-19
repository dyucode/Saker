#ifndef SAKER_FFMPEG_BRIDGE_H
#define SAKER_FFMPEG_BRIDGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct SakerFFContext SakerFFContext;

typedef enum SakerFFPacketKind {
    SAKER_FF_PKT_NONE = 0,
    SAKER_FF_PKT_VIDEO = 1,
    SAKER_FF_PKT_AUDIO = 2,
    SAKER_FF_PKT_EOF = 3,
    SAKER_FF_PKT_ERROR = 4
} SakerFFPacketKind;

typedef struct SakerFFAudioTrack {
    int32_t stream_index;
    char lang[16];
    char title[64];
    char codec[32];
} SakerFFAudioTrack;

typedef struct SakerFFStreamInfo {
    bool is_hevc;
    bool has_dovi;
    int32_t width;
    int32_t height;
    double fps;
    double duration_secs;
    int32_t color_primaries; // 1=BT709, 9=BT2020, 12=P3
    int32_t color_trc;       // 1=BT709, 16=SMPTE2084(PQ), 18=HLG
    int32_t color_space;     // 1=BT709, 9=BT2020_NCL
    const uint8_t *video_extradata;
    int32_t video_extradata_len;
    char video_codec[32];
    char audio_codec[32];
    int32_t audio_sample_rate;
    int32_t audio_channels;
    int32_t active_audio_stream;
    int32_t audio_track_count;
    SakerFFAudioTrack audio_tracks[16];
    int32_t sub_track_count;
    SakerFFAudioTrack sub_tracks[16];
} SakerFFStreamInfo;

typedef struct SakerFFPacket {
    SakerFFPacketKind kind;
    const uint8_t *data;
    int32_t size;
    double pts_secs;
    double dts_secs;
    double duration_secs;
    bool is_keyframe;
    int32_t pcm_frames;
    int32_t pcm_sample_rate;
    int32_t pcm_channels;
} SakerFFPacket;

/// Dynamically loads bundled/system `libavformat`, `libavcodec`, `libavutil`, `libswresample`.
bool saker_ff_load(const char *frameworks_dir);
bool saker_ff_is_available(void);

/// Opens an MKV/TS/MP4 container for Apple-Native `AVSampleBufferDisplayLayer` zero-copy playback.
/// Returns NULL if the video stream is not hardware-compatible H.264/HEVC with valid extradata.
SakerFFContext *saker_ff_open(const char *path, SakerFFStreamInfo *out_info);

/// Reads the next compressed video packet (HVCC/AVCC) or decoded 48kHz stereo Float32 PCM audio chunk.
SakerFFPacketKind saker_ff_read_next(SakerFFContext *ctx, SakerFFPacket *out_pkt);

/// Keyframe-seeks to `target_secs` and flushes audio decoder + resampler buffers.
bool saker_ff_seek(SakerFFContext *ctx, double target_secs);

/// Switches the active decoded audio stream to `stream_index`.
bool saker_ff_select_audio(SakerFFContext *ctx, int32_t stream_index);

/// Closes the demuxer, audio decoder, and resampler cleanly.
void saker_ff_close(SakerFFContext *ctx);

#ifdef __cplusplus
}
#endif

#endif
