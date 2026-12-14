import Foundation
import Metal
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
    public private(set) var handle: OpaquePointer?
    public let isMetalNextActive: Bool
    public let rendererLabel: String

    // Dedicated lock guarding `_state` across main thread & `saker-mpv-events` thread (eliminates Swift ARC data races!)
    private let stateLock = NSLock()
    private var _state = PlaybackState()
    public var state: PlaybackState {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _state
    }

    private func mutateState(_ body: (inout PlaybackState) -> Void) -> PlaybackState {
        stateLock.lock()
        body(&_state)
        let copy = _state
        stateLock.unlock()
        return copy
    }

    private let lifecycleLock = NSLock()
    private let queryQueue = DispatchQueue(label: "saker.mpv.query", qos: .userInitiated)
    private let eventLoopDone = DispatchSemaphore(value: 0)
    private var eventLoopStarted = false
    private var eventThread: Thread?
    private var shuttingDown = false
    private var lastReportedTime: Double = -1.0

    public static func createBestAvailable(
        metalLayerPtr: Int64?,
        preferMetal: Bool,
        ao: String = "coreaudio"
    ) throws -> MPVEngine {
        if preferMetal,
           let ptr = metalLayerPtr,
           ptr != 0,
           MTLCreateSystemDefaultDevice() != nil,
           let metalEngine = try? MPVEngine(vo: "gpu-next", ao: ao, wid: ptr, enableMetalNext: true) {
            return metalEngine
        }
        return try MPVEngine(vo: "libmpv", ao: ao)
    }

    public init(
        vo: String = "libmpv",
        ao: String = "coreaudio",
        wid: Int64? = nil,
        enableMetalNext: Bool = false
    ) throws {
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
        self.isMetalNextActive = enableMetalNext
        if enableMetalNext {
            self.rendererLabel = "Metal EDR (gpu-next · macvk)"
        } else if vo == "libmpv" {
            self.rendererLabel = "OpenGL Core (CAOpenGLLayer)"
        } else {
            self.rendererLabel = "Headless (\(vo))"
        }

        // Core macOS Apple Silicon configuration:
        // - Metal EDR path: `vo=gpu-next` + `macvk` (MoltenVK) bound to `CAMetalLayer` (`wid`) with XDR EDR tone-mapping.
        // - OpenGL fallback path: `vo=libmpv` renders into our native `CAOpenGLLayer` with VideoToolbox zero-copy + EDR.
        if enableMetalNext, let widVal = wid, widVal != 0 {
            let widRc = "wid".withCString { saker_mpv_set_option_int64(h, $0, widVal) }
            let voRc = setOptionChecked("vo", "gpu-next")
            let apiRc = setOptionChecked("gpu-api", "vulkan")
            let ctxRc = setOptionChecked("gpu-context", "macvk")
            if widRc < 0 || voRc < 0 || apiRc < 0 || ctxRc < 0 {
                saker_mpv_terminate_destroy(h)
                self.handle = nil
                throw NSError(
                    domain: "SakerMPV",
                    code: Int(min(voRc, ctxRc)),
                    userInfo: [NSLocalizedDescriptionKey: "Metal EDR gpu-next/macvk not supported by bundled libmpv"]
                )
            }
            setOption("macos-render-timer", "feedback")
        } else {
            setOption("vo", vo)
        }
        setOption("ao", ao)
        setOption("hwdec", SakerPreferences.shared.hwdecEnabled ? "videotoolbox" : "no")
        setOption("hwdec-codecs", "all")
        setOption("target-colorspace-hint", "yes")
        setOption("tone-mapping", "bt.2446a")
        setOption("hdr-compute-peak", "yes")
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

        _ = mutateState { $0.volume = SakerPreferences.shared.volume }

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
        lifecycleLock.lock()
        if shuttingDown {
            lifecycleLock.unlock()
            return
        }
        shuttingDown = true
        let h = handle
        lifecycleLock.unlock()
        if let h {
            saker_mpv_wakeup(h)
        }
    }

    public func destroyHandle() {
        lifecycleLock.lock()
        let h = handle
        let wasStarted = eventLoopStarted
        handle = nil
        eventLoopStarted = false
        shuttingDown = true
        lifecycleLock.unlock()

        if let h {
            // Wake `mpv_wait_event` immediately and wait for the event loop & query queue
            // to exit BEFORE freeing the `mpv_handle` talloc pool (eliminates `ta.c` UAF!).
            saker_mpv_wakeup(h)
            if wasStarted {
                _ = eventLoopDone.wait(timeout: .now() + 2.0)
            }
            queryQueue.sync {}
            saker_mpv_terminate_destroy(h)
        }
    }

    private func currentHandle() -> OpaquePointer? {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        return shuttingDown ? nil : handle
    }

    @discardableResult
    private func setOptionChecked(_ name: String, _ value: String) -> Int32 {
        guard let h = handle else { return -1 }
        return name.withCString { n in
            value.withCString { v in
                saker_mpv_set_option_string(h, n, v)
            }
        }
    }

    private func setOption(_ name: String, _ value: String) {
        _ = setOptionChecked(name, value)
    }

    private func observe(_ name: String, format: mpv_format, id: UInt64) {
        guard let h = handle else { return }
        _ = name.withCString { n in
            saker_mpv_observe_property(h, id, n, format)
        }
    }

    public func command(_ args: [String]) {
        guard let h = currentHandle() else { return }
        let cStrings = args.map { strdup($0) }
        defer { cStrings.forEach { free($0) } }
        var ptrs: [UnsafePointer<CChar>?] = cStrings.map { UnsafePointer($0) }
        ptrs.append(nil)
        ptrs.withUnsafeMutableBufferPointer { buf in
            _ = saker_mpv_command_async(h, 0, buf.baseAddress)
        }
    }

    public func setPropertyString(_ name: String, _ value: String) {
        guard let h = currentHandle() else { return }
        _ = name.withCString { n in
            value.withCString { v in
                saker_mpv_set_property_string_async(h, n, v)
            }
        }
    }

    public func setPropertyDouble(_ name: String, _ value: Double) {
        guard let h = currentHandle() else { return }
        _ = name.withCString { n in
            saker_mpv_set_property_double_async(h, n, value)
        }
    }

    public func setPropertyInt(_ name: String, _ value: Int64) {
        guard let h = currentHandle() else { return }
        _ = name.withCString { n in
            saker_mpv_set_property_int64_async(h, n, value)
        }
    }

    public func setPropertyFlag(_ name: String, _ value: Bool) {
        guard let h = currentHandle() else { return }
        _ = name.withCString { n in
            saker_mpv_set_property_flag_async(h, n, value ? 1 : 0)
        }
    }

    public func getPropertyString(_ name: String) -> String? {
        guard let h = currentHandle() else { return nil }
        guard let ptr = name.withCString({ saker_mpv_get_property_string(h, $0) }) else { return nil }
        defer { saker_mpv_free(ptr) }
        return String(cString: ptr)
    }

    public func getPropertyDouble(_ name: String) -> Double? {
        guard let h = currentHandle() else { return nil }
        var out: Double = 0
        let rc = name.withCString { saker_mpv_get_property_double(h, $0, &out) }
        return rc >= 0 ? out : nil
    }

    public func getPropertyInt(_ name: String) -> Int64? {
        guard let h = currentHandle() else { return nil }
        var out: Int64 = 0
        let rc = name.withCString { saker_mpv_get_property_int64(h, $0, &out) }
        return rc >= 0 ? out : nil
    }

    // MARK: - Playback Controls

    public func loadFile(_ path: String, startSeconds: Double? = nil) {
        _ = mutateState {
            $0.filePath = path
            $0.title = URL(fileURLWithPath: path).lastPathComponent
            $0.isAudioOnly = SakerMediaRules.isAudioPath(path)
            $0.position = startSeconds ?? 0.0
            $0.isPaused = false
        }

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
        _ = mutateState {
            $0.isPaused = true
            $0.position = 0
            $0.duration = 0
            $0.filePath = ""
            $0.tracks = []
            $0.chapters = []
        }
    }

    public func togglePause() {
        let next = !state.isPaused
        _ = mutateState { $0.isPaused = next }
        setPropertyFlag("pause", next)
    }

    public func setPaused(_ paused: Bool) {
        _ = mutateState { $0.isPaused = paused }
        setPropertyFlag("pause", paused)
    }

    public func seek(to seconds: Double, exact: Bool = false) {
        let dur = state.duration
        let clamped = max(0.0, min(seconds, max(dur, seconds)))
        _ = mutateState { $0.position = clamped }
        command(["seek", String(format: "%.3f", clamped), exact ? "absolute+exact" : "absolute+keyframes"])
    }

    public func seekRelative(_ delta: Double) {
        command(["seek", String(format: "%.2f", delta), "relative"])
    }

    public func setVolume(_ vol: Double) {
        let clamped = min(max(vol, 0.0), 150.0)
        _ = mutateState { $0.volume = clamped }
        SakerPreferences.shared.volume = clamped
        setPropertyDouble("volume", clamped)
    }

    public func toggleMute() {
        let next = !state.isMuted
        _ = mutateState { $0.isMuted = next }
        setPropertyFlag("mute", next)
    }

    public func setSpeed(_ speed: Double) {
        let clamped = min(max(speed, 0.25), 4.0)
        _ = mutateState { $0.speed = clamped }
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
        _ = mutateState { $0.subDelay = delay }
        setPropertyDouble("sub-delay", delay)
    }

    public func selectAudioTrack(_ id: Int64) {
        setPropertyString("aid", id <= 0 ? "no" : "\(id)")
        refreshTracksAndChaptersAsync()
    }

    public func selectSubtitleTrack(_ id: Int64, winW: Double = 1920, winH: Double = 1080) {
        setPropertyString("sid", id <= 0 ? "no" : "\(id)")
        queryQueue.async { [weak self] in
            guard let self else { return }
            self.refreshTracksAndChapters()
            if SakerPreferences.shared.subAutoFit {
                _ = self.applyAutoSubtitleFit(winW: winW, winH: winH)
            }
            let snap = self.state
            DispatchQueue.main.async {
                self.delegate?.mpvEngineDidUpdateState(self, state: snap)
            }
        }
    }

    public func addSubtitleFile(_ path: String, winW: Double = 1920, winH: Double = 1080) {
        command(["sub-add", path, "select"])
        queryQueue.asyncAfter(deadline: .now() + 0.35) { [weak self] in
            guard let self else { return }
            self.refreshTracksAndChapters()
            if SakerPreferences.shared.subAutoFit {
                _ = self.applyAutoSubtitleFit(winW: winW, winH: winH)
            }
            let snap = self.state
            DispatchQueue.main.async {
                self.delegate?.mpvEngineDidUpdateState(self, state: snap)
            }
        }
    }

    public func refreshTracksAndChaptersAsync() {
        queryQueue.async { [weak self] in
            guard let self else { return }
            self.refreshTracksAndChapters()
            let snap = self.state
            DispatchQueue.main.async {
                self.delegate?.mpvEngineDidUpdateState(self, state: snap)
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
        let snap = state
        let isBitmap = activeSubtitleIsBitmap()
        let fit = SakerMediaRules.computeAutoLetterboxSubtitle(
            winW: winW,
            winH: winH,
            vidW: snap.videoWidth,
            vidH: snap.videoHeight,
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

        let chapCount = Int(min(max(getPropertyInt("chapter-list/count") ?? 0, 0), 128))
        var chapters: [ChapterItem] = []
        for i in 0..<chapCount {
            let title = getPropertyString("chapter-list/\(i)/title") ?? "Chapter \(i + 1)"
            let start = getPropertyDouble("chapter-list/\(i)/time") ?? 0.0
            chapters.append(ChapterItem(id: i, title: title, startSeconds: start))
        }

        _ = mutateState {
            $0.tracks = tracks
            $0.chapters = chapters
        }
    }

    private func refreshStreamMetadata() -> PlaybackState {
        let vw = Int(getPropertyInt("video-params/w") ?? getPropertyInt("width") ?? 0)
        let vh = Int(getPropertyInt("video-params/h") ?? getPropertyInt("height") ?? 0)
        let vc = getPropertyString("video-codec") ?? ""
        let ac = getPropertyString("audio-codec-name") ?? ""
        let hw = getPropertyString("hwdec-current") ?? ""
        let cp = getPropertyString("video-params/primaries") ?? ""
        let cg = getPropertyString("video-params/gamma") ?? ""
        let fps = getPropertyDouble("estimated-vf-fps") ?? getPropertyDouble("container-fps") ?? 0.0
        let dur = getPropertyDouble("duration") ?? state.duration

        refreshTracksAndChapters()
        return mutateState {
            $0.videoWidth = vw
            $0.videoHeight = vh
            $0.videoCodec = vc
            $0.audioCodec = ac
            $0.hwdecCurrent = hw
            $0.colorPrimaries = cp
            $0.colorGamma = cg
            $0.fps = fps
            $0.duration = dur
            $0.isAudioOnly = (vw == 0 && vh == 0) || SakerMediaRules.isAudioPath($0.filePath)
        }
    }

    // MARK: - Event Loop

    private func startEventLoop() {
        lifecycleLock.lock()
        eventLoopStarted = true
        lifecycleLock.unlock()
        let thread = Thread { [weak self] in
            self?.runEventLoop()
        }
        thread.name = "saker-mpv-events"
        thread.qualityOfService = .userInitiated
        self.eventThread = thread
        thread.start()
    }

    private func runEventLoop() {
        defer { eventLoopDone.signal() }
        while true {
            guard let h = currentHandle() else { break }
            guard let evPtr = saker_mpv_wait_event(h, 0.25) else { continue }
            let ev = evPtr.pointee

            switch ev.event_id {
            case MPV_EVENT_NONE:
                continue
            case MPV_EVENT_SHUTDOWN:
                return
            case MPV_EVENT_FILE_LOADED:
                setPropertyString("start", "none")
                setPropertyString("hr-seek", "yes")
                let snap = refreshStreamMetadata()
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
                var snap = state
                switch ev.reply_userdata {
                case 1:
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        let val = p.assumingMemoryBound(to: Double.self).pointee
                        snap = mutateState { $0.position = val }
                        if abs(val - lastReportedTime) >= 0.15 {
                            lastReportedTime = val
                            shouldNotify = true
                        }
                    }
                case 2:
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        let val = p.assumingMemoryBound(to: Double.self).pointee
                        snap = mutateState { $0.duration = val }
                        shouldNotify = true
                    }
                case 3:
                    if prop.format == MPV_FORMAT_FLAG, let p = prop.data {
                        let val = (p.assumingMemoryBound(to: Int32.self).pointee != 0)
                        snap = mutateState { $0.isPaused = val }
                        shouldNotify = true
                    }
                case 4:
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        let val = p.assumingMemoryBound(to: Double.self).pointee
                        snap = mutateState { $0.volume = val }
                        shouldNotify = true
                    }
                case 5:
                    if prop.format == MPV_FORMAT_FLAG, let p = prop.data {
                        let val = (p.assumingMemoryBound(to: Int32.self).pointee != 0)
                        snap = mutateState { $0.isMuted = val }
                        shouldNotify = true
                    }
                case 6:
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        let val = p.assumingMemoryBound(to: Double.self).pointee
                        snap = mutateState { $0.speed = val }
                        shouldNotify = true
                    }
                case 7:
                    if prop.format == MPV_FORMAT_DOUBLE, let p = prop.data {
                        let val = p.assumingMemoryBound(to: Double.self).pointee
                        snap = mutateState { $0.subDelay = val }
                        shouldNotify = true
                    }
                default:
                    break
                }
                if shouldNotify {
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
