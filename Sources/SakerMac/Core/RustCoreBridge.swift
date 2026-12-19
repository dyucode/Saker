import Foundation
import CSakerCore

public struct RustAudioSnapshot: Equatable {
    public let active: Bool
    public let paused: Bool
    public let eof: Bool
    public let position: Double
    public let duration: Double
    public let sampleRate: UInt32
    public let deviceRate: UInt32
    public let channels: UInt32
    public let bitsPerSample: UInt32
    public let underruns: UInt64
    public let exclusiveActive: Bool
    public let bitExact: Bool
    public let backendAuHal: Bool
    public let trackGeneration: UInt64
    public let codec: String
    public let currentPath: String
    public let trackTitle: String
    public let trackArtist: String
    public let trackAlbum: String
    public let lyricLine: String
    public let lyricTranslation: String
}

public struct RustPeqState: Equatable {
    public let enabled: Bool
    public let preampDb: Float
    public let bandFreqs: [Float]
    public let bandGains: [Float]
    public let presetName: String
}

public struct RustVisualizerSnapshot: Equatable {
    public let bands: [Float]
    public let vuLeft: Float
    public let vuRight: Float
}

public struct SyncedLyricLine: Equatable {
    public let timeSeconds: Double
    public let text: String
    public let translation: String
}

public struct CueTrackItem: Identifiable, Equatable {
    public let id: UInt32
    public var number: UInt32 { id }
    public let title: String
    public let performer: String
    public let startSeconds: Double
}

public struct CueSheetData: Equatable {
    public let albumTitle: String
    public let albumPerformer: String
    public let audioPath: String
    public let tracks: [CueTrackItem]
}

private func decodeFixedCString<T>(_ tuple: T) -> String {
    withUnsafeBytes(of: tuple) { buf -> String in
        let bytes = buf.prefix { $0 != 0 }
        return String(decoding: bytes, as: UTF8.self)
    }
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

    public static func parseCueFile(_ path: String) -> CueSheetData? {
        var raw = SakerCoreCueSheet()
        let ok = path.withCString { cPath in
            saker_core_parse_cue_file(cPath, &raw)
        }
        guard ok, raw.track_count > 0 else { return nil }
        let albumTitle = decodeFixedCString(raw.album_title)
        let albumPerformer = decodeFixedCString(raw.album_performer)
        let audioPath = decodeFixedCString(raw.audio_path)

        let count = Int(min(raw.track_count, 64))
        var tracks: [CueTrackItem] = []
        tracks.reserveCapacity(count)
        withUnsafeBytes(of: raw.tracks) { rawBuf in
            let typed = rawBuf.bindMemory(to: SakerCoreCueTrack.self)
            for i in 0..<min(count, typed.count) {
                let t = typed[i]
                tracks.append(
                    CueTrackItem(
                        id: t.number,
                        title: decodeFixedCString(t.title),
                        performer: decodeFixedCString(t.performer),
                        startSeconds: t.start_secs
                    )
                )
            }
        }
        return CueSheetData(
            albumTitle: albumTitle,
            albumPerformer: albumPerformer,
            audioPath: audioPath,
            tracks: tracks
        )
    }
}

/// Pure-Rust Apple Silicon NEON + `CoreAudio` HAL Hi-Fi Audio Controller (`libsaker_core.a`).
public final class RustAudioController {
    private var handle: OpaquePointer?

