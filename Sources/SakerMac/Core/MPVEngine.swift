import Foundation
import CMPV

public struct PlaybackState {
    public var filePath: String = ""
    public var title: String = ""
    public var isAudioOnly: Bool = false
    public var isPaused: Bool = true
    public var isMuted: Bool = false
    public var position: Double = 0.0
    public var duration: Double = 0.0
    public var volume: Double = 100.0
    public var speed: Double = 1.0
    public var videoWidth: Int = 0
    public var videoHeight: Int = 0
    public var videoCodec: String = ""
    public var audioCodec: String = ""
    public var hwdecCurrent: String = ""
    public var colorPrimaries: String = ""
    public var colorGamma: String = ""
    public var fps: Double = 0.0
    public var subDelay: Double = 0.0
    public var tracks: [MediaTrack] = []
    public var chapters: [ChapterItem] = []

    public var isHDR: Bool {
        let g = colorGamma.lowercased()
        let p = colorPrimaries.lowercased()
        return g.contains("pq") || g.contains("hlg") || g.contains("dovi") || p.contains("2020")
    }

    public var formatBadges: [String] {
        var badges: [String] = []
        if videoWidth >= 7000 { badges.append("8K") }
        else if videoWidth >= 3600 { badges.append("4K") }
        else if videoHeight >= 1000 { badges.append("1080p") }

        let g = colorGamma.lowercased()
        if g.contains("dovi") || g.contains("dolby") { badges.append("Dolby Vision") }
        else if g.contains("hlg") { badges.append("HLG") }
        else if g.contains("pq") || isHDR { badges.append("HDR10") }

        let ac = audioCodec.lowercased()
        if ac.contains("truehd") { badges.append("TrueHD") }
        else if ac.contains("eac3") { badges.append("DD+") }
        else if ac.contains("dts") { badges.append("DTS") }
        else if ac.contains("flac") { badges.append("FLAC") }

        if !hwdecCurrent.isEmpty && hwdecCurrent != "no" {
            badges.append("VideoToolbox")
        }
        return badges
    }
}

public protocol MPVEngineDelegate: AnyObject {
    func mpvEngineDidUpdateState(_ engine: MPVEngine, state: PlaybackState)
    func mpvEngineDidLoadFile(_ engine: MPVEngine, state: PlaybackState)
    func mpvEngineDidEndFile(_ engine: MPVEngine, eofReached: Bool)
    func mpvEngineDidFail(_ engine: MPVEngine, message: String)
}

public final class MPVEngine {
    public weak var delegate: MPVEngineDelegate?
    public private(set) var state = PlaybackState()
    public private(set) var handle: OpaquePointer?

    private let lock = NSLock()
    private var eventThread: Thread?
    private var shuttingDown = false
    private var lastReportedTime: Double = -1.0

