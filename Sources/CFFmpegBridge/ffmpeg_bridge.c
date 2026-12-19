#include "ffmpeg_bridge.h"

#include <dirent.h>
#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if __has_include(<libavformat/avformat.h>) && __has_include(<libavcodec/avcodec.h>) && __has_include(<libswresample/swresample.h>)
#define SAKER_HAS_FFMPEG_HEADERS 1
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/dict.h>
#include <libavutil/opt.h>
#include <libswresample/swresample.h>
#else
#define SAKER_HAS_FFMPEG_HEADERS 0
#endif

#if SAKER_HAS_FFMPEG_HEADERS

typedef int (*fn_avformat_open_input)(AVFormatContext **, const char *, const AVInputFormat *, AVDictionary **);
typedef int (*fn_avformat_find_stream_info)(AVFormatContext *, AVDictionary **);
typedef void (*fn_avformat_close_input)(AVFormatContext **);
typedef int (*fn_av_find_best_stream)(AVFormatContext *, enum AVMediaType, int, int, const AVCodec **, int);
typedef int (*fn_av_read_frame)(AVFormatContext *, AVPacket *);
typedef int (*fn_av_seek_frame)(AVFormatContext *, int, int64_t, int);

typedef const AVCodec *(*fn_avcodec_find_decoder)(enum AVCodecID);
typedef AVCodecContext *(*fn_avcodec_alloc_context3)(const AVCodec *);
typedef int (*fn_avcodec_parameters_to_context)(AVCodecContext *, const AVCodecParameters *);
typedef int (*fn_avcodec_open2)(AVCodecContext *, const AVCodec *, AVDictionary **);
typedef void (*fn_avcodec_free_context)(AVCodecContext **);
typedef void (*fn_avcodec_flush_buffers)(AVCodecContext *);
typedef int (*fn_avcodec_send_packet)(AVCodecContext *, const AVPacket *);
typedef int (*fn_avcodec_receive_frame)(AVCodecContext *, AVFrame *);
typedef const char *(*fn_avcodec_get_name)(enum AVCodecID);
typedef AVPacket *(*fn_av_packet_alloc)(void);
typedef void (*fn_av_packet_free)(AVPacket **);
typedef void (*fn_av_packet_unref)(AVPacket *);
typedef const AVPacketSideData *(*fn_av_packet_side_data_get)(const AVPacketSideData *, int, enum AVPacketSideDataType);

typedef AVFrame *(*fn_av_frame_alloc)(void);
typedef void (*fn_av_frame_free)(AVFrame **);
typedef void (*fn_av_frame_unref)(AVFrame *);
typedef AVDictionaryEntry *(*fn_av_dict_get)(const AVDictionary *, const char *, const AVDictionaryEntry *, int);
typedef void (*fn_av_channel_layout_default)(AVChannelLayout *, int);

typedef int (*fn_swr_alloc_set_opts2)(struct SwrContext **, const AVChannelLayout *, enum AVSampleFormat, int, const AVChannelLayout *, enum AVSampleFormat, int, int, void *);
typedef int (*fn_swr_init)(struct SwrContext *);
typedef int (*fn_swr_convert)(struct SwrContext *, uint8_t * const *, int, const uint8_t * const *, int);
typedef void (*fn_swr_free)(struct SwrContext **);
typedef int64_t (*fn_swr_get_delay)(struct SwrContext *, int64_t);

static pthread_mutex_t g_ff_mutex = PTHREAD_MUTEX_INITIALIZER;
static bool g_ff_loaded = false;

static fn_avformat_open_input p_avformat_open_input = NULL;
static fn_avformat_find_stream_info p_avformat_find_stream_info = NULL;
static fn_avformat_close_input p_avformat_close_input = NULL;
static fn_av_find_best_stream p_av_find_best_stream = NULL;
static fn_av_read_frame p_av_read_frame = NULL;
static fn_av_seek_frame p_av_seek_frame = NULL;