    public init() {
        self.handle = saker_core_audio_create()
        let prefs = SakerPreferences.shared
        setVolume(prefs.volume)
        setExclusive(prefs.dacExclusiveMode)
        setReplayGainMode(prefs.replayGainMode)
        setVisualizerEnabled(prefs.visualizerEnabled)
        if !prefs.autoEqProfilePath.isEmpty,
           FileManager.default.fileExists(atPath: prefs.autoEqProfilePath),
           loadAutoEqFile(prefs.autoEqProfilePath) != nil {
            // AutoEQ profile restored cleanly
        } else {
            setPeqPreset(prefs.peqPreset)
        }
        setCrossfeed(prefs.crossfeedEnabled)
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

    public func queueNext(path: String) {
        guard let h = handle else { return }
        path.withCString { cPath in
            saker_core_audio_queue_next(h, cPath)
        }
    }

    public func clearNext() {
        guard let h = handle else { return }
        saker_core_audio_clear_next(h)
    }

    public func syncedLyrics() -> [SyncedLyricLine] {
        guard let h = handle else { return [] }
        let count = Int(saker_core_audio_get_lyrics_count(h))
        guard count > 0 else { return [] }
        var lines: [SyncedLyricLine] = []
        lines.reserveCapacity(count)
        var raw = SakerCoreLyricLine()
        for i in 0..<count {
            if saker_core_audio_get_lyric_line(h, UInt32(i), &raw) {
                lines.append(SyncedLyricLine(
                    timeSeconds: raw.time_secs,
                    text: decodeFixedCString(raw.text),
                    translation: decodeFixedCString(raw.translation)
                ))
            }
        }
        return lines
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

    public func setPeqBand(_ bandIndex: Int, gainDb: Float) {
        guard let h = handle, (0..<10).contains(bandIndex) else { return }
        saker_core_audio_set_peq_band(h, UInt32(bandIndex), min(max(gainDb, -12.0), 12.0))
    }

    public func loadAutoEqFile(_ path: String) -> String? {
        guard let h = handle else { return nil }
        var nameBuf = [UInt8](repeating: 0, count: 64)
        let ok = path.withCString { cPath in
            nameBuf.withUnsafeMutableBufferPointer { buf in
                saker_core_audio_load_autoeq_file(h, cPath, buf.baseAddress, buf.count)
            }
        }
        guard ok else { return nil }
        let bytes = nameBuf.prefix { $0 != 0 }
        return String(decoding: bytes, as: UTF8.self)
    }

    public func peqState() -> RustPeqState? {
        guard let h = handle else { return nil }
        var raw = SakerCorePeqState()
        guard saker_core_audio_get_peq_state(h, &raw) else { return nil }
        let freqs = withUnsafeBytes(of: raw.band_freqs) { Array($0.bindMemory(to: Float.self)) }
        let gains = withUnsafeBytes(of: raw.band_gains) { Array($0.bindMemory(to: Float.self)) }
        return RustPeqState(
            enabled: raw.enabled,
            preampDb: raw.preamp_db,
            bandFreqs: freqs,
            bandGains: gains,
            presetName: decodeFixedCString(raw.preset_name)
        )
    }

    public func setCrossfeed(_ enabled: Bool) {
        guard let h = handle else { return }
        saker_core_audio_set_crossfeed(h, enabled)
    }

    public func setExclusive(_ enabled: Bool) {
        guard let h = handle else { return }
        saker_core_audio_set_exclusive(h, enabled)
    }

    public func setReplayGainMode(_ mode: Int) {
        guard let h = handle else { return }
        saker_core_audio_set_replaygain_mode(h, UInt8(min(max(mode, 0), 2)))
    }

    public func replayGainMode() -> Int {
        guard let h = handle else { return 0 }
        return Int(saker_core_audio_get_replaygain_mode(h))
    }

    public func setVisualizerEnabled(_ enabled: Bool) {
        guard let h = handle else { return }
        saker_core_audio_set_visualizer_enabled(h, enabled)
    }

    public func pollVisualizer() -> RustVisualizerSnapshot? {
        guard let h = handle else { return nil }
        var raw = SakerCoreVisualizerSnapshot()
        guard saker_core_audio_get_visualizer(h, &raw) else { return nil }
        let bands = withUnsafeBytes(of: raw.bands) { Array($0.bindMemory(to: Float.self)) }
        return RustVisualizerSnapshot(bands: bands, vuLeft: raw.vu_left, vuRight: raw.vu_right)
    }

    public func pollSnapshot() -> RustAudioSnapshot? {
        guard let h = handle else { return nil }
        var raw = SakerCoreAudioSnapshot()
        guard saker_core_audio_get_snapshot(h, &raw) else { return nil }

        return RustAudioSnapshot(
            active: raw.active,
            paused: raw.paused,
            eof: raw.eof,
            position: raw.position,
            duration: raw.duration,
            sampleRate: raw.sample_rate,
            deviceRate: raw.device_rate,
            channels: raw.channels,
            bitsPerSample: raw.bits_per_sample,
            underruns: raw.underruns,
            exclusiveActive: raw.exclusive_active,
            bitExact: raw.bit_exact,
            backendAuHal: raw.backend_auhal,
            trackGeneration: raw.track_generation,
            codec: decodeFixedCString(raw.codec),
            currentPath: decodeFixedCString(raw.current_path),
            trackTitle: decodeFixedCString(raw.track_title),
            trackArtist: decodeFixedCString(raw.track_artist),
            trackAlbum: decodeFixedCString(raw.track_album),
            lyricLine: decodeFixedCString(raw.lyric_line),
            lyricTranslation: decodeFixedCString(raw.lyric_translation)
        )
    }
}