    public init() throws {
        var errBuf = [CChar](repeating: 0, count: 512)
        let bundleFrameworks = Bundle.main.privateFrameworksPath.map { "\($0)/libmpv.2.dylib" } ?? ""
        let loaded = bundleFrameworks.withCString { cPath in
            saker_mpv_load(cPath, &errBuf, errBuf.count)
        }
        guard loaded else {
            let msg = String(cString: errBuf)
            throw NSError(domain: "SakerMPV", code: 1, userInfo: [NSLocalizedDescriptionKey: msg])
        }

        guard let h = saker_mpv_create() else {
            throw NSError(domain: "SakerMPV", code: 2, userInfo: [NSLocalizedDescriptionKey: "mpv_create failed"])
        }
        self.handle = h

        // Core IINA-grade macOS Apple Silicon configuration:
        // vo=libmpv renders into our native CAOpenGLLayer with VideoToolbox zero-copy decode.
        setOption("vo", "libmpv")
        setOption("ao", "coreaudio")
        setOption("hwdec", SakerPreferences.shared.hwdecEnabled ? "videotoolbox" : "no")
        setOption("hwdec-codecs", "all")
        setOption("target-colorspace-hint", "yes")
        setOption("keep-open", "yes")
        setOption("idle", "yes")
        setOption("osd-level", "0")
        setOption("osc", "no")
        setOption("input-default-bindings", "no")
        setOption("input-vo-keyboard", "no")
        setOption("cache", "auto")
        setOption("demuxer-max-bytes", "384MiB")
        setOption("demuxer-max-back-bytes", "96MiB")
        setOption("vd-lavc-threads", "0")
        setOption("vd-lavc-dr", "yes")
        setOption("deband", SakerPreferences.shared.debandEnabled ? "yes" : "no")
        setOption("volume", String(format: "%.0f", SakerPreferences.shared.volume))
        setOption("volume-max", "150")
        setOption("slang", "zh,zh-CN,chi,zho,chs,sc,en")
        setOption("alang", "zh,zh-CN,chi,zho,jpn,ja,en")
        setOption("sub-auto", "fuzzy")
        setOption("sub-use-margins", "yes")
        setOption("sub-ass-force-margins", "yes")
        setOption("sub-back-color", "#00000000")
        setOption("sub-border-color", "#D8000000")
        setOption("sub-shadow-color", "#99000000")
        setOption("sub-margin-y", "8")
        setOption("sub-scale", String(format: "%.2f", SakerPreferences.shared.subScale))
        setOption("sub-pos", "\(SakerPreferences.shared.subPos)")

        let rc = saker_mpv_initialize(h)
        guard rc >= 0 else {
            let err = String(cString: saker_mpv_error_string(rc))
            saker_mpv_terminate_destroy(h)
            self.handle = nil
            throw NSError(domain: "SakerMPV", code: Int(rc), userInfo: [NSLocalizedDescriptionKey: "mpv_initialize: \(err)"])
        }

        // Observe key properties
        observe("time-pos", format: MPV_FORMAT_DOUBLE, id: 1)
        observe("duration", format: MPV_FORMAT_DOUBLE, id: 2)
        observe("pause", format: MPV_FORMAT_FLAG, id: 3)
        observe("volume", format: MPV_FORMAT_DOUBLE, id: 4)
        observe("mute", format: MPV_FORMAT_FLAG, id: 5)
        observe("speed", format: MPV_FORMAT_DOUBLE, id: 6)
        observe("sub-delay", format: MPV_FORMAT_DOUBLE, id: 7)

        startEventLoop()
    }

    deinit {
        shutdown()
    }

    public func shutdown() {
        lock.lock()
        if shuttingDown {
            lock.unlock()
            return
        }
        shuttingDown = true
        let h = handle
        lock.unlock()
        if let h {
            saker_mpv_wakeup(h)
        }
    }

    public func destroyHandle() {
        lock.lock()
        let h = handle
        handle = nil
        shuttingDown = true
        lock.unlock()
        if let h {
            saker_mpv_terminate_destroy(h)
        }
    }