static fn_avcodec_find_decoder p_avcodec_find_decoder = NULL;
static fn_avcodec_alloc_context3 p_avcodec_alloc_context3 = NULL;
static fn_avcodec_parameters_to_context p_avcodec_parameters_to_context = NULL;
static fn_avcodec_open2 p_avcodec_open2 = NULL;
static fn_avcodec_free_context p_avcodec_free_context = NULL;
static fn_avcodec_flush_buffers p_avcodec_flush_buffers = NULL;
static fn_avcodec_send_packet p_avcodec_send_packet = NULL;
static fn_avcodec_receive_frame p_avcodec_receive_frame = NULL;
static fn_avcodec_get_name p_avcodec_get_name = NULL;
static fn_av_packet_alloc p_av_packet_alloc = NULL;
static fn_av_packet_free p_av_packet_free = NULL;
static fn_av_packet_unref p_av_packet_unref = NULL;
static fn_av_packet_side_data_get p_av_packet_side_data_get = NULL;

static fn_av_frame_alloc p_av_frame_alloc = NULL;
static fn_av_frame_free p_av_frame_free = NULL;
static fn_av_frame_unref p_av_frame_unref = NULL;
static fn_av_dict_get p_av_dict_get = NULL;
static fn_av_channel_layout_default p_av_channel_layout_default = NULL;

static fn_swr_alloc_set_opts2 p_swr_alloc_set_opts2 = NULL;
static fn_swr_init p_swr_init = NULL;
static fn_swr_convert p_swr_convert = NULL;
static fn_swr_free p_swr_free = NULL;
static fn_swr_get_delay p_swr_get_delay = NULL;

static void *dlopen_prefix(const char *dir, const char *prefix) {
    if (dir && dir[0] != '\0') {
        DIR *d = opendir(dir);
        if (d) {
            struct dirent *ent;
            size_t plen = strlen(prefix);
            while ((ent = readdir(d)) != NULL) {
                if (strncmp(ent->d_name, prefix, plen) == 0 && strstr(ent->d_name, ".dylib") != NULL) {
                    char full[1024];
                    snprintf(full, sizeof(full), "%s/%s", dir, ent->d_name);
                    void *h = dlopen(full, RTLD_NOW | RTLD_LOCAL);
                    if (h) {
                        closedir(d);
                        return h;
                    }
                }
            }
            closedir(d);
        }
    }
    const char *dirs[3] = { "/opt/homebrew/lib", "/usr/local/lib", NULL };
    for (int i = 0; i < 3; i++) {
        char full[512];
        if (dirs[i]) {
            snprintf(full, sizeof(full), "%s/%sdylib", dirs[i], prefix);
        } else {
            snprintf(full, sizeof(full), "%sdylib", prefix);
        }
        void *h = dlopen(full, RTLD_NOW | RTLD_LOCAL);
        if (h) return h;
    }
    return NULL;
}

#define FF_SYM(lib, var, sym) do { \
    var = dlsym((lib), (sym)); \
    if (!(var)) { pthread_mutex_unlock(&g_ff_mutex); return false; } \
} while (0)

bool saker_ff_load(const char *frameworks_dir) {
    pthread_mutex_lock(&g_ff_mutex);
    if (g_ff_loaded) {
        pthread_mutex_unlock(&g_ff_mutex);
        return true;
    }
    void *h_util = dlopen_prefix(frameworks_dir, "libavutil.");
    void *h_swr = dlopen_prefix(frameworks_dir, "libswresample.");
    void *h_codec = dlopen_prefix(frameworks_dir, "libavcodec.");
    void *h_fmt = dlopen_prefix(frameworks_dir, "libavformat.");
    if (!h_util || !h_swr || !h_codec || !h_fmt) {
        pthread_mutex_unlock(&g_ff_mutex);
        return false;
    }

    FF_SYM(h_fmt, p_avformat_open_input, "avformat_open_input");
    FF_SYM(h_fmt, p_avformat_find_stream_info, "avformat_find_stream_info");
    FF_SYM(h_fmt, p_avformat_close_input, "avformat_close_input");
    FF_SYM(h_fmt, p_av_find_best_stream, "av_find_best_stream");
    FF_SYM(h_fmt, p_av_read_frame, "av_read_frame");
    FF_SYM(h_fmt, p_av_seek_frame, "av_seek_frame");

    FF_SYM(h_codec, p_avcodec_find_decoder, "avcodec_find_decoder");
    FF_SYM(h_codec, p_avcodec_alloc_context3, "avcodec_alloc_context3");
    FF_SYM(h_codec, p_avcodec_parameters_to_context, "avcodec_parameters_to_context");
    FF_SYM(h_codec, p_avcodec_open2, "avcodec_open2");
    FF_SYM(h_codec, p_avcodec_free_context, "avcodec_free_context");
    FF_SYM(h_codec, p_avcodec_flush_buffers, "avcodec_flush_buffers");
    FF_SYM(h_codec, p_avcodec_send_packet, "avcodec_send_packet");
    FF_SYM(h_codec, p_avcodec_receive_frame, "avcodec_receive_frame");
    FF_SYM(h_codec, p_avcodec_get_name, "avcodec_get_name");
    FF_SYM(h_codec, p_av_packet_alloc, "av_packet_alloc");
    FF_SYM(h_codec, p_av_packet_free, "av_packet_free");
    FF_SYM(h_codec, p_av_packet_unref, "av_packet_unref");
    p_av_packet_side_data_get = dlsym(h_codec, "av_packet_side_data_get");

    FF_SYM(h_util, p_av_frame_alloc, "av_frame_alloc");
    FF_SYM(h_util, p_av_frame_free, "av_frame_free");
    FF_SYM(h_util, p_av_frame_unref, "av_frame_unref");
    FF_SYM(h_util, p_av_dict_get, "av_dict_get");
    FF_SYM(h_util, p_av_channel_layout_default, "av_channel_layout_default");

    FF_SYM(h_swr, p_swr_alloc_set_opts2, "swr_alloc_set_opts2");
    FF_SYM(h_swr, p_swr_init, "swr_init");
    FF_SYM(h_swr, p_swr_convert, "swr_convert");
    FF_SYM(h_swr, p_swr_free, "swr_free");
    FF_SYM(h_swr, p_swr_get_delay, "swr_get_delay");

    g_ff_loaded = true;
    pthread_mutex_unlock(&g_ff_mutex);
    return true;
}

