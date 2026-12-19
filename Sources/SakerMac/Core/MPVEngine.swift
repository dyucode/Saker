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
    public var audioSampleRate: UInt32 = 0
    public var hwdecCurrent: String = ""
    public var colorPrimaries: String = ""
    public var colorGamma: String = ""
    public var fps: Double = 0.0
    public var subDelay: Double = 0.0
    public var audioDelay: Double = 0.0
    public var aspectOverride: String = "-1"
    public var videoRotate: Int = 0
    public var videoZoom: Double = 0.0
    public var brightness: Int = 0
    public var contrast: Int = 0
    public var saturation: Int = 0
    public var gamma: Int = 0
    public var abLoopA: Double? = nil
    public var abLoopB: Double? = nil
    public var secondarySubId: Int64 = 0
    public var droppedFrames: Int64 = 0
    public var decoderDroppedFrames: Int64 = 0
    public var videoBitrateKbps: Double = 0.0
    public var audioBitrateKbps: Double = 0.0
    public var avSyncMs: Double = 0.0
    public var cacheDurationSecs: Double = 0.0
    public var currentVO: String = ""
    public var isNetworkStream: Bool = false
    public var timeToFirstFrameMs: Double = 0.0
    public var tracks: [MediaTrack] = []
    public var chapters: [ChapterItem] = []

    public var isHDR: Bool {
        let g = colorGamma.lowercased()
        let p = colorPrimaries.lowercased()
        return g.contains("pq") || g.contains("hlg") || g.contains("dovi") || p.contains("2020")
    }

    /// Minimalist top-right badges: ONLY display active dynamic-range format (`Dolby Vision` / `HDR10` / `HLG`).
    public var formatBadges: [String] {
        let g = colorGamma.lowercased()
        let vc = videoCodec.lowercased()
        if g.contains("dovi") || g.contains("dolby") || vc.contains("dovi") || vc.contains("dolby") {
            return ["Dolby Vision"]
        }
        if g.contains("hlg") || g.contains("arib") {
            return ["HLG"]
        }
        if g.contains("pq") || g.contains("2084") || isHDR {
            return ["HDR10"]
        }
        return []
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
    public var fallbackReason: String?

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

    private static let teardownQueue = DispatchQueue(label: "saker.mpv.teardown", qos: .userInitiated)
    private let lifecycleLock = NSLock()
    private let queryQueue = DispatchQueue(label: "saker.mpv.query", qos: .userInitiated)
    private let eventLoopDone = DispatchSemaphore(value: 0)
    private let inFlightDrained = DispatchSemaphore(value: 0)
    private var retainedMetalLayer: AnyObject?
    private var activeCalls: Int = 0
    private var waitingForDrain = false
    private var eventLoopStarted = false
    private var eventThread: Thread?
    private var shuttingDown = false
    private var lastReportedTime: Double = -1.0
    private var loadGeneration: UInt64 = 0
    private var loadStartTime: CFAbsoluteTime = 0
    private var telemetryInFlight = false

    /// Configures bundled `MoltenVK_icd.json` so self-contained `Saker.app` finds `libMoltenVK.dylib`
    /// on clean user Macs without Homebrew `molten-vk` installed.
    public static func configureBundledVulkanICDIfPresent() {
        guard getenv("VK_ICD_FILENAMES") == nil else { return }
        if let resPath = Bundle.main.resourcePath {
            let bundledICD = "\(resPath)/vulkan/icd.d/MoltenVK_icd.json"
            if FileManager.default.fileExists(atPath: bundledICD) {
                setenv("VK_ICD_FILENAMES", bundledICD, 0)
                return
            }
        }
        let brewICD = "/opt/homebrew/etc/vulkan/icd.d/MoltenVK_icd.json"
        if FileManager.default.fileExists(atPath: brewICD) {
            setenv("VK_ICD_FILENAMES", brewICD, 0)
        }
    }

    public static func createBestAvailable(
        metalLayerPtr: Int64?,
        preferMetal: Bool,
        ao: String = "coreaudio"
    ) throws -> MPVEngine {
        // NOTE: Upstream `libmpv` `gpu-context=macvk` ignores `wid` on macOS and spawns an
        // unembedded standalone `... - mpv` NSWindow without Saker's UI/OSC. Always use
        // 100% embedded `vo=libmpv` (`mpv_render_context` into our `MPVVideoLayer` with optional
        // 16-bit Half-Float EDR surface + Display P3 color space + VideoToolbox hardware decode).
        return try MPVEngine(vo: "libmpv", ao: ao, wid: nil, enableMetalNext: preferMetal)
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
        self.isMetalNextActive = false
        let effectiveVO = (vo == "gpu-next") ? "libmpv" : vo
        if effectiveVO == "libmpv" {
            self.rendererLabel = enableMetalNext
                ? "Embedded GL3 · 16-bit EDR (Display P3)"
                : "Embedded GL3 (Display P3)"
        } else {
            self.rendererLabel = "Headless (\(effectiveVO))"
        }

        setOption("vo", effectiveVO)
        setOption("ao", ao)
        setOption("audio-channels", "auto-safe")
        setOption("keepaspect", "yes")
        setOption("video-unscaled", "no")
        setOption("background-color", "#000000")
        setOption("image-display-duration", "inf")
        setOption("hwdec", SakerPreferences.shared.hwdecEnabled ? "videotoolbox" : "no")
        setOption("hwdec-codecs", "all")
        if effectiveVO == "libmpv" {
            // Start in matched Display P3 sRGB on a 16-bit half-float FBO; `syncColorOutput`
            // dynamically promotes HDR10/DoVi to ITU-R BT.2100 PQ (or HLG) on XDR displays
            // once `mpvEngineDidLoadFile` reports the stream's exact transfer characteristics.
            setOption("fbo-format", "rgba16f")
            setOption("target-prim", "display-p3")
            setOption("target-trc", "srgb")
        }
        setOption("target-colorspace-hint", "yes")
        setOption("tone-mapping", "bt.2446a")
        setOption("hdr-compute-peak", "yes")
        setOption("keep-open", "yes")
        setOption("idle", "yes")
        setOption("osd-level", "0")
        setOption("osc", "no")
        setOption("screenshot-sw", "yes")
        setOption("screenshot-png-compression", "3")
        setOption("input-default-bindings", "no")
        setOption("input-vo-keyboard", "no")
        setOption("cache", "auto")
        setOption("demuxer-max-bytes", "96MiB")
        setOption("demuxer-max-back-bytes", "32MiB")
        setOption("vd-lavc-threads", "0")
        setOption("vd-lavc-dr", "yes")
        setOption("deband", SakerPreferences.shared.debandEnabled ? "yes" : "no")
        let prefs = SakerPreferences.shared
        setOption("volume", String(format: "%.0f", prefs.volume))
        setOption("volume-max", "150")
        setOption("slang", prefs.preferredSubLangs)
        setOption("alang", prefs.preferredAudioLangs)
        setOption("sub-auto", "fuzzy")
        setOption("sub-codepage", "auto")
        setOption("sub-fix-timing", "yes")
        setOption("sub-font", "PingFang SC")
        setOption("sub-spacing", "0.4")
        setOption("sub-blur", "0.15")
        setOption("sub-use-margins", "yes")
        setOption("sub-ass-force-margins", "yes")
        setOption("sub-margin-y", "8")
        setOption("sub-scale", String(format: "%.2f", SakerPreferences.shared.subScale))
        setOption("sub-pos", "\(SakerPreferences.shared.subPos)")
        let initSubStyle = Self.subtitleStyleSpec(for: prefs.subStylePreset)
        setOption("sub-color", initSubStyle.color)
        setOption("sub-border-color", initSubStyle.borderColor)
        setOption("sub-border-size", String(format: "%.1f", initSubStyle.borderSize))
        setOption("sub-shadow-color", initSubStyle.shadowColor)
        setOption("sub-shadow-offset", String(format: "%.1f", initSubStyle.shadowOffset))
        setOption("sub-back-color", initSubStyle.backColor)
        setOption("sub-bold", prefs.subBold ? "yes" : "no")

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
        let metalRef = retainedMetalLayer
        retainedMetalLayer = nil
        handle = nil
        eventLoopStarted = false
        shuttingDown = true
        let needWaitInFlight: Bool
        if activeCalls > 0 {
            waitingForDrain = true
            needWaitInFlight = true
        } else {
            needWaitInFlight = false
        }
        lifecycleLock.unlock()

        if let h {
            // Wake `mpv_wait_event` immediately. NEVER block `Thread.isMainThread` waiting on
            // `libmpv` queues or `mpv_terminate_destroy` (`macvk` / `MacCommon` dispatches
            // synchronously onto `dispatch_get_main_queue()`). Running the unbounded drain on
            // our serial `teardownQueue` ensures stalled NAS reads finish cleanly before free,
            // guaranteeing BOTH zero UAF and zero leaked handles!
            saker_mpv_wakeup(h)
            let eventSem = eventLoopDone
            let inFlightSem = inFlightDrained
            let drainAndDestroy = {
                if wasStarted {
                    eventSem.wait()
                }
                if needWaitInFlight {
                    inFlightSem.wait()
                }
                saker_mpv_terminate_destroy(h)
                _ = metalRef
            }
            if Thread.isMainThread {
                MPVEngine.teardownQueue.async(execute: drainAndDestroy)
            } else {
                drainAndDestroy()
            }
        }
    }

    /// Executes `body` with a pinned `mpv_handle` reference, preventing `destroyHandle()` from
    /// freeing the handle while any C API call is in flight across threads.
    private func withHandle<T>(_ body: (OpaquePointer) -> T) -> T? {
        lifecycleLock.lock()
        guard !shuttingDown, let h = handle else {
            lifecycleLock.unlock()
            return nil
        }
        activeCalls += 1
        lifecycleLock.unlock()

        defer {
            lifecycleLock.lock()
            activeCalls -= 1
            let shouldSignal = waitingForDrain && activeCalls == 0
            if shouldSignal {
                waitingForDrain = false
            }
            lifecycleLock.unlock()
            if shouldSignal {
                inFlightDrained.signal()
            }
        }
        return body(h)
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
        _ = withHandle { h in
            let cStrings = args.map { strdup($0) }
            defer { cStrings.forEach { free($0) } }
            var ptrs: [UnsafePointer<CChar>?] = cStrings.map { UnsafePointer($0) }
            ptrs.append(nil)
            ptrs.withUnsafeMutableBufferPointer { buf in
                _ = saker_mpv_command_async(h, 0, buf.baseAddress)
            }
        }
    }

    public func setPropertyString(_ name: String, _ value: String) {
        _ = withHandle { h in
            _ = name.withCString { n in
                value.withCString { v in
                    saker_mpv_set_property_string_async(h, n, v)
                }
            }
        }
    }

    public func setPropertyDouble(_ name: String, _ value: Double) {
        _ = withHandle { h in
            _ = name.withCString { n in
                saker_mpv_set_property_double_async(h, n, value)
            }
        }
    }

    public func setPropertyInt(_ name: String, _ value: Int64) {
        _ = withHandle { h in
            _ = name.withCString { n in
                saker_mpv_set_property_int64_async(h, n, value)
            }
        }
    }

    public func setPropertyFlag(_ name: String, _ value: Bool) {
        _ = withHandle { h in
            _ = name.withCString { n in
                saker_mpv_set_property_flag_async(h, n, value ? 1 : 0)
            }
        }
    }

    // STRICT INVARIANT: Synchronous `mpv_get_property_*` calls MUST remain `private` and execute
    // ONLY on background worker queues (`queryQueue`) — NEVER on `@MainActor`, preventing 3-way
    // deadlocks with `vo_gpu_next` / `MacCommon` `dispatch_sync(main_queue)`.
    private func getPropertyString(_ name: String) -> String? {
        withHandle { h -> String? in
            guard let ptr = name.withCString({ saker_mpv_get_property_string(h, $0) }) else { return nil }
            defer { saker_mpv_free(ptr) }
            return String(cString: ptr)
        } ?? nil
    }

    private func getPropertyDouble(_ name: String) -> Double? {
        withHandle { h -> Double? in
            var out: Double = 0
            let rc = name.withCString { saker_mpv_get_property_double(h, $0, &out) }
            return rc >= 0 ? out : nil
        } ?? nil
    }

    private func getPropertyInt(_ name: String) -> Int64? {
        withHandle { h -> Int64? in
            var out: Int64 = 0
            let rc = name.withCString { saker_mpv_get_property_int64(h, $0, &out) }
            return rc >= 0 ? out : nil
        } ?? nil
    }

    // MARK: - Playback Controls

    public func loadFile(_ path: String, startSeconds: Double? = nil, isNetworkVolume: Bool = false) {
        lifecycleLock.lock()
        loadGeneration &+= 1
        loadStartTime = CFAbsoluteTimeGetCurrent()
        lifecycleLock.unlock()

        let cleanTitle = SakerMediaRules.parseCleanTitleAndArtist(fromPath: path).title
        _ = mutateState {
            $0.filePath = path
            $0.title = cleanTitle
            $0.isAudioOnly = SakerMediaRules.isAudioPath(path)
            $0.isNetworkStream = isNetworkVolume
            $0.timeToFirstFrameMs = 0
            $0.position = startSeconds ?? 0.0
            $0.isPaused = false
            $0.audioSampleRate = 0
            $0.audioDelay = 0.0
            $0.aspectOverride = "-1"
            $0.videoRotate = 0
            $0.videoZoom = 0.0
            $0.abLoopA = nil
            $0.abLoopB = nil
            $0.tracks = []
            $0.chapters = []
        }

        // Reset per-file transient transforms/delays/A-B loop cleanly (Windows x64 player.rs parity)
        setPropertyDouble("audio-delay", 0.0)
        setPropertyString("video-aspect-override", "-1")
        setPropertyString("video-rotate", "0")
        setPropertyDouble("video-zoom", 0.0)
        setPropertyString("ab-loop-a", "no")
        setPropertyString("ab-loop-b", "no")

        // Build atomic per-file option list (`loadfile <url> replace -1 <opts>`):
        // - Network / SMB NAS Profile: disables directory-wide `sub-auto=fuzzy` SMB stalls,
        //   enables 4 MiB sequential SMB3 stream chunks + 25s / 512 MiB readahead cache, and uses
        //   fast keyframe resume (`hr-seek=no`) for 60–100 GiB 4K UHD Blu-ray Remuxes.
        var fileOpts: [String] = []
        if isNetworkVolume {
            fileOpts.append("sub-auto=exact")
            fileOpts.append("cache=yes")
            fileOpts.append("cache-secs=15")
            fileOpts.append("demuxer-readahead-secs=15")
            fileOpts.append("demuxer-max-bytes=224MiB")
            fileOpts.append("demuxer-max-back-bytes=48MiB")
            fileOpts.append("stream-buffer-size=2MiB")
        } else {
            fileOpts.append("sub-auto=fuzzy")
            fileOpts.append("cache=auto")
            fileOpts.append("demuxer-max-bytes=96MiB")
            fileOpts.append("demuxer-max-back-bytes=32MiB")
            fileOpts.append("stream-buffer-size=512KiB")
        }
        if let start = startSeconds, start >= 3.0 {
            fileOpts.append(String(format: "start=%.3f", start))
            fileOpts.append("hr-seek=no")
        }
        setPropertyFlag("pause", false)
        command(["loadfile", path, "replace", "-1", fileOpts.joined(separator: ",")])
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

    /// Configures real-time GPU scaling / sharpening preset (`0 = Off`, `1 = Cinema Crisp`, `2 = Anime Crisp`).
    public func setVideoShaderPreset(_ preset: Int) {
        switch preset {
        case 1:
            setPropertyString("scale", "ewa_lanczossharp")
            setPropertyString("sharpen", "0.35")
        case 2:
            setPropertyString("scale", "ewa_lanczossharp")
            setPropertyString("sharpen", "0.65")
            setPropertyString("deband", "yes")
        default:
            setPropertyString("scale", "bilinear")
            setPropertyString("sharpen", "0")
            setPropertyString("deband", SakerPreferences.shared.debandEnabled ? "yes" : "no")
        }
    }

    private struct SubtitleStyleSpec {
        let color: String
        let borderColor: String
        let borderSize: Double
        let shadowColor: String
        let shadowOffset: Double
        let backColor: String
    }

    private static func subtitleStyleSpec(for preset: Int) -> SubtitleStyleSpec {
        switch preset {
        case 1: // HDR Soft (~78% luminance — comfortable on 1000-nit XDR HDR10 / Dolby Vision)
            return SubtitleStyleSpec(
                color: "#FFCFD6E0",
                borderColor: "#E0000000",
                borderSize: 2.0,
                shadowColor: "#A0000000",
                shadowOffset: 1.0,
                backColor: "#00000000"
            )
        case 2: // Cinema Gold (classic theater readability on bright scenes)
            return SubtitleStyleSpec(
                color: "#FFFDE047",
                borderColor: "#E6000000",
                borderSize: 2.4,
                shadowColor: "#B0000000",
                shadowOffset: 1.3,
                backColor: "#00000000"
            )
        case 3: // Translucent Glass Box (Apple TV+ crisp backdrop style)
            return SubtitleStyleSpec(
                color: "#FFF8FAFC",
                borderColor: "#00000000",
                borderSize: 0.0,
                shadowColor: "#00000000",
                shadowOffset: 0.0,
                backColor: "#8A0A0C12"
            )
        default: // 0: Cinema White (crisp optical white with refined outline & drop shadow)
            return SubtitleStyleSpec(
                color: "#FFF8FAFC",
                borderColor: "#D8000000",
                borderSize: 2.2,
                shadowColor: "#A8000000",
                shadowOffset: 1.2,
                backColor: "#00000000"
            )
        }
    }

    public func setSubStylePreset(_ preset: Int) {
        let clamped = min(max(preset, 0), 3)
        SakerPreferences.shared.subStylePreset = clamped
        let s = Self.subtitleStyleSpec(for: clamped)
        setPropertyString("sub-color", s.color)
        setPropertyString("sub-border-color", s.borderColor)
        setPropertyDouble("sub-border-size", s.borderSize)
        setPropertyString("sub-shadow-color", s.shadowColor)
        setPropertyDouble("sub-shadow-offset", s.shadowOffset)
        setPropertyString("sub-back-color", s.backColor)
    }

    public func setSubBold(_ bold: Bool) {
        SakerPreferences.shared.subBold = bold
        setPropertyString("sub-bold", bold ? "yes" : "no")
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

    public func setAudioDelay(_ delay: Double) {
        let clamped = min(max((delay * 100.0).rounded() / 100.0, -5.0), 5.0)
        _ = mutateState { $0.audioDelay = clamped }
        setPropertyDouble("audio-delay", clamped)
    }

    public func frameStep(forward: Bool) {
        _ = mutateState { $0.isPaused = true }
        command([forward ? "frame-step" : "frame-back-step"])
    }

    @discardableResult
    public func cycleABLoop() -> (a: Double?, b: Double?) {
        let st = state
        if st.abLoopA == nil {
            let a = max(0.0, st.position)
            _ = mutateState {
                $0.abLoopA = a
                $0.abLoopB = nil
            }
            setPropertyDouble("ab-loop-a", a)
            setPropertyString("ab-loop-b", "no")
            return (a, nil)
        } else if st.abLoopB == nil, let a = st.abLoopA {
            let cur = max(0.0, st.position)
            let lo = min(a, cur)
            let hi = max(a, cur)
            guard hi - lo >= 0.25 else {
                clearABLoop()
                return (nil, nil)
            }
            _ = mutateState {
                $0.abLoopA = lo
                $0.abLoopB = hi
            }
            setPropertyDouble("ab-loop-a", lo)
            setPropertyDouble("ab-loop-b", hi)
            return (lo, hi)
        } else {
            clearABLoop()
            return (nil, nil)
        }
    }

    public func clearABLoop() {
        _ = mutateState {
            $0.abLoopA = nil
            $0.abLoopB = nil
        }
        setPropertyString("ab-loop-a", "no")
        setPropertyString("ab-loop-b", "no")
    }

    public func setAspectRatio(_ ratio: String) {
        _ = mutateState { $0.aspectOverride = ratio }
        setPropertyString("video-aspect-override", ratio)
    }

    @discardableResult
    public func rotateVideoClockwise() -> Int {
        let next = (state.videoRotate + 90) % 360
        _ = mutateState { $0.videoRotate = next }
        setPropertyString("video-rotate", "\(next)")
        return next
    }

    public func setVideoZoom(_ zoom: Double) {
        let clamped = min(max((zoom * 100.0).rounded() / 100.0, -0.5), 1.5)
        _ = mutateState { $0.videoZoom = clamped }
        setPropertyDouble("video-zoom", clamped)
    }

    public func setVideoColorEQ(brightness: Int, contrast: Int, saturation: Int, gamma: Int) {
        let b = min(max(brightness, -50), 50)
        let c = min(max(contrast, -50), 50)
        let s = min(max(saturation, -50), 50)
        let g = min(max(gamma, -50), 50)
        _ = mutateState {
            $0.brightness = b
            $0.contrast = c
            $0.saturation = s
            $0.gamma = g
        }
        setPropertyInt("brightness", Int64(b))
        setPropertyInt("contrast", Int64(c))
        setPropertyInt("saturation", Int64(s))
        setPropertyInt("gamma", Int64(g))
    }

    public func selectAudioTrack(_ id: Int64) {
        setPropertyString("aid", id <= 0 ? "no" : "\(id)")
        refreshTracksAndChaptersAsync()
    }

    public func selectSubtitleTrack(_ id: Int64, winW: Double = 1920, winH: Double = 1080) {
        _ = mutateState { st in
            st.tracks = st.tracks.map { t in
                guard t.kind == "sub" else { return t }
                return MediaTrack(id: t.id, kind: t.kind, title: t.title, lang: t.lang, codec: t.codec, selected: t.id == id)
            }
        }
        setPropertyString("sid", id <= 0 ? "no" : "\(id)")
        if SakerPreferences.shared.subAutoFit {
            _ = applyAutoSubtitleFit(winW: winW, winH: winH)
        }
        refreshTracksAndChaptersAsync()
    }

    public func selectSecondarySubtitleTrack(_ id: Int64) {
        let clean = id <= 0 ? 0 : id
        _ = mutateState { $0.secondarySubId = clean }
        setPropertyString("secondary-sid", clean == 0 ? "no" : "\(clean)")
    }

    public func syncColorOutput(mode: VideoColorOutputMode, edrHeadroom: Double) {
        switch mode {
        case .hdrPQ:
            setPropertyString("target-prim", "bt.2020")
            setPropertyString("target-trc", "pq")
            if edrHeadroom > 1.05 {
                let nits = min(max(Int((edrHeadroom * 203.0).rounded()), 203), 1600)
                setPropertyString("target-peak", "\(nits)")
            } else {
                setPropertyString("target-peak", "auto")
            }
        case .hdrHLG:
            setPropertyString("target-prim", "bt.2020")
            setPropertyString("target-trc", "hlg")
            setPropertyString("target-peak", "auto")
        case .sdrDisplayP3:
            setPropertyString("target-prim", "display-p3")
            setPropertyString("target-trc", "srgb")
            setPropertyString("target-peak", "auto")
        }
    }

    public func syncEDRTargetPeak(edrHeadroom: Double, edrEnabled: Bool = SakerPreferences.shared.metalGpuNextEnabled) {
        let mode: VideoColorOutputMode
        if edrEnabled && edrHeadroom > 1.05 {
            let g = state.colorGamma.lowercased()
            if g.contains("hlg") {
                mode = .hdrHLG
            } else if g.contains("pq") || g.contains("dovi") || g.contains("dolby") {
                mode = .hdrPQ
            } else {
                mode = .sdrDisplayP3
            }
        } else {
            mode = .sdrDisplayP3
        }
        syncColorOutput(mode: mode, edrHeadroom: edrHeadroom)
    }

    public func takeScreenshot(to outputPath: String) {
        command(["screenshot-to-file", outputPath, "subtitles"])
    }

    /// Bridges the 10-band Parametric EQ into `libmpv` (`af` `lavfi=[equalizer=...]`) so EQ presets,
    /// custom band sliders, and AutoEQ profiles ALSO shape video soundtracks and mpv-fallback audio!
    public func applyAudioEqualizer(freqs: [Float], gains: [Float], preampDb: Float, enabled: Bool) {
        guard enabled, freqs.count == gains.count, !freqs.isEmpty else {
            setPropertyString("af", "")
            return
        }
        var filters: [String] = []
        if abs(preampDb) > 0.1 {
            filters.append(String(format: "volume=%.1fdB", preampDb))
        }
        for i in 0..<freqs.count {
            let g = gains[i]
            let f = max(20.0, min(freqs[i], 20000.0))
            if abs(g) > 0.08 {
                filters.append(String(format: "equalizer=f=%.0f:t=q:w=1.41:g=%.1f", f, g))
            }
        }
        if filters.isEmpty {
            setPropertyString("af", "")
        } else {
            // Coalesce tiny 40-sample TrueHD packets into 1024-sample blocks (`asetnsamples`) and
            // force single-threaded `AVFilterGraph` (`o=[threads=1]`) to prevent FFmpeg's
            // `avpriv_slicethread_execute` condvar storm on 7.1 Atmos soundtracks (+71% CPU bug!).
            let graph = "asetnsamples=n=1024:p=0,\(filters.joined(separator: ","))"
            setPropertyString("af", "lavfi:graph=[\(graph)]:o=[threads=1]")
        }
    }

    /// Asynchronously samples live `libmpv` telemetry off the main thread (`queryQueue`),
    /// coalescing overlapping requests so SMB demux stalls can never freeze `@MainActor`.
    public func requestLiveTelemetryAsync(_ completion: @escaping (PlaybackState) -> Void) {
        lifecycleLock.lock()
        if shuttingDown || telemetryInFlight {
            lifecycleLock.unlock()
            return
        }
        telemetryInFlight = true
        let gen = loadGeneration
        lifecycleLock.unlock()

        queryQueue.async { [weak self] in
            guard let self else { return }
            defer {
                self.lifecycleLock.lock()
                self.telemetryInFlight = false
                self.lifecycleLock.unlock()
            }
            let voDrops = self.getPropertyInt("frame-drop-count") ?? 0
            let decDrops = self.getPropertyInt("decoder-frame-drop-count") ?? 0
            let vBitrate = (self.getPropertyDouble("video-bitrate") ?? 0.0) / 1000.0
            let aBitrate = (self.getPropertyDouble("audio-bitrate") ?? 0.0) / 1000.0
            let avSync = (self.getPropertyDouble("avsync") ?? 0.0) * 1000.0
            let cacheDur = self.getPropertyDouble("demuxer-cache-duration") ?? 0.0
            let curVO = self.getPropertyString("current-vo") ?? ""
            let hw = self.getPropertyString("hwdec-current") ?? self.state.hwdecCurrent
            let vw = Int(self.getPropertyInt("video-params/w") ?? Int64(self.state.videoWidth))
            let vh = Int(self.getPropertyInt("video-params/h") ?? Int64(self.state.videoHeight))
            let cp = self.getPropertyString("video-params/primaries") ?? self.state.colorPrimaries
            let cg = self.getPropertyString("video-params/gamma") ?? self.state.colorGamma
            let fps = self.getPropertyDouble("estimated-vf-fps") ?? self.getPropertyDouble("container-fps") ?? self.state.fps

            self.lifecycleLock.lock()
            let stillCurrent = (!self.shuttingDown && self.loadGeneration == gen)
            self.lifecycleLock.unlock()
            guard stillCurrent else { return }

            let updated = self.mutateState {
                $0.droppedFrames = voDrops
                $0.decoderDroppedFrames = decDrops
                $0.videoBitrateKbps = vBitrate
                $0.audioBitrateKbps = aBitrate
                $0.avSyncMs = avSync
                $0.cacheDurationSecs = cacheDur
                $0.currentVO = curVO
                if !hw.isEmpty { $0.hwdecCurrent = hw }
                if vw > 0 { $0.videoWidth = vw }
                if vh > 0 { $0.videoHeight = vh }
                if !cp.isEmpty { $0.colorPrimaries = cp }
                if !cg.isEmpty { $0.colorGamma = cg }
                if fps > 0.1 { $0.fps = fps }
            }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.lifecycleLock.lock()
                let stillSameOnMain = (!self.shuttingDown && self.loadGeneration == gen)
                self.lifecycleLock.unlock()
                guard stillSameOnMain else { return }
                completion(updated)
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

    /// Pure lock-free cached check — NEVER calls `mpv_get_property` synchronously!
    public func activeSubtitleIsBitmap() -> Bool {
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
        let asr = UInt32(max(0, getPropertyInt("audio-params/samplerate") ?? 0))
        let hw = getPropertyString("hwdec-current") ?? ""
        let cp = getPropertyString("video-params/primaries") ?? ""
        let cg = getPropertyString("video-params/gamma") ?? ""
        let fps = getPropertyDouble("estimated-vf-fps") ?? getPropertyDouble("container-fps") ?? 0.0
        let dur = getPropertyDouble("duration") ?? state.duration
        let curVO = getPropertyString("current-vo") ?? ""

        refreshTracksAndChapters()
        return mutateState {
            $0.videoWidth = vw
            $0.videoHeight = vh
            $0.videoCodec = vc
            $0.audioCodec = ac
            $0.audioSampleRate = asr
            $0.hwdecCurrent = hw
            $0.colorPrimaries = cp
            $0.colorGamma = cg
            $0.fps = fps
            $0.duration = dur
            $0.currentVO = curVO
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

    private func eventLoopHandle() -> OpaquePointer? {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        return shuttingDown ? nil : handle
    }

    private func runEventLoop() {
        defer { eventLoopDone.signal() }
        while true {
            guard let h = eventLoopHandle() else { break }
            guard let evPtr = saker_mpv_wait_event(h, -1.0) else { continue }
            let ev = evPtr.pointee

            switch ev.event_id {
            case MPV_EVENT_NONE:
                continue
            case MPV_EVENT_SHUTDOWN:
                return
            case MPV_EVENT_FILE_LOADED:
                setPropertyString("hr-seek", "yes")
                lifecycleLock.lock()
                let gen = loadGeneration
                let startedAt = loadStartTime
                lifecycleLock.unlock()
                let ttff = startedAt > 0 ? max(0.0, (CFAbsoluteTimeGetCurrent() - startedAt) * 1000.0) : 0.0
                queryQueue.async { [weak self] in
                    guard let self else { return }
                    self.lifecycleLock.lock()
                    let ok = (!self.shuttingDown && self.loadGeneration == gen)
                    self.lifecycleLock.unlock()
                    guard ok else { return }
                    var snap = self.refreshStreamMetadata()
                    snap = self.mutateState { $0.timeToFirstFrameMs = ttff }
                    DispatchQueue.main.async { [weak self] in
                        guard let self else { return }
                        self.lifecycleLock.lock()
                        let stillCurrent = (!self.shuttingDown && self.loadGeneration == gen)
                        self.lifecycleLock.unlock()
                        guard stillCurrent else { return }
                        self.delegate?.mpvEngineDidLoadFile(self, state: snap)
                    }
                }
            case MPV_EVENT_VIDEO_RECONFIG:
                lifecycleLock.lock()
                let gen = loadGeneration
                lifecycleLock.unlock()
                queryQueue.async { [weak self] in
                    guard let self else { return }
                    self.lifecycleLock.lock()
                    let ok = (!self.shuttingDown && self.loadGeneration == gen)
                    self.lifecycleLock.unlock()
                    guard ok else { return }
                    let vw = Int(self.getPropertyInt("video-params/w") ?? 0)
                    let vh = Int(self.getPropertyInt("video-params/h") ?? 0)
                    let cp = self.getPropertyString("video-params/primaries") ?? ""
                    let cg = self.getPropertyString("video-params/gamma") ?? ""
                    let hw = self.getPropertyString("hwdec-current") ?? ""
                    let fps = self.getPropertyDouble("estimated-vf-fps") ?? self.getPropertyDouble("container-fps") ?? 0.0
                    let curVO = self.getPropertyString("current-vo") ?? ""
                    let snap = self.mutateState {
                        if vw > 0 { $0.videoWidth = vw }
                        if vh > 0 { $0.videoHeight = vh }
                        if !cp.isEmpty { $0.colorPrimaries = cp }
                        if !cg.isEmpty { $0.colorGamma = cg }
                        if !hw.isEmpty { $0.hwdecCurrent = hw }
                        if fps > 0.1 { $0.fps = fps }
                        if !curVO.isEmpty { $0.currentVO = curVO }
                    }
                    DispatchQueue.main.async { [weak self] in
                        guard let self else { return }
                        self.lifecycleLock.lock()
                        let stillCurrent = (!self.shuttingDown && self.loadGeneration == gen)
                        self.lifecycleLock.unlock()
                        guard stillCurrent else { return }
                        self.delegate?.mpvEngineDidUpdateState(self, state: snap)
                    }
                }
            case MPV_EVENT_END_FILE:
                lifecycleLock.lock()
                let gen = loadGeneration
                lifecycleLock.unlock()
                var isEOF = false
                if let data = ev.data {
                    let endInfo = data.assumingMemoryBound(to: mpv_event_end_file.self).pointee
                    isEOF = (endInfo.reason == 0)
                }
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    self.lifecycleLock.lock()
                    let stillCurrent = (!self.shuttingDown && self.loadGeneration == gen)
                    self.lifecycleLock.unlock()
                    guard stillCurrent else { return }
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
