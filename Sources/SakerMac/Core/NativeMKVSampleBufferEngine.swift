import AppKit
import AVFoundation
import CoreMedia
import Foundation
import CFFmpegBridge

public protocol NativeMKVSampleBufferEngineDelegate: AnyObject {
    func nativeMKVEngineDidLoadFile(_ engine: NativeMKVSampleBufferEngine, state: PlaybackState)
    func nativeMKVEngineDidUpdateState(_ engine: NativeMKVSampleBufferEngine, state: PlaybackState)
    func nativeMKVEngineDidEndFile(_ engine: NativeMKVSampleBufferEngine)
    func nativeMKVEngineShouldFallbackToMpv(_ engine: NativeMKVSampleBufferEngine, path: String, atSeconds: Double, reason: String)
}

/// Infuse-class Apple-Native MKV Zero-Copy Hardware Video Engine:
/// `CFFmpegBridge` (`libavformat` demux + `libavcodec`/`libswresample` TrueHD/DTS audio)
/// → `AVSampleBufferDisplayLayer` (Hardware VideoToolbox decode + IOSurface zero-copy XDR PQ/HLG/DoVi EDR)
/// + `AVSampleBufferAudioRenderer` locked via `AVSampleBufferRenderSynchronizer`.
public final class NativeMKVSampleBufferEngine {
    public weak var delegate: NativeMKVSampleBufferEngineDelegate?
    public let displayLayer: AVSampleBufferDisplayLayer
    public private(set) var state = PlaybackState()

    private let audioRenderer = AVSampleBufferAudioRenderer()
    private let synchronizer = AVSampleBufferRenderSynchronizer()
    private let demuxQueue = DispatchQueue(label: "saker.native.mkv.demux", qos: .userInitiated)
    private let stateLock = NSLock()

    private var isRunning = false
    private var generation: UInt64 = 0
    private var pendingSeekTarget: Double?
    private var pendingAudioStream: Int32?
    private var preferredSpeed: Double = 1.0
    private var isPausedFlag = false
    private var clockStarted = false
    private var seekInFlight = false
    private var timeObserver: Any?
    private var wakeSem = DispatchSemaphore(value: 0)

    public static func canAttemptFastPath(for path: String) -> Bool {
        if path.contains("://") { return false }
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        guard ["mkv", "mp4", "mov", "m4v"].contains(ext) else { return false }
        let fwDir = Bundle.main.privateFrameworksPath ?? ""
        return fwDir.withCString { saker_ff_load($0) }
    }