bool saker_ff_is_available(void) {
    pthread_mutex_lock(&g_ff_mutex);
    bool ok = g_ff_loaded;
    pthread_mutex_unlock(&g_ff_mutex);
    return ok;
}

struct SakerFFContext {
    AVFormatContext *fmt;
    int video_stream_idx;
    int audio_stream_idx;
    AVCodecContext *audio_dec;
    struct SwrContext *swr;
    AVPacket *pkt;
    AVFrame *frame;
    uint8_t *video_extradata;
    int32_t video_extradata_len;
    float *pcm_buf;
    int pcm_buf_frames;
    int out_sample_rate;
    bool draining_audio;
    bool eof_flushing;
    bool swr_draining;
    bool has_pending_audio_pkt;
};

static bool open_audio_decoder(SakerFFContext *ctx, int stream_idx) {
    if (ctx->audio_dec) {
        p_avcodec_free_context(&ctx->audio_dec);
    }
    if (ctx->swr) {
        p_swr_free(&ctx->swr);
    }
    ctx->audio_stream_idx = -1;
    ctx->draining_audio = false;
    ctx->eof_flushing = false;
    ctx->swr_draining = false;
    ctx->has_pending_audio_pkt = false;
    if (stream_idx < 0 || (unsigned int)stream_idx >= ctx->fmt->nb_streams) {
        return false;
    }
    AVStream *st = ctx->fmt->streams[stream_idx];
    const AVCodec *codec = p_avcodec_find_decoder(st->codecpar->codec_id);
    if (!codec) return false;
    AVCodecContext *dec = p_avcodec_alloc_context3(codec);
    if (!dec) return false;
    if (p_avcodec_parameters_to_context(dec, st->codecpar) < 0) {
        p_avcodec_free_context(&dec);
        return false;
    }
    dec->thread_count = 2;
    if (p_avcodec_open2(dec, codec, NULL) < 0) {
        p_avcodec_free_context(&dec);
        return false;
    }

    AVChannelLayout out_layout;
    memset(&out_layout, 0, sizeof(out_layout));
    p_av_channel_layout_default(&out_layout, 2);

    AVChannelLayout in_layout = dec->ch_layout;
    if (in_layout.nb_channels <= 0) {
        p_av_channel_layout_default(&in_layout, 2);
    }

    ctx->out_sample_rate = (dec->sample_rate >= 8000 && dec->sample_rate <= 192000) ? dec->sample_rate : 48000;
    struct SwrContext *swr = NULL;
    if (p_swr_alloc_set_opts2(
            &swr,
            &out_layout, AV_SAMPLE_FMT_FLT, ctx->out_sample_rate,
            &in_layout, dec->sample_fmt, dec->sample_rate > 0 ? dec->sample_rate : 48000,
            0, NULL) < 0 || !swr || p_swr_init(swr) < 0) {
        if (swr) p_swr_free(&swr);
        p_avcodec_free_context(&dec);
        return false;
    }

    ctx->audio_dec = dec;
    ctx->swr = swr;
    ctx->audio_stream_idx = stream_idx;
    return true;
}