    private func setOption(_ name: String, _ value: String) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            value.withCString { v in
                saker_mpv_set_option_string(h, n, v)
            }
        }
    }

    private func observe(_ name: String, format: mpv_format, id: UInt64) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            saker_mpv_observe_property(h, id, n, format)
        }
    }

    public func command(_ args: [String]) {
        guard let h = handle else { return }
        let cStrings = args.map { strdup($0) }
        defer { cStrings.forEach { free($0) } }
        var ptrs: [UnsafePointer<CChar>?] = cStrings.map { UnsafePointer($0) }
        ptrs.append(nil)
        ptrs.withUnsafeMutableBufferPointer { buf in
            _ = saker_mpv_command_async(h, 0, buf.baseAddress)
        }
    }

    public func setPropertyString(_ name: String, _ value: String) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            value.withCString { v in
                saker_mpv_set_property_string(h, n, v)
            }
        }
    }

    public func setPropertyDouble(_ name: String, _ value: Double) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            saker_mpv_set_property_double(h, n, value)
        }
    }

    public func setPropertyInt(_ name: String, _ value: Int64) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            saker_mpv_set_property_int64(h, n, value)
        }
    }

    public func setPropertyFlag(_ name: String, _ value: Bool) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            saker_mpv_set_property_flag(h, n, value ? 1 : 0)
        }
    }

    public func getPropertyString(_ name: String) -> String? {
        guard let h = handle else { return nil }
        guard let ptr = name.withCString({ saker_mpv_get_property_string(h, $0) }) else { return nil }
        defer { saker_mpv_free(ptr) }
        return String(cString: ptr)
    }

    public func getPropertyDouble(_ name: String) -> Double? {
        guard let h = handle else { return nil }
        var out: Double = 0
        let rc = name.withCString { saker_mpv_get_property_double(h, $0, &out) }
        return rc >= 0 ? out : nil
    }

    public func getPropertyInt(_ name: String) -> Int64? {
        guard let h = handle else { return nil }
        var out: Int64 = 0
        let rc = name.withCString { saker_mpv_get_property_int64(h, $0, &out) }
        return rc >= 0 ? out : nil
    }

    // MARK: - Playback Controls

    public func loadFile(_ path: String, startSeconds: Double? = nil) {
        state.filePath = path
        state.title = URL(fileURLWithPath: path).lastPathComponent
        state.isAudioOnly = SakerMediaRules.isAudioPath(path)
        state.position = startSeconds ?? 0.0

        if let start = startSeconds, start >= 3.0 {
            setPropertyString("hr-seek", "no")
            setPropertyString("start", String(format: "%.3f", start))
        } else {
            setPropertyString("start", "none")
        }
        setPropertyFlag("pause", false)
        command(["loadfile", path, "replace"])
    }

    public func stop() {
        command(["stop"])
        state.isPaused = true
        state.position = 0
        state.duration = 0
        state.filePath = ""
    }

    public func togglePause() {
        let next = !state.isPaused
        state.isPaused = next
        setPropertyFlag("pause", next)
    }

    public func setPaused(_ paused: Bool) {
        state.isPaused = paused
        setPropertyFlag("pause", paused)
    }

    public func seek(to seconds: Double, exact: Bool = false) {
        let clamped = max(0.0, min(seconds, max(state.duration, seconds)))
        state.position = clamped
        command(["seek", String(format: "%.3f", clamped), exact ? "absolute+exact" : "absolute+keyframes"])
    }

    public func seekRelative(_ delta: Double) {
        command(["seek", String(format: "%.2f", delta), "relative"])
    }

    public func setVolume(_ vol: Double) {
        let clamped = min(max(vol, 0.0), 150.0)
        state.volume = clamped
        SakerPreferences.shared.volume = clamped
        setPropertyDouble("volume", clamped)
    }

    public func toggleMute() {
        let next = !state.isMuted
        state.isMuted = next
        setPropertyFlag("mute", next)
    }

    public func setSpeed(_ speed: Double) {
        let clamped = min(max(speed, 0.25), 4.0)
        state.speed = clamped
        setPropertyDouble("speed", clamped)
    }

    public func setHwdec(_ enabled: Bool) {
        SakerPreferences.shared.hwdecEnabled = enabled
        setPropertyString("hwdec", enabled ? "videotoolbox" : "no")
    }

    public func setDeband(_ enabled: Bool) {
        SakerPreferences.shared.debandEnabled = enabled
        setPropertyString("deband", enabled ? "yes" : "no")
    }

    public func setSubScale(_ scale: Double) {
        let clamped = min(max(scale, 0.45), 2.0)
        SakerPreferences.shared.subScale = clamped
        setPropertyDouble("sub-scale", clamped)
    }

    public func setSubPos(_ pos: Int) {
        let clamped = min(max(pos, 50), 135)
        SakerPreferences.shared.subPos = clamped
        setPropertyInt("sub-pos", Int64(clamped))
    }

    public func setSubMarginY(_ margin: Int) {
        setPropertyInt("sub-margin-y", Int64(max(0, margin)))
    }

    public func setSubDelay(_ delay: Double) {
        state.subDelay = delay
        setPropertyDouble("sub-delay", delay)
    }

    public func selectAudioTrack(_ id: Int64) {
        setPropertyString("aid", id <= 0 ? "no" : "\(id)")
        refreshTracksAndChapters()
    }

    public func selectSubtitleTrack(_ id: Int64) {
        setPropertyString("sid", id <= 0 ? "no" : "\(id)")
        refreshTracksAndChapters()
        if SakerPreferences.shared.subAutoFit {
            applyAutoSubtitleFit(winW: 1920, winH: 1080)
        }
    }

    public func addSubtitleFile(_ path: String) {
        command(["sub-add", path, "select"])
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { [weak self] in
            self?.refreshTracksAndChapters()
            if SakerPreferences.shared.subAutoFit {
                self?.applyAutoSubtitleFit(winW: 1920, winH: 1080)
            }
        }
    }

    public func activeSubtitleIsBitmap() -> Bool {
        if let codec = getPropertyString("current-tracks/sub/codec"), !codec.isEmpty {
            return SakerMediaRules.isBitmapSubtitleCodec(codec)
        }
        if let active = state.tracks.first(where: { $0.kind == "sub" && $0.selected }) {
            return SakerMediaRules.isBitmapSubtitleCodec(active.codec)
        }
        return false
    }

    @discardableResult
    public func applyAutoSubtitleFit(winW: Double, winH: Double) -> SubtitleAutoFitResult {
        let isBitmap = activeSubtitleIsBitmap()
        let fit = SakerMediaRules.computeAutoLetterboxSubtitle(
            winW: winW,
            winH: winH,
            vidW: state.videoWidth,
            vidH: state.videoHeight,
            isBitmapSub: isBitmap
        )
        setSubScale(fit.scale)
        setSubPos(fit.pos)
        setSubMarginY(fit.marginY)
        return fit
    }

    public func refreshTracksAndChapters() {
        let trackCount = Int(min(max(getPropertyInt("track-list/count") ?? 0, 0), 64))
        var tracks: [MediaTrack] = []
        for i in 0..<trackCount {
            let kind = getPropertyString("track-list/\(i)/type") ?? ""
            guard kind == "audio" || kind == "sub" else { continue }
            let id = getPropertyInt("track-list/\(i)/id") ?? 0
            let title = getPropertyString("track-list/\(i)/title") ?? ""
            let lang = getPropertyString("track-list/\(i)/lang") ?? ""
            let codec = getPropertyString("track-list/\(i)/codec") ?? ""
            let selected = (getPropertyString("track-list/\(i)/selected") ?? "") == "yes"
            tracks.append(MediaTrack(id: id, kind: kind, title: title, lang: lang, codec: codec, selected: selected))
        }
        state.tracks = tracks

        let chapCount = Int(min(max(getPropertyInt("chapter-list/count") ?? 0, 0), 128))
        var chapters: [ChapterItem] = []
        for i in 0..<chapCount {
            let title = getPropertyString("chapter-list/\(i)/title") ?? "Chapter \(i + 1)"
            let start = getPropertyDouble("chapter-list/\(i)/time") ?? 0.0
            chapters.append(ChapterItem(id: i, title: title, startSeconds: start))
        }
        state.chapters = chapters
    }

    private func refreshStreamMetadata() {
        state.videoWidth = Int(getPropertyInt("video-params/w") ?? getPropertyInt("width") ?? 0)
        state.videoHeight = Int(getPropertyInt("video-params/h") ?? getPropertyInt("height") ?? 0)
        state.videoCodec = getPropertyString("video-codec") ?? ""
        state.audioCodec = getPropertyString("audio-codec-name") ?? ""
        state.hwdecCurrent = getPropertyString("hwdec-current") ?? ""
        state.colorPrimaries = getPropertyString("video-params/primaries") ?? ""
        state.colorGamma = getPropertyString("video-params/gamma") ?? ""
        state.fps = getPropertyDouble("estimated-vf-fps") ?? getPropertyDouble("container-fps") ?? 0.0
        state.duration = getPropertyDouble("duration") ?? state.duration
        state.isAudioOnly = (state.videoWidth == 0 && state.videoHeight == 0) || SakerMediaRules.isAudioPath(state.filePath)
        refreshTracksAndChapters()
    }

    // MARK: - Event Loop

    private func startEventLoop() {
        let thread = Thread { [weak self] in
            self?.runEventLoop()
        }
        thread.name = "saker-mpv-events"
        thread.qualityOfService = .userInitiated
        self.eventThread = thread
        thread.start()
    }

    private func runEventLoop() {
        while true {
            lock.lock()
            let stop = shuttingDown
            let h = handle
            lock.unlock()
            if stop || h == nil { break }

            guard let evPtr = saker_mpv_wait_event(h, 0.25) else { continue }
            let ev = evPtr.pointee

            switch ev.event_id {
            case MPV_EVENT_NONE:
                continue
            case MPV_EVENT_SHUTDOWN:
                return
            case MPV_EVENT_FILE_LOADED:
                // Clear resume start option so subsequent seeks work cleanly
                setPropertyString("start", "none")
                setPropertyString("hr-seek", "yes")
                refreshStreamMetadata()
                if SakerPreferences.shared.subAutoFit && !state.isAudioOnly {
                    _ = applyAutoSubtitleFit(winW: 1920, winH: 1080)
                }
                let snap = state
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    self.delegate?.mpvEngineDidLoadFile(self, state: snap)
                }
            case MPV_EVENT_END_FILE:
                var isEOF = false
                if let data = ev.data {
                    let endInfo = data.assumingMemoryBound(to: mpv_event_end_file.self).pointee
                    isEOF = (endInfo.reason == 0)
                }
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    self.delegate?.mpvEngineDidEndFile(self, eofReached: isEOF)
                }
            case MPV_EVENT_PROPERTY_CHANGE:
                guard let data = ev.data else { continue }
                let prop = data.assumingMemoryBound(to: mpv_event_property.self).pointee
                var shouldNotify = false
                switch ev.reply_userdata {
                case 1: // time-pos
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        let val = p.assumingMemoryBound(to: Double.self).pointee
                        state.position = val
                        if abs(val - lastReportedTime) >= 0.15 {
                            lastReportedTime = val
                            shouldNotify = true
                        }
                    }
                case 2: // duration
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        state.duration = p.assumingMemoryBound(to: Double.self).pointee
                        shouldNotify = true
                    }
                case 3: // pause
                    if prop.format == MPV_FORMAT_FLAG, let p = prop.data {
                        state.isPaused = (p.assumingMemoryBound(to: Int32.self).pointee != 0)
                        shouldNotify = true
                    }
                case 4: // volume
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        state.volume = p.assumingMemoryBound(to: Double.self).pointee
                        shouldNotify = true
                    }
                case 5: // mute
                    if prop.format == MPV_FORMAT_FLAG, let p = prop.data {
                        state.isMuted = (p.assumingMemoryBound(to: Int32.self).pointee != 0)
                        shouldNotify = true
                    }
                case 6: // speed
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        state.speed = p.assumingMemoryBound(to: Double.self).pointee
                        shouldNotify = true
                    }
                case 7: // sub-delay
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        state.subDelay = p.assumingMemoryBound(to: Double.self).pointee
                        shouldNotify = true
                    }
                default:
                    break
                }
                if shouldNotify {
                    let snap = state
                    DispatchQueue.main.async { [weak self] in
                        guard let self else { return }
                        self.delegate?.mpvEngineDidUpdateState(self, state: snap)
                    }
                }
            default:
                break
            }
        }
    }
}