    public init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
        synchronizer.addRenderer(displayLayer)
        synchronizer.addRenderer(audioRenderer)
        audioRenderer.volume = Float(min(max(SakerPreferences.shared.volume / 100.0, 0.0), 1.0))
    }

    deinit {
        stop()
    }

    public func loadFile(_ path: String, startSeconds: Double? = nil, isNetworkVolume: Bool = false) {
        stop()
        let loadStart = CFAbsoluteTimeGetCurrent()

        stateLock.lock()
        generation &+= 1
        let myGen = generation
        isRunning = true
        isPausedFlag = false
        clockStarted = false
        seekInFlight = false
        preferredSpeed = 1.0
        pendingSeekTarget = nil
        pendingAudioStream = nil
        stateLock.unlock()

        let cleanTitle = SakerMediaRules.parseCleanTitleAndArtist(fromPath: path).title
        state = PlaybackState()
        state.filePath = path
        state.title = cleanTitle
        state.isNetworkStream = isNetworkVolume
        state.isAudioOnly = false
        state.isPaused = false
        state.volume = SakerPreferences.shared.volume
        state.speed = 1.0
        state.hwdecCurrent = "videotoolbox-zero-copy"
        state.currentVO = "AVSampleBufferDisplayLayer (Metal/EDR)"

        audioRenderer.volume = Float(min(max(SakerPreferences.shared.volume / 100.0, 0.0), 1.0))
        audioRenderer.isMuted = false

        demuxQueue.async { [weak self] in
            self?.openAndPump(path: path, gen: myGen, loadStart: loadStart, startSeconds: startSeconds)
        }
    }

    public func stop() {
        stateLock.lock()
        generation &+= 1
        isRunning = false
        clockStarted = false
        seekInFlight = false
        pendingSeekTarget = nil
        pendingAudioStream = nil
        stateLock.unlock()
        wakeSem.signal()

        if let obs = timeObserver {
            synchronizer.removeTimeObserver(obs)
            timeObserver = nil
        }
        synchronizer.rate = 0
        displayLayer.flushAndRemoveImage()
        audioRenderer.flush()
    }

    // MARK: - Demux & Zero-Copy Sample Buffer Feeder

    private func openAndPump(path: String, gen: UInt64, loadStart: CFAbsoluteTime, startSeconds: Double?) {
        let fwDir = Bundle.main.privateFrameworksPath ?? ""
        guard fwDir.withCString({ saker_ff_load($0) }) else {
            fallbackOnMain(gen: gen, path: path, atSeconds: startSeconds ?? 0, reason: "FFmpeg bridge unavailable")
            return
        }

        var info = SakerFFStreamInfo()
        guard let ctx = path.withCString({ saker_ff_open($0, &info) }) else {
            fallbackOnMain(gen: gen, path: path, atSeconds: startSeconds ?? 0, reason: "Codec requires universal libmpv")
            return
        }
        // Strictly scoped RAII close on `demuxQueue`: impossible to leak even if `self` deinits early!
        defer { saker_ff_close(ctx) }
        guard isGenerationActive(gen) else {
            return
        }

        guard let vDesc = Self.makeVideoFormatDescription(from: info) else {
            fallbackOnMain(gen: gen, path: path, atSeconds: startSeconds ?? 0, reason: "Video format description unsupported")
            return
        }
        var currentAudioRate: Int32 = info.audio_sample_rate > 0 ? info.audio_sample_rate : 48000
        var currentAudioDesc = Self.makeAudioFormatDescription(sampleRate: Double(currentAudioRate), channels: 2)

        if let start = startSeconds, start >= 3.0 {
            _ = saker_ff_seek(ctx, start)
        }

        // Build clean metadata snapshot for UI
        let vCodecStr = Self.cStr(info.video_codec)
        let aCodecStr = Self.cStr(info.audio_codec)
        let primariesStr: String = {
            switch info.color_primaries {
            case 9: return "bt.2020"
            case 12: return "display-p3"
            default: return "bt.709"
            }
        }()
        let gammaStr: String = {
            if info.has_dovi { return "dovi" }
            switch info.color_trc {
            case 16: return "pq"
            case 18: return "hlg"
            default: return "bt.1886"
            }
        }()

        var tracks: [MediaTrack] = []
        let trackCount = Int(min(max(info.audio_track_count, 0), 16))
        withUnsafeBytes(of: info.audio_tracks) { rawBuf in
            let typed = rawBuf.bindMemory(to: SakerFFAudioTrack.self)
            for i in 0..<min(trackCount, typed.count) {
                let t = typed[i]
                tracks.append(MediaTrack(
                    id: Int64(t.stream_index),
                    kind: "audio",
                    title: Self.cStr(t.title),
                    lang: Self.cStr(t.lang),
                    codec: Self.cStr(t.codec),
                    selected: t.stream_index == info.active_audio_stream
                ))
            }
        }
        let subCount = Int(min(max(info.sub_track_count, 0), 16))
        withUnsafeBytes(of: info.sub_tracks) { rawBuf in
            let typed = rawBuf.bindMemory(to: SakerFFAudioTrack.self)
            for i in 0..<min(subCount, typed.count) {
                let t = typed[i]
                tracks.append(MediaTrack(
                    id: Int64(t.stream_index),
                    kind: "sub",
                    title: Self.cStr(t.title),
                    lang: Self.cStr(t.lang),
                    codec: Self.cStr(t.codec),
                    selected: false
                ))
            }
        }

        let ttff = max(0.0, (CFAbsoluteTimeGetCurrent() - loadStart) * 1000.0)
        DispatchQueue.main.async { [weak self] in
            guard let self, self.isGenerationActive(gen) else { return }
            self.state.videoWidth = Int(info.width)
            self.state.videoHeight = Int(info.height)
            self.state.fps = info.fps
            self.state.duration = info.duration_secs
            self.state.videoCodec = vCodecStr.uppercased()
            self.state.audioCodec = aCodecStr.uppercased()
            self.state.audioSampleRate = UInt32(max(0, info.audio_sample_rate))
            self.state.colorPrimaries = primariesStr
            self.state.colorGamma = gammaStr
            self.state.timeToFirstFrameMs = ttff
            self.state.tracks = tracks
            self.installTimeObserver(gen: gen)
            self.delegate?.nativeMKVEngineDidLoadFile(self, state: self.state)
        }

        // Main zero-copy demux & enqueue loop
        var awaitingKeyframe = true
        var pkt = SakerFFPacket()
        var localStarted = false
        var firstPTS: Double?
        var videoFramesQueued = 0
        var audioFramesQueued = 0
        // Batch micro-frames (e.g. TrueHD 40-sample 0.833ms frames with 1ms MKV PTS jitter) into
        // crisp ~21.3ms (1024-frame) sample-contiguous CMSampleBuffers for AVSampleBufferAudioRenderer!
        let audioBatchTargetFrames = 1024
        var pcmAccum: [Float] = []
        pcmAccum.reserveCapacity(audioBatchTargetFrames * 4)
        var audioSampleCursor: Int64?

        let flushAudioBatch = {
            let frames = pcmAccum.count / 2
            guard frames > 0, let aDesc = currentAudioDesc else {
                pcmAccum.removeAll(keepingCapacity: true)
                return
            }
            let startSample = audioSampleCursor ?? Int64(((firstPTS ?? 0.0) * Double(currentAudioRate)).rounded())
            let pts = CMTime(value: startSample, timescale: currentAudioRate)
            audioSampleCursor = startSample + Int64(frames)
            let ok = pcmAccum.withUnsafeBytes { rawBuf -> Bool in
                guard let base = rawBuf.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return false }
                guard let sb = Self.makeAudioSampleBuffer(
                    data: base,
                    length: rawBuf.count,
                    numFrames: frames,
                    sampleRate: currentAudioRate,
                    formatDesc: aDesc,
                    pts: pts
                ) else { return false }
                self.audioRenderer.enqueue(sb)
                return true
            }
            if ok { audioFramesQueued += frames }
            pcmAccum.removeAll(keepingCapacity: true)
        }

        while isGenerationActive(gen) {
            // 1. Handle pending seek or audio stream switch
            stateLock.lock()
            let seekTo = pendingSeekTarget
            pendingSeekTarget = nil
            let nextAudio = pendingAudioStream
            pendingAudioStream = nil
            let pausedNow = isPausedFlag
            let speedNow = preferredSpeed
            stateLock.unlock()

            if let seekSec = seekTo {
                _ = saker_ff_seek(ctx, max(0.0, seekSec))
                awaitingKeyframe = true
                localStarted = false
                firstPTS = nil
                videoFramesQueued = 0
                audioFramesQueued = 0
                pcmAccum.removeAll(keepingCapacity: true)
                audioSampleCursor = nil
                self.displayLayer.flush()
                self.audioRenderer.flush()
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.isGenerationActive(gen) else { return }
                    self.synchronizer.rate = 0
                }
            }

            if let nextAud = nextAudio {
                if saker_ff_select_audio(ctx, nextAud) {
                    pcmAccum.removeAll(keepingCapacity: true)
                    audioSampleCursor = nil
                    self.audioRenderer.flush()
                }
            }

            // 2. Backpressure: pause reading once Apple renderers have buffered enough (~1–2s)
            let videoFull = !displayLayer.isReadyForMoreMediaData
            let audioFull = !audioRenderer.isReadyForMoreMediaData || info.active_audio_stream < 0
            if localStarted && ((videoFull && audioFull) || (pausedNow && videoFull)) {
                _ = wakeSem.wait(timeout: .now() + 0.015)
                continue
            }

            if displayLayer.status == .failed || audioRenderer.status == .failed {
                let errMsg = displayLayer.error?.localizedDescription
                    ?? audioRenderer.error?.localizedDescription
                    ?? "Apple native sample buffer renderer failed"
                let curPos = synchronizer.currentTime().seconds
                fallbackOnMain(gen: gen, path: path, atSeconds: curPos.isFinite ? curPos : 0, reason: errMsg)
                break
            }

            let kind = saker_ff_read_next(ctx, &pkt)
            if kind == SAKER_FF_PKT_EOF {
                flushAudioBatch()
                if !localStarted, let startPts = firstPTS {
                    localStarted = true
                    stateLock.lock()
                    clockStarted = true
                    stateLock.unlock()
                    let startTime = CMTime(seconds: startPts, preferredTimescale: 90000)
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.isGenerationActive(gen) else { return }
                        self.synchronizer.setRate(pausedNow ? 0.0 : Float(speedNow), time: startTime)
                    }
                }
                // Wait until synchronizer plays out buffered tail or stopped
                let endDeadline = Date().addingTimeInterval(3.0)
                while isGenerationActive(gen) && Date() < endDeadline {
                    let cur = synchronizer.currentTime().seconds
                    if info.duration_secs > 1.0 && cur >= info.duration_secs - 0.35 {
                        break
                    }
                    _ = wakeSem.wait(timeout: .now() + 0.1)
                }
                if isGenerationActive(gen) {
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.isGenerationActive(gen) else { return }
                        self.state.isPaused = true
                        self.delegate?.nativeMKVEngineDidEndFile(self)
                    }
                }
                break
            }
            if kind == SAKER_FF_PKT_ERROR {
                let curPos = synchronizer.currentTime().seconds
                fallbackOnMain(gen: gen, path: path, atSeconds: curPos.isFinite ? curPos : 0, reason: "Demux error")
                break
            }

            if kind == SAKER_FF_PKT_VIDEO, let rawPtr = pkt.data, pkt.size > 0 {
                if awaitingKeyframe {
                    if !pkt.is_keyframe { continue }
                    awaitingKeyframe = false
                }
                let ptsSec = pkt.pts_secs >= 0 ? pkt.pts_secs : max(0.0, pkt.dts_secs)
                let dtsSec = pkt.dts_secs >= 0 ? pkt.dts_secs : ptsSec
                let durSec = pkt.duration_secs > 0 ? pkt.duration_secs : (info.fps > 1.0 ? 1.0 / info.fps : (1.0 / 24.0))

                if let sb = Self.makeVideoSampleBuffer(
                    data: rawPtr,
                    length: Int(pkt.size),
                    formatDesc: vDesc,
                    pts: CMTime(seconds: ptsSec, preferredTimescale: 90000),
                    dts: CMTime(seconds: dtsSec, preferredTimescale: 90000),
                    duration: CMTime(seconds: durSec, preferredTimescale: 90000),
                    isKeyframe: pkt.is_keyframe
                ) {
                    if firstPTS == nil { firstPTS = ptsSec }
                    displayLayer.enqueue(sb)
                    videoFramesQueued += 1
                    let readyToStart = (info.active_audio_stream < 0 && videoFramesQueued >= 2)
                        || (audioFramesQueued >= audioBatchTargetFrames * 2)
                        || (videoFramesQueued >= 12)
                    if !localStarted && readyToStart, let startPts = firstPTS {
                        localStarted = true
                        stateLock.lock()
                        clockStarted = true
                        stateLock.unlock()
                        let startTime = CMTime(seconds: startPts, preferredTimescale: 90000)
                        DispatchQueue.main.async { [weak self] in
                            guard let self, self.isGenerationActive(gen) else { return }
                            self.stateLock.lock()
                            self.seekInFlight = false
                            let pausedLater = self.isPausedFlag
                            let speedLater = self.preferredSpeed
                            self.stateLock.unlock()
                            self.synchronizer.setRate(pausedLater ? 0.0 : Float(speedLater), time: startTime)
                        }
                    }
                }
            } else if kind == SAKER_FF_PKT_AUDIO, let rawPtr = pkt.data, pkt.pcm_frames > 0, !awaitingKeyframe {
                let pktRate = Int32(max(8000, pkt.pcm_sample_rate))
                if pktRate != currentAudioRate || currentAudioDesc == nil {
                    flushAudioBatch()
                    currentAudioRate = pktRate
                    currentAudioDesc = Self.makeAudioFormatDescription(sampleRate: Double(pktRate), channels: 2)
                    audioSampleCursor = nil
                }
                if pkt.pts_secs >= 0 {
                    let pktSample = Int64((pkt.pts_secs * Double(currentAudioRate)).rounded())
                    if let cursor = audioSampleCursor {
                        let pendingFrames = Int64(pcmAccum.count / 2)
                        let driftSamples = abs(pktSample - (cursor + pendingFrames))
                        // Only resync on real discontinuity (> 50 ms), ignoring 1ms Matroska PTS quantization!
                        if driftSamples > Int64(currentAudioRate / 20) {
                            flushAudioBatch()
                            audioSampleCursor = pktSample
                        }
                    } else {
                        audioSampleCursor = pktSample
                    }
                }
                let floatCount = Int(pkt.pcm_frames) * 2
                rawPtr.withMemoryRebound(to: Float.self, capacity: floatCount) { fPtr in
                    pcmAccum.append(contentsOf: UnsafeBufferPointer(start: fPtr, count: floatCount))
                }
                if pcmAccum.count >= audioBatchTargetFrames * 2 {
                    flushAudioBatch()
                    if !localStarted && videoFramesQueued >= 1 && audioFramesQueued >= audioBatchTargetFrames * 2,
                       let startPts = firstPTS {
                        localStarted = true
                        stateLock.lock()
                        clockStarted = true
                        stateLock.unlock()
                        let startTime = CMTime(seconds: startPts, preferredTimescale: 90000)
                        DispatchQueue.main.async { [weak self] in
                            guard let self, self.isGenerationActive(gen) else { return }
                            self.stateLock.lock()
                            self.seekInFlight = false
                            let pausedLater = self.isPausedFlag
                            let speedLater = self.preferredSpeed
                            self.stateLock.unlock()
                            self.synchronizer.setRate(pausedLater ? 0.0 : Float(speedLater), time: startTime)
                        }
                    }
                }
            }
        }
    }

    private func installTimeObserver(gen: UInt64) {
        if let obs = timeObserver {
            synchronizer.removeTimeObserver(obs)
            timeObserver = nil
        }
        let interval = CMTime(seconds: 0.2, preferredTimescale: 600)
        timeObserver = synchronizer.addPeriodicTimeObserver(forInterval: interval, queue: .main) { [weak self] cm in
            guard let self, self.isGenerationActive(gen) else { return }
            self.stateLock.lock()
            let seeking = self.seekInFlight
            self.stateLock.unlock()
            if seeking { return }
            let sec = cm.seconds.isFinite ? max(0.0, cm.seconds) : self.state.position
            self.state.position = sec
            self.state.isPaused = (self.synchronizer.rate == 0)
            if let a = self.state.abLoopA, let b = self.state.abLoopB, b > a + 0.25, sec >= b {
                self.seek(to: a)
            }
            self.delegate?.nativeMKVEngineDidUpdateState(self, state: self.state)
        }
    }

    private func isGenerationActive(_ gen: UInt64) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return isRunning && generation == gen
    }

    private func fallbackOnMain(gen: UInt64, path: String, atSeconds: Double, reason: String) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.isGenerationActive(gen) else { return }
            self.stop()
            self.delegate?.nativeMKVEngineShouldFallbackToMpv(self, path: path, atSeconds: atSeconds, reason: reason)
        }
    }

    // MARK: - Playback Controls

    public func togglePause() {
        setPaused(!state.isPaused)
    }

    public func setPaused(_ paused: Bool) {
        stateLock.lock()
        isPausedFlag = paused
        let speedNow = preferredSpeed
        let started = clockStarted
        stateLock.unlock()
        state.isPaused = paused
        if started {
            synchronizer.rate = paused ? 0.0 : Float(speedNow)
        }
        wakeSem.signal()
        delegate?.nativeMKVEngineDidUpdateState(self, state: state)
    }

    public func seek(to seconds: Double) {
        let clamped = state.duration > 0 ? min(max(seconds, 0.0), state.duration) : max(0.0, seconds)
        state.position = clamped
        stateLock.lock()
        pendingSeekTarget = clamped
        seekInFlight = true
        stateLock.unlock()
        // Immediately halt stale pre-seek playback clock on main so UI never snaps back!
        synchronizer.rate = 0
        wakeSem.signal()
        delegate?.nativeMKVEngineDidUpdateState(self, state: state)
    }

    public func seekRelative(_ delta: Double) {
        seek(to: state.position + delta)
    }

    public func setVolume(_ vol: Double) {
        let clamped = min(max(vol, 0.0), 150.0)
        state.volume = clamped
        SakerPreferences.shared.volume = clamped
        audioRenderer.volume = Float(min(clamped / 100.0, 1.0))
        delegate?.nativeMKVEngineDidUpdateState(self, state: state)
    }

    public func toggleMute() {
        state.isMuted.toggle()
        audioRenderer.isMuted = state.isMuted
        delegate?.nativeMKVEngineDidUpdateState(self, state: state)
    }

    public func setSpeed(_ speed: Double) {
        let clamped = min(max(speed, 0.25), 4.0)
        stateLock.lock()
        preferredSpeed = clamped
        let pausedNow = isPausedFlag
        let started = clockStarted
        stateLock.unlock()
        state.speed = clamped
        if started && !pausedNow {
            synchronizer.rate = Float(clamped)
        }
        delegate?.nativeMKVEngineDidUpdateState(self, state: state)
    }

    public func selectAudioTrack(_ streamId: Int64) {
        state.tracks = state.tracks.map { t in
            guard t.kind == "audio" else { return t }
            return MediaTrack(id: t.id, kind: t.kind, title: t.title, lang: t.lang, codec: t.codec, selected: t.id == streamId)
        }
        stateLock.lock()
        pendingAudioStream = Int32(streamId)
        stateLock.unlock()
        wakeSem.signal()
        delegate?.nativeMKVEngineDidUpdateState(self, state: state)
    }

    @discardableResult
    public func cycleABLoop() -> (a: Double?, b: Double?) {
        if state.abLoopA == nil {
            state.abLoopA = max(0.0, state.position)
            state.abLoopB = nil
            return (state.abLoopA, nil)
        } else if state.abLoopB == nil, let a = state.abLoopA {
            let lo = min(a, state.position)
            let hi = max(a, state.position)
            guard hi - lo >= 0.25 else {
                state.abLoopA = nil
                state.abLoopB = nil
                return (nil, nil)
            }
            state.abLoopA = lo
            state.abLoopB = hi
            return (lo, hi)
        } else {
            state.abLoopA = nil
            state.abLoopB = nil
            return (nil, nil)
        }
    }

    // MARK: - CoreMedia Format & SampleBuffer Builders

    private static func makeVideoFormatDescription(from info: SakerFFStreamInfo) -> CMVideoFormatDescription? {
        guard let extraPtr = info.video_extradata, info.video_extradata_len > 0,
              info.width > 0, info.height > 0 else { return nil }
        let extraData = Data(bytes: extraPtr, count: Int(info.video_extradata_len))
        let atomKey = info.is_hevc ? "hvcC" : "avcC"
        let codecType: CMVideoCodecType = info.is_hevc ? kCMVideoCodecType_HEVC : kCMVideoCodecType_H264

        var ext: [CFString: Any] = [
            kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms: [atomKey: extraData]
        ]
        if info.color_primaries == 9 {
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_ITU_R_2020
        } else if info.color_primaries == 12 {
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_P3_D65
        } else {
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_ITU_R_709_2
        }
        if info.color_trc == 16 {
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ
        } else if info.color_trc == 18 {
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG
        } else {
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_ITU_R_709_2
        }
        if info.color_space == 9 {
            ext[kCMFormatDescriptionExtension_YCbCrMatrix] = kCMFormatDescriptionYCbCrMatrix_ITU_R_2020
        } else {
            ext[kCMFormatDescriptionExtension_YCbCrMatrix] = kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2
        }

        var desc: CMVideoFormatDescription?
        let status = CMVideoFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            codecType: codecType,
            width: info.width,
            height: info.height,
            extensions: ext as CFDictionary,
            formatDescriptionOut: &desc
        )
        return status == noErr ? desc : nil
    }

    private static func makeAudioFormatDescription(sampleRate: Double, channels: UInt32) -> CMAudioFormatDescription? {
        var asbd = AudioStreamBasicDescription(
            mSampleRate: sampleRate,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: channels * 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: channels * 4,
            mChannelsPerFrame: channels,
            mBitsPerChannel: 32,
            mReserved: 0
        )
        var desc: CMAudioFormatDescription?
        let st = CMAudioFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            asbd: &asbd,
            layoutSize: 0,
            layout: nil,
            magicCookieSize: 0,
            magicCookie: nil,
            extensions: nil,
            formatDescriptionOut: &desc
        )
        return st == noErr ? desc : nil
    }

    private static func makeVideoSampleBuffer(
        data: UnsafePointer<UInt8>,
        length: Int,
        formatDesc: CMVideoFormatDescription,
        pts: CMTime,
        dts: CMTime,
        duration: CMTime,
        isKeyframe: Bool
    ) -> CMSampleBuffer? {
        var blockBuf: CMBlockBuffer?
        let st1 = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: length,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: length,
            flags: 0,
            blockBufferOut: &blockBuf
        )
        guard st1 == kCMBlockBufferNoErr, let blockBuf else { return nil }
        let st2 = CMBlockBufferReplaceDataBytes(with: data, blockBuffer: blockBuf, offsetIntoDestination: 0, dataLength: length)
        guard st2 == kCMBlockBufferNoErr else { return nil }

        var timing = CMSampleTimingInfo(duration: duration, presentationTimeStamp: pts, decodeTimeStamp: dts)
        var sampleSize = length
        var sb: CMSampleBuffer?
        let st3 = CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault,
            dataBuffer: blockBuf,
            formatDescription: formatDesc,
            sampleCount: 1,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 1,
            sampleSizeArray: &sampleSize,
            sampleBufferOut: &sb
        )
        guard st3 == noErr, let sb else { return nil }
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: true) as? [NSMutableDictionary],
           let dict = attachments.first {
            dict[kCMSampleAttachmentKey_NotSync as NSString] = (!isKeyframe) as NSNumber
        }
        return sb
    }

    private static func makeAudioSampleBuffer(
        data: UnsafePointer<UInt8>,
        length: Int,
        numFrames: Int,
        sampleRate: Int32,
        formatDesc: CMAudioFormatDescription,
        pts: CMTime
    ) -> CMSampleBuffer? {
        var blockBuf: CMBlockBuffer?
        let st1 = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: length,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: length,
            flags: 0,
            blockBufferOut: &blockBuf
        )
        guard st1 == kCMBlockBufferNoErr, let blockBuf else { return nil }
        let st2 = CMBlockBufferReplaceDataBytes(with: data, blockBuffer: blockBuf, offsetIntoDestination: 0, dataLength: length)
        guard st2 == kCMBlockBufferNoErr else { return nil }

        let timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: sampleRate),
            presentationTimeStamp: pts,
            decodeTimeStamp: .invalid
        )
        var sb: CMSampleBuffer?
        let st3 = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: kCFAllocatorDefault,
            dataBuffer: blockBuf,
            formatDescription: formatDesc,
            sampleCount: numFrames,
            presentationTimeStamp: timing.presentationTimeStamp,
            packetDescriptions: nil,
            sampleBufferOut: &sb
        )
        return st3 == noErr ? sb : nil
    }

    private static func cStr<T>(_ tuple: T) -> String {
        withUnsafeBytes(of: tuple) { buf in
            let bytes = buf.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }
    }
}