SakerFFContext *saker_ff_open(const char *path, SakerFFStreamInfo *out_info) {
    if (!g_ff_loaded || !path || !out_info) return NULL;
    memset(out_info, 0, sizeof(*out_info));

    AVFormatContext *fmt = NULL;
    if (p_avformat_open_input(&fmt, path, NULL, NULL) < 0 || !fmt) {
        return NULL;
    }
    if (p_avformat_find_stream_info(fmt, NULL) < 0) {
        p_avformat_close_input(&fmt);
        return NULL;
    }

    int v_idx = p_av_find_best_stream(fmt, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    if (v_idx < 0) {
        p_avformat_close_input(&fmt);
        return NULL;
    }
    AVStream *vst = fmt->streams[v_idx];
    AVCodecParameters *vpar = vst->codecpar;
    // Verify valid MP4/MKV HVCC (version 1, >= 23 bytes) or AVCC (version 1, >= 7 bytes) — rejects Annex-B
    bool valid_hvcc = (vpar->codec_id == AV_CODEC_ID_HEVC && vpar->extradata && vpar->extradata_size >= 23 && vpar->extradata[0] == 1);
    bool valid_avcc = (vpar->codec_id == AV_CODEC_ID_H264 && vpar->extradata && vpar->extradata_size >= 7 && vpar->extradata[0] == 1);
    if (!valid_hvcc && !valid_avcc) {
        p_avformat_close_input(&fmt);
        return NULL;
    }

    SakerFFContext *ctx = calloc(1, sizeof(SakerFFContext));
    if (!ctx) {
        p_avformat_close_input(&fmt);
        return NULL;
    }
    ctx->fmt = fmt;
    ctx->video_stream_idx = v_idx;
    ctx->audio_stream_idx = -1;
    ctx->pkt = p_av_packet_alloc();
    ctx->frame = p_av_frame_alloc();
    ctx->pcm_buf_frames = 16384;
    ctx->pcm_buf = calloc((size_t)ctx->pcm_buf_frames * 2, sizeof(float));
    ctx->video_extradata = malloc((size_t)vpar->extradata_size);
    if (!ctx->pkt || !ctx->frame || !ctx->pcm_buf || !ctx->video_extradata) {
        saker_ff_close(ctx);
        return NULL;
    }
    memcpy(ctx->video_extradata, vpar->extradata, (size_t)vpar->extradata_size);
    ctx->video_extradata_len = vpar->extradata_size;

    out_info->is_hevc = (vpar->codec_id == AV_CODEC_ID_HEVC);
    out_info->width = vpar->width;
    out_info->height = vpar->height;
    if (vst->avg_frame_rate.den > 0 && vst->avg_frame_rate.num > 0) {
        out_info->fps = (double)vst->avg_frame_rate.num / (double)vst->avg_frame_rate.den;
    } else if (vst->r_frame_rate.den > 0 && vst->r_frame_rate.num > 0) {
        out_info->fps = (double)vst->r_frame_rate.num / (double)vst->r_frame_rate.den;
    }
    out_info->duration_secs = (fmt->duration > 0) ? ((double)fmt->duration / (double)AV_TIME_BASE) : 0.0;
    out_info->color_primaries = (int32_t)vpar->color_primaries;
    out_info->color_trc = (int32_t)vpar->color_trc;
    out_info->color_space = (int32_t)vpar->color_space;
    out_info->video_extradata = ctx->video_extradata;
    out_info->video_extradata_len = ctx->video_extradata_len;
    if (p_av_packet_side_data_get && vpar->coded_side_data && vpar->nb_coded_side_data > 0) {
        if (p_av_packet_side_data_get(vpar->coded_side_data, vpar->nb_coded_side_data, AV_PKT_DATA_DOVI_CONF) != NULL) {
            out_info->has_dovi = true;
        }
    }
    const char *vname = p_avcodec_get_name(vpar->codec_id);
    snprintf(out_info->video_codec, sizeof(out_info->video_codec), "%s", vname ? vname : "hevc");

    // Enumerate audio & subtitle streams
    int a_count = 0;
    int s_count = 0;
    for (unsigned int i = 0; i < fmt->nb_streams; i++) {
        AVStream *st = fmt->streams[i];
        if (st->codecpar->codec_type == AVMEDIA_TYPE_AUDIO && a_count < 16) {
            SakerFFAudioTrack *tr = &out_info->audio_tracks[a_count++];
            tr->stream_index = (int32_t)i;
            AVDictionaryEntry *lang = p_av_dict_get(st->metadata, "language", NULL, 0);
            AVDictionaryEntry *title = p_av_dict_get(st->metadata, "title", NULL, 0);
            const char *cname = p_avcodec_get_name(st->codecpar->codec_id);
            snprintf(tr->lang, sizeof(tr->lang), "%s", (lang && lang->value) ? lang->value : "");
            snprintf(tr->title, sizeof(tr->title), "%s", (title && title->value) ? title->value : "");
            snprintf(tr->codec, sizeof(tr->codec), "%s", cname ? cname : "audio");
        } else if (st->codecpar->codec_type == AVMEDIA_TYPE_SUBTITLE) {
            int sub_ordinal = s_count + 1; // 1-based ordinal matching libmpv `sid`
            if (s_count < 16) {
                SakerFFAudioTrack *tr = &out_info->sub_tracks[s_count];
                tr->stream_index = sub_ordinal;
                AVDictionaryEntry *lang = p_av_dict_get(st->metadata, "language", NULL, 0);
                AVDictionaryEntry *title = p_av_dict_get(st->metadata, "title", NULL, 0);
                const char *cname = p_avcodec_get_name(st->codecpar->codec_id);
                snprintf(tr->lang, sizeof(tr->lang), "%s", (lang && lang->value) ? lang->value : "");
                snprintf(tr->title, sizeof(tr->title), "%s", (title && title->value) ? title->value : "");
                snprintf(tr->codec, sizeof(tr->codec), "%s", cname ? cname : "sub");
            }
            s_count++;
        }
    }
    out_info->audio_track_count = a_count;
    out_info->sub_track_count = s_count;

    int best_a = p_av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, v_idx, NULL, 0);
    if (best_a >= 0 && open_audio_decoder(ctx, best_a)) {
        AVStream *ast = fmt->streams[best_a];
        const char *aname = p_avcodec_get_name(ast->codecpar->codec_id);
        snprintf(out_info->audio_codec, sizeof(out_info->audio_codec), "%s", aname ? aname : "audio");
        out_info->audio_sample_rate = ctx->out_sample_rate;
        out_info->audio_channels = 2;
        out_info->active_audio_stream = best_a;
    } else {
        out_info->active_audio_stream = -1;
    }

    return ctx;
}

