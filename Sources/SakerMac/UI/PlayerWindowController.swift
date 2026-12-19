import AppKit
import AVFoundation
import CoreImage
import Darwin
import QuartzCore
import UniformTypeIdentifiers

/// Draggable translucent Stats for Nerds card with inline `[×]` close affordance (Windows x64 parity).
private final class DraggableStatsOverlayView: NSVisualEffectView {
    override var mouseDownCanMoveWindow: Bool { false }
    var onDragDelta: ((CGFloat, CGFloat) -> Void)?
    private var dragOrigin: NSPoint?

    override func mouseDown(with event: NSEvent) {
        dragOrigin = event.locationInWindow
    }

    override func mouseDragged(with event: NSEvent) {
        guard let prev = dragOrigin else { return }
        let cur = event.locationInWindow
        dragOrigin = cur
        onDragDelta?(cur.x - prev.x, cur.y - prev.y)
    }

    override func mouseUp(with event: NSEvent) {
        dragOrigin = nil
    }
}

/// Sleek Apple TV / QuickTime-style vertical top gradient scrim for Cinema Video Mode.
/// Replaces harsh opaque gray titlebars and ignores clicks while faded out (`alphaValue < 0.05`).
private final class TopCinemaScrimView: NSView {
    private let gradLayer = CAGradientLayer()

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setup()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        setup()
    }

    private func setup() {
        wantsLayer = true
        gradLayer.colors = [
            NSColor(white: 0.0, alpha: 0.72).cgColor,
            NSColor(white: 0.0, alpha: 0.28).cgColor,
            NSColor(white: 0.0, alpha: 0.0).cgColor
        ]
        gradLayer.locations = [0.0, 0.55, 1.0]
        // CoreAnimation default layer coordinates on non-flipped NSView: (0,1) is top, (0,0) is bottom
        gradLayer.startPoint = CGPoint(x: 0.5, y: 1.0)
        gradLayer.endPoint = CGPoint(x: 0.5, y: 0.0)
        layer?.addSublayer(gradLayer)
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        gradLayer.frame = bounds
        CATransaction.commit()
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        alphaValue < 0.05 || isHidden ? nil : super.hitTest(point)
    }
}

/// Interactive Apple Music-style darkroom container for the audio stage: renders an ambient
/// CoreImage-blurred album-art backdrop + dark scrim edge-to-edge in windowed & fullscreen mode,
/// and forwards right-click context menus, double-click fullscreen, scroll volume, and drag-and-drop.
private final class AudioStageContainerView: NSView {
    var contextMenuProvider: (() -> NSMenu)?
    var onDoubleClick: (() -> Void)?
    var onSingleClick: (() -> Void)?
    var onScrollVolume: ((Double) -> Void)?
    var onFilesDropped: (([URL]) -> Void)?
    var onBoundsChanged: ((NSSize) -> Void)?

    private let scrimLayer = CAGradientLayer()

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setup()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        setup()
    }

    private func setup() {
        wantsLayer = true
        layer?.backgroundColor = NSColor(red: 0.04, green: 0.05, blue: 0.08, alpha: 1.0).cgColor
        scrimLayer.colors = [
            NSColor(red: 0.04, green: 0.05, blue: 0.08, alpha: 0.52).cgColor,
            NSColor(red: 0.03, green: 0.04, blue: 0.07, alpha: 0.68).cgColor,
            NSColor(red: 0.02, green: 0.03, blue: 0.05, alpha: 0.86).cgColor
        ]
        scrimLayer.locations = [0.0, 0.55, 1.0]
        scrimLayer.startPoint = CGPoint(x: 0.5, y: 1.0)
        scrimLayer.endPoint = CGPoint(x: 0.5, y: 0.0)
        registerForDraggedTypes([.fileURL])
    }

    func installScrimAbove(_ view: NSView) {
        view.wantsLayer = true
        view.layer?.addSublayer(scrimLayer)
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        scrimLayer.frame = bounds
        CATransaction.commit()
        onBoundsChanged?(bounds.size)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        contextMenuProvider?()
    }

    override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2 {
            onDoubleClick?()
        } else {
            onSingleClick?()
        }
    }

    override func scrollWheel(with event: NSEvent) {
        if abs(event.scrollingDeltaY) > 0.3 {
            let scale: Double = event.hasPreciseScrollingDeltas ? 0.18 : 2.0
            onScrollVolume?(Double(event.scrollingDeltaY) * scale)
        }
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        .copy
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        guard let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [
            .urlReadingFileURLsOnly: false
        ]) as? [URL], !urls.isEmpty else {
            return false
        }
        onFilesDropped?(urls)
        return true
    }
}

public final class PlayerWindowController: NSWindowController, NSWindowDelegate, MPVEngineDelegate, NativeAVVideoEngineDelegate, NativeMKVSampleBufferEngineDelegate {
    public var onReturnToWelcome: (() -> Void)?

    public private(set) var engine: MPVEngine?
    private var nativeVideoEngine: NativeAVVideoEngine?
    private var nativeMKVEngine: NativeMKVSampleBufferEngine?
    private var usingNativeVideo = false
    private var usingNativeMKV = false
    private let rustAudio = RustAudioController()
    private let thumbnailer = VideoThumbnailer()
    private let ioQueue = DispatchQueue(label: "saker.player.io", qos: .userInitiated)
    private var openGeneration: UInt64 = 0
    private var isProgrammaticFrameChange = false
    private var usingRustAudio = false
    private var rustState = PlaybackState()
    private var lastRustSnap: RustAudioSnapshot?
    private var lastRustTrackGeneration: UInt64 = 0
    private var activeSyncedLyrics: [SyncedLyricLine] = []
    private var activeCueSheet: CueSheetData?
    private var activeCueTrackNumber: UInt32 = 0
    private var currentArtworkImage: NSImage?
    private var currentArtistName: String = ""
    private var currentAlbumName: String = ""
    private var rustPollTimer: Timer?
    private var statsRefreshTimer: Timer?
    private var screenParamsObserver: NSObjectProtocol?
    private let mediaRemote = MediaRemoteBridge()

    private let videoView = MPVVideoView()
    private let audioStageView = AudioStageContainerView()
    private let ambientBackdropView = NSImageView()
    private let ambientScrimHost = NSView()
    private let artCardView = NSView()
    private var artWidthConstraint: NSLayoutConstraint?
    private var artHeightConstraint: NSLayoutConstraint?
    private let audioArtworkView = NSImageView()
    private let audioFallbackIcon = NSImageView()
    private let audioTitleLabel = NSTextField(labelWithString: "")
    private let audioSubtitleLabel = NSTextField(labelWithString: "")
    private let audioQualityButton = NSButton()
    private let lyricPrimaryLabel = NSTextField(labelWithString: "")
    private let lyricTranslationLabel = NSTextField(labelWithString: "")
    private let audioSpectrumView = AudioSpectrumView()
    private let splitLyricsView = SyncedLyricsStageView()
    private var audioCenterXConstraint: NSLayoutConstraint?
    private var audioSplitLeadingConstraint: NSLayoutConstraint?
    private var audioStackRef: NSStackView?

    private let topBarView = TopCinemaScrimView()
    private var topBarTrailingConstraint: NSLayoutConstraint?
    private let titleLabel = NSTextField(labelWithString: "Saker")
    private let badgeStack = NSStackView()
    private var pipRestoreButton = NSButton()
    private let floatingOSC = FloatingOSCView()
    private var oscTrailingConstraint: NSLayoutConstraint?
    // Unclipped root-hosted seekbar hover preview (thumbnail card for video / sleek pill for music)
    private let hoverPreviewCard = NSView()
    private let hoverThumbImageView = NSImageView()
    private let hoverThumbTimeLabel = NSTextField(labelWithString: "")
    private var hoverCardLeadingConstraint: NSLayoutConstraint?
    private let hoverTimePill = NSView()
    private let hoverPillLabel = NSTextField(labelWithString: "")
    private var hoverPillLeadingConstraint: NSLayoutConstraint?
    private let inspectorPanel = InspectorPanelView()
    private let subtitleOverlay = SubtitleInteractiveOverlayView()
    private var lastVideoBadges: [String] = []
    private var lastVideoColorGamma: String = ""
    private let osdPill = NSVisualEffectView()
    private let osdLabel = NSTextField(labelWithString: "")
    private let statsOverlay = DraggableStatsOverlayView()
    private var statsLeadingConstraint: NSLayoutConstraint?
    private var statsTopConstraint: NSLayoutConstraint?
    private let statsLabel = NSTextField(wrappingLabelWithString: "")
    private let statsSparkline = StatsSparklineView()
    private var showStats = false
    private var pendingReturnAfterExitFS = false

    // Playback transport & parity state (matching Windows x64)
    private var musicShuffle = false
    private var repeatMode: RepeatMode = .off
    private var rustABLoopA: Double?
    private var rustABLoopB: Double?
    private var lastRewindTapAt: CFAbsoluteTime = 0
    private var lastForwardTapAt: CFAbsoluteTime = 0
    private var lastVideoScrubDispatchAt: CFAbsoluteTime = 0

    public private(set) var playlistPaths: [String] = []
    private var hasExplicitPlaylist = false
    private var hudHideTimer: Timer?
    private var osdHideTimer: Timer?
    private var isPiP = false
    private var savedNormalFrame: NSRect?
    private var keyMonitor: Any?
    private var mouseMoveMonitor: Any?
    private var gestureMonitor: Any?

    public init() {
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1180, height: 680),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.title = "Saker"
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.isMovableByWindowBackground = true
        win.acceptsMouseMovedEvents = true
        win.appearance = NSAppearance(named: .darkAqua)
        win.backgroundColor = .black
        win.collectionBehavior = [.fullScreenPrimary]
        win.minSize = NSSize(width: 420, height: 240)
        win.center()
        super.init(window: win)
        win.delegate = self

