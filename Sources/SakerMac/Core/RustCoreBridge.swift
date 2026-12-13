import Foundation
import CSakerCore

public struct RustAudioSnapshot: Equatable {
    public let active: Bool
    public let paused: Bool
    public let eof: Bool
    public let position: Double
    public let duration: Double
    public let sampleRate: UInt32
    public let channels: UInt32
    public let codec: String
    public let lyricLine: String
    public let lyricTranslation: String
}

public enum RustCoreBridge {
    public static var versionString: String {
        guard let ptr = saker_core_version() else { return "Saker Pure-Rust Core" }
        return String(cString: ptr)
    }

    public static func supportsAudioPath(_ path: String) -> Bool {
        path.withCString { saker_core_supports_audio_path($0) }
    }

    public static func computeAutoLetterboxSubtitle(
        winW: Double,
        winH: Double,
        vidW: Int,
        vidH: Int,
        isBitmapSub: Bool
    ) -> SubtitleAutoFitResult {
        let res = saker_core_compute_sub_autofit(winW, winH, Int32(vidW), Int32(vidH), isBitmapSub)
        return SubtitleAutoFitResult(scale: res.scale, pos: Int(res.pos), marginY: Int(res.margin_y))
    }
}

/// Pure-Rust Apple Silicon NEON + `CoreAudio` Hi-Fi Audio Controller (`libsaker_core.a`).
public final class RustAudioController {
    private var handle: OpaquePointer?

    public init() {
        self.handle = saker_core_audio_create()
        setVolume(SakerPreferences.shared.volume)
        setPeqPreset(SakerPreferences.shared.peqPreset)
        setCrossfeed(SakerPreferences.shared.crossfeedEnabled)
    }

    deinit {
        destroy()
    }

    public func destroy() {
        if let h = handle {
            handle = nil
            saker_core_audio_destroy(h)
        }
    }

    public func load(path: String, startSeconds: Double = 0.0) {
        guard let h = handle else { return }
        path.withCString { cPath in
            saker_core_audio_load(h, cPath, startSeconds)
        }
    }

    public func stop() {
        guard let h = handle else { return }
        saker_core_audio_stop(h)
    }

    public func setPaused(_ paused: Bool) {
        guard let h = handle else { return }
        saker_core_audio_set_paused(h, paused)
    }

    public func seek(to seconds: Double) {
        guard let h = handle else { return }
        saker_core_audio_seek(h, max(0.0, seconds))
    }

    public func setVolume(_ volume: Double) {
        guard let h = handle else { return }
        saker_core_audio_set_volume(h, Float(min(max(volume, 0.0), 150.0)))
    }

    public func setMuted(_ muted: Bool) {
        guard let h = handle else { return }
        saker_core_audio_set_muted(h, muted)
    }

    public func setSpeed(_ speed: Double) {
        guard let h = handle else { return }
        saker_core_audio_set_speed(h, Float(min(max(speed, 0.25), 4.0)))
    }

    public func setPeqPreset(_ presetId: Int) {
        guard let h = handle else { return }
        saker_core_audio_set_peq_preset(h, UInt8(min(max(presetId, 0), 3)))
    }

    public func setCrossfeed(_ enabled: Bool) {
        guard let h = handle else { return }
        saker_core_audio_set_crossfeed(h, enabled)
    }

    public func pollSnapshot() -> RustAudioSnapshot? {
        guard let h = handle else { return nil }
        var raw = SakerCoreAudioSnapshot()
        guard saker_core_audio_get_snapshot(h, &raw) else { return nil }

        let codecStr = withUnsafeBytes(of: raw.codec) { buf -> String in
            let bytes = buf.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }
        let lyricStr = withUnsafeBytes(of: raw.lyric_line) { buf -> String in
            let bytes = buf.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }
        let lyricTrStr = withUnsafeBytes(of: raw.lyric_translation) { buf -> String in
            let bytes = buf.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }

        return RustAudioSnapshot(
            active: raw.active,
            paused: raw.paused,
            eof: raw.eof,
            position: raw.position,
            duration: raw.duration,
            sampleRate: raw.sample_rate,
            channels: raw.channels,
            codec: codecStr,
            lyricLine: lyricStr,
            lyricTranslation: lyricTrStr
        )
    }
}