static double ts_to_secs(int64_t ts, AVRational tb) {
    if (ts == AV_NOPTS_VALUE || tb.den == 0) return -1.0;
    return (double)ts * ((double)tb.num / (double)tb.den);
}

static bool drain_one_audio_frame(SakerFFContext *ctx, SakerFFPacket *out_pkt) {
    if (!ctx->audio_dec || !ctx->swr) return false;
    int rc = p_avcodec_receive_frame(ctx->audio_dec, ctx->frame);
    if (rc < 0) {
        ctx->draining_audio = false;
        return false;
    }
    AVStream *ast = ctx->fmt->streams[ctx->audio_stream_idx];
    int64_t delay = p_swr_get_delay(ctx->swr, ctx->audio_dec->sample_rate > 0 ? ctx->audio_dec->sample_rate : 48000);
    int max_out = (int)(((int64_t)ctx->frame->nb_samples + delay) * ctx->out_sample_rate / (ctx->audio_dec->sample_rate > 0 ? ctx->audio_dec->sample_rate : 48000)) + 256;
    if (max_out > ctx->pcm_buf_frames) {
        float *grown = realloc(ctx->pcm_buf, (size_t)max_out * 2 * sizeof(float));
        if (!grown) {
            p_av_frame_unref(ctx->frame);
            return false;
        }
        ctx->pcm_buf = grown;
        ctx->pcm_buf_frames = max_out;
    }
    uint8_t *out_planes[1] = { (uint8_t *)ctx->pcm_buf };
    int converted = p_swr_convert(
        ctx->swr,
        out_planes,
        ctx->pcm_buf_frames,
        (const uint8_t * const *)ctx->frame->extended_data,
        ctx->frame->nb_samples
    );
    double pts = ts_to_secs(ctx->frame->best_effort_timestamp, ast->time_base);
    p_av_frame_unref(ctx->frame);
    if (converted <= 0) {
        return false;
    }
    out_pkt->kind = SAKER_FF_PKT_AUDIO;
    out_pkt->data = (const uint8_t *)ctx->pcm_buf;
    out_pkt->size = converted * 2 * (int32_t)sizeof(float);
    out_pkt->pts_secs = pts;
    out_pkt->dts_secs = pts;
    out_pkt->duration_secs = (double)converted / (double)ctx->out_sample_rate;
    out_pkt->is_keyframe = true;
    out_pkt->pcm_frames = converted;
    out_pkt->pcm_sample_rate = ctx->out_sample_rate;
    out_pkt->pcm_channels = 2;
    return true;
}