        buildUI()
        // Route-lazy dual engines: `libmpv` is initialized on demand only when opening a video/non-Rust
        // stream, saving ~70 MB RAM and ~15 threads during Pure-Rust lossless music playback!
        setupMediaRemote()
        installEventMonitors()
        screenParamsObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.syncVideoColorPipeline()
        }
    }

    required init?(coder: NSCoder) {
        return nil
    }

    deinit {
        teardownEngine()
    }

    public func teardownEngine() {
        if let obs = screenParamsObserver {
            NotificationCenter.default.removeObserver(obs)
            screenParamsObserver = nil
        }
        if let m = keyMonitor { NSEvent.removeMonitor(m); keyMonitor = nil }
        if let m = mouseMoveMonitor { NSEvent.removeMonitor(m); mouseMoveMonitor = nil }
        if let m = gestureMonitor { NSEvent.removeMonitor(m); gestureMonitor = nil }
        hudHideTimer?.invalidate()
        hudHideTimer = nil
        osdHideTimer?.invalidate()
        osdHideTimer = nil
        rustPollTimer?.invalidate()
        rustPollTimer = nil
        statsRefreshTimer?.invalidate()
        statsRefreshTimer = nil
        rustAudio.destroy()
        nativeVideoEngine?.teardown()
        nativeVideoEngine = nil
        usingNativeVideo = false
        nativeMKVEngine?.stop()
        nativeMKVEngine = nil
        usingNativeMKV = false
        videoView.setNativeAVPlayer(nil)
        videoView.setSampleBufferMode(false)
        videoView.videoLayer.detach()
        _ = videoView.recycleMetalLayer()
        engine?.destroyHandle()
        engine = nil
    }

    private var activePlaybackState: PlaybackState {
        if usingRustAudio { return rustState }
        if usingNativeMKV, let mkv = nativeMKVEngine { return mkv.state }
        if usingNativeVideo, let nv = nativeVideoEngine { return nv.state }
        return engine?.state ?? PlaybackState()
    }

    // MARK: - Setup & Renderer Migration

    /// Lazily initializes the embedded `libmpv` video engine only when a video (or non-Rust audio)
    /// track is actually opened, keeping Pure-Rust Music Mode ultra-light (~35–45 MB, ~8 threads).
    @discardableResult
    private func ensureVideoEngine(preferMetal: Bool = SakerPreferences.shared.metalGpuNextEnabled) -> MPVEngine? {
        if let existing = engine {
            return existing
        }
        setupEngine(preferMetal: preferMetal)
        return engine
    }

    private func setupEngine(preferMetal: Bool = SakerPreferences.shared.metalGpuNextEnabled) {
        // Always render 100% embedded inside `videoView.videoLayer` (`vo=libmpv` + optional 16-bit
        // Float EDR surface) — never allow `libmpv` to spawn an external unembedded `... - mpv` window!
        videoView.setRendererMode(useMetal: false)
        videoView.videoLayer.setEDREnabled(preferMetal)
        videoView.videoLayer.onSurfaceCapabilitiesChanged = { [weak self] _ in
            guard let self else { return }
            self.syncVideoColorPipeline()
            if !self.inspectorPanel.isHidden { self.syncInspector() }
        }
        do {
            let eng = try MPVEngine.createBestAvailable(
                metalLayerPtr: nil,
                preferMetal: preferMetal
            )
            eng.delegate = self
            self.engine = eng
            if let h = eng.handle {
                videoView.videoLayer.attach(mpvHandle: h)
            }
            syncVideoColorPipeline()
            syncPeqToVideoEngine()
        } catch {
            showOSD("Engine error: \(error.localizedDescription)")
        }
    }

    private func desiredVideoColorOutputMode() -> VideoColorOutputMode {
        let edrHeadroom = Double(videoView.currentEDRHeadroom)
        guard SakerPreferences.shared.metalGpuNextEnabled,
              videoView.videoLayer.isFloatSurfaceActive,
              edrHeadroom > 1.05,
              !usingRustAudio,
              let st = engine?.state,
              !st.isAudioOnly else {
            return .sdrDisplayP3
        }
        let g = st.colorGamma.lowercased()
        if g.contains("hlg") {
            return .hdrHLG
        }
        if g.contains("pq") || g.contains("dovi") || g.contains("dolby") {
            return .hdrPQ
        }
        return .sdrDisplayP3
    }

    private func syncVideoColorPipeline() {
        let mode = desiredVideoColorOutputMode()
        videoView.videoLayer.setColorOutputMode(mode)
        engine?.syncColorOutput(mode: mode, edrHeadroom: Double(videoView.currentEDRHeadroom))
    }

    public func setMetalRendererEnabled(_ preferEDR: Bool) {
        SakerPreferences.shared.metalGpuNextEnabled = preferEDR
        videoView.videoLayer.setEDREnabled(preferEDR)
        syncVideoColorPipeline()
        showOSD(
            preferEDR
                ? L10n.tr("XDR 扩展动态范围输出: 开启 (ITU-R BT.2100 PQ / Display P3)", "Extended Dynamic Range: On (BT.2100 PQ / Display P3)")
                : L10n.tr("XDR 扩展动态范围输出: 关闭 (标准 Display P3)", "Extended Dynamic Range: Off (Display P3 sRGB)")
        )
        syncInspector()
    }

    public func applyUpdatedPreferences() {
        let prefs = SakerPreferences.shared
        rustAudio.setExclusive(prefs.dacExclusiveMode)
        rustAudio.setReplayGainMode(prefs.replayGainMode)
        rustAudio.setVisualizerEnabled(prefs.visualizerEnabled)
        rustAudio.setCrossfeed(prefs.crossfeedEnabled)
        audioSpectrumView.isHidden = !prefs.visualizerEnabled
        if !prefs.visualizerEnabled {
            audioSpectrumView.reset()
        }
        if let eng = engine {
            eng.setHwdec(prefs.hwdecEnabled)
            eng.setDeband(prefs.debandEnabled)
            eng.setPropertyString("alang", prefs.preferredAudioLangs)
            eng.setPropertyString("slang", prefs.preferredSubLangs)
            if prefs.subAutoFit && !usingRustAudio && !eng.state.isAudioOnly {
                let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                _ = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
            }
        }
        syncInspector()
    }

    private func syncPeqToVideoEngine() {
        guard let eng = engine, let st = rustAudio.peqState() else { return }
        eng.applyAudioEqualizer(freqs: st.bandFreqs, gains: st.bandGains, preampDb: st.preampDb, enabled: st.enabled)
    }

    private func switchVideoRenderer(preferMetal: Bool) {
        setMetalRendererEnabled(preferMetal)
    }

    private func setupMediaRemote() {
        mediaRemote.onPlay = { [weak self] in
            guard let self else { return }
            if self.usingRustAudio {
                self.rustState.isPaused = false
                self.rustAudio.setPaused(false)
                self.updateOSCForActiveState()
            } else if self.usingNativeMKV {
                self.nativeMKVEngine?.setPaused(false)
            } else if self.usingNativeVideo {
                self.nativeVideoEngine?.setPaused(false)
            } else {
                self.engine?.setPaused(false)
            }
        }
        mediaRemote.onPause = { [weak self] in
            guard let self else { return }
            if self.usingRustAudio {
                self.rustState.isPaused = true
                self.rustAudio.setPaused(true)
                self.updateOSCForActiveState()
            } else if self.usingNativeMKV {
                self.nativeMKVEngine?.setPaused(true)
            } else if self.usingNativeVideo {
                self.nativeVideoEngine?.setPaused(true)
            } else {
                self.engine?.setPaused(true)
            }
        }
        mediaRemote.onTogglePlayPause = { [weak self] in self?.togglePause() }
        mediaRemote.onNextTrack = { [weak self] in self?.playPlaylistDelta(1) }
        mediaRemote.onPreviousTrack = { [weak self] in self?.playPlaylistDelta(-1) }
        mediaRemote.onSeekTo = { [weak self] relSeconds in
            guard let self else { return }
            if self.usingRustAudio {
                let base = self.activeCueSegment(totalDuration: self.rustState.duration)?.start ?? 0.0
                let target = base + max(0.0, relSeconds)
                self.rustAudio.seek(to: target)
                self.rustState.position = target
                self.updateOSCForActiveState()
            } else if self.usingNativeMKV {
                self.nativeMKVEngine?.seek(to: relSeconds)
            } else if self.usingNativeVideo {
                self.nativeVideoEngine?.seek(to: relSeconds, exact: true)
            } else {
                self.engine?.seek(to: relSeconds, exact: true)
            }
        }
    }

    // MARK: - UI Construction

    private func buildUI() {
        guard let win = window else { return }
        let root = NSView()
        root.wantsLayer = true
        root.layer?.backgroundColor = NSColor.black.cgColor

        // 1. Live Video Layer (full-bleed edge-to-edge)
        videoView.translatesAutoresizingMaskIntoConstraints = false
        videoView.onDoubleClick = { [weak self] in self?.toggleFullscreen() }
        videoView.onSingleClick = { [weak self] in
            guard let self else { return }
            if !self.inspectorPanel.isHidden {
                self.setInspectorVisible(false)
            }
            self.wakeHUD()
        }
        videoView.onScrollVolume = { [weak self] delta in self?.adjustVolume(delta) }
        videoView.onScrollSeek = { [weak self] delta in self?.seekRelative(delta) }
        videoView.contextMenuProvider = { [weak self] in self?.buildContextMenu() ?? NSMenu() }
        videoView.onFilesDropped = { [weak self] urls in
            self?.handleDroppedURLs(urls)
        }
        root.addSubview(videoView)

        // 2. Dedicated Apple Music-style Darkroom Audio Stage (hidden during video)
        buildAudioStage()
        audioStageView.contextMenuProvider = { [weak self] in self?.buildContextMenu() ?? NSMenu() }
        audioStageView.onDoubleClick = { [weak self] in self?.toggleFullscreen() }
        audioStageView.onSingleClick = { [weak self] in
            guard let self else { return }
            if !self.inspectorPanel.isHidden {
                self.setInspectorVisible(false)
            }
            self.wakeHUD()
        }
        audioStageView.onScrollVolume = { [weak self] delta in self?.adjustVolume(delta) }
        audioStageView.onFilesDropped = { [weak self] urls in self?.handleDroppedURLs(urls) }
        root.addSubview(audioStageView)

        // 3. Top Cinema Gradient Scrim (Video Mode only — zero solid gray slab, zero `<` chevron!)
        topBarView.translatesAutoresizingMaskIntoConstraints = false

        titleLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        titleLabel.textColor = NSColor(white: 1.0, alpha: 0.94)
        titleLabel.alignment = .center
        titleLabel.lineBreakMode = .byTruncatingMiddle
        titleLabel.translatesAutoresizingMaskIntoConstraints = false

        badgeStack.orientation = .horizontal
        badgeStack.spacing = 6
        badgeStack.alignment = .centerY
        badgeStack.translatesAutoresizingMaskIntoConstraints = false

        pipRestoreButton = SakerTheme.pillButton(
            title: L10n.tr("返回", "Restore"),
            accent: true,
            target: self,
            action: #selector(ctxTogglePiP)
        )
        pipRestoreButton.isHidden = true

        topBarView.addSubview(titleLabel)
        topBarView.addSubview(badgeStack)
        topBarView.addSubview(pipRestoreButton)
        root.addSubview(topBarView)

        // 4. Windows x64-Matched Pure Transparent 2-Row Edge-to-Edge Bottom Control Bar
        floatingOSC.onTogglePause = { [weak self] in self?.togglePause() }
        floatingOSC.onPrevTrack = { [weak self] in self?.playPlaylistDelta(-1) }
        floatingOSC.onNextTrack = { [weak self] in self?.playPlaylistDelta(1) }
        floatingOSC.onSeekRelative = { [weak self] d in self?.seekRelative(d) }
        floatingOSC.onTapRewind = { [weak self] in self?.handleSmartTransportTap(forward: false) }
        floatingOSC.onTapForward = { [weak self] in self?.handleSmartTransportTap(forward: true) }
        floatingOSC.onResetSpeed = { [weak self] in self?.setPlaybackSpeed(1.0) }
        floatingOSC.onToggleShuffle = { [weak self] in self?.toggleShuffle() }
        floatingOSC.onCycleRepeat = { [weak self] in self?.cycleRepeatMode() }
        floatingOSC.onScrubTo = { [weak self] absSecs, isFinal in
            guard let self else { return }
            if self.usingRustAudio {
                self.rustState.position = absSecs
                // Coalesce audio scrub drags so Rust FIFO command queue never backs up (Codex P2 #3)
                if isFinal {
                    self.rustAudio.seek(to: absSecs)
                }
                self.updateOSCForActiveState()
            } else if self.usingNativeMKV, let mkv = self.nativeMKVEngine {
                if isFinal {
                    mkv.seek(to: absSecs)
                }
            } else if self.usingNativeVideo, let nv = self.nativeVideoEngine {
                let now = CFAbsoluteTimeGetCurrent()
                let interval = nv.state.isNetworkStream ? 0.18 : 0.05
                if isFinal || (now - self.lastVideoScrubDispatchAt) >= interval {
                    self.lastVideoScrubDispatchAt = now
                    nv.seek(to: absSecs, exact: isFinal)
                }
            } else {
                // On NAS/SMB streams commit seek cleanly on release (zero SMB thrash); on local SSD scrub keyframes at ~20Hz
                let isNet = self.engine?.state.isNetworkStream ?? false
                let now = CFAbsoluteTimeGetCurrent()
                if isFinal || (!isNet && (now - self.lastVideoScrubDispatchAt) >= 0.05) {
                    self.lastVideoScrubDispatchAt = now
                    self.engine?.seek(to: absSecs, exact: isFinal)
                }
            }
            self.wakeHUD()
        }
        floatingOSC.onVolumeChanged = { [weak self] v in
            guard let self else { return }
            SakerPreferences.shared.volume = v
            if self.usingRustAudio {
                self.rustState.volume = v
                self.rustAudio.setVolume(v)
            } else if self.usingNativeMKV {
                self.nativeMKVEngine?.setVolume(v)
            } else if self.usingNativeVideo {
                self.nativeVideoEngine?.setVolume(v)
            } else {
                self.engine?.setVolume(v)
            }
            self.showOSD(String(format: L10n.tr("音量 %.0f%%", "Volume %.0f%%"), v))
        }
        floatingOSC.onToggleMute = { [weak self] in self?.toggleMute() }
        floatingOSC.onToggleInspectorTab = { [weak self] tab in self?.toggleInspector(tab: tab) }
        floatingOSC.onToggleStats = { [weak self] in self?.toggleStatsOverlay() }
        floatingOSC.onTogglePiP = { [weak self] in self?.togglePiP() }
        floatingOSC.onToggleFullscreen = { [weak self] in self?.toggleFullscreen() }
        floatingOSC.onSeekbarHover = { [weak self] absSec, label, xInOSC in
            guard let self else { return }
            guard let absSec, let xInOSC else {
                self.hoverPreviewCard.isHidden = true
                self.hoverTimePill.isHidden = true
                return
            }
            let rootW = self.window?.contentView?.bounds.width ?? 1000
            self.hoverPillLabel.stringValue = label
            let pillW = max(56, self.hoverPillLabel.intrinsicContentSize.width + 18)
            self.hoverPillLeadingConstraint?.constant = min(max(xInOSC - pillW * 0.5, 12), max(12, rootW - pillW - 12))

            if self.usingRustAudio || self.activePlaybackState.isAudioOnly {
                self.hoverPreviewCard.isHidden = true
                self.hoverTimePill.isHidden = false
                return
            }

            // Video mode: show sleek timestamp pill immediately, upgrade to 160×90 thumbnail as soon as frame arrives
            self.hoverThumbTimeLabel.stringValue = label
            self.hoverCardLeadingConstraint?.constant = min(max(xInOSC - 80.0, 12), max(12, rootW - 172.0))
            if self.hoverPreviewCard.isHidden {
                self.hoverTimePill.isHidden = false
            }
            self.thumbnailer.requestThumbnail(at: absSec) { [weak self] _, img in
                guard let self, !self.hoverTimePill.isHidden || !self.hoverPreviewCard.isHidden else { return }
                if let img {
                    self.hoverThumbImageView.image = img
                    self.hoverTimePill.isHidden = true
                    self.hoverPreviewCard.isHidden = false
                }
            }
        }
        root.addSubview(floatingOSC)

        // 4B. Unclipped root-hosted floating seekbar preview card (160×90 video thumbnail) & timestamp pill
        hoverPreviewCard.wantsLayer = true
        hoverPreviewCard.layer?.backgroundColor = NSColor(red: 0.055, green: 0.071, blue: 0.106, alpha: 0.96).cgColor
        hoverPreviewCard.layer?.cornerRadius = 8
        hoverPreviewCard.layer?.borderWidth = 1
        hoverPreviewCard.layer?.borderColor = SakerTheme.borderHairline.cgColor
        hoverPreviewCard.layer?.masksToBounds = true
        hoverPreviewCard.isHidden = true
        hoverPreviewCard.translatesAutoresizingMaskIntoConstraints = false

        hoverThumbImageView.imageScaling = .scaleProportionallyUpOrDown
        hoverThumbImageView.translatesAutoresizingMaskIntoConstraints = false
        hoverThumbTimeLabel.font = .monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold)
        hoverThumbTimeLabel.textColor = SakerTheme.amber
        hoverThumbTimeLabel.alignment = .center
        hoverThumbTimeLabel.wantsLayer = true
        hoverThumbTimeLabel.layer?.backgroundColor = NSColor(white: 0.0, alpha: 0.76).cgColor
        hoverThumbTimeLabel.translatesAutoresizingMaskIntoConstraints = false
        hoverPreviewCard.addSubview(hoverThumbImageView)
        hoverPreviewCard.addSubview(hoverThumbTimeLabel)
        root.addSubview(hoverPreviewCard)

        hoverTimePill.wantsLayer = true
        hoverTimePill.layer?.backgroundColor = NSColor(red: 0.055, green: 0.071, blue: 0.106, alpha: 0.94).cgColor
        hoverTimePill.layer?.cornerRadius = 6
        hoverTimePill.layer?.borderWidth = 1
        hoverTimePill.layer?.borderColor = SakerTheme.borderHairline.cgColor
        hoverTimePill.isHidden = true
        hoverTimePill.translatesAutoresizingMaskIntoConstraints = false
        hoverPillLabel.font = .monospacedDigitSystemFont(ofSize: 11.0, weight: .semibold)
        hoverPillLabel.textColor = SakerTheme.amber
        hoverPillLabel.translatesAutoresizingMaskIntoConstraints = false
        hoverTimePill.addSubview(hoverPillLabel)
        root.addSubview(hoverTimePill)

        // 5. Slide-Over Frosted Inspector Panel
        inspectorPanel.isHidden = true
        inspectorPanel.onClose = { [weak self] in self?.setInspectorVisible(false) }
        inspectorPanel.onSelectSubTrack = { [weak self] id in
            guard let self else { return }
            if self.usingNativeMKV {
                self.handoffNativeVideoToMpv { eng in
                    let b = self.window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                    eng.selectSubtitleTrack(id, winW: Double(b.width), winH: Double(b.height))
                }
            } else if self.usingNativeVideo, let nv = self.nativeVideoEngine {
                nv.selectSubtitleTrack(id)
            } else {
                let b = self.window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                self.engine?.selectSubtitleTrack(id, winW: Double(b.width), winH: Double(b.height))
            }
            self.showOSD(id <= 0 ? L10n.tr("主字幕: 关闭", "Subtitles Off") : "\(L10n.tr("主字幕", "Subtitle")) #\(id)")
        }
        inspectorPanel.onSelectSecondarySubTrack = { [weak self] id in
            guard let self else { return }
            if self.usingNativeVideo || self.usingNativeMKV {
                self.handoffNativeVideoToMpv { eng in
                    eng.selectSecondarySubtitleTrack(id)
                }
            } else {
                self.engine?.selectSecondarySubtitleTrack(id)
            }
            self.syncInspector()
            self.showOSD(id <= 0 ? L10n.tr("副字幕: 关闭", "Secondary Subtitle Off") : "\(L10n.tr("副字幕", "Secondary Subtitle")) #\(id)")
        }
        inspectorPanel.onSelectAudioTrack = { [weak self] id in
            guard let self else { return }
            if self.usingNativeMKV, let mkv = self.nativeMKVEngine {
                mkv.selectAudioTrack(id)
            } else if self.usingNativeVideo, let nv = self.nativeVideoEngine {
                nv.selectAudioTrack(id)
            } else {
                self.engine?.selectAudioTrack(id)
            }
            self.showOSD("\(L10n.tr("音轨", "Audio Track")) #\(id)")
        }
        inspectorPanel.onToggleAutoSubFit = { [weak self] on in
            SakerPreferences.shared.subAutoFit = on
            if on, let self, let eng = self.engine {
                let b = self.window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                let fit = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
                self.showOSD(String(format: "Auto Black-Bar Fit (%.2f× · %d%%)", fit.scale, fit.pos))
            } else {
                self?.showOSD(L10n.tr("手动字幕位置模式", "Manual Subtitle Mode"))
            }
        }
        inspectorPanel.onSetSubScale = { [weak self] scale in
            SakerPreferences.shared.subAutoFit = false
            self?.engine?.setSubScale(scale)
            self?.showOSD(String(format: "Subtitle Size: %.2f×", SakerPreferences.shared.subScale))
        }
        inspectorPanel.onSetSubPos = { [weak self] pos in
            SakerPreferences.shared.subAutoFit = false
            self?.engine?.setSubPos(pos)
            self?.showOSD("Subtitle Position: \(SakerPreferences.shared.subPos)%")
        }
        inspectorPanel.onSnapSubBlackBar = { [weak self] in
            guard let self, let eng = self.engine else { return }
            SakerPreferences.shared.subAutoFit = false
            let target = eng.activeSubtitleIsBitmap() ? 113 : 100
            eng.setSubPos(target)
            self.showOSD("Subtitle Position: Black Bar (\(target)%)")
        }
        inspectorPanel.onAdjustSubDelay = { [weak self] delay in
            self?.engine?.setSubDelay(delay)
            self?.showOSD(String(format: "Subtitle Delay: %+.1fs", delay))
        }
        inspectorPanel.onLoadExternalSub = { [weak self] in self?.promptLoadExternalSubtitle() }
        inspectorPanel.onOpenInteractiveSubEditor = { [weak self] in
            self?.setInteractiveSubtitleEditorVisible(true)
        }
        inspectorPanel.onSetSubStylePreset = { [weak self] preset in
            let names = [
                L10n.tr("影院纯白", "Cinema White"),
                L10n.tr("HDR 柔白", "HDR Soft"),
                L10n.tr("电影暖黄", "Cinema Gold"),
                L10n.tr("半透明底框", "Glass Box")
            ]
            SakerPreferences.shared.subStylePreset = preset
            self?.engine?.setSubStylePreset(preset)
            self?.showOSD("\(L10n.tr("字幕风格", "Subtitle Style")): \(names[min(max(preset, 0), names.count - 1)])")
        }
        inspectorPanel.onToggleSubBold = { [weak self] bold in
            SakerPreferences.shared.subBold = bold
            self?.engine?.setSubBold(bold)
            self?.showOSD(bold ? L10n.tr("字幕加粗: 开启", "Subtitle Bold: On") : L10n.tr("字幕加粗: 关闭", "Subtitle Bold: Off"))
        }
        inspectorPanel.onSetShaderPreset = { [weak self] preset in
            guard let self else { return }
            let names = [L10n.tr("关闭", "Off"), L10n.tr("影院锐化 (EWA Lanczos)", "Cinema Crisp"), "Anime Crisp + Deband"]
            let label = names[min(max(preset, 0), names.count - 1)]
            if (self.usingNativeVideo || self.usingNativeMKV) && preset > 0 {
                self.handoffNativeVideoToMpv { eng in
                    eng.setVideoShaderPreset(preset)
                }
            } else {
                self.engine?.setVideoShaderPreset(preset)
            }
            self.showOSD("\(L10n.tr("画面超分 / 锐化", "Video Filter")): \(label)")
        }
        inspectorPanel.onSetSpeed = { [weak self] spd in
            self?.setPlaybackSpeed(spd)
        }
        inspectorPanel.onToggleHwdec = { [weak self] on in
            self?.engine?.setHwdec(on)
            self?.showOSD(on ? L10n.tr("硬件解码: VideoToolbox", "Hardware Decode: VideoToolbox") : L10n.tr("CPU 软件解码", "Software CPU Decode"))
        }
        inspectorPanel.onToggleDeband = { [weak self] on in
            self?.engine?.setDeband(on)
            self?.showOSD(on ? L10n.tr("去色带: 开启", "Deband: On") : L10n.tr("去色带: 关闭", "Deband: Off"))
        }
        inspectorPanel.onToggleMetalRenderer = { [weak self] on in
            self?.switchVideoRenderer(preferMetal: on)
        }
        inspectorPanel.onSetAspectRatio = { [weak self] ratio in
            self?.setAspectRatio(ratio)
        }
        inspectorPanel.onRotateVideo = { [weak self] in
            self?.rotateVideoClockwise()
        }
        inspectorPanel.onCycleABLoop = { [weak self] in
            self?.cycleABLoop()
        }
        inspectorPanel.onFrameStep = { [weak self] forward in
            self?.frameStep(forward: forward)
        }
        inspectorPanel.onAdjustAudioDelay = { [weak self] delay in
            self?.setAudioDelay(delay)
        }
        inspectorPanel.onSetVideoColorEQ = { [weak self] b, c, s, g in
            self?.engine?.setVideoColorEQ(brightness: b, contrast: c, saturation: s, gamma: g)
            self?.showOSD("Color EQ  B:\(b) C:\(c) S:\(s) G:\(g)")
        }
        inspectorPanel.onToggleDacExclusive = { [weak self] on in
            self?.rustAudio.setExclusive(on)
            self?.showOSD(
                on
                    ? L10n.tr("硬件自动采样率 / 独占请求已开启", "Hardware Auto-Rate / Exclusive Requested")
                    : L10n.tr("已恢复系统原始采样率 (共享输出)", "Restored System Sample Rate (Shared Output)")
            )
            self?.syncInspector()
        }
        inspectorPanel.onSetReplayGainMode = { [weak self] mode in
            guard let self else { return }
            self.rustAudio.setReplayGainMode(mode)
            let names = [
                L10n.tr("ReplayGain: 关闭 (Bit-Exact 直通)", "ReplayGain: Off (Bit-Exact)"),
                L10n.tr("ReplayGain: 单曲增益", "ReplayGain: Track"),
                L10n.tr("ReplayGain: 专辑增益", "ReplayGain: Album")
            ]
            self.showOSD(names.indices.contains(mode) ? names[mode] : names[0])
            self.syncInspector()
        }
        inspectorPanel.onToggleVisualizer = { [weak self] on in
            guard let self else { return }
            self.rustAudio.setVisualizerEnabled(on)
            self.audioSpectrumView.isHidden = !on
            if !on { self.audioSpectrumView.reset() }
            self.showOSD(on ? L10n.tr("24 段实时频谱: 开启", "24-Band Spectrum: On") : L10n.tr("24 段实时频谱: 关闭 (0% CPU)", "24-Band Spectrum: Off (0% CPU)"))
        }
        inspectorPanel.onSetPeqPreset = { [weak self] presetId in
            guard let self else { return }
            self.rustAudio.setPeqPreset(presetId)
            self.syncPeqToVideoEngine()
            let names = [L10n.tr("关闭", "Off"), "Harman Reference", L10n.tr("暖声低频", "Warm Bass"), L10n.tr("人声清澈", "Vocal Clarity")]
            let label = names.indices.contains(presetId) ? names[presetId] : "Off"
            self.showOSD("10-Band PEQ: \(label)")
            if let st = self.rustAudio.peqState() {
                self.inspectorPanel.refreshPeqDisplay(st)
            }
        }
        inspectorPanel.onSetPeqBand = { [weak self] idx, gain in
            guard let self else { return }
            self.rustAudio.setPeqBand(idx, gainDb: gain)
            self.syncPeqToVideoEngine()
        }
        inspectorPanel.onImportAutoEq = { [weak self] in
            self?.promptImportAutoEqProfile()
        }
        inspectorPanel.onToggleCrossfeed = { [weak self] on in
            self?.rustAudio.setCrossfeed(on)
            self?.showOSD(on ? "Bauer Crossfeed: On" : "Bauer Crossfeed: Off")
        }
        inspectorPanel.onSelectCueTrack = { [weak self] track in
            self?.jumpToCueTrack(track)
        }
        inspectorPanel.onOpenPlaylistItem = { [weak self] path in
            guard let self else { return }
            self.openMedia(path: path, explicitPlaylist: self.hasExplicitPlaylist ? self.playlistPaths : nil)
        }
        inspectorPanel.onSeekChapter = { [weak self] sec in self?.engine?.seek(to: sec, exact: true) }
        root.addSubview(inspectorPanel)

        // 6. Floating Darkroom Optical OSD Pill (`#0E121BE6` + `#FFFFFF1F` border)
        osdPill.material = .hudWindow
        osdPill.blendingMode = .withinWindow
        osdPill.state = .inactive
        osdPill.appearance = NSAppearance(named: .darkAqua)
        osdPill.wantsLayer = true
        osdPill.layer?.backgroundColor = SakerTheme.glassObsidian.cgColor
        osdPill.layer?.cornerRadius = 8
        osdPill.layer?.borderWidth = 1
        osdPill.layer?.borderColor = SakerTheme.glassBorder.cgColor
        osdPill.alphaValue = 0
        osdPill.translatesAutoresizingMaskIntoConstraints = false

        osdLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        osdLabel.textColor = SakerTheme.textPrimary
        osdLabel.translatesAutoresizingMaskIntoConstraints = false
        osdPill.addSubview(osdLabel)
        root.addSubview(osdPill)

        // 7. Draggable Darkroom Optical Stats for Nerds Overlay (`#101319E8`, Windows x64 parity with `[×]` close)
        statsOverlay.material = .hudWindow
        statsOverlay.blendingMode = .withinWindow
        statsOverlay.state = .inactive
        statsOverlay.appearance = NSAppearance(named: .darkAqua)
        statsOverlay.wantsLayer = true
        statsOverlay.layer?.backgroundColor = NSColor(red: 0.063, green: 0.075, blue: 0.098, alpha: 0.91).cgColor
        statsOverlay.layer?.cornerRadius = 8
        statsOverlay.layer?.borderWidth = 1
        statsOverlay.layer?.borderColor = SakerTheme.glassBorder.cgColor
        statsOverlay.isHidden = true
        statsOverlay.translatesAutoresizingMaskIntoConstraints = false
        statsOverlay.onDragDelta = { [weak self] dx, dy in
            guard let self, let rootBounds = self.window?.contentView?.bounds else { return }
            let nextLead = (self.statsLeadingConstraint?.constant ?? 20) + dx
            let nextTop = (self.statsTopConstraint?.constant ?? 54) - dy
            let maxLead = max(20, rootBounds.width - self.statsOverlay.bounds.width - 20)
            let maxTop = max(44, rootBounds.height - self.statsOverlay.bounds.height - 108)
            self.statsLeadingConstraint?.constant = min(max(nextLead, 12), maxLead)
            self.statsTopConstraint?.constant = min(max(nextTop, 44), maxTop)
        }

        let statsCloseBtn = SakerTheme.falconButton(
            icon: .close,
            size: 11.0,
            tint: SakerTheme.textMuted,
            tooltip: L10n.tr("关闭极客统计", "Close Stats for Nerds"),
            target: self,
            action: #selector(ctxToggleStats)
        )

        statsLabel.font = .monospacedSystemFont(ofSize: 11.0, weight: .regular)
        statsLabel.textColor = SakerTheme.textPrimary
        statsLabel.isEditable = false
        statsLabel.isSelectable = false
        statsLabel.drawsBackground = false
        statsLabel.isBezeled = false
        statsLabel.translatesAutoresizingMaskIntoConstraints = false
        statsSparkline.translatesAutoresizingMaskIntoConstraints = false
        statsOverlay.addSubview(statsLabel)
        statsOverlay.addSubview(statsSparkline)
        statsOverlay.addSubview(statsCloseBtn)
        root.addSubview(statsOverlay)

        // 7B. Direct-Manipulation On-Canvas Subtitle Editor Overlay
        subtitleOverlay.isHidden = true
        subtitleOverlay.translatesAutoresizingMaskIntoConstraints = false
        subtitleOverlay.onScaleChanged = { [weak self] scale in
            SakerPreferences.shared.subAutoFit = false
            self?.engine?.setSubScale(scale)
        }
        subtitleOverlay.onPosChanged = { [weak self] pos in
            SakerPreferences.shared.subAutoFit = false
            self?.engine?.setSubPos(pos)
        }
        subtitleOverlay.onStylePresetSelected = { [weak self] preset in
            SakerPreferences.shared.subStylePreset = preset
            self?.engine?.setSubStylePreset(preset)
        }
        subtitleOverlay.onBoldToggled = { [weak self] bold in
            SakerPreferences.shared.subBold = bold
            self?.engine?.setSubBold(bold)
        }
        subtitleOverlay.onAutoBlackBar = { [weak self] in
            guard let self else { return }
            SakerPreferences.shared.subAutoFit = true
            let b = self.window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
            if let fit = self.engine?.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height)) {
                self.subtitleOverlay.syncState(
                    scale: fit.scale,
                    pos: fit.pos,
                    snapPos: (self.engine?.activeSubtitleIsBitmap() == true) ? 113 : 100,
                    style: SakerPreferences.shared.subStylePreset,
                    bold: SakerPreferences.shared.subBold
                )
            }
        }
        subtitleOverlay.onDismiss = { [weak self] in
            self?.setInteractiveSubtitleEditorVisible(false)
        }
        root.addSubview(subtitleOverlay, positioned: .above, relativeTo: videoView)

        win.contentView = root

        let topTrailing = topBarView.trailingAnchor.constraint(equalTo: root.trailingAnchor)
        let oscTrailing = floatingOSC.trailingAnchor.constraint(equalTo: root.trailingAnchor)
        let stLead = statsOverlay.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20)
        let stTop = statsOverlay.topAnchor.constraint(equalTo: root.topAnchor, constant: 54)
        let hCardLead = hoverPreviewCard.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 24)
        let hPillLead = hoverTimePill.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 24)
        self.topBarTrailingConstraint = topTrailing
        self.oscTrailingConstraint = oscTrailing
        self.statsLeadingConstraint = stLead
        self.statsTopConstraint = stTop
        self.hoverCardLeadingConstraint = hCardLead
        self.hoverPillLeadingConstraint = hPillLead

        NSLayoutConstraint.activate([
            videoView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            videoView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            videoView.topAnchor.constraint(equalTo: root.topAnchor),
            videoView.bottomAnchor.constraint(equalTo: root.bottomAnchor),

            subtitleOverlay.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            subtitleOverlay.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            subtitleOverlay.topAnchor.constraint(equalTo: root.topAnchor),
            subtitleOverlay.bottomAnchor.constraint(equalTo: root.bottomAnchor),

            audioStageView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            audioStageView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            audioStageView.topAnchor.constraint(equalTo: root.topAnchor),
            audioStageView.bottomAnchor.constraint(equalTo: root.bottomAnchor),

            topBarView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            topTrailing,
            topBarView.topAnchor.constraint(equalTo: root.topAnchor),
            topBarView.heightAnchor.constraint(equalToConstant: 80),

            titleLabel.centerXAnchor.constraint(equalTo: topBarView.centerXAnchor).withPriority(.defaultLow),
            titleLabel.topAnchor.constraint(equalTo: topBarView.topAnchor, constant: 12),
            titleLabel.leadingAnchor.constraint(greaterThanOrEqualTo: topBarView.leadingAnchor, constant: 86).withPriority(NSLayoutConstraint.Priority(999)),
            titleLabel.trailingAnchor.constraint(lessThanOrEqualTo: badgeStack.leadingAnchor, constant: -12).withPriority(NSLayoutConstraint.Priority(999)),

            badgeStack.trailingAnchor.constraint(equalTo: pipRestoreButton.leadingAnchor, constant: -8).withPriority(.defaultHigh),
            badgeStack.trailingAnchor.constraint(lessThanOrEqualTo: topBarView.trailingAnchor, constant: -16),
            badgeStack.centerYAnchor.constraint(equalTo: titleLabel.centerYAnchor),

            pipRestoreButton.trailingAnchor.constraint(equalTo: topBarView.trailingAnchor, constant: -16),
            pipRestoreButton.centerYAnchor.constraint(equalTo: titleLabel.centerYAnchor),
            pipRestoreButton.heightAnchor.constraint(equalToConstant: 24),

            // Pure Transparent 2-Row Edge-to-Edge Bottom Bar (1:1 Windows x64 geometry — zero Fullscreen clamping!)
            floatingOSC.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            oscTrailing,
            floatingOSC.bottomAnchor.constraint(equalTo: root.bottomAnchor),

            hCardLead,
            hoverPreviewCard.bottomAnchor.constraint(equalTo: floatingOSC.topAnchor, constant: -4),
            hoverPreviewCard.widthAnchor.constraint(equalToConstant: 160),
            hoverPreviewCard.heightAnchor.constraint(equalToConstant: 90),
            hoverThumbImageView.leadingAnchor.constraint(equalTo: hoverPreviewCard.leadingAnchor),
            hoverThumbImageView.trailingAnchor.constraint(equalTo: hoverPreviewCard.trailingAnchor),
            hoverThumbImageView.topAnchor.constraint(equalTo: hoverPreviewCard.topAnchor),
            hoverThumbImageView.bottomAnchor.constraint(equalTo: hoverPreviewCard.bottomAnchor),
            hoverThumbTimeLabel.leadingAnchor.constraint(equalTo: hoverPreviewCard.leadingAnchor),
            hoverThumbTimeLabel.trailingAnchor.constraint(equalTo: hoverPreviewCard.trailingAnchor),
            hoverThumbTimeLabel.bottomAnchor.constraint(equalTo: hoverPreviewCard.bottomAnchor),
            hoverThumbTimeLabel.heightAnchor.constraint(equalToConstant: 18),

            hPillLead,
            hoverTimePill.bottomAnchor.constraint(equalTo: floatingOSC.topAnchor, constant: -4),
            hoverTimePill.heightAnchor.constraint(equalToConstant: 24),
            hoverPillLabel.leadingAnchor.constraint(equalTo: hoverTimePill.leadingAnchor, constant: 9),
            hoverPillLabel.trailingAnchor.constraint(equalTo: hoverTimePill.trailingAnchor, constant: -9),
            hoverPillLabel.centerYAnchor.constraint(equalTo: hoverTimePill.centerYAnchor),

            inspectorPanel.topAnchor.constraint(equalTo: root.topAnchor),
            inspectorPanel.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            inspectorPanel.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            inspectorPanel.widthAnchor.constraint(equalToConstant: 316),

            osdPill.topAnchor.constraint(equalTo: root.topAnchor, constant: 54),
            osdPill.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            osdLabel.leadingAnchor.constraint(equalTo: osdPill.leadingAnchor, constant: 12),
            osdLabel.trailingAnchor.constraint(equalTo: osdPill.trailingAnchor, constant: -12),
            osdLabel.topAnchor.constraint(equalTo: osdPill.topAnchor, constant: 6),
            osdLabel.bottomAnchor.constraint(equalTo: osdPill.bottomAnchor, constant: -6),

            stTop,
            stLead,
            statsOverlay.trailingAnchor.constraint(lessThanOrEqualTo: root.trailingAnchor, constant: -20),
            statsOverlay.bottomAnchor.constraint(lessThanOrEqualTo: floatingOSC.topAnchor, constant: -12),
            statsOverlay.widthAnchor.constraint(lessThanOrEqualToConstant: 430),
            statsCloseBtn.topAnchor.constraint(equalTo: statsOverlay.topAnchor, constant: 7),
            statsCloseBtn.trailingAnchor.constraint(equalTo: statsOverlay.trailingAnchor, constant: -8),
            statsCloseBtn.widthAnchor.constraint(equalToConstant: 18),
            statsCloseBtn.heightAnchor.constraint(equalToConstant: 18),
            statsLabel.leadingAnchor.constraint(equalTo: statsOverlay.leadingAnchor, constant: 12),
            statsLabel.trailingAnchor.constraint(equalTo: statsCloseBtn.leadingAnchor, constant: -6),
            statsLabel.topAnchor.constraint(equalTo: statsOverlay.topAnchor, constant: 9),
            statsSparkline.leadingAnchor.constraint(equalTo: statsOverlay.leadingAnchor, constant: 12),
            statsSparkline.trailingAnchor.constraint(equalTo: statsOverlay.trailingAnchor, constant: -12),
            statsSparkline.topAnchor.constraint(equalTo: statsLabel.bottomAnchor, constant: 6),
            statsSparkline.heightAnchor.constraint(equalToConstant: 32),
            statsSparkline.bottomAnchor.constraint(equalTo: statsOverlay.bottomAnchor, constant: -9)
        ])
    }

    private func buildAudioStage() {
        audioStageView.isHidden = true
        audioStageView.translatesAutoresizingMaskIntoConstraints = false
        audioStageView.onBoundsChanged = { [weak self] sz in
            self?.updateResponsiveMusicStage(for: sz)
        }

        // Full-bleed edge-to-edge CoreImage ambient album-art glow + darkroom readability scrim
        ambientBackdropView.imageScaling = .scaleAxesIndependently
        ambientBackdropView.wantsLayer = true
        ambientBackdropView.alphaValue = 0.0
        ambientBackdropView.translatesAutoresizingMaskIntoConstraints = false

        ambientScrimHost.wantsLayer = true
        ambientScrimHost.translatesAutoresizingMaskIntoConstraints = false
        audioStageView.installScrimAbove(ambientScrimHost)

        audioStageView.addSubview(ambientBackdropView)
        audioStageView.addSubview(ambientScrimHost)

        artCardView.wantsLayer = true
        artCardView.layer?.cornerRadius = 20
        artCardView.layer?.backgroundColor = NSColor(red: 0.11, green: 0.13, blue: 0.19, alpha: 0.92).cgColor
        artCardView.layer?.borderWidth = 0.8
        artCardView.layer?.borderColor = NSColor(white: 1.0, alpha: 0.14).cgColor
        artCardView.layer?.shadowColor = NSColor.black.cgColor
        artCardView.layer?.shadowOpacity = 0.58
        artCardView.layer?.shadowRadius = 32
        artCardView.layer?.shadowOffset = CGSize(width: 0, height: -14)
        artCardView.translatesAutoresizingMaskIntoConstraints = false

        audioFallbackIcon.image = SakerIcons.image(.music, size: 64.0, color: SakerTheme.amber.withAlphaComponent(0.70))
        audioFallbackIcon.translatesAutoresizingMaskIntoConstraints = false
        artCardView.addSubview(audioFallbackIcon)

        audioArtworkView.imageScaling = .scaleProportionallyUpOrDown
        audioArtworkView.wantsLayer = true
        audioArtworkView.layer?.cornerRadius = 20
        audioArtworkView.layer?.masksToBounds = true
        audioArtworkView.isHidden = true
        audioArtworkView.translatesAutoresizingMaskIntoConstraints = false
        artCardView.addSubview(audioArtworkView)

        audioTitleLabel.font = .systemFont(ofSize: 24, weight: .bold)
        audioTitleLabel.textColor = .white
        audioTitleLabel.alignment = .center
        audioTitleLabel.lineBreakMode = .byTruncatingMiddle
        audioTitleLabel.translatesAutoresizingMaskIntoConstraints = false

        audioSubtitleLabel.font = .systemFont(ofSize: 15, weight: .medium)
        audioSubtitleLabel.textColor = NSColor(white: 1.0, alpha: 0.72)
        audioSubtitleLabel.alignment = .center
        audioSubtitleLabel.lineBreakMode = .byTruncatingTail
        audioSubtitleLabel.translatesAutoresizingMaskIntoConstraints = false

        audioQualityButton.isBordered = false
        audioQualityButton.wantsLayer = true
        audioQualityButton.layer?.cornerRadius = 5
        audioQualityButton.layer?.borderWidth = 0.8
        audioQualityButton.layer?.borderColor = NSColor(white: 1.0, alpha: 0.24).cgColor
        audioQualityButton.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
        audioQualityButton.font = .systemFont(ofSize: 10.5, weight: .semibold)
        audioQualityButton.contentTintColor = NSColor(white: 1.0, alpha: 0.82)
        audioQualityButton.toolTip = nil
        audioQualityButton.target = nil
        audioQualityButton.action = nil
        audioQualityButton.isHidden = true
        audioQualityButton.translatesAutoresizingMaskIntoConstraints = false

        lyricPrimaryLabel.font = .systemFont(ofSize: 16.5, weight: .semibold)
        lyricPrimaryLabel.textColor = SakerTheme.amber
        lyricPrimaryLabel.alignment = .center
        lyricPrimaryLabel.lineBreakMode = .byTruncatingTail
        lyricPrimaryLabel.isHidden = true
        lyricPrimaryLabel.translatesAutoresizingMaskIntoConstraints = false

        lyricTranslationLabel.font = .systemFont(ofSize: 13.5, weight: .regular)
        lyricTranslationLabel.textColor = NSColor(white: 1.0, alpha: 0.66)
        lyricTranslationLabel.alignment = .center
        lyricTranslationLabel.lineBreakMode = .byTruncatingTail
        lyricTranslationLabel.isHidden = true
        lyricTranslationLabel.translatesAutoresizingMaskIntoConstraints = false

        audioSpectrumView.translatesAutoresizingMaskIntoConstraints = false
        audioSpectrumView.isHidden = !SakerPreferences.shared.visualizerEnabled

        let contentStack = NSStackView(views: [
            artCardView,
            audioTitleLabel,
            audioSubtitleLabel,
            audioQualityButton,
            lyricPrimaryLabel,
            lyricTranslationLabel,
            audioSpectrumView
        ])
        contentStack.orientation = .vertical
        contentStack.alignment = .centerX
        contentStack.spacing = 6
        contentStack.detachesHiddenViews = true
        contentStack.setCustomSpacing(22, after: artCardView)
        contentStack.setCustomSpacing(8, after: audioSubtitleLabel)
        contentStack.setCustomSpacing(16, after: audioQualityButton)
        contentStack.setCustomSpacing(14, after: lyricTranslationLabel)
        contentStack.translatesAutoresizingMaskIntoConstraints = false
        audioStackRef = contentStack
        audioStageView.addSubview(contentStack)

        splitLyricsView.isHidden = true
        splitLyricsView.translatesAutoresizingMaskIntoConstraints = false
        splitLyricsView.onSeekToTime = { [weak self] ts in
            guard let self, self.usingRustAudio else { return }
            self.rustAudio.seek(to: ts)
            self.rustState.position = ts
            self.updateOSCForActiveState()
        }
        audioStageView.addSubview(splitLyricsView)

        let artW = artCardView.widthAnchor.constraint(equalToConstant: 256)
        let artH = artCardView.heightAnchor.constraint(equalToConstant: 256)
        self.artWidthConstraint = artW
        self.artHeightConstraint = artH
        let centerX = contentStack.centerXAnchor.constraint(equalTo: audioStageView.centerXAnchor)
        let splitLead = contentStack.leadingAnchor.constraint(equalTo: audioStageView.leadingAnchor, constant: 56)
        splitLead.isActive = false
        self.audioCenterXConstraint = centerX
        self.audioSplitLeadingConstraint = splitLead

        NSLayoutConstraint.activate([
            ambientBackdropView.leadingAnchor.constraint(equalTo: audioStageView.leadingAnchor),
            ambientBackdropView.trailingAnchor.constraint(equalTo: audioStageView.trailingAnchor),
            ambientBackdropView.topAnchor.constraint(equalTo: audioStageView.topAnchor),
            ambientBackdropView.bottomAnchor.constraint(equalTo: audioStageView.bottomAnchor),

            ambientScrimHost.leadingAnchor.constraint(equalTo: audioStageView.leadingAnchor),
            ambientScrimHost.trailingAnchor.constraint(equalTo: audioStageView.trailingAnchor),
            ambientScrimHost.topAnchor.constraint(equalTo: audioStageView.topAnchor),
            ambientScrimHost.bottomAnchor.constraint(equalTo: audioStageView.bottomAnchor),

            artW,
            artH,
            audioFallbackIcon.centerXAnchor.constraint(equalTo: artCardView.centerXAnchor),
            audioFallbackIcon.centerYAnchor.constraint(equalTo: artCardView.centerYAnchor),
            audioArtworkView.leadingAnchor.constraint(equalTo: artCardView.leadingAnchor),
            audioArtworkView.trailingAnchor.constraint(equalTo: artCardView.trailingAnchor),
            audioArtworkView.topAnchor.constraint(equalTo: artCardView.topAnchor),
            audioArtworkView.bottomAnchor.constraint(equalTo: artCardView.bottomAnchor),

            audioTitleLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -96),
            audioSubtitleLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -96),
            audioQualityButton.heightAnchor.constraint(equalToConstant: 20),
            lyricPrimaryLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -96),
            lyricTranslationLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -96),
            audioSpectrumView.widthAnchor.constraint(equalToConstant: 280),
            audioSpectrumView.heightAnchor.constraint(equalToConstant: 28),

            centerX,
            contentStack.centerYAnchor.constraint(equalTo: audioStageView.centerYAnchor, constant: -46).withPriority(.defaultLow),
            contentStack.topAnchor.constraint(greaterThanOrEqualTo: audioStageView.topAnchor, constant: 42),
            contentStack.bottomAnchor.constraint(lessThanOrEqualTo: audioStageView.bottomAnchor, constant: -116),

            splitLyricsView.leadingAnchor.constraint(equalTo: contentStack.trailingAnchor, constant: 40),
            splitLyricsView.trailingAnchor.constraint(equalTo: audioStageView.trailingAnchor, constant: -44),
            splitLyricsView.topAnchor.constraint(equalTo: audioStageView.topAnchor, constant: 56),
            splitLyricsView.bottomAnchor.constraint(equalTo: audioStageView.bottomAnchor, constant: -124)
        ])
    }

    private func updateResponsiveMusicStage(for size: NSSize) {
        guard size.width > 100, size.height > 100 else { return }
        let useSplit = !activeSyncedLyrics.isEmpty && size.width >= 680 && size.height >= 420
        splitLyricsView.isHidden = !useSplit
        audioCenterXConstraint?.isActive = !useSplit
        audioSplitLeadingConstraint?.isActive = useSplit
        let isLarge = size.height >= 820 && size.width >= 1100
        let maxArt: CGFloat = useSplit ? min(size.width * 0.28, 300) : (isLarge ? 328 : 264)
        let targetArt = min(max(min(size.height * 0.34, size.width * 0.34), 148), maxArt)
        artWidthConstraint?.constant = targetArt
        artHeightConstraint?.constant = targetArt
        audioTitleLabel.font = .systemFont(ofSize: isLarge ? 28 : 24, weight: .bold)
        audioSubtitleLabel.font = .systemFont(ofSize: isLarge ? 17 : 15, weight: .medium)
        audioSpectrumView.isHidden = !SakerPreferences.shared.visualizerEnabled || size.height < 420
        if useSplit {
            lyricPrimaryLabel.isHidden = true
            lyricTranslationLabel.isHidden = true
        }
    }

    /// Computes and pre-queues the next sequential audio track into `RustAudioEngine` for 0ms gapless handoff.
    private func syncGaplessNextTrack() {
        guard usingRustAudio, activeCueSheet == nil, !musicShuffle, repeatMode != .one else {
            rustAudio.clearNext()
            return
        }
        let cur = rustState.filePath
        guard !cur.isEmpty, let idx = playlistPaths.firstIndex(of: cur) else {
            rustAudio.clearNext()
            return
        }
        var nextCandidate: String?
        if playlistPaths.indices.contains(idx + 1) {
            nextCandidate = playlistPaths[idx + 1]
        } else if repeatMode == .all, playlistPaths.count > 1 {
            nextCandidate = playlistPaths.first
        }
        if let next = nextCandidate, RustCoreBridge.supportsAudioPath(next) {
            rustAudio.queueNext(path: next)
        } else {
            rustAudio.clearNext()
        }
    }

    // MARK: - Media Lifecycle & CUE Virtual-Track Management

    private func activeCueSegment(totalDuration: Double) -> (start: Double, duration: Double, track: CueTrackItem)? {
        guard let cue = activeCueSheet, !cue.tracks.isEmpty else { return nil }
        let idx = cue.tracks.firstIndex(where: { $0.number == activeCueTrackNumber }) ?? 0
        let tr = cue.tracks[idx]
        let nextStart: Double
        if idx + 1 < cue.tracks.count {
            nextStart = cue.tracks[idx + 1].startSeconds
        } else {
            nextStart = max(totalDuration, tr.startSeconds)
        }
        return (tr.startSeconds, max(0.0, nextStart - tr.startSeconds), tr)
    }

    private func updateOSCForActiveState() {
        let st = activePlaybackState
        let inspTab: Int? = inspectorPanel.isHidden ? nil : inspectorPanel.activeTab
        let dspOn = (rustAudio.peqState()?.enabled == true) || SakerPreferences.shared.crossfeedEnabled
        let isFS = window?.styleMask.contains(.fullScreen) == true
        let abTuple: (a: Double, b: Double?)? = {
            if usingRustAudio, let a = rustABLoopA { return (a, rustABLoopB) }
            if !usingRustAudio, let a = st.abLoopA { return (a, st.abLoopB) }
            return nil
        }()
        if usingRustAudio, let seg = activeCueSegment(totalDuration: st.duration) {
            floatingOSC.update(
                state: st,
                segmentStart: seg.start,
                segmentDuration: seg.duration,
                statsActive: showStats,
                inspectorTabOpen: inspTab,
                dspActive: dspOn,
                shuffleEnabled: musicShuffle,
                repeatMode: repeatMode,
                isFullscreen: isFS,
                isPiP: isPiP,
                abLoop: abTuple
            )
        } else {
            floatingOSC.update(
                state: st,
                statsActive: showStats,
                inspectorTabOpen: inspTab,
                dspActive: dspOn,
                shuffleEnabled: musicShuffle,
                repeatMode: repeatMode,
                isFullscreen: isFS,
                isPiP: isPiP,
                abLoop: abTuple
            )
        }
    }

    private func refreshMusicHumanMetadataDisplay() {
        let parts = [currentArtistName, currentAlbumName].filter { !$0.isEmpty }
        if !parts.isEmpty {
            audioSubtitleLabel.stringValue = parts.joined(separator: " — ")
        } else {
            audioSubtitleLabel.stringValue = ""
        }
    }

    private func updateAppleMusicQualityPill(codec: String, sampleRate: UInt32, bitsPerSample: UInt32) {
        let up = codec.uppercased()
        let label: String?
        if up.contains("DSD") {
            label = "  DSD Master  "
        } else if ["FLAC", "ALAC", "WAV", "AIFF", "AIF", "APE", "WV"].contains(up) {
            if sampleRate > 48_000 || (bitsPerSample >= 24 && sampleRate >= 88_200) {
                label = L10n.tr("  高解析度无损  ", "  Hi-Res Lossless  ")
            } else {
                label = L10n.tr("  无损  ", "  Lossless  ")
            }
        } else {
            label = nil
        }
        if let label {
            audioQualityButton.attributedTitle = NSAttributedString(
                string: label,
                attributes: [
                    .font: NSFont.systemFont(ofSize: 10.5, weight: .semibold),
                    .foregroundColor: SakerTheme.textSecondary
                ]
            )
            audioQualityButton.isHidden = false
        } else {
            audioQualityButton.isHidden = true
        }
    }

    /// Seamlessly transitions active Apple-Native `AVPlayer` or `AVSampleBufferDisplayLayer` playback
    /// to `libmpv` at the exact current timestamp when external subtitles, shaders, aspect/rotation, or PEQ are requested.
    private func handoffNativeVideoToMpv(afterLoad: ((MPVEngine) -> Void)? = nil) {
        let path: String
        let pos: Double
        let isNet: Bool
        let wasPaused: Bool
        let prevSpeed: Double
        if usingNativeMKV, let mkv = nativeMKVEngine {
            path = mkv.state.filePath
            pos = mkv.state.position
            isNet = mkv.state.isNetworkStream
            wasPaused = mkv.state.isPaused
            prevSpeed = mkv.state.speed
            usingNativeMKV = false
            mkv.stop()
            videoView.setSampleBufferMode(false)
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            path = nv.state.filePath
            pos = nv.state.position
            isNet = nv.state.isNetworkStream
            wasPaused = nv.state.isPaused
            prevSpeed = nv.state.speed
            usingNativeVideo = false
            nv.stop()
            videoView.setNativeAVPlayer(nil)
        } else {
            return
        }
        guard !path.isEmpty else { return }

        guard let eng = ensureVideoEngine() else { return }
        syncVideoColorPipeline()
        syncPeqToVideoEngine()
        eng.loadFile(path, startSeconds: pos >= 1.0 ? pos : nil, isNetworkVolume: isNet)
        if !videoView.isUsingMetalLayer {
            videoView.videoLayer.setNeedsDisplay()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) {
            if abs(prevSpeed - 1.0) > 0.01 {
                eng.setSpeed(prevSpeed)
            }
            if wasPaused {
                eng.setPaused(true)
            }
            afterLoad?(eng)
        }
        syncInspector()
    }

    public func addExternalSubtitle(_ path: String) {
        if (usingNativeVideo || usingNativeMKV), !activePlaybackState.filePath.isEmpty {
            let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
            handoffNativeVideoToMpv { eng in
                eng.addSubtitleFile(path, winW: Double(b.width), winH: Double(b.height))
            }
            showOSD("\(L10n.tr("已切换至专业内核并加载字幕", "Loaded Subtitle via libmpv")): \(URL(fileURLWithPath: path).lastPathComponent)")
            return
        }
        guard !usingRustAudio, let eng = engine, !eng.state.filePath.isEmpty else {
            showOSD(L10n.tr("请先打开视频再加载外挂字幕", "Open a video first before loading an external subtitle"))
            return
        }
        let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
        eng.addSubtitleFile(path, winW: Double(b.width), winH: Double(b.height))
        showOSD("\(L10n.tr("已加载字幕", "Subtitle Loaded")): \(URL(fileURLWithPath: path).lastPathComponent)")
        syncInspector()
    }

    private func jumpToCueTrack(_ track: CueTrackItem) {
        activeCueTrackNumber = track.number
        currentArtistName = track.performer.isEmpty ? (activeCueSheet?.albumPerformer ?? "") : track.performer
        rustAudio.seek(to: track.startSeconds)
        rustState.position = track.startSeconds
        rustState.title = track.title
        audioTitleLabel.stringValue = track.title
        titleLabel.stringValue = track.title
        window?.title = track.title
        refreshMusicHumanMetadataDisplay()
        updateOSCForActiveState()
        showOSD(String(format: "CUE %02d · %@", track.number, track.title))
        syncInspector()
    }

    public func openMedia(path: String, explicitPlaylist: [String]? = nil) {
        if SakerMediaRules.isSubtitlePath(path) {
            addExternalSubtitle(path)
            return
        }
        saveProgress()
        openGeneration &+= 1
        let gen = openGeneration

        rustPollTimer?.invalidate()
        rustPollTimer = nil
        // Stop ALL prior audio/video engines immediately before async I/O check so opening a missing
        // file can NEVER leave any previous Rust, libmpv, AVPlayer, or NativeMKV stream playing!
        rustAudio.stop()
        nativeVideoEngine?.stop()
        usingNativeVideo = false
        nativeMKVEngine?.stop()
        usingNativeMKV = false
        videoView.setNativeAVPlayer(nil)
        videoView.setSampleBufferMode(false)
        engine?.stop()
        floatingOSC.clearSeekSettleGuard()
        rustABLoopA = nil
        rustABLoopB = nil
        activeCueSheet = nil
        activeCueTrackNumber = 0
        lastRustSnap = nil
        currentArtworkImage = nil

        let fallbackParsed = SakerMediaRules.parseCleanTitleAndArtist(fromPath: path)
        currentArtistName = fallbackParsed.artist
        currentAlbumName = ""

        if let explicit = explicitPlaylist, !explicit.isEmpty {
            hasExplicitPlaylist = true
            playlistPaths = explicit
        } else {
            hasExplicitPlaylist = false
            playlistPaths = [path]
        }

        let immediateAudio = RustCoreBridge.supportsAudioPath(path) || SakerMediaRules.isCuePath(path) || SakerMediaRules.isAudioPath(path)
        titleLabel.stringValue = fallbackParsed.title
        window?.title = fallbackParsed.title
        topBarView.isHidden = immediateAudio
        audioStageView.isHidden = !immediateAudio
        if immediateAudio {
            engine?.stop()
            usingRustAudio = true
            rustState = PlaybackState()
            rustState.filePath = path
            rustState.title = fallbackParsed.title
            rustState.isAudioOnly = true
            rustState.isPaused = false
            rustState.volume = SakerPreferences.shared.volume
            audioTitleLabel.stringValue = fallbackParsed.title
            refreshMusicHumanMetadataDisplay()
            audioQualityButton.isHidden = true
            lyricPrimaryLabel.stringValue = ""
            lyricPrimaryLabel.isHidden = true
            lyricTranslationLabel.stringValue = ""
            lyricTranslationLabel.isHidden = true
            audioArtworkView.image = nil
            audioArtworkView.isHidden = true
            ambientBackdropView.image = nil
            ambientBackdropView.alphaValue = 0.0
            audioFallbackIcon.isHidden = false
            audioSpectrumView.isHidden = !SakerPreferences.shared.visualizerEnabled
            audioSpectrumView.reset()
        } else {
            rustAudio.stop()
            usingRustAudio = false
            refreshBadges([])
        }

        // Present window immediately (< 3 ms) — zero synchronous SMB/filesystem stat on `@MainActor`!
        showWindow(nil)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        updateOSCForActiveState()
        wakeHUD()

        ioQueue.async { [weak self] in
            let isURL = path.contains("://")
            if !isURL && !FileManager.default.fileExists(atPath: path) {
                DispatchQueue.main.async {
                    guard let self, self.openGeneration == gen else { return }
                    self.showOSD(L10n.tr("文件不存在或 NAS 未连接", "File not found or NAS disconnected"))
                }
                return
            }

            var resolvedPath = path
            var cueSheet: CueSheetData?
            var cueStart: Double?
            if SakerMediaRules.isCuePath(path),
               let sheet = RustCoreBridge.parseCueFile(path),
               FileManager.default.fileExists(atPath: sheet.audioPath) {
                cueSheet = sheet
                resolvedPath = sheet.audioPath
                cueStart = sheet.tracks.first?.startSeconds
            } else if RustCoreBridge.supportsAudioPath(path) && !isURL {
                let companionCue = URL(fileURLWithPath: path).deletingPathExtension().appendingPathExtension("cue").path
                if FileManager.default.fileExists(atPath: companionCue),
                   let sheet = RustCoreBridge.parseCueFile(companionCue) {
                    cueSheet = sheet
                }
            }

            let isNet = SakerMediaRules.isNetworkVolumePath(resolvedPath)
            let resume = cueStart ?? HistoryStore.shared.resumePosition(for: resolvedPath)
            let useRust = RustCoreBridge.supportsAudioPath(resolvedPath)

            DispatchQueue.main.async { [weak self] in
                guard let self, self.openGeneration == gen else { return }
                if let sheet = cueSheet {
                    self.activeCueSheet = sheet
                    self.activeCueTrackNumber = sheet.tracks.first?.number ?? 0
                    if !sheet.albumTitle.isEmpty { self.currentAlbumName = sheet.albumTitle }
                    let perf = sheet.tracks.first?.performer ?? sheet.albumPerformer
                    if !perf.isEmpty { self.currentArtistName = perf }
                }

                let resolvedFallback = SakerMediaRules.parseCleanTitleAndArtist(fromPath: resolvedPath)
                let cleanDisplayTitle = (self.activeCueSheet?.tracks.first?.title.isEmpty == false)
                    ? (self.activeCueSheet?.tracks.first?.title ?? resolvedFallback.title)
                    : resolvedFallback.title
                if self.currentArtistName.isEmpty && !resolvedFallback.artist.isEmpty {
                    self.currentArtistName = resolvedFallback.artist
                }

                self.titleLabel.stringValue = cleanDisplayTitle
                self.window?.title = cleanDisplayTitle

                if !self.hasExplicitPlaylist {
                    self.scanFolderPlaylist(around: path)
                }

                if useRust {
                    self.topBarView.isHidden = true
                    self.usingNativeVideo = false
                    self.usingNativeMKV = false
                    self.nativeVideoEngine?.stop()
                    self.nativeMKVEngine?.stop()
                    self.videoView.setNativeAVPlayer(nil)
                    self.videoView.setSampleBufferMode(false)
                    self.engine?.stop()
                    self.usingRustAudio = true
                    self.rustState.filePath = SakerMediaRules.isCuePath(path) ? path : resolvedPath
                    self.rustState.title = cleanDisplayTitle
                    self.rustState.isAudioOnly = true
                    self.rustState.isNetworkStream = isNet
                    self.rustState.isPaused = false
                    self.rustState.volume = SakerPreferences.shared.volume
                    self.rustState.position = resume ?? 0.0

                    self.audioStageView.isHidden = false
                    self.audioTitleLabel.stringValue = cleanDisplayTitle
                    self.refreshMusicHumanMetadataDisplay()
                    self.loadAlbumArtwork(for: resolvedPath)

                    let prefs = SakerPreferences.shared
                    self.rustAudio.setVolume(prefs.volume)
                    self.rustAudio.setReplayGainMode(prefs.replayGainMode)
                    self.rustAudio.setCrossfeed(prefs.crossfeedEnabled)
                    self.rustAudio.setVisualizerEnabled(prefs.visualizerEnabled)
                    self.rustAudio.setExclusive(prefs.dacExclusiveMode)
                    self.rustAudio.load(path: resolvedPath, startSeconds: resume ?? 0.0)
                    self.activeSyncedLyrics = []
                    self.splitLyricsView.setLyrics([])
                    self.updateResponsiveMusicStage(for: self.audioStageView.bounds.size)
                    self.syncGaplessNextTrack()
                    self.mediaRemote.setSleepAssertion(.preventIdleSystemSleep)
                    self.startRustPollTimer()
                    self.refreshBadges([])
                    self.updateOSCForActiveState()
                    self.syncInspector()
                } else {
                    self.topBarView.isHidden = false
                    self.rustPollTimer?.invalidate()
                    self.rustPollTimer = nil
                    self.rustAudio.stop()
                    self.usingRustAudio = false
                    self.audioStageView.isHidden = true
                    self.thumbnailer.setMediaPath(resolvedPath)
                    self.statsSparkline.reset()

                    let allowNativeFastPath = SakerPreferences.shared.metalGpuNextEnabled
                        && SakerPreferences.shared.hwdecEnabled
                        && (self.rustAudio.peqState()?.enabled != true)
                    let useNativeAV = allowNativeFastPath && NativeAVVideoEngine.canUseNativeFastPath(for: resolvedPath)
                    let useNativeMKV = !useNativeAV && allowNativeFastPath && NativeMKVSampleBufferEngine.canAttemptFastPath(for: resolvedPath)

                    if useNativeAV {
                        self.engine?.stop()
                        self.usingNativeMKV = false
                        self.nativeMKVEngine?.stop()
                        self.usingNativeVideo = true
                        let nv = self.nativeVideoEngine ?? {
                            let created = NativeAVVideoEngine()
                            created.delegate = self
                            self.nativeVideoEngine = created
                            return created
                        }()
                        self.videoView.setNativeAVPlayer(nv.player)
                        nv.loadFile(resolvedPath, startSeconds: resume, isNetworkVolume: isNet)
                        self.syncInspector()
                    } else if useNativeMKV {
                        self.engine?.stop()
                        self.usingNativeVideo = false
                        self.nativeVideoEngine?.stop()
                        self.usingNativeMKV = true
                        let mkv = self.nativeMKVEngine ?? {
                            let created = NativeMKVSampleBufferEngine(displayLayer: self.videoView.sampleBufferLayer)
                            created.delegate = self
                            self.nativeMKVEngine = created
                            return created
                        }()
                        self.videoView.setSampleBufferMode(true)
                        mkv.loadFile(resolvedPath, startSeconds: resume, isNetworkVolume: isNet)
                        self.syncInspector()
                    } else {
                        self.usingNativeVideo = false
                        self.usingNativeMKV = false
                        self.nativeVideoEngine?.stop()
                        self.nativeMKVEngine?.stop()
                        self.videoView.setNativeAVPlayer(nil)
                        self.videoView.setSampleBufferMode(false)
                        if isNet {
                            self.showOSD(L10n.tr("正在缓冲 NAS 视频流…", "Buffering NAS stream…"))
                        }
                        let eng = self.ensureVideoEngine()
                        self.syncVideoColorPipeline()
                        self.syncPeqToVideoEngine()
                        eng?.loadFile(resolvedPath, startSeconds: resume, isNetworkVolume: isNet)
                        if !self.videoView.isUsingMetalLayer {
                            self.videoView.videoLayer.setNeedsDisplay()
                        }
                        self.syncInspector()
                    }
                }
            }
        }
    }

    private func currentAudioRouteSummary() -> String {
        guard let snap = lastRustSnap, snap.active, snap.sampleRate > 0 else {
            return SakerPreferences.shared.dacExclusiveMode
                ? L10n.tr("就绪 · 自动匹配硬件采样率 / 独占请求", "Ready · Hardware Auto-Rate / Exclusive")
                : L10n.tr("就绪 · 跟随系统输出采样率 (ARM64 NEON)", "Ready · System Output Rate (ARM64 NEON)")
        }
        if snap.deviceRate == 0 {
            return L10n.tr("等待音频输出设备…", "Waiting for audio output…")
        }
        let srcKhz = String(format: "%.1f", Double(snap.sampleRate) / 1000.0)
        let devKhz = String(format: "%.1f", Double(snap.deviceRate) / 1000.0)
        if snap.bitExact {
            return "\(snap.codec) · \(srcKhz) kHz → \(devKhz) kHz · DAC Exclusive · Bit-Exact 1:1"
        }
        if snap.exclusiveActive {
            return "\(snap.codec) · \(srcKhz) kHz → \(devKhz) kHz · DAC Exclusive"
        }
        if SakerPreferences.shared.dacExclusiveMode && snap.deviceRate == snap.sampleRate {
            return "\(snap.codec) · \(srcKhz) kHz → \(devKhz) kHz · Auto-Rate · Direct Passthrough"
        }
        return "\(snap.codec) · \(srcKhz) kHz → \(devKhz) kHz · Shared Mixer · NEON DSP"
    }

    private func currentVideoRendererSummary() -> String {
        if usingNativeMKV {
            return "Apple Native AVSampleBufferDisplayLayer · VideoToolbox Zero-Copy EDR"
        }
        if usingNativeVideo {
            return "Apple Native AVFoundation · VideoToolbox Zero-Copy Metal/EDR"
        }
        let edr = Double(videoView.currentEDRHeadroom)
        switch videoView.videoLayer.colorOutputMode {
        case .hdrPQ:
            return String(format: "Embedded GL3 · BT.2100 PQ XDR (16-bit Float · EDR %.1f×)", edr)
        case .hdrHLG:
            return String(format: "Embedded GL3 · BT.2100 HLG XDR (16-bit Float · EDR %.1f×)", edr)
        case .sdrDisplayP3:
            let bits = videoView.videoLayer.isFloatSurfaceActive ? "16-bit Float" : "8-bit"
            return String(format: "Embedded GL3 · Display P3 sRGB (%@ · Screen EDR %.1f×)", bits, edr)
        }
    }

    private func syncInspector() {
        inspectorPanel.update(
            state: activePlaybackState,
            playlist: playlistPaths,
            peq: rustAudio.peqState(),
            cue: activeCueSheet,
            activeCueTrack: activeCueTrackNumber,
            usingRustAudio: usingRustAudio,
            bitExact: lastRustSnap?.bitExact ?? false,
            audioRoute: currentAudioRouteSummary(),
            rendererStatus: currentVideoRendererSummary()
        )
    }

    private func startRustPollTimer() {
        rustPollTimer?.invalidate()
        rustPollTimer = Timer.scheduledTimer(withTimeInterval: 0.08, repeats: true) { [weak self] _ in
            guard let self, self.usingRustAudio, let snap = self.rustAudio.pollSnapshot() else { return }
            self.lastRustSnap = snap
            // Detect seamless 0ms gapless track transition inside Rust worker!
            if snap.trackGeneration != self.lastRustTrackGeneration && snap.trackGeneration > 0 {
                self.lastRustTrackGeneration = snap.trackGeneration
                if !snap.currentPath.isEmpty && snap.currentPath != self.rustState.filePath && self.activeCueSheet == nil {
                    self.rustState.filePath = snap.currentPath
                    let fb = SakerMediaRules.parseCleanTitleAndArtist(fromPath: snap.currentPath)
                    let nextTitle = snap.trackTitle.isEmpty ? fb.title : snap.trackTitle
                    self.rustState.title = nextTitle
                    self.currentArtistName = snap.trackArtist.isEmpty ? fb.artist : snap.trackArtist
                    self.currentAlbumName = snap.trackAlbum
                    self.audioTitleLabel.stringValue = nextTitle
                    self.titleLabel.stringValue = nextTitle
                    self.window?.title = nextTitle
                    self.refreshMusicHumanMetadataDisplay()
                    self.loadAlbumArtwork(for: snap.currentPath)
                    self.syncGaplessNextTrack()
                    if !self.inspectorPanel.isHidden { self.syncInspector() }
                }
                let loadedLyrics = self.rustAudio.syncedLyrics()
                if loadedLyrics != self.activeSyncedLyrics {
                    self.activeSyncedLyrics = loadedLyrics
                    self.splitLyricsView.setLyrics(loadedLyrics)
                    self.updateResponsiveMusicStage(for: self.audioStageView.bounds.size)
                }
            }
            self.rustState.isPaused = snap.paused
            self.rustState.position = snap.position
            self.rustState.duration = snap.duration
            self.rustState.audioCodec = snap.codec

            if SakerPreferences.shared.visualizerEnabled && !snap.paused
                && (self.window?.isVisible == true) && (self.window?.isMiniaturized == false),
               let vis = self.rustAudio.pollVisualizer() {
                self.audioSpectrumView.update(snapshot: vis)
            }

            // Hydrate clean track title / artist / album straight from Rust Symphonia tags!
            if self.activeCueSheet == nil {
                if !snap.trackTitle.isEmpty && self.rustState.title != snap.trackTitle {
                    self.rustState.title = snap.trackTitle
                    self.audioTitleLabel.stringValue = snap.trackTitle
                    self.titleLabel.stringValue = snap.trackTitle
                    self.window?.title = snap.trackTitle
                }
                var metaChanged = false
                if !snap.trackArtist.isEmpty && self.currentArtistName != snap.trackArtist {
                    self.currentArtistName = snap.trackArtist
                    metaChanged = true
                }
                if !snap.trackAlbum.isEmpty && self.currentAlbumName != snap.trackAlbum {
                    self.currentAlbumName = snap.trackAlbum
                    metaChanged = true
                }
                if metaChanged {
                    self.refreshMusicHumanMetadataDisplay()
                }
            }

            // Track live CUE track boundaries if an album CUE sheet is attached
            if let cue = self.activeCueSheet, !cue.tracks.isEmpty {
                if let currentTrack = cue.tracks.last(where: { $0.startSeconds <= snap.position + 0.15 }) {
                    if currentTrack.number != self.activeCueTrackNumber {
                        self.activeCueTrackNumber = currentTrack.number
                        self.currentArtistName = currentTrack.performer.isEmpty ? cue.albumPerformer : currentTrack.performer
                        self.rustState.title = currentTrack.title
                        self.audioTitleLabel.stringValue = currentTrack.title
                        self.titleLabel.stringValue = currentTrack.title
                        self.window?.title = currentTrack.title
                        self.refreshMusicHumanMetadataDisplay()
                        if !self.inspectorPanel.isHidden { self.syncInspector() }
                    }
                }
            }

            if snap.sampleRate > 0 {
                self.updateAppleMusicQualityPill(
                    codec: snap.codec,
                    sampleRate: snap.sampleRate,
                    bitsPerSample: snap.bitsPerSample
                )
            }
            self.mediaRemote.setSleepAssertion(snap.paused ? .none : .preventIdleSystemSleep)
            if !self.splitLyricsView.isHidden {
                self.splitLyricsView.updatePosition(snap.position)
                self.lyricPrimaryLabel.isHidden = true
                self.lyricTranslationLabel.isHidden = true
            } else {
                self.lyricPrimaryLabel.stringValue = snap.lyricLine
                self.lyricPrimaryLabel.isHidden = snap.lyricLine.isEmpty
                self.lyricTranslationLabel.stringValue = snap.lyricTranslation
                self.lyricTranslationLabel.isHidden = snap.lyricTranslation.isEmpty
            }
            self.updateOSCForActiveState()
            if self.showStats { self.refreshStatsText(self.rustState) }

            let seg = self.activeCueSegment(totalDuration: snap.duration)
            let npPos = seg.map { max(0.0, snap.position - $0.start) } ?? snap.position
            let npDur = seg?.duration ?? snap.duration
            self.mediaRemote.updateNowPlaying(
                title: self.rustState.title,
                artist: self.currentArtistName,
                album: self.currentAlbumName,
                artwork: self.currentArtworkImage,
                position: npPos,
                duration: npDur,
                speed: self.rustState.speed,
                isPlaying: !snap.paused
            )
            // Enforce A-B Loop in Rust Audio mode (Windows x64 parity)
            if let a = self.rustABLoopA, let b = self.rustABLoopB, b > a + 0.25, snap.position >= b {
                self.rustAudio.seek(to: a)
                self.rustState.position = a
            }
            if snap.eof {
                self.rustPollTimer?.invalidate()
                self.rustPollTimer = nil
                self.advanceAfterEOF()
            }
        }
    }

    private func advanceAfterEOF() {
        // 1. Repeat One: replay active CUE track or current file from start
        if repeatMode == .one {
            if usingRustAudio {
                let startSec = activeCueSegment(totalDuration: rustState.duration)?.start ?? 0.0
                rustAudio.seek(to: startSec)
                rustAudio.setPaused(false)
                rustState.position = startSec
                rustState.isPaused = false
                startRustPollTimer()
                updateOSCForActiveState()
            } else if usingNativeMKV {
                nativeMKVEngine?.seek(to: 0.0)
                nativeMKVEngine?.setPaused(false)
            } else if usingNativeVideo {
                nativeVideoEngine?.seek(to: 0.0)
                nativeVideoEngine?.setPaused(false)
            } else {
                engine?.seek(to: 0.0, exact: true)
                engine?.setPaused(false)
            }
            return
        }

        // 2. Shuffle across playlist
        let cur = activePlaybackState.filePath
        guard !cur.isEmpty, playlistPaths.count > 1 else {
            if repeatMode == .all, !cur.isEmpty {
                openMedia(path: cur, explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
            }
            return
        }
        if musicShuffle {
            let candidates = playlistPaths.filter { $0 != cur }
            if let pick = candidates.randomElement() {
                openMedia(path: pick, explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
            }
            return
        }

        // 3. Sequential advance (with Repeat All wrap-around!)
        guard let idx = playlistPaths.firstIndex(of: cur) else { return }
        if playlistPaths.indices.contains(idx + 1) {
            openMedia(path: playlistPaths[idx + 1], explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
        } else if repeatMode == .all, let first = playlistPaths.first {
            openMedia(path: first, explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
        }
    }

    // MARK: - Context Menu & Stats Overlay

    private func buildContextMenu() -> NSMenu {
        let menu = NSMenu(title: "Saker")
        let isPaused = activePlaybackState.isPaused
        menu.addItem(withTitle: isPaused ? L10n.tr("播放", "Play") : L10n.tr("暂停", "Pause"), action: #selector(ctxTogglePause), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("上一曲 / 上一集", "Previous"), action: #selector(ctxPrev), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("下一曲 / 下一集", "Next"), action: #selector(ctxNext), keyEquivalent: "").target = self
        menu.addItem(.separator())
        if !usingRustAudio && !activePlaybackState.isAudioOnly {
            menu.addItem(withTitle: L10n.tr("字幕与双语副字幕…", "Subtitles & Dual Sub…"), action: #selector(ctxOpenSubtitles), keyEquivalent: "").target = self
            menu.addItem(withTitle: L10n.tr("在画面上直接调整字幕…", "Adjust Subtitles on Video…"), action: #selector(ctxOpenSubEditor), keyEquivalent: "").target = self
        }
        menu.addItem(withTitle: L10n.tr("音频、视频与均衡器…", "Audio, Video & PEQ…"), action: #selector(ctxOpenAV), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("播放列表、章节与 CUE…", "Playlist, Chapters & CUE…"), action: #selector(ctxOpenPlaylist), keyEquivalent: "").target = self
        if !usingRustAudio && !activePlaybackState.isAudioOnly {
            menu.addItem(withTitle: L10n.tr("保存视频截图", "Save Screenshot"), action: #selector(ctxScreenshot), keyEquivalent: "").target = self
        }
        menu.addItem(withTitle: L10n.tr("极客统计 / 信号链路 (⌘I)", "Stats for Nerds / Signal Path (⌘I)"), action: #selector(ctxToggleStats), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: isPiP ? L10n.tr("退出悬浮小窗", "Exit Floating Mini-Player") : L10n.tr("悬浮小窗 (跨桌面)", "Floating Mini-Player"), action: #selector(ctxTogglePiP), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("切换全屏", "Toggle Fullscreen"), action: #selector(ctxToggleFullscreen), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: L10n.tr("返回欢迎页", "Back to Welcome"), action: #selector(handleBackToWelcome), keyEquivalent: "").target = self
        return menu
    }

    @objc private func ctxTogglePause() { togglePause() }
    @objc private func ctxPrev() { playPlaylistDelta(-1) }
    @objc private func ctxNext() { playPlaylistDelta(1) }
    @objc private func ctxOpenSubtitles() { toggleInspector(tab: 0) }
    @objc private func ctxOpenSubEditor() { setInteractiveSubtitleEditorVisible(true) }

    public var isInteractiveSubtitleEditorVisible: Bool { !subtitleOverlay.isHidden }

    public func setInteractiveSubtitleEditorVisible(_ visible: Bool) {
        if visible {
            guard !usingRustAudio, !activePlaybackState.isAudioOnly else { return }
            if usingNativeMKV || usingNativeVideo {
                handoffNativeVideoToMpv { [weak self] eng in
                    guard let self else { return }
                    let subs = eng.state.tracks.filter { $0.kind == "sub" }
                    if subs.allSatisfy({ !$0.selected }), let first = subs.first {
                        let b = self.window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                        eng.selectSubtitleTrack(first.id, winW: Double(b.width), winH: Double(b.height))
                    }
                }
            }
            setInspectorVisible(false)
            let prefs = SakerPreferences.shared
            let snapPos = (engine?.activeSubtitleIsBitmap() == true) ? 113 : 100
            subtitleOverlay.syncState(
                scale: prefs.subScale,
                pos: prefs.subPos,
                snapPos: snapPos,
                style: prefs.subStylePreset,
                bold: prefs.subBold
            )
            subtitleOverlay.isHidden = false
            wakeHUD()
        } else {
            subtitleOverlay.isHidden = true
            syncInspector()
        }
    }
    @objc private func ctxOpenAV() { toggleInspector(tab: 1) }
    @objc private func ctxOpenPlaylist() { toggleInspector(tab: 2) }
    @objc private func ctxScreenshot() { takeVideoScreenshot() }
    @objc private func ctxToggleStats() { toggleStatsOverlay() }
    @objc private func ctxTogglePiP() { togglePiP() }
    @objc private func ctxToggleFullscreen() { toggleFullscreen() }

    public var isStatsOverlayVisible: Bool { showStats }

    public func setStatsOverlayVisible(_ visible: Bool) {
        if showStats != visible {
            toggleStatsOverlay()
        }
    }

    public func toggleStatsOverlay() {
        showStats.toggle()
        statsOverlay.isHidden = !showStats
        updateOSCForActiveState()
        statsRefreshTimer?.invalidate()
        statsRefreshTimer = nil
        if showStats {
            refreshStatsText(activePlaybackState)
            if !usingRustAudio && !usingNativeVideo && !usingNativeMKV, let eng = engine {
                eng.requestLiveTelemetryAsync { [weak self] updated in
                    guard let self, self.showStats else { return }
                    self.refreshStatsText(updated)
                }
            }
            statsRefreshTimer = Timer.scheduledTimer(withTimeInterval: 0.8, repeats: true) { [weak self] _ in
                guard let self, self.showStats else { return }
                if !self.usingRustAudio && !self.usingNativeVideo && !self.usingNativeMKV, let eng = self.engine {
                    eng.requestLiveTelemetryAsync { [weak self] updated in
                        guard let self, self.showStats else { return }
                        self.refreshStatsText(updated)
                    }
                } else {
                    self.refreshStatsText(self.activePlaybackState)
                }
            }
        }
    }

    private func refreshStatsText(_ st: PlaybackState) {
        let renderer = currentVideoRendererSummary()
        let storage = st.isNetworkStream ? "Network SMB / NAS" : "Local APFS"
        let peqSummary: String = {
            if let p = rustAudio.peqState(), p.enabled {
                return "\(p.presetName.isEmpty ? "Custom" : p.presetName) (\(String(format: "%+.1f dB", p.preampDb)))"
            }
            return "Off"
        }()

        let ramMb = Self.currentProcessMemoryMB()
        let ramText = ramMb > 1 ? String(format: " · RAM %.0f MB", ramMb) : ""

        if usingRustAudio {
            let rgNames = ["Off", "Track", "Album"]
            let rgLabel = rgNames[min(max(SakerPreferences.shared.replayGainMode, 0), 2)]
            let snap = lastRustSnap
            let backend = (snap?.backendAuHal == true) ? "CoreAudio AUHAL" : "CoreAudio Queue"
            let bitText = (snap?.bitsPerSample ?? 0) > 0 ? "\(snap?.bitsPerSample ?? 0)-bit" : "Float32"
            let srcKhz = snap.flatMap { $0.sampleRate > 0 ? String(format: "%.1f", Double($0.sampleRate) / 1000.0) : nil } ?? "—"
            let devKhz = snap.flatMap { $0.deviceRate > 0 ? String(format: "%.1f", Double($0.deviceRate) / 1000.0) : nil } ?? "—"
            let modeTag: String
            if snap?.bitExact == true { modeTag = "Bit-Exact 1:1" }
            else if snap?.exclusiveActive == true { modeTag = "DAC Exclusive" }
            else { modeTag = "Shared · NEON" }
            let underruns = snap?.underruns ?? 0
            statsSparkline.isHidden = usingRustAudio
        if !usingRustAudio {
            statsSparkline.pushSample(bitrateMbps: st.videoBitrateKbps / 1000.0, cacheSeconds: st.cacheDurationSecs)
        }
        statsLabel.stringValue = """
            Engine:  Rust NEON · \(backend)\(ramText)
            Track:   \(st.title)\(currentArtistName.isEmpty ? "" : " — \(currentArtistName)")
            Source:  \((snap?.codec ?? "PCM").uppercased()) \(bitText) · \(storage)
            Signal:  \(srcKhz) → \(devKhz) kHz · \(modeTag) · \(underruns) drop
            DSP:     PEQ \(peqSummary) · RG \(rgLabel) · Vol \(Int(st.volume))%
            Time:    \(SakerMediaRules.formatTime(st.position)) / \(SakerMediaRules.formatTime(st.duration)) (\(String(format: "%.2f×", st.speed)))
            """
            return
        }

        let res = st.videoWidth > 0 ? "\(st.videoWidth)×\(st.videoHeight)" : "Audio"
        let fpsText = st.fps > 0.1 ? String(format: "%.2f fps", st.fps) : "—"
        let color = st.colorPrimaries.isEmpty ? "SDR (BT.709)" : "\(st.colorPrimaries.uppercased()) / \(st.colorGamma.uppercased())"
        let hw = st.hwdecCurrent.isEmpty || st.hwdecCurrent == "no" ? "SW CPU" : st.hwdecCurrent
        let shortCodec = st.videoCodec.split(separator: " ").first.map(String.init) ?? (st.videoCodec.isEmpty ? "—" : st.videoCodec)
        let vKbps = st.videoBitrateKbps > 1 ? String(format: " · %.0f kbps", st.videoBitrateKbps) : ""
        let aKbps = st.audioBitrateKbps > 1 ? String(format: " (%.0f kbps)", st.audioBitrateKbps) : ""
        let ttffText = st.timeToFirstFrameMs > 1 ? String(format: " · TTFF %.0fms", st.timeToFirstFrameMs) : ""
        statsSparkline.isHidden = usingRustAudio
        if !usingRustAudio {
            statsSparkline.pushSample(bitrateMbps: st.videoBitrateKbps / 1000.0, cacheSeconds: st.cacheDurationSecs)
        }
        statsLabel.stringValue = """
        Engine:  \(renderer)\(ramText)
        Source:  \(st.title) · \(storage)\(ttffText)
        Video:   \(res) @ \(fpsText) · \(shortCodec) (\(hw))\(vKbps)
        Color:   \(color)
        Sync:    A/V \(String(format: "%+.1fms", st.avSyncMs)) · Drops \(st.droppedFrames)/\(st.decoderDroppedFrames) · Cache \(String(format: "%.1fs", st.cacheDurationSecs))
        Audio:   \(st.audioCodec.isEmpty ? "—" : st.audioCodec.uppercased())\(aKbps) · PEQ \(peqSummary) · Vol \(Int(st.volume))%
        Time:    \(SakerMediaRules.formatTime(st.position)) / \(SakerMediaRules.formatTime(st.duration)) (\(String(format: "%.2f×", st.speed)))
        """
    }

    private static func currentProcessMemoryMB() -> Double {
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size) / 4
        let kr: kern_return_t = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        return kr == KERN_SUCCESS ? Double(info.resident_size) / (1024.0 * 1024.0) : 0.0
    }

    // MARK: - Window Sizing & Multi-Format Artwork Extraction

    public func scaleWindowToVideo(factor: CGFloat) {
        let st = activePlaybackState
        guard let win = window,
              st.videoWidth > 0, st.videoHeight > 0,
              !isPiP,
              !win.styleMask.contains(.fullScreen) else { return }
        let screenFrame = win.screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let backing = win.backingScaleFactor > 0 ? win.backingScaleFactor : 2.0
        // Convert video pixel dimensions to logical points at `1.0x` Retina or standard factor
        let basePtW = CGFloat(st.videoWidth) / (st.videoWidth >= 2560 ? backing : 1.0)
        let ar = CGFloat(st.videoWidth) / CGFloat(st.videoHeight)
        var targetW = min(max(basePtW * factor, 480), screenFrame.width * 0.96)
        var targetH = targetW / ar
        if targetH > screenFrame.height * 0.94 {
            targetH = screenFrame.height * 0.94
            targetW = targetH * ar
        }
        let newX = screenFrame.midX - targetW / 2
        let newY = screenFrame.midY - targetH / 2
        win.setFrame(NSRect(x: newX, y: newY, width: targetW, height: targetH), display: true, animate: true)
        showOSD(String(format: L10n.tr("窗口缩放 %.0f%%", "Window Zoom %.0f%%"), factor * 100))
    }

    private func fitWindowToVideoAspect(width: Int, height: Int) {
        guard let win = window,
              width > 0, height > 0,
              !isPiP,
              !win.styleMask.contains(.fullScreen) else { return }
        let screenFrame = win.screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let maxW = screenFrame.width * 0.80
        let maxH = screenFrame.height * 0.80
        let ar = CGFloat(width) / CGFloat(height)
        var targetW = min(max(CGFloat(width) * 0.5, 960), maxW)
        var targetH = targetW / ar
        if targetH > maxH {
            targetH = maxH
            targetW = targetH * ar
        }
        targetW = max(targetW, 560)
        targetH = max(targetH, 320)
        let newX = screenFrame.midX - targetW / 2
        let newY = screenFrame.midY - targetH / 2
        isProgrammaticFrameChange = true
        defer { isProgrammaticFrameChange = false }
        // `animate: false` avoids a synchronous 250ms AppKit modal resize loop right as `libmpv`
        // `vo_gpu_next` configures its first frame swapchain on `@MainActor`.
        win.setFrame(NSRect(x: newX, y: newY, width: targetW, height: targetH), display: true, animate: false)
    }

    private func loadAlbumArtwork(for path: String) {
        currentArtworkImage = nil
        audioArtworkView.image = nil
        audioArtworkView.isHidden = true
        ambientBackdropView.image = nil
        ambientBackdropView.alphaValue = 0.0
        audioFallbackIcon.isHidden = false
        guard !path.contains("://") else { return }
        let url = URL(fileURLWithPath: path)
        let gen = openGeneration
        Task.detached(priority: .utility) { [weak self] in
            var loadedImg: NSImage?
            var titleMeta = ""
            var artistMeta = ""
            var albumMeta = ""

            // 1. AVFoundation metadata (M4A / MP3 / ALAC)
            let asset = AVURLAsset(url: url)
            if let metadata = try? await asset.load(.commonMetadata) {
                for item in metadata {
                    if item.commonKey == .commonKeyTitle, titleMeta.isEmpty,
                       let val = try? await item.load(.stringValue) {
                        titleMeta = val.trimmingCharacters(in: .whitespacesAndNewlines)
                    } else if item.commonKey == .commonKeyArtist, artistMeta.isEmpty,
                              let val = try? await item.load(.stringValue) {
                        artistMeta = val.trimmingCharacters(in: .whitespacesAndNewlines)
                    } else if item.commonKey == .commonKeyAlbumName, albumMeta.isEmpty,
                              let val = try? await item.load(.stringValue) {
                        albumMeta = val.trimmingCharacters(in: .whitespacesAndNewlines)
                    } else if item.commonKey == .commonKeyArtwork, loadedImg == nil,
                              let data = try? await item.load(.dataValue),
                              let img = NSImage(data: data) {
                        loadedImg = img
                    }
                }
            }

            // 2. Native binary FLAC METADATA_BLOCK_PICTURE & sibling folder cover art (`cover.jpg`, `folder.png`, etc.)
            if loadedImg == nil {
                loadedImg = Self.extractFlacOrFolderArtwork(for: url)
            }

            // 3. Render Apple Music-style CoreImage blurred ambient backdrop off-main
            let ambientImg = loadedImg.flatMap { Self.makeAmbientBackdropImage(from: $0) }
            let finalTitle = titleMeta
            let finalArtist = artistMeta
            let finalAlbum = albumMeta
            let finalImg = loadedImg

            await MainActor.run {
                guard let self, self.openGeneration == gen else { return }
                if self.activeCueSheet == nil, !finalTitle.isEmpty,
                   (self.lastRustSnap?.trackTitle.isEmpty ?? true) {
                    self.rustState.title = finalTitle
                    self.audioTitleLabel.stringValue = finalTitle
                    self.titleLabel.stringValue = finalTitle
                    self.window?.title = finalTitle
                }
                var changed = false
                if self.currentArtistName.isEmpty && !finalArtist.isEmpty {
                    self.currentArtistName = finalArtist
                    changed = true
                }
                if self.currentAlbumName.isEmpty && !finalAlbum.isEmpty {
                    self.currentAlbumName = finalAlbum
                    changed = true
                }
                if changed {
                    self.refreshMusicHumanMetadataDisplay()
                }
                if let img = finalImg {
                    self.currentArtworkImage = img
                    self.audioArtworkView.image = img
                    self.audioArtworkView.isHidden = false
                    self.audioFallbackIcon.isHidden = true
                }
                if let amb = ambientImg {
                    self.ambientBackdropView.image = amb
                    NSAnimationContext.runAnimationGroup { ctx in
                        ctx.duration = 0.45
                        self.ambientBackdropView.animator().alphaValue = 1.0
                    }
                }
            }
        }
    }

    private nonisolated static let sharedCIContext = CIContext(options: [.useSoftwareRenderer: false])

    private nonisolated static func makeAmbientBackdropImage(from image: NSImage) -> NSImage? {
        guard let tiff = image.tiffRepresentation,
              let ciInput = CIImage(data: tiff) else { return nil }
        // Downsample to 220px first so CoreImage Gaussian Blur renders in < 4 ms with zero memory spike
        let srcExtent = ciInput.extent
        guard srcExtent.width > 4, srcExtent.height > 4 else { return nil }
        let scale = 220.0 / max(srcExtent.width, srcExtent.height)
        let scaled = ciInput.transformed(by: CGAffineTransform(scaleX: scale, y: scale))
        let clamped = scaled.clampedToExtent()
        guard let blur = CIFilter(name: "CIGaussianBlur") else { return nil }
        blur.setValue(clamped, forKey: kCIInputImageKey)
        blur.setValue(24.0, forKey: kCIInputRadiusKey)
        guard let blurred = blur.outputImage?.cropped(to: scaled.extent) else { return nil }

        guard let colorAdj = CIFilter(name: "CIColorControls") else { return nil }
        colorAdj.setValue(blurred, forKey: kCIInputImageKey)
        colorAdj.setValue(1.38, forKey: kCIInputSaturationKey)
        colorAdj.setValue(-0.08, forKey: kCIInputBrightnessKey)
        colorAdj.setValue(1.06, forKey: kCIInputContrastKey)
        guard let finalCI = colorAdj.outputImage,
              let cgImg = sharedCIContext.createCGImage(finalCI, from: scaled.extent) else {
            return nil
        }
        return NSImage(cgImage: cgImg, size: NSSize(width: scaled.extent.width, height: scaled.extent.height))
    }

    private nonisolated static func extractFlacOrFolderArtwork(for audioURL: URL) -> NSImage? {
        // Check FLAC METADATA_BLOCK_PICTURE (block type 6) directly if `.flac`
        if audioURL.pathExtension.lowercased() == "flac",
           let fh = try? FileHandle(forReadingFrom: audioURL) {
            defer { try? fh.close() }
            if let magic = try? fh.read(upToCount: 4), magic == Data([0x66, 0x4C, 0x61, 0x43]) {
                var isLast = false
                while !isLast {
                    guard let hdr = try? fh.read(upToCount: 4), hdr.count == 4 else { break }
                    isLast = (hdr[0] & 0x80) != 0
                    let blockType = hdr[0] & 0x7F
                    let length = (Int(hdr[1]) << 16) | (Int(hdr[2]) << 8) | Int(hdr[3])
                    guard length > 0 && length < 24_000_000 else { break }
                    guard let body = try? fh.read(upToCount: length), body.count == length else { break }
                    if blockType == 6, let img = parseFlacPictureBlock(body) {
                        return img
                    }
                }
            }
        }

        // Sibling folder artwork fallback (`cover.jpg`, `folder.jpg`, `front.png`, `<stem>.jpg`)
        let dir = audioURL.deletingLastPathComponent()
        let stem = audioURL.deletingPathExtension().lastPathComponent.lowercased()
        let preferredNames = [
            "\(stem).jpg", "\(stem).png",
            "cover.jpg", "cover.jpeg", "cover.png",
            "folder.jpg", "folder.jpeg", "folder.png",
            "front.jpg", "front.png", "album.jpg", "album.png"
        ]
        if let entries = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) {
            for target in preferredNames {
                if let match = entries.first(where: { $0.lastPathComponent.lowercased() == target }),
                   let img = NSImage(contentsOf: match) {
                    return img
                }
            }
        }
        return nil
    }

    private nonisolated static func parseFlacPictureBlock(_ data: Data) -> NSImage? {
        let bytes = [UInt8](data)
        let readU32 = { (off: Int) -> Int? in
            guard off + 4 <= bytes.count else { return nil }
            return (Int(bytes[off]) << 24) | (Int(bytes[off + 1]) << 16) | (Int(bytes[off + 2]) << 8) | Int(bytes[off + 3])
        }
        var cursor = 4 // skip picture type
        guard let mimeLen = readU32(cursor), mimeLen >= 0, cursor + 4 + mimeLen <= bytes.count else { return nil }
        cursor += 4 + mimeLen
        guard let descLen = readU32(cursor), descLen >= 0, cursor + 4 + descLen <= bytes.count else { return nil }
        cursor += 4 + descLen
        cursor += 16 // width, height, depth, indexed colors
        guard let imgLen = readU32(cursor), imgLen > 0, cursor + 4 + imgLen <= bytes.count else { return nil }
        cursor += 4
        return NSImage(data: Data(bytes[cursor..<(cursor + imgLen)]))
    }

    // MARK: - Persistence & Folder Playlist

    public func saveProgress() {
        let st = activePlaybackState
        guard !st.filePath.isEmpty else { return }
        HistoryStore.shared.saveProgress(
            path: st.filePath,
            title: st.title,
            position: st.position,
            duration: st.duration,
            isAudio: st.isAudioOnly,
            tracks: st.tracks,
            subDelay: st.subDelay
        )
    }

    private func scanFolderPlaylist(around path: String) {
        guard !path.contains("://") else {
            playlistPaths = [path]
            return
        }
        playlistPaths = [path]
        let dir = URL(fileURLWithPath: path).deletingLastPathComponent()
        let isAudio = SakerMediaRules.isAudioPath(path)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let expanded = SakerMediaRules.expandMediaURLs([dir])
                .filter { isAudio ? SakerMediaRules.isAudioPath($0) : SakerMediaRules.isVideoPath($0) }
            DispatchQueue.main.async {
                guard let self, !self.hasExplicitPlaylist, self.activePlaybackState.filePath == path else { return }
                self.playlistPaths = expanded.contains(path) ? expanded : ([path] + expanded)
                self.syncGaplessNextTrack()
                if !self.inspectorPanel.isHidden {
                    self.syncInspector()
                }
            }
        }
    }

    private func handleDroppedURLs(_ urls: [URL]) {
        var subLoaded = false
        var nonAuxURLs: [URL] = []
        for url in urls {
            let ext = url.pathExtension.lowercased()
            if SakerMediaRules.subtitleExtensions.contains(ext) {
                addExternalSubtitle(url.path)
                subLoaded = true
            } else if ext == "txt", let name = rustAudio.loadAutoEqFile(url.path) {
                SakerPreferences.shared.autoEqProfilePath = url.path
                syncPeqToVideoEngine()
                showOSD("AutoEQ Loaded: \(name)")
                if let st = rustAudio.peqState() {
                    inspectorPanel.refreshPeqDisplay(st)
                }
                subLoaded = true
            } else {
                nonAuxURLs.append(url)
            }
        }
        guard !nonAuxURLs.isEmpty else {
            if subLoaded { syncInspector() }
            return
        }
        ioQueue.async { [weak self] in
            let mediaList = SakerMediaRules.expandMediaURLs(nonAuxURLs)
            DispatchQueue.main.async {
                guard let self else { return }
                if let first = mediaList.first {
                    self.openMedia(path: first, explicitPlaylist: mediaList.count > 1 ? mediaList : nil)
                }
            }
        }
    }

    // MARK: - Playback Controls & Shortcuts

    public func togglePause() {
        if usingRustAudio {
            let next = !rustState.isPaused
            rustState.isPaused = next
            rustAudio.setPaused(next)
            updateOSCForActiveState()
            showOSD(next ? L10n.tr("已暂停", "Paused") : L10n.tr("播放中", "Playing"))
        } else if usingNativeMKV, let mkv = nativeMKVEngine {
            mkv.togglePause()
            showOSD(mkv.state.isPaused ? L10n.tr("已暂停", "Paused") : L10n.tr("播放中", "Playing"))
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.togglePause()
            showOSD(nv.state.isPaused ? L10n.tr("已暂停", "Paused") : L10n.tr("播放中", "Playing"))
        } else {
            engine?.togglePause()
            let paused = engine?.state.isPaused ?? true
            showOSD(paused ? L10n.tr("已暂停", "Paused") : L10n.tr("播放中", "Playing"))
        }
        wakeHUD()
    }

    public func seekRelative(_ delta: Double) {
        if usingRustAudio {
            let target = max(0.0, min(rustState.position + delta, max(rustState.duration, 0.0)))
            rustState.position = target
            rustAudio.seek(to: target)
            updateOSCForActiveState()
        } else if usingNativeMKV, let mkv = nativeMKVEngine {
            mkv.seekRelative(delta)
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.seekRelative(delta)
        } else {
            engine?.seekRelative(delta)
        }
        showOSD(delta >= 0 ? "+\(Int(delta))s" : "\(Int(delta))s")
        wakeHUD()
    }

    public func setPlaybackSpeed(_ speed: Double) {
        let clamped = min(max((speed * 100).rounded() / 100.0, 0.25), 4.0)
        if usingRustAudio {
            rustState.speed = clamped
            rustAudio.setSpeed(clamped)
            updateOSCForActiveState()
        } else if usingNativeMKV, let mkv = nativeMKVEngine {
            mkv.setSpeed(clamped)
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.setSpeed(clamped)
        } else {
            engine?.setSpeed(clamped)
        }
        syncInspector()
        showOSD(String(format: L10n.tr("倍速: %.2f×", "Speed: %.2f×"), clamped))
    }

    public func adjustVolume(_ delta: Double) {
        let cur = activePlaybackState.volume
        let next = min(max(cur + delta, 0), 150)
        SakerPreferences.shared.volume = next
        if usingRustAudio {
            rustState.volume = next
            rustAudio.setVolume(next)
            updateOSCForActiveState()
        } else if usingNativeMKV, let mkv = nativeMKVEngine {
            mkv.setVolume(next)
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.setVolume(next)
        } else {
            engine?.setVolume(next)
        }
        showOSD(String(format: L10n.tr("音量 %.0f%%", "Volume %.0f%%"), next))
    }

    public func toggleMute() {
        if usingRustAudio {
            let next = !rustState.isMuted
            rustState.isMuted = next
            rustAudio.setMuted(next)
            updateOSCForActiveState()
            showOSD(next ? L10n.tr("已静音", "Muted") : L10n.tr("取消静音", "Unmuted"))
        } else if usingNativeMKV, let mkv = nativeMKVEngine {
            mkv.toggleMute()
            showOSD(mkv.state.isMuted ? L10n.tr("已静音", "Muted") : L10n.tr("取消静音", "Unmuted"))
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.toggleMute()
            showOSD(nv.state.isMuted ? L10n.tr("已静音", "Muted") : L10n.tr("取消静音", "Unmuted"))
        } else {
            engine?.toggleMute()
            showOSD((engine?.state.isMuted ?? false) ? L10n.tr("已静音", "Muted") : L10n.tr("取消静音", "Unmuted"))
        }
    }

    public func cycleAudioTrack() {
        guard !usingRustAudio else { return }
        let audios = activePlaybackState.tracks.filter { $0.kind == "audio" }
        guard audios.count > 1 else {
            showOSD(L10n.tr("仅单条音轨", "Single Audio Track"))
            return
        }
        let curIdx = audios.firstIndex(where: { $0.selected }) ?? 0
        let next = audios[(curIdx + 1) % audios.count]
        if usingNativeMKV {
            nativeMKVEngine?.selectAudioTrack(next.id)
        } else if usingNativeVideo {
            nativeVideoEngine?.selectAudioTrack(next.id)
        } else {
            engine?.selectAudioTrack(next.id)
        }
        showOSD("\(L10n.tr("音轨", "Audio")): \(next.displayLabel)")
    }

    public func cycleSubtitleTrack() {
        guard !usingRustAudio else { return }
        if usingNativeMKV {
            handoffNativeVideoToMpv()
            showOSD(L10n.tr("已切换至专业内核以启用内嵌字幕", "Switched to libmpv for Embedded Subtitles"))
            return
        }
        let subs = activePlaybackState.tracks.filter { $0.kind == "sub" }
        guard !subs.isEmpty else {
            showOSD(L10n.tr("无内嵌字幕", "No Subtitle Tracks"))
            return
        }
        let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
        let applySub: (Int64) -> Void = { [weak self] id in
            guard let self else { return }
            if self.usingNativeVideo {
                self.nativeVideoEngine?.selectSubtitleTrack(id)
            } else {
                self.engine?.selectSubtitleTrack(id, winW: Double(b.width), winH: Double(b.height))
            }
        }
        if let curIdx = subs.firstIndex(where: { $0.selected }) {
            if curIdx + 1 < subs.count {
                let next = subs[curIdx + 1]
                applySub(next.id)
                showOSD("\(L10n.tr("字幕", "Subtitle")): \(next.displayLabel)")
            } else {
                applySub(0)
                showOSD(L10n.tr("字幕: 关闭", "Subtitles: Off"))
            }
        } else if let first = subs.first {
            applySub(first.id)
            showOSD("\(L10n.tr("字幕", "Subtitle")): \(first.displayLabel)")
        }
    }

    public func takeVideoScreenshot() {
        guard !usingRustAudio, !activePlaybackState.isAudioOnly else {
            showOSD(L10n.tr("当前无视频画面可截图", "Screenshot available during video playback"))
            return
        }
        let dir = FileManager.default.urls(for: .picturesDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Desktop")
        let fmt = DateFormatter()
        fmt.dateFormat = "yyyy-MM-dd_HH-mm-ss"
        let name = "Saker_\(fmt.string(from: Date())).png"
        let outURL = dir.appendingPathComponent(name)
        if usingNativeMKV {
            handoffNativeVideoToMpv { eng in eng.takeScreenshot(to: outURL.path) }
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.takeScreenshot(to: outURL.path)
        } else {
            engine?.takeScreenshot(to: outURL.path)
        }
        showOSD("\(L10n.tr("已保存截图", "Screenshot Saved")): \(name)")
    }

    public func playPlaylistDelta(_ delta: Int) {
        // 1. If an album CUE sheet is active, step across CUE virtual tracks first!
        if usingRustAudio, let cue = activeCueSheet, cue.tracks.count > 1 {
            let curCueIdx = cue.tracks.firstIndex(where: { $0.number == activeCueTrackNumber }) ?? 0
            if delta < 0 {
                let curTrack = cue.tracks[curCueIdx]
                if rustState.position - curTrack.startSeconds > 4.0 {
                    jumpToCueTrack(curTrack)
                    return
                } else if curCueIdx > 0 {
                    jumpToCueTrack(cue.tracks[curCueIdx - 1])
                    return
                }
            } else if delta > 0 && curCueIdx + 1 < cue.tracks.count {
                jumpToCueTrack(cue.tracks[curCueIdx + 1])
                return
            }
        }

        // 2. Otherwise step across the folder / explicit playlist (honoring Shuffle & Repeat All!)
        let cur = activePlaybackState.filePath
        guard !cur.isEmpty, !playlistPaths.isEmpty else { return }
        if musicShuffle && playlistPaths.count > 1 && delta > 0 {
            let candidates = playlistPaths.filter { $0 != cur }
            if let pick = candidates.randomElement() {
                openMedia(path: pick, explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
                return
            }
        }
        guard let idx = playlistPaths.firstIndex(of: cur) else { return }
        let nextIdx = idx + delta
        if playlistPaths.indices.contains(nextIdx) {
            openMedia(path: playlistPaths[nextIdx], explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
        } else if repeatMode == .all && playlistPaths.count > 1 {
            let wrapped = (nextIdx + playlistPaths.count) % playlistPaths.count
            openMedia(path: playlistPaths[wrapped], explicitPlaylist: hasExplicitPlaylist ? playlistPaths : nil)
        }
    }

    /// Windows x64 smart transport tap (`handle_forward_tap` / `handle_rewind_tap`):
    /// Single tap at 1.0× seeks ±10s; rapid second tap (<950ms) or tap while speed != 1.0× cycles speed!
    public func handleSmartTransportTap(forward: Bool) {
        let now = CFAbsoluteTimeGetCurrent()
        let prevTap = forward ? lastForwardTapAt : lastRewindTapAt
        let rapid = (now - prevTap) < 0.95
        if forward { lastForwardTapAt = now } else { lastRewindTapAt = now }

        let sp = activePlaybackState.speed
        if !rapid && abs(sp - 1.0) < 0.03 {
            seekRelative(forward ? 10.0 : -10.0)
            return
        }
        let next: Double
        if forward {
            if sp < 0.97 { next = 1.0 }
            else if abs(sp - 1.0) < 0.06 { next = 1.2 }
            else if abs(sp - 1.2) < 0.08 { next = 1.5 }
            else if abs(sp - 1.5) < 0.12 { next = 2.0 }
            else { next = 1.0 }
        } else {
            if sp > 1.03 { next = 1.0 }
            else if abs(sp - 1.0) < 0.06 { next = 0.8 }
            else if abs(sp - 0.8) < 0.08 { next = 0.5 }
            else { next = 1.0 }
        }
        setPlaybackSpeed(next)
    }

    public func toggleShuffle() {
        musicShuffle.toggle()
        syncGaplessNextTrack()
        updateOSCForActiveState()
        showOSD(musicShuffle ? L10n.tr("随机播放: 开启", "Shuffle: On") : L10n.tr("随机播放: 关闭", "Shuffle: Off"))
    }

    public func cycleRepeatMode() {
        repeatMode = RepeatMode(rawValue: (repeatMode.rawValue + 1) % 3) ?? .off
        syncGaplessNextTrack()
        updateOSCForActiveState()
        switch repeatMode {
        case .off: showOSD(L10n.tr("循环播放: 关闭", "Repeat: Off"))
        case .all: showOSD(L10n.tr("列表循环", "Repeat All"))
        case .one: showOSD(L10n.tr("单曲循环", "Repeat One"))
        }
    }

    public func frameStep(forward: Bool) {
        guard !usingRustAudio, !activePlaybackState.isAudioOnly else { return }
        if usingNativeMKV {
            handoffNativeVideoToMpv { eng in eng.frameStep(forward: forward) }
        } else if usingNativeVideo, let nv = nativeVideoEngine {
            nv.frameStep(forward: forward)
        } else {
            engine?.frameStep(forward: forward)
        }
        updateOSCForActiveState()
        showOSD(forward ? L10n.tr("下一帧 ▶", "Next Frame ▶") : L10n.tr("◀ 上一帧", "◀ Previous Frame"))
    }

    public func cycleABLoop() {
        if usingRustAudio {
            if rustABLoopA == nil {
                rustABLoopA = rustState.position
                rustABLoopB = nil
                showOSD("A-B: A = \(SakerMediaRules.formatTime(rustState.position))")
            } else if rustABLoopB == nil, let a = rustABLoopA {
                let lo = min(a, rustState.position)
                let hi = max(a, rustState.position)
                if hi - lo >= 0.25 {
                    rustABLoopA = lo
                    rustABLoopB = hi
                    showOSD("A-B: \(SakerMediaRules.formatTime(lo)) → \(SakerMediaRules.formatTime(hi))")
                } else {
                    rustABLoopA = nil
                    rustABLoopB = nil
                    showOSD(L10n.tr("A-B 循环: 已清除", "A-B Loop: Cleared"))
                }
            } else {
                rustABLoopA = nil
                rustABLoopB = nil
                showOSD(L10n.tr("A-B 循环: 已清除", "A-B Loop: Cleared"))
            }
            updateOSCForActiveState()
            return
        }
        if usingNativeMKV, let res = nativeMKVEngine?.cycleABLoop() {
            if let a = res.a, let b = res.b {
                showOSD("A-B: \(SakerMediaRules.formatTime(a)) → \(SakerMediaRules.formatTime(b))")
            } else if let a = res.a {
                showOSD("A-B: A = \(SakerMediaRules.formatTime(a))")
            } else {
                showOSD(L10n.tr("A-B 循环: 已清除", "A-B Loop: Cleared"))
            }
            updateOSCForActiveState()
            syncInspector()
            return
        }
        if usingNativeVideo, let res = nativeVideoEngine?.cycleABLoop() {
            if let a = res.a, let b = res.b {
                showOSD("A-B: \(SakerMediaRules.formatTime(a)) → \(SakerMediaRules.formatTime(b))")
            } else if let a = res.a {
                showOSD("A-B: A = \(SakerMediaRules.formatTime(a))")
            } else {
                showOSD(L10n.tr("A-B 循环: 已清除", "A-B Loop: Cleared"))
            }
            updateOSCForActiveState()
            syncInspector()
            return
        }
        guard let res = engine?.cycleABLoop() else { return }
        if let a = res.a, let b = res.b {
            showOSD("A-B: \(SakerMediaRules.formatTime(a)) → \(SakerMediaRules.formatTime(b))")
        } else if let a = res.a {
            showOSD("A-B: A = \(SakerMediaRules.formatTime(a))")
        } else {
            showOSD(L10n.tr("A-B 循环: 已清除", "A-B Loop: Cleared"))
        }
        updateOSCForActiveState()
        syncInspector()
    }

    public func setAspectRatio(_ ratio: String) {
        guard !usingRustAudio else { return }
        if usingNativeVideo || usingNativeMKV {
            handoffNativeVideoToMpv { eng in eng.setAspectRatio(ratio) }
        } else {
            engine?.setAspectRatio(ratio)
        }
        let display = (ratio == "-1") ? L10n.tr("自动", "Auto") : ratio
        showOSD("\(L10n.tr("画面比例", "Aspect Ratio")): \(display)")
        syncInspector()
    }

    public func cycleAspectRatio() {
        guard !usingRustAudio, !activePlaybackState.isAudioOnly else { return }
        let order = ["-1", "16:9", "2.39:1", "4:3", "1:1"]
        let cur = activePlaybackState.aspectOverride
        let next = order[((order.firstIndex(of: cur) ?? 0) + 1) % order.count]
        setAspectRatio(next)
    }

    public func rotateVideoClockwise() {
        guard !usingRustAudio, !activePlaybackState.isAudioOnly else { return }
        if usingNativeVideo || usingNativeMKV {
            handoffNativeVideoToMpv { eng in _ = eng.rotateVideoClockwise() }
            showOSD("\(L10n.tr("画面旋转", "Rotate")): 90°")
            syncInspector()
            return
        }
        let deg = engine?.rotateVideoClockwise() ?? 0
        showOSD("\(L10n.tr("画面旋转", "Rotate")): \(deg)°")
        syncInspector()
    }

    public func setAudioDelay(_ delay: Double) {
        guard !usingRustAudio else { return }
        if usingNativeVideo || usingNativeMKV {
            handoffNativeVideoToMpv { eng in eng.setAudioDelay(delay) }
        } else {
            engine?.setAudioDelay(delay)
        }
        showOSD(String(format: L10n.tr("音频延迟: %+.1fs", "Audio Delay: %+.1fs"), delay))
        syncInspector()
    }

    private func updateInspectorLayoutOffset() {
        let visible = !inspectorPanel.isHidden
        let winW = window?.contentView?.bounds.width ?? 0
        // Shift edge-to-edge topBar & bottom OSC left beside the 316pt Inspector when wide enough (>= 880pt);
        // on narrow windows (down to 420pt minSize), let Inspector slide over cleanly without collapsing HUD!
        let sidebarOffset: CGFloat = (visible && winW >= 880) ? 316.0 : 0.0
        topBarTrailingConstraint?.constant = -sidebarOffset
        oscTrailingConstraint?.constant = -sidebarOffset
        window?.contentView?.layoutSubtreeIfNeeded()
    }

    private func setInspectorVisible(_ visible: Bool) {
        inspectorPanel.isHidden = !visible
        updateInspectorLayoutOffset()
        updateOSCForActiveState()
    }

    public func toggleInspector(tab: Int) {
        if !inspectorPanel.isHidden && inspectorPanel.activeTab == tab {
            setInspectorVisible(false)
        } else {
            setInspectorVisible(true)
            syncInspector()
            inspectorPanel.setTab(tab)
        }
        wakeHUD()
    }

    public func togglePiP() {
        guard let win = window else { return }
        if win.styleMask.contains(.fullScreen) {
            showOSD(L10n.tr("请先退出全屏再开启悬浮小窗", "Exit Fullscreen to enter Floating Mini-Player"))
            return
        }
        isPiP.toggle()
        if isPiP {
            savedNormalFrame = win.frame
            win.level = .floating
            win.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            let screenFrame = win.screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let st = activePlaybackState
            let ar = (st.videoWidth > 0 && st.videoHeight > 0)
                ? CGFloat(st.videoWidth) / CGFloat(st.videoHeight)
                : (16.0 / 9.0)
            let pipW: CGFloat = 460
            let pipH = min(max(pipW / ar, 190), 340)
            let pipRect = NSRect(x: screenFrame.maxX - pipW - 24, y: screenFrame.minY + 24, width: pipW, height: pipH)
            win.setFrame(pipRect, display: true, animate: true)
            showOSD(L10n.tr("跨桌面悬浮小窗", "Floating Mini-Player"))
        } else {
            win.level = .normal
            win.collectionBehavior = [.fullScreenPrimary]
            if let saved = savedNormalFrame {
                win.setFrame(saved, display: true, animate: true)
            }
            showOSD(L10n.tr("标准窗口", "Standard Window"))
        }
        pipRestoreButton.isHidden = !isPiP
        badgeStack.isHidden = isPiP
        updateOSCForActiveState()
    }

    public func toggleFullscreen() {
        window?.toggleFullScreen(nil)
    }

    @objc public func handleBackToWelcome() {
        saveProgress()
        rustPollTimer?.invalidate()
        rustPollTimer = nil
        statsRefreshTimer?.invalidate()
        statsRefreshTimer = nil
        rustAudio.stop()
        usingRustAudio = false
        nativeVideoEngine?.stop()
        usingNativeVideo = false
        nativeMKVEngine?.stop()
        usingNativeMKV = false
        videoView.setNativeAVPlayer(nil)
        videoView.setSampleBufferMode(false)
        engine?.stop()
        mediaRemote.setPreventDisplaySleep(false)
        mediaRemote.clearNowPlaying()
        setInspectorVisible(false)
        showStats = false
        statsOverlay.isHidden = true
        if window?.styleMask.contains(.fullScreen) == true {
            pendingReturnAfterExitFS = true
            window?.toggleFullScreen(nil)
            return
        }
        window?.orderOut(nil)
        onReturnToWelcome?()
    }

    private func promptImportAutoEqProfile() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [.plainText]
        panel.prompt = L10n.tr("导入 AutoEQ", "Import AutoEQ")
        if panel.runModal() == .OK, let url = panel.url {
            if let name = rustAudio.loadAutoEqFile(url.path) {
                SakerPreferences.shared.autoEqProfilePath = url.path
                syncPeqToVideoEngine()
                showOSD("AutoEQ: \(name)")
                if let st = rustAudio.peqState() {
                    inspectorPanel.refreshPeqDisplay(st)
                }
            } else {
                showOSD(L10n.tr("AutoEQ 文件格式无效", "Invalid AutoEQ / EqualizerAPO .txt file"))
            }
        }
    }

    private func promptLoadExternalSubtitle() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = L10n.tr("加载字幕", "Load Subtitle")
        if panel.runModal() == .OK, let url = panel.url {
            addExternalSubtitle(url.path)
        }
    }

    // MARK: - HUD Auto-Hide & OSD

    private func wakeHUD() {
        hudHideTimer?.invalidate()
        let wasHidden = topBarView.alphaValue < 0.99 || floatingOSC.alphaValue < 0.99
        if wasHidden {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.16
                topBarView.animator().alphaValue = 1.0
                floatingOSC.animator().alphaValue = 1.0
            }
        }
        let isAudio = activePlaybackState.isAudioOnly
        let isPaused = activePlaybackState.isPaused
        if wasHidden && !isAudio {
            engine?.setSubMarginY(72)
        }
        if !isAudio && !isPaused && inspectorPanel.isHidden {
            hudHideTimer = Timer.scheduledTimer(withTimeInterval: 2.5, repeats: false) { [weak self] _ in
                self?.hideHUD()
            }
        }
    }

    private func hideHUD() {
        let st = activePlaybackState
        guard inspectorPanel.isHidden, !st.isPaused, !st.isAudioOnly else {
            return
        }
        hoverPreviewCard.isHidden = true
        hoverTimePill.isHidden = true
        engine?.setSubMarginY(8)
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.25
            topBarView.animator().alphaValue = 0.0
            floatingOSC.animator().alphaValue = 0.0
        }
    }

    private func showOSD(_ text: String) {
        osdHideTimer?.invalidate()
        osdLabel.stringValue = text
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.12
            osdPill.animator().alphaValue = 1.0
        }
        osdHideTimer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: false) { [weak self] _ in
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.25
                self?.osdPill.animator().alphaValue = 0.0
            }
        }
    }

    private func refreshBadges(_ badges: [String]) {
        for v in badgeStack.arrangedSubviews {
            badgeStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        for b in badges {
            let pill = NSTextField(labelWithString: " \(b) ")
            pill.font = .systemFont(ofSize: 10.5, weight: .semibold)
            pill.textColor = .white
            pill.wantsLayer = true
            pill.layer?.cornerRadius = 4
            pill.layer?.borderWidth = 1
            pill.layer?.borderColor = NSColor(white: 1.0, alpha: 0.38).cgColor
            pill.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
            badgeStack.addArrangedSubview(pill)
        }
    }

    // MARK: - Event Monitors (Keyboard & Mouse)

    private func installEventMonitors() {
        mouseMoveMonitor = NSEvent.addLocalMonitorForEvents(matching: [.mouseMoved]) { [weak self] event in
            guard let self else { return event }
            if event.window == self.window
                || (self.window?.styleMask.contains(.fullScreen) == true && self.window?.isKeyWindow == true) {
                self.wakeHUD()
            }
            return event
        }

        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown]) { [weak self] event in
            guard let self, self.window?.isKeyWindow == true else { return event }
            // Never swallow typing when a text field / search field editor has keyboard focus!
            if self.window?.firstResponder is NSTextView {
                return event
            }
            let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            switch event.keyCode {
            case 49 where mods.isEmpty: // Space
                self.togglePause()
                return nil
            case 51 where mods.isEmpty: // Delete / Backspace -> reset speed 1.0x
                self.setPlaybackSpeed(1.0)
                return nil
            case 53 where mods.isEmpty: // Esc -> Apple HIG: dismiss subtitle editor, exit Fullscreen, or dismiss panels
                if !self.subtitleOverlay.isHidden {
                    self.setInteractiveSubtitleEditorVisible(false)
                } else if self.window?.styleMask.contains(.fullScreen) == true {
                    self.toggleFullscreen()
                } else if !self.inspectorPanel.isHidden {
                    self.setInspectorVisible(false)
                } else if self.showStats {
                    self.toggleStatsOverlay()
                }
                return nil
            case 123: // Left
                if mods.contains(.command) {
                    self.playPlaylistDelta(-1)
                } else {
                    self.seekRelative(mods.contains(.shift) ? -30 : -5)
                }
                return nil
            case 124: // Right
                if mods.contains(.command) {
                    self.playPlaylistDelta(1)
                } else {
                    self.seekRelative(mods.contains(.shift) ? 30 : 5)
                }
                return nil
            case 126: // Up
                if mods.contains(.option) {
                    SakerPreferences.shared.subAutoFit = false
                    self.engine?.setSubPos(SakerPreferences.shared.subPos - 2)
                    self.showOSD("Subtitle Position: \(SakerPreferences.shared.subPos)%")
                } else {
                    self.adjustVolume(5)
                }
                return nil
            case 125: // Down
                if mods.contains(.option) {
                    SakerPreferences.shared.subAutoFit = false
                    self.engine?.setSubPos(SakerPreferences.shared.subPos + 2)
                    self.showOSD("Subtitle Position: \(SakerPreferences.shared.subPos)%")
                } else {
                    self.adjustVolume(-5)
                }
                return nil
            default:
                break
            }
            if mods.isEmpty {
                switch event.keyCode {
                case 33: // Physical '[' (works identically under English & Chinese Pinyin IME!)
                    self.setPlaybackSpeed(self.activePlaybackState.speed - 0.10)
                    return nil
                case 30: // Physical ']' (works identically under English & Chinese Pinyin IME!)
                    self.setPlaybackSpeed(self.activePlaybackState.speed + 0.10)
                    return nil
                case 43: // Physical ',' -> Previous Frame (Windows x64 parity, IME-safe!)
                    self.frameStep(forward: false)
                    return nil
                case 47: // Physical '.' -> Next Frame (Windows x64 parity, IME-safe!)
                    self.frameStep(forward: true)
                    return nil
                default:
                    break
                }
                if let ch = event.charactersIgnoringModifiers?.lowercased() {
                    switch ch {
                    case "f": self.toggleFullscreen(); return nil
                    case "p": self.togglePiP(); return nil
                    case "m": self.toggleMute(); return nil
                    case "i": self.toggleStatsOverlay(); return nil
                    case "b": self.cycleABLoop(); return nil
                    case "a": self.cycleAspectRatio(); return nil
                    case "r": self.rotateVideoClockwise(); return nil
                    case "l": self.cycleRepeatMode(); return nil
                    case "s":
                        if self.activePlaybackState.isAudioOnly {
                            self.toggleShuffle()
                        } else {
                            self.takeVideoScreenshot()
                        }
                        return nil
                    case "[", "【": self.setPlaybackSpeed(self.activePlaybackState.speed - 0.10); return nil
                    case "]", "】": self.setPlaybackSpeed(self.activePlaybackState.speed + 0.10); return nil
                    default: break
                    }
                }
            }
            return event
        }

        gestureMonitor = NSEvent.addLocalMonitorForEvents(matching: [.magnify, .scrollWheel]) { [weak self] event in
            guard let self,
                  self.window?.isKeyWindow == true,
                  !self.usingRustAudio,
                  !self.activePlaybackState.isAudioOnly,
                  self.subtitleOverlay.isHidden else {
                return event
            }
            let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            guard mods == [.option] else { return event }
            let prefs = SakerPreferences.shared
            var nextScale = prefs.subScale
            if event.type == .magnify {
                nextScale = min(max(((nextScale * (1.0 + Double(event.magnification))) * 100.0).rounded() / 100.0, 0.45), 2.0)
            } else if event.type == .scrollWheel {
                let dy = Double(event.scrollingDeltaY)
                guard abs(dy) > 0.1 else { return nil }
                let factor = event.hasPreciseScrollingDeltas ? 0.0025 : 0.03
                nextScale = min(max(((nextScale + dy * factor) * 100.0).rounded() / 100.0, 0.45), 2.0)
            }
            if abs(nextScale - prefs.subScale) >= 0.01 {
                prefs.subAutoFit = false
                self.engine?.setSubScale(nextScale)
                self.showOSD(String(format: L10n.tr("字幕大小 %.2f×", "Subtitle Size %.2f×"), nextScale))
            }
            return nil
        }
    }

    // MARK: - NSWindowDelegate

    public func windowDidBecomeKey(_ notification: Notification) {
        if !videoView.isUsingMetalLayer {
            videoView.videoLayer.setNeedsDisplay()
        }
    }

    public func windowDidChangeScreen(_ notification: Notification) {
        syncVideoColorPipeline()
    }

    public func windowDidEnterFullScreen(_ notification: Notification) {
        videoView.videoLayer.setNeedsDisplay()
        if SakerPreferences.shared.subAutoFit, let eng = engine, !eng.state.isAudioOnly {
            let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
            _ = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
        }
        updateOSCForActiveState()
        wakeHUD()
    }

    public func windowDidExitFullScreen(_ notification: Notification) {
        videoView.videoLayer.setNeedsDisplay()
        if pendingReturnAfterExitFS {
            pendingReturnAfterExitFS = false
            window?.orderOut(nil)
            onReturnToWelcome?()
            return
        }
        if SakerPreferences.shared.subAutoFit, let eng = engine, !eng.state.isAudioOnly {
            let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
            _ = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
        }
        updateOSCForActiveState()
        wakeHUD()
    }

    public func windowDidResize(_ notification: Notification) {
        if !inspectorPanel.isHidden {
            updateInspectorLayoutOffset()
        }
    }

    public func windowDidEndLiveResize(_ notification: Notification) {
        guard !isProgrammaticFrameChange else { return }
        if SakerPreferences.shared.subAutoFit, let eng = engine, !eng.state.isAudioOnly {
            let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
            _ = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
        }
    }

    public func windowShouldClose(_ sender: NSWindow) -> Bool {
        if sender.styleMask.contains(.fullScreen) {
            handleBackToWelcome()
            return false
        }
        return true
    }

    public func windowWillClose(_ notification: Notification) {
        saveProgress()
        rustPollTimer?.invalidate()
        rustPollTimer = nil
        statsRefreshTimer?.invalidate()
        statsRefreshTimer = nil
        rustAudio.stop()
        usingRustAudio = false
        nativeVideoEngine?.stop()
        usingNativeVideo = false
        nativeMKVEngine?.stop()
        usingNativeMKV = false
        videoView.setNativeAVPlayer(nil)
        videoView.setSampleBufferMode(false)
        engine?.stop()
        mediaRemote.setSleepAssertion(.none)
        mediaRemote.clearNowPlaying()
        setInspectorVisible(false)
        onReturnToWelcome?()
    }

    // MARK: - MPVEngineDelegate

    public func mpvEngineDidLoadFile(_ engine: MPVEngine, state: PlaybackState) {
        let saved = HistoryStore.shared.inheritedPreferences(for: state.filePath)
        let isSameFile = (saved?.path == state.filePath)
        let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
        if let id = SakerMediaRules.resolveTrackID(in: state.tracks, kind: "audio", savedKey: saved?.audioKey) {
            engine.selectAudioTrack(id)
        }
        if let id = SakerMediaRules.resolveTrackID(in: state.tracks, kind: "sub", savedKey: saved?.subtitleKey) {
            engine.selectSubtitleTrack(id, winW: Double(b.width), winH: Double(b.height))
            engine.setSubDelay(id > 0 ? (saved?.subtitleDelay ?? 0) : 0)
        } else if isSameFile && saved?.subtitleKey == nil {
            engine.setSubDelay(saved?.subtitleDelay ?? 0)
        } else {
            engine.setSubDelay(0)
        }
        topBarView.isHidden = state.isAudioOnly
        audioStageView.isHidden = !state.isAudioOnly
        audioSpectrumView.isHidden = true
        if state.isAudioOnly {
            audioTitleLabel.stringValue = state.title
            refreshMusicHumanMetadataDisplay()
            // Pass real `audio-params/samplerate` (0 if unknown — never fabricate 48 kHz, Codex P2 #5!)
            updateAppleMusicQualityPill(codec: state.audioCodec, sampleRate: state.audioSampleRate, bitsPerSample: 0)
            loadAlbumArtwork(for: state.filePath)
        } else {
            fitWindowToVideoAspect(width: state.videoWidth, height: state.videoHeight)
            if SakerPreferences.shared.subAutoFit {
                let nb = window?.contentView?.bounds ?? b
                _ = engine.applyAutoSubtitleFit(winW: Double(nb.width), winH: Double(nb.height))
            }
        }
        syncVideoColorPipeline()
        if !videoView.isUsingMetalLayer {
            videoView.videoLayer.setNeedsDisplay()
        }
        if state.isAudioOnly {
            lastVideoBadges = []
            lastVideoColorGamma = ""
            refreshBadges([])
        } else {
            let badges = state.formatBadges
            lastVideoBadges = badges
            lastVideoColorGamma = state.colorGamma
            refreshBadges(badges)
        }
        if showStats { refreshStatsText(state) }
        updateOSCForActiveState()
        syncInspector()
        if state.isPaused {
            mediaRemote.setSleepAssertion(.none)
        } else {
            mediaRemote.setSleepAssertion(state.isAudioOnly ? .preventIdleSystemSleep : .preventDisplaySleep)
        }
        mediaRemote.updateNowPlaying(
            title: state.title,
            artwork: currentArtworkImage,
            position: state.position,
            duration: state.duration,
            speed: state.speed,
            isPlaying: !state.isPaused
        )
        wakeHUD()
    }

    public func mpvEngineDidUpdateState(_ engine: MPVEngine, state: PlaybackState) {
        if !state.isAudioOnly {
            if state.colorGamma != lastVideoColorGamma {
                lastVideoColorGamma = state.colorGamma
                syncVideoColorPipeline()
            }
            let badges = state.formatBadges
            if badges != lastVideoBadges {
                lastVideoBadges = badges
                refreshBadges(badges)
            }
        }
        updateOSCForActiveState()
        if showStats { refreshStatsText(state) }
        if state.isPaused {
            mediaRemote.setSleepAssertion(.none)
        } else {
            mediaRemote.setSleepAssertion(state.isAudioOnly ? .preventIdleSystemSleep : .preventDisplaySleep)
        }
        mediaRemote.updateNowPlaying(
            title: state.title,
            artwork: currentArtworkImage,
            position: state.position,
            duration: state.duration,
            speed: state.speed,
            isPlaying: !state.isPaused
        )
    }

    public func mpvEngineDidEndFile(_ engine: MPVEngine, eofReached: Bool) {
        if eofReached {
            advanceAfterEOF()
        }
    }

    public func mpvEngineDidFail(_ engine: MPVEngine, message: String) {
        showOSD(message)
    }

    // MARK: - NativeAVVideoEngineDelegate (P2 Apple-Native Zero-Copy Fast Path)

    public func nativeVideoEngineDidLoadFile(_ engine: NativeAVVideoEngine, state: PlaybackState) {
        fitWindowToVideoAspect(width: state.videoWidth, height: state.videoHeight)
        let badges = state.formatBadges
        lastVideoBadges = badges
        refreshBadges(badges)
        if showStats { refreshStatsText(state) }
        updateOSCForActiveState()
        syncInspector()
        mediaRemote.setSleepAssertion(state.isPaused ? .none : .preventDisplaySleep)
        mediaRemote.updateNowPlaying(
            title: state.title,
            artwork: nil,
            position: state.position,
            duration: state.duration,
            speed: state.speed,
            isPlaying: !state.isPaused
        )
        wakeHUD()
    }

    public func nativeVideoEngineDidUpdateState(_ engine: NativeAVVideoEngine, state: PlaybackState) {
        updateOSCForActiveState()
        if showStats { refreshStatsText(state) }
        mediaRemote.setSleepAssertion(state.isPaused ? .none : .preventDisplaySleep)
        mediaRemote.updateNowPlaying(
            title: state.title,
            artwork: nil,
            position: state.position,
            duration: state.duration,
            speed: state.speed,
            isPlaying: !state.isPaused
        )
    }

    public func nativeVideoEngineDidEndFile(_ engine: NativeAVVideoEngine) {
        advanceAfterEOF()
    }

    public func nativeVideoEngineShouldFallbackToMpv(_ engine: NativeAVVideoEngine, path: String, atSeconds: Double, reason: String) {
        usingNativeVideo = false
        nativeVideoEngine?.stop()
        videoView.setNativeAVPlayer(nil)
        let eng = ensureVideoEngine()
        syncVideoColorPipeline()
        syncPeqToVideoEngine()
        eng?.loadFile(path, startSeconds: atSeconds >= 3.0 ? atSeconds : nil, isNetworkVolume: SakerMediaRules.isNetworkVolumePath(path))
        showOSD(L10n.tr("自动切换至专业全能解码内核", "Switched to Universal libmpv Kernel"))
    }

    // MARK: - NativeMKVSampleBufferEngineDelegate (P2 Apple-Native MKV Zero-Copy Fast Path)

    public func nativeMKVEngineDidLoadFile(_ engine: NativeMKVSampleBufferEngine, state: PlaybackState) {
        fitWindowToVideoAspect(width: state.videoWidth, height: state.videoHeight)
        let badges = state.formatBadges
        lastVideoBadges = badges
        refreshBadges(badges)
        if showStats { refreshStatsText(state) }
        updateOSCForActiveState()
        syncInspector()
        mediaRemote.setSleepAssertion(state.isPaused ? .none : .preventDisplaySleep)
        mediaRemote.updateNowPlaying(
            title: state.title,
            artwork: nil,
            position: state.position,
            duration: state.duration,
            speed: state.speed,
            isPlaying: !state.isPaused
        )
        wakeHUD()
    }

    public func nativeMKVEngineDidUpdateState(_ engine: NativeMKVSampleBufferEngine, state: PlaybackState) {
        updateOSCForActiveState()
        if showStats { refreshStatsText(state) }
        mediaRemote.setSleepAssertion(state.isPaused ? .none : .preventDisplaySleep)
        mediaRemote.updateNowPlaying(
            title: state.title,
            artwork: nil,
            position: state.position,
            duration: state.duration,
            speed: state.speed,
            isPlaying: !state.isPaused
        )
    }

    public func nativeMKVEngineDidEndFile(_ engine: NativeMKVSampleBufferEngine) {
        advanceAfterEOF()
    }

    public func nativeMKVEngineShouldFallbackToMpv(_ engine: NativeMKVSampleBufferEngine, path: String, atSeconds: Double, reason: String) {
        usingNativeMKV = false
        nativeMKVEngine?.stop()
        videoView.setSampleBufferMode(false)
        let eng = ensureVideoEngine()
        syncVideoColorPipeline()
        syncPeqToVideoEngine()
        eng?.loadFile(path, startSeconds: atSeconds >= 3.0 ? atSeconds : nil, isNetworkVolume: SakerMediaRules.isNetworkVolumePath(path))
        showOSD(L10n.tr("自动切换至专业全能解码内核", "Switched to Universal libmpv Kernel"))
    }
}

private extension NSLayoutConstraint {
    func withPriority(_ p: NSLayoutConstraint.Priority) -> NSLayoutConstraint {
        self.priority = p
        return self
    }
}