static bool drain_swr_tail(SakerFFContext *ctx, SakerFFPacket *out_pkt) {
    if (!ctx->swr || !ctx->audio_dec) return false;
    int max_out = 2048;
    if (max_out > ctx->pcm_buf_frames) {
        float *grown = realloc(ctx->pcm_buf, (size_t)max_out * 2 * sizeof(float));
        if (!grown) return false;
        ctx->pcm_buf = grown;
        ctx->pcm_buf_frames = max_out;
    }
    uint8_t *out_planes[1] = { (uint8_t *)ctx->pcm_buf };
    int converted = p_swr_convert(ctx->swr, out_planes, max_out, NULL, 0);
    if (converted <= 0) {
        ctx->swr_draining = false;
        return false;
    }
    out_pkt->kind = SAKER_FF_PKT_AUDIO;
    out_pkt->data = (const uint8_t *)ctx->pcm_buf;
    out_pkt->size = converted * 2 * (int32_t)sizeof(float);
    out_pkt->pts_secs = -1.0;
    out_pkt->dts_secs = -1.0;
    out_pkt->duration_secs = (double)converted / (double)ctx->out_sample_rate;
    out_pkt->is_keyframe = true;
    out_pkt->pcm_frames = converted;
    out_pkt->pcm_sample_rate = ctx->out_sample_rate;
    out_pkt->pcm_channels = 2;
    return true;
}

SakerFFPacketKind saker_ff_read_next(SakerFFContext *ctx, SakerFFPacket *out_pkt) {
    if (!ctx || !out_pkt) return SAKER_FF_PKT_ERROR;
    memset(out_pkt, 0, sizeof(*out_pkt));

    if (ctx->swr_draining) {
        if (drain_swr_tail(ctx, out_pkt)) {
            return SAKER_FF_PKT_AUDIO;
        }
        out_pkt->kind = SAKER_FF_PKT_EOF;
        return SAKER_FF_PKT_EOF;
    }

    if (ctx->draining_audio) {
        if (drain_one_audio_frame(ctx, out_pkt)) {
            return SAKER_FF_PKT_AUDIO;
        }
        if (ctx->has_pending_audio_pkt && ctx->audio_dec) {
            ctx->has_pending_audio_pkt = false;
            if (p_avcodec_send_packet(ctx->audio_dec, ctx->pkt) >= 0) {
                ctx->draining_audio = true;
                if (drain_one_audio_frame(ctx, out_pkt)) {
                    return SAKER_FF_PKT_AUDIO;
                }
            }
        }
        if (ctx->eof_flushing) {
            ctx->swr_draining = true;
            if (drain_swr_tail(ctx, out_pkt)) {
                return SAKER_FF_PKT_AUDIO;
            }
            out_pkt->kind = SAKER_FF_PKT_EOF;
            return SAKER_FF_PKT_EOF;
        }
    }

    while (true) {
        p_av_packet_unref(ctx->pkt);
        int rc = p_av_read_frame(ctx->fmt, ctx->pkt);
        if (rc < 0) {
            if (ctx->audio_dec && !ctx->eof_flushing) {
                ctx->eof_flushing = true;
                (void)p_avcodec_send_packet(ctx->audio_dec, NULL);
                ctx->draining_audio = true;
                if (drain_one_audio_frame(ctx, out_pkt)) {
                    return SAKER_FF_PKT_AUDIO;
                }
                ctx->swr_draining = true;
                if (drain_swr_tail(ctx, out_pkt)) {
                    return SAKER_FF_PKT_AUDIO;
                }
            }
            out_pkt->kind = SAKER_FF_PKT_EOF;
            return SAKER_FF_PKT_EOF;
        }
        if (ctx->pkt->stream_index == ctx->video_stream_idx) {
            AVStream *vst = ctx->fmt->streams[ctx->video_stream_idx];
            out_pkt->kind = SAKER_FF_PKT_VIDEO;
            out_pkt->data = ctx->pkt->data;
            out_pkt->size = ctx->pkt->size;
            out_pkt->pts_secs = ts_to_secs(ctx->pkt->pts, vst->time_base);
            out_pkt->dts_secs = ts_to_secs(ctx->pkt->dts, vst->time_base);
            out_pkt->duration_secs = (ctx->pkt->duration > 0)
                ? ts_to_secs(ctx->pkt->duration, vst->time_base)
                : 0.0;
            out_pkt->is_keyframe = (ctx->pkt->flags & AV_PKT_FLAG_KEY) != 0;
            return SAKER_FF_PKT_VIDEO;
        }
        if (ctx->pkt->stream_index == ctx->audio_stream_idx && ctx->audio_dec) {
            int send_rc = p_avcodec_send_packet(ctx->audio_dec, ctx->pkt);
            if (send_rc == AVERROR(EAGAIN)) {
                ctx->has_pending_audio_pkt = true;
                ctx->draining_audio = true;
                if (drain_one_audio_frame(ctx, out_pkt)) {
                    return SAKER_FF_PKT_AUDIO;
                }
                ctx->has_pending_audio_pkt = false;
                send_rc = p_avcodec_send_packet(ctx->audio_dec, ctx->pkt);
            }
            if (send_rc >= 0) {
                ctx->draining_audio = true;
                if (drain_one_audio_frame(ctx, out_pkt)) {
                    return SAKER_FF_PKT_AUDIO;
                }
            }
        }
    }
}

bool saker_ff_seek(SakerFFContext *ctx, double target_secs) {
    if (!ctx || !ctx->fmt) return false;
    int64_t ts = (int64_t)(target_secs * (double)AV_TIME_BASE);
    if (ts < 0) ts = 0;
    int rc = p_av_seek_frame(ctx->fmt, -1, ts, AVSEEK_FLAG_BACKWARD);
    if (ctx->audio_dec) {
        p_avcodec_flush_buffers(ctx->audio_dec);
    }
    if (ctx->swr) {
        (void)p_swr_init(ctx->swr);
    }
    ctx->draining_audio = false;
    ctx->eof_flushing = false;
    ctx->swr_draining = false;
    ctx->has_pending_audio_pkt = false;
    return rc >= 0;
}

bool saker_ff_select_audio(SakerFFContext *ctx, int32_t stream_index) {
    if (!ctx || !ctx->fmt) return false;
    return open_audio_decoder(ctx, stream_index);
}

void saker_ff_close(SakerFFContext *ctx) {
    if (!ctx) return;
    if (ctx->audio_dec) p_avcodec_free_context(&ctx->audio_dec);
    if (ctx->swr) p_swr_free(&ctx->swr);
    if (ctx->pkt) p_av_packet_free(&ctx->pkt);
    if (ctx->frame) p_av_frame_free(&ctx->frame);
    if (ctx->fmt) p_avformat_close_input(&ctx->fmt);
    free(ctx->video_extradata);
    free(ctx->pcm_buf);
    free(ctx);
}

#else

bool saker_ff_load(const char *frameworks_dir) { (void)frameworks_dir; return false; }
bool saker_ff_is_available(void) { return false; }
SakerFFContext *saker_ff_open(const char *path, SakerFFStreamInfo *out_info) { (void)path; (void)out_info; return NULL; }
SakerFFPacketKind saker_ff_read_next(SakerFFContext *ctx, SakerFFPacket *out_pkt) { (void)ctx; (void)out_pkt; return SAKER_FF_PKT_ERROR; }
bool saker_ff_seek(SakerFFContext *ctx, double target_secs) { (void)ctx; (void)target_secs; return false; }
bool saker_ff_select_audio(SakerFFContext *ctx, int32_t stream_index) { (void)ctx; (void)stream_index; return false; }
void saker_ff_close(SakerFFContext *ctx) { (void)ctx; }

#endif
