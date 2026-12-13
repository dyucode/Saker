import AppKit
import AVFoundation
import UniformTypeIdentifiers

public final class PlayerWindowController: NSWindowController, NSWindowDelegate, MPVEngineDelegate {
    public var onReturnToWelcome: (() -> Void)?

    public private(set) var engine: MPVEngine?
    private let rustAudio = RustAudioController()
    private var usingRustAudio = false
    private var rustState = PlaybackState()
    private var rustPollTimer: Timer?
    private let mediaRemote = MediaRemoteBridge()

    private let videoView = MPVVideoView()
    private let audioStageView = NSView()
    private let audioArtworkView = NSImageView()
    private let audioFallbackIcon = NSImageView()
    private let audioTitleLabel = NSTextField(labelWithString: "")
    private let audioSubtitleLabel = NSTextField(labelWithString: "")
    private let lyricPrimaryLabel = NSTextField(labelWithString: "")
    private let lyricTranslationLabel = NSTextField(labelWithString: "")

    private let topBarView = NSVisualEffectView()
    private var backBtnLeading: NSLayoutConstraint?
    private let titleLabel = NSTextField(labelWithString: "Saker")
    private let badgeStack = NSStackView()
    private let floatingOSC = FloatingOSCView()
    private let inspectorPanel = InspectorPanelView()
    private let osdPill = NSVisualEffectView()
    private let osdLabel = NSTextField(labelWithString: "")
    private let statsOverlay = NSVisualEffectView()
    private let statsLabel = NSTextField(wrappingLabelWithString: "")
    private var showStats = false
    private var pendingReturnAfterExitFS = false

    private var playlistPaths: [String] = []
    private var hudHideTimer: Timer?
    private var osdHideTimer: Timer?
    private var isPiP = false
    private var savedNormalFrame: NSRect?
    private var keyMonitor: Any?
    private var mouseMoveMonitor: Any?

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
        win.backgroundColor = SakerTheme.obsidian
        win.collectionBehavior = [.fullScreenPrimary]
        win.minSize = NSSize(width: 480, height: 270)
        win.center()
        super.init(window: win)
        win.delegate = self

        buildUI()
        setupEngine()
        setupMediaRemote()
        installEventMonitors()
    }

    required init?(coder: NSCoder) {
        return nil
    }

    deinit {
        teardownEngine()
    }

    public func teardownEngine() {
        if let m = keyMonitor { NSEvent.removeMonitor(m); keyMonitor = nil }
        if let m = mouseMoveMonitor { NSEvent.removeMonitor(m); mouseMoveMonitor = nil }
        hudHideTimer?.invalidate()
        hudHideTimer = nil
        osdHideTimer?.invalidate()
        osdHideTimer = nil
        rustPollTimer?.invalidate()
        rustPollTimer = nil
        rustAudio.destroy()
        videoView.videoLayer.detach()
        engine?.destroyHandle()
        engine = nil
    }

    private var activePlaybackState: PlaybackState {
        usingRustAudio ? rustState : (engine?.state ?? PlaybackState())
    }

    // MARK: - Setup

    private func setupEngine() {
        do {
            let eng = try MPVEngine()
            eng.delegate = self
            self.engine = eng
            if let h = eng.handle {
                videoView.videoLayer.attach(mpvHandle: h)
            }
        } catch {
            showOSD("Engine error: \(error.localizedDescription)")
        }
    }

    private func setupMediaRemote() {
        mediaRemote.onPlay = { [weak self] in self?.engine?.setPaused(false) }
        mediaRemote.onPause = { [weak self] in self?.engine?.setPaused(true) }
        mediaRemote.onTogglePlayPause = { [weak self] in self?.togglePause() }
        mediaRemote.onNextTrack = { [weak self] in self?.playPlaylistDelta(1) }
        mediaRemote.onPreviousTrack = { [weak self] in self?.playPlaylistDelta(-1) }
    }

    private func buildUI() {
        guard let win = window else { return }
        let root = NSView()
        root.wantsLayer = true
        root.layer?.backgroundColor = SakerTheme.obsidian.cgColor

        // 1. Live Video Layer (full-bleed edge-to-edge)
        videoView.translatesAutoresizingMaskIntoConstraints = false
        videoView.onDoubleClick = { [weak self] in self?.toggleFullscreen() }
        videoView.onSingleClick = { [weak self] in
            guard let self else { return }
            if !self.inspectorPanel.isHidden {
                self.inspectorPanel.isHidden = true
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
        root.addSubview(audioStageView)

        // 3. Top Frosted Titlebar (Traffic Lights live at x: 12..72; Back button cleanly inset at x=82!)
        topBarView.material = .hudWindow
        topBarView.blendingMode = .withinWindow
        topBarView.state = .active
        topBarView.appearance = NSAppearance(named: .darkAqua)
        topBarView.translatesAutoresizingMaskIntoConstraints = false

        let backBtn = SakerTheme.symbolButton(
            symbol: "chevron.left",
            size: 13.5,
            tint: SakerTheme.textPrimary,
            tooltip: "Back to Welcome (Esc)",
            target: self,
            action: #selector(handleBackToWelcome)
        )

        titleLabel.font = .systemFont(ofSize: 13, weight: .medium)
        titleLabel.textColor = SakerTheme.textPrimary
        titleLabel.alignment = .center
        titleLabel.lineBreakMode = .byTruncatingMiddle
        titleLabel.translatesAutoresizingMaskIntoConstraints = false

        badgeStack.orientation = .horizontal
        badgeStack.spacing = 6
        badgeStack.alignment = .centerY
        badgeStack.translatesAutoresizingMaskIntoConstraints = false

        topBarView.addSubview(backBtn)
        topBarView.addSubview(titleLabel)
        topBarView.addSubview(badgeStack)
        root.addSubview(topBarView)

        // 4. Floating Frosted-Glass OSC (IINA signature!)
        floatingOSC.onTogglePause = { [weak self] in self?.togglePause() }
        floatingOSC.onSeekRelative = { [weak self] d in self?.seekRelative(d) }
        floatingOSC.onScrubTo = { [weak self] secs, isFinal in
            guard let self else { return }
            if self.usingRustAudio {
                self.rustAudio.seek(to: secs)
                self.rustState.position = secs
                self.floatingOSC.update(state: self.rustState)
            } else {
                self.engine?.seek(to: secs, exact: isFinal)
            }
            self.wakeHUD()
        }
        floatingOSC.onVolumeChanged = { [weak self] v in
            guard let self else { return }
            SakerPreferences.shared.volume = v
            if self.usingRustAudio {
                self.rustState.volume = v
                self.rustAudio.setVolume(v)
            } else {
                self.engine?.setVolume(v)
            }
            self.showOSD(String(format: L10n.tr("音量 %.0f%%", "Volume %.0f%%"), v))
        }
        floatingOSC.onToggleMute = { [weak self] in self?.toggleMute() }
        floatingOSC.onToggleInspectorTab = { [weak self] tab in self?.toggleInspector(tab: tab) }
        floatingOSC.onTogglePiP = { [weak self] in self?.togglePiP() }
        floatingOSC.onToggleFullscreen = { [weak self] in self?.toggleFullscreen() }
        root.addSubview(floatingOSC)

        // 5. Slide-Over Frosted Inspector Panel
        inspectorPanel.isHidden = true
        inspectorPanel.onClose = { [weak self] in self?.inspectorPanel.isHidden = true }
        inspectorPanel.onSelectSubTrack = { [weak self] id in
            self?.engine?.selectSubtitleTrack(id)
            self?.showOSD(id <= 0 ? "Subtitles Off" : "Subtitle Track #\(id)")
        }
        inspectorPanel.onSelectAudioTrack = { [weak self] id in
            self?.engine?.selectAudioTrack(id)
            self?.showOSD("Audio Track #\(id)")
        }
        inspectorPanel.onToggleAutoSubFit = { [weak self] on in
            SakerPreferences.shared.subAutoFit = on
            if on, let self, let eng = self.engine {
                let b = self.window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                let fit = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
                self.showOSD(String(format: "Auto Black-Bar Fit (%.2f× · %d%%)", fit.scale, fit.pos))
            } else {
                self?.showOSD("Manual Subtitle Mode")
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
        inspectorPanel.onSetSpeed = { [weak self] spd in
            guard let self else { return }
            if self.usingRustAudio {
                self.rustState.speed = spd
                self.rustAudio.setSpeed(spd)
            } else {
                self.engine?.setSpeed(spd)
            }
            self.showOSD(String(format: L10n.tr("倍速: %.2f×", "Speed: %.2f×"), spd))
        }
        inspectorPanel.onToggleHwdec = { [weak self] on in
            self?.engine?.setHwdec(on)
            self?.showOSD(on ? L10n.tr("硬件解码: VideoToolbox", "Hardware Decode: VideoToolbox") : L10n.tr("CPU 软件解码", "Software CPU Decode"))
        }
        inspectorPanel.onToggleDeband = { [weak self] on in
            self?.engine?.setDeband(on)
            self?.showOSD(on ? L10n.tr("去色带: 开启", "Deband: On") : L10n.tr("去色带: 关闭", "Deband: Off"))
        }
        inspectorPanel.onSetPeqPreset = { [weak self] presetId in
            self?.rustAudio.setPeqPreset(presetId)
            let names = [L10n.tr("关闭", "Off"), "Harman Reference", L10n.tr("暖声低频", "Warm Bass"), L10n.tr("人声清澈", "Vocal Clarity")]
            let label = names.indices.contains(presetId) ? names[presetId] : "Off"
            self?.showOSD("Rust 64-bit PEQ: \(label)")
        }
        inspectorPanel.onToggleCrossfeed = { [weak self] on in
            self?.rustAudio.setCrossfeed(on)
            self?.showOSD(on ? "Rust Bauer Crossfeed: On" : "Rust Bauer Crossfeed: Off")
        }
        inspectorPanel.onOpenPlaylistItem = { [weak self] path in self?.openMedia(path: path) }
        inspectorPanel.onSeekChapter = { [weak self] sec in self?.engine?.seek(to: sec, exact: true) }
        root.addSubview(inspectorPanel)

        // 6. Floating OSD Pill
        osdPill.material = .hudWindow
        osdPill.blendingMode = .withinWindow
        osdPill.state = .active
        osdPill.appearance = NSAppearance(named: .darkAqua)
        osdPill.wantsLayer = true
        osdPill.layer?.cornerRadius = 10
        osdPill.layer?.borderWidth = 1
        osdPill.layer?.borderColor = SakerTheme.hairline.cgColor
        osdPill.alphaValue = 0
        osdPill.translatesAutoresizingMaskIntoConstraints = false

        osdLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        osdLabel.textColor = SakerTheme.textPrimary
        osdLabel.translatesAutoresizingMaskIntoConstraints = false
        osdPill.addSubview(osdLabel)
        root.addSubview(osdPill)

        // 7. Translucent Stats for Nerds Overlay (`I`)
        statsOverlay.material = .hudWindow
        statsOverlay.blendingMode = .withinWindow
        statsOverlay.state = .active
        statsOverlay.appearance = NSAppearance(named: .darkAqua)
        statsOverlay.wantsLayer = true
        statsOverlay.layer?.cornerRadius = 12
        statsOverlay.layer?.borderWidth = 1
        statsOverlay.layer?.borderColor = SakerTheme.hairline.cgColor
        statsOverlay.isHidden = true
        statsOverlay.translatesAutoresizingMaskIntoConstraints = false

        statsLabel.font = .monospacedSystemFont(ofSize: 11.5, weight: .regular)
        statsLabel.textColor = SakerTheme.textPrimary
        statsLabel.isEditable = false
        statsLabel.isSelectable = false
        statsLabel.drawsBackground = false
        statsLabel.isBezeled = false
        statsLabel.translatesAutoresizingMaskIntoConstraints = false
        statsOverlay.addSubview(statsLabel)
        root.addSubview(statsOverlay)

        win.contentView = root

        NSLayoutConstraint.activate([
            videoView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            videoView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            videoView.topAnchor.constraint(equalTo: root.topAnchor),
            videoView.bottomAnchor.constraint(equalTo: root.bottomAnchor),

            audioStageView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            audioStageView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            audioStageView.topAnchor.constraint(equalTo: root.topAnchor),
            audioStageView.bottomAnchor.constraint(equalTo: root.bottomAnchor),

            topBarView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            topBarView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            topBarView.topAnchor.constraint(equalTo: root.topAnchor),
            topBarView.heightAnchor.constraint(equalToConstant: 40),

            // Cleanly inset past macOS Red/Yellow/Green Traffic Lights (slides left in Fullscreen)!
            backBtn.centerYAnchor.constraint(equalTo: topBarView.centerYAnchor),
            backBtn.widthAnchor.constraint(equalToConstant: 26),
            backBtn.heightAnchor.constraint(equalToConstant: 26),

            titleLabel.centerXAnchor.constraint(equalTo: topBarView.centerXAnchor),
            titleLabel.centerYAnchor.constraint(equalTo: topBarView.centerYAnchor),
            titleLabel.leadingAnchor.constraint(greaterThanOrEqualTo: backBtn.trailingAnchor, constant: 12),
            titleLabel.trailingAnchor.constraint(lessThanOrEqualTo: badgeStack.leadingAnchor, constant: -12),

            badgeStack.trailingAnchor.constraint(equalTo: topBarView.trailingAnchor, constant: -16),
            badgeStack.centerYAnchor.constraint(equalTo: topBarView.centerYAnchor),

            floatingOSC.centerXAnchor.constraint(equalTo: root.centerXAnchor),
            floatingOSC.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -24),
            floatingOSC.widthAnchor.constraint(lessThanOrEqualToConstant: 660),
            floatingOSC.widthAnchor.constraint(equalTo: root.widthAnchor, multiplier: 0.72).withPriority(.defaultHigh),

            inspectorPanel.topAnchor.constraint(equalTo: root.topAnchor),
            inspectorPanel.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            inspectorPanel.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            inspectorPanel.widthAnchor.constraint(equalToConstant: 310),

            osdPill.topAnchor.constraint(equalTo: topBarView.bottomAnchor, constant: 16),
            osdPill.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            osdLabel.leadingAnchor.constraint(equalTo: osdPill.leadingAnchor, constant: 12),
            osdLabel.trailingAnchor.constraint(equalTo: osdPill.trailingAnchor, constant: -12),
            osdLabel.topAnchor.constraint(equalTo: osdPill.topAnchor, constant: 6),
            osdLabel.bottomAnchor.constraint(equalTo: osdPill.bottomAnchor, constant: -6),

            statsOverlay.topAnchor.constraint(equalTo: topBarView.bottomAnchor, constant: 16),
            statsOverlay.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            statsOverlay.widthAnchor.constraint(lessThanOrEqualToConstant: 420),
            statsLabel.leadingAnchor.constraint(equalTo: statsOverlay.leadingAnchor, constant: 14),
            statsLabel.trailingAnchor.constraint(equalTo: statsOverlay.trailingAnchor, constant: -14),
            statsLabel.topAnchor.constraint(equalTo: statsOverlay.topAnchor, constant: 10),
            statsLabel.bottomAnchor.constraint(equalTo: statsOverlay.bottomAnchor, constant: -10)
        ])

        let backLead = backBtn.leadingAnchor.constraint(equalTo: topBarView.leadingAnchor, constant: 82)
        backLead.isActive = true
        self.backBtnLeading = backLead
    }

    private func buildAudioStage() {
        audioStageView.wantsLayer = true
        audioStageView.layer?.backgroundColor = SakerTheme.obsidian.cgColor
        audioStageView.isHidden = true
        audioStageView.translatesAutoresizingMaskIntoConstraints = false

        let artCard = NSView()
        artCard.wantsLayer = true
        artCard.layer?.cornerRadius = 18
        artCard.layer?.backgroundColor = NSColor(red: 0.10, green: 0.13, blue: 0.20, alpha: 1.0).cgColor
        artCard.layer?.borderWidth = 1
        artCard.layer?.borderColor = SakerTheme.hairline.cgColor
        artCard.translatesAutoresizingMaskIntoConstraints = false

        audioFallbackIcon.image = NSImage(systemSymbolName: "music.note", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 56, weight: .light))
        audioFallbackIcon.contentTintColor = SakerTheme.amber
        audioFallbackIcon.translatesAutoresizingMaskIntoConstraints = false
        artCard.addSubview(audioFallbackIcon)

        audioArtworkView.imageScaling = .scaleProportionallyUpOrDown
        audioArtworkView.wantsLayer = true
        audioArtworkView.layer?.cornerRadius = 18
        audioArtworkView.layer?.masksToBounds = true
        audioArtworkView.isHidden = true
        audioArtworkView.translatesAutoresizingMaskIntoConstraints = false
        artCard.addSubview(audioArtworkView)

        audioTitleLabel.font = .systemFont(ofSize: 22, weight: .bold)
        audioTitleLabel.textColor = SakerTheme.textPrimary
        audioTitleLabel.alignment = .center
        audioTitleLabel.lineBreakMode = .byTruncatingMiddle
        audioTitleLabel.translatesAutoresizingMaskIntoConstraints = false

        audioSubtitleLabel.font = .systemFont(ofSize: 13, weight: .medium)
        audioSubtitleLabel.textColor = SakerTheme.textSecondary
        audioSubtitleLabel.alignment = .center
        audioSubtitleLabel.translatesAutoresizingMaskIntoConstraints = false

        lyricPrimaryLabel.font = .systemFont(ofSize: 16, weight: .semibold)
        lyricPrimaryLabel.textColor = SakerTheme.amber
        lyricPrimaryLabel.alignment = .center
        lyricPrimaryLabel.lineBreakMode = .byTruncatingTail
        lyricPrimaryLabel.translatesAutoresizingMaskIntoConstraints = false

        lyricTranslationLabel.font = .systemFont(ofSize: 13, weight: .regular)
        lyricTranslationLabel.textColor = SakerTheme.textSecondary
        lyricTranslationLabel.alignment = .center
        lyricTranslationLabel.lineBreakMode = .byTruncatingTail
        lyricTranslationLabel.translatesAutoresizingMaskIntoConstraints = false

        audioStageView.addSubview(artCard)
        audioStageView.addSubview(audioTitleLabel)
        audioStageView.addSubview(audioSubtitleLabel)
        audioStageView.addSubview(lyricPrimaryLabel)
        audioStageView.addSubview(lyricTranslationLabel)

        NSLayoutConstraint.activate([
            artCard.centerXAnchor.constraint(equalTo: audioStageView.centerXAnchor),
            artCard.centerYAnchor.constraint(equalTo: audioStageView.centerYAnchor, constant: -82),
            artCard.widthAnchor.constraint(equalToConstant: 210),
            artCard.heightAnchor.constraint(equalToConstant: 210),
            audioFallbackIcon.centerXAnchor.constraint(equalTo: artCard.centerXAnchor),
            audioFallbackIcon.centerYAnchor.constraint(equalTo: artCard.centerYAnchor),
            audioArtworkView.leadingAnchor.constraint(equalTo: artCard.leadingAnchor),
            audioArtworkView.trailingAnchor.constraint(equalTo: artCard.trailingAnchor),
            audioArtworkView.topAnchor.constraint(equalTo: artCard.topAnchor),
            audioArtworkView.bottomAnchor.constraint(equalTo: artCard.bottomAnchor),

            audioTitleLabel.topAnchor.constraint(equalTo: artCard.bottomAnchor, constant: 18),
            audioTitleLabel.centerXAnchor.constraint(equalTo: audioStageView.centerXAnchor),
            audioTitleLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -80),

            audioSubtitleLabel.topAnchor.constraint(equalTo: audioTitleLabel.bottomAnchor, constant: 5),
            audioSubtitleLabel.centerXAnchor.constraint(equalTo: audioStageView.centerXAnchor),

            lyricPrimaryLabel.topAnchor.constraint(equalTo: audioSubtitleLabel.bottomAnchor, constant: 16),
            lyricPrimaryLabel.centerXAnchor.constraint(equalTo: audioStageView.centerXAnchor),
            lyricPrimaryLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -80),

            lyricTranslationLabel.topAnchor.constraint(equalTo: lyricPrimaryLabel.bottomAnchor, constant: 4),
            lyricTranslationLabel.centerXAnchor.constraint(equalTo: audioStageView.centerXAnchor),
            lyricTranslationLabel.widthAnchor.constraint(lessThanOrEqualTo: audioStageView.widthAnchor, constant: -80)
        ])
    }

    // MARK: - Media Lifecycle

    public func openMedia(path: String) {
        saveProgress()
        scanFolderPlaylist(around: path)
        let resume = HistoryStore.shared.resumePosition(for: path)
        let fileName = URL(fileURLWithPath: path).lastPathComponent
        titleLabel.stringValue = fileName
        window?.title = fileName

        if RustCoreBridge.supportsAudioPath(path) {
            // Pure-Rust ARM64 NEON + CoreAudio Hi-Fi Fast-Lane (zero libmpv!)
            engine?.stop()
            usingRustAudio = true
            rustState = PlaybackState()
            rustState.filePath = path
            rustState.title = fileName
            rustState.isAudioOnly = true
            rustState.isPaused = false
            rustState.volume = SakerPreferences.shared.volume
            rustState.position = resume ?? 0.0

            audioStageView.isHidden = false
            audioTitleLabel.stringValue = fileName
            audioSubtitleLabel.stringValue = "Pure-Rust ARM64 NEON · CoreAudio"
            lyricPrimaryLabel.stringValue = ""
            lyricTranslationLabel.stringValue = ""
            loadAlbumArtwork(for: path)

            rustAudio.setVolume(SakerPreferences.shared.volume)
            rustAudio.setPeqPreset(SakerPreferences.shared.peqPreset)
            rustAudio.setCrossfeed(SakerPreferences.shared.crossfeedEnabled)
            rustAudio.load(path: path, startSeconds: resume ?? 0.0)
            startRustPollTimer()
            refreshBadges(["Rust NEON", "CoreAudio"])
            floatingOSC.update(state: rustState)
        } else {
            rustPollTimer?.invalidate()
            rustPollTimer = nil
            rustAudio.stop()
            usingRustAudio = false
            audioStageView.isHidden = true
            engine?.loadFile(path, startSeconds: resume)
            videoView.videoLayer.setNeedsDisplay()
        }

        showWindow(nil)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        wakeHUD()
    }

    private func startRustPollTimer() {
        rustPollTimer?.invalidate()
        rustPollTimer = Timer.scheduledTimer(withTimeInterval: 0.16, repeats: true) { [weak self] _ in
            guard let self, self.usingRustAudio, let snap = self.rustAudio.pollSnapshot() else { return }
            self.rustState.isPaused = snap.paused
            self.rustState.position = snap.position
            self.rustState.duration = snap.duration
            self.rustState.audioCodec = snap.codec

            if snap.sampleRate > 0 {
                let khz = String(format: "%.1f kHz", Double(snap.sampleRate) / 1000.0)
                self.audioSubtitleLabel.stringValue = "\(snap.codec) · \(khz) · Pure-Rust NEON"
                self.refreshBadges(["Rust NEON", "\(snap.codec) \(khz)"])
            }
            self.lyricPrimaryLabel.stringValue = snap.lyricLine
            self.lyricTranslationLabel.stringValue = snap.lyricTranslation
            self.floatingOSC.update(state: self.rustState)
            if self.showStats { self.refreshStatsText(self.rustState) }
            self.mediaRemote.updateNowPlaying(
                title: self.rustState.title,
                position: snap.position,
                duration: snap.duration,
                isPlaying: !snap.paused
            )
            if snap.eof {
                self.rustPollTimer?.invalidate()
                self.rustPollTimer = nil
                self.playPlaylistDelta(1)
            }
        }
    }

    private func buildContextMenu() -> NSMenu {
        let menu = NSMenu(title: "Saker")
        let isPaused = engine?.state.isPaused ?? true
        menu.addItem(withTitle: isPaused ? L10n.tr("播放", "Play") : L10n.tr("暂停", "Pause"), action: #selector(ctxTogglePause), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: L10n.tr("字幕设置…", "Subtitles…"), action: #selector(ctxOpenSubtitles), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("音视频设置…", "Audio & Video…"), action: #selector(ctxOpenAV), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("播放列表与章节…", "Playlist & Chapters…"), action: #selector(ctxOpenPlaylist), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("极客统计信息 (I)", "Stats for Nerds (I)"), action: #selector(ctxToggleStats), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: isPiP ? L10n.tr("退出画中画", "Exit Picture in Picture") : L10n.tr("画中画", "Picture in Picture"), action: #selector(ctxTogglePiP), keyEquivalent: "").target = self
        menu.addItem(withTitle: L10n.tr("切换全屏", "Toggle Fullscreen"), action: #selector(ctxToggleFullscreen), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: L10n.tr("返回欢迎页", "Back to Welcome"), action: #selector(handleBackToWelcome), keyEquivalent: "").target = self
        return menu
    }

    @objc private func ctxTogglePause() { togglePause() }
    @objc private func ctxOpenSubtitles() { toggleInspector(tab: 0) }
    @objc private func ctxOpenAV() { toggleInspector(tab: 1) }
    @objc private func ctxOpenPlaylist() { toggleInspector(tab: 2) }
    @objc private func ctxToggleStats() { toggleStatsOverlay() }
    @objc private func ctxTogglePiP() { togglePiP() }
    @objc private func ctxToggleFullscreen() { toggleFullscreen() }

    public func toggleStatsOverlay() {
        showStats.toggle()
        statsOverlay.isHidden = !showStats
        if showStats, let st = engine?.state {
            refreshStatsText(st)
        }
    }

    private func refreshStatsText(_ st: PlaybackState) {
        let engineLabel = usingRustAudio
            ? RustCoreBridge.versionString
            : "libmpv (CAOpenGLLayer) + \(RustCoreBridge.versionString)"
        let res = st.videoWidth > 0 ? "\(st.videoWidth)×\(st.videoHeight)" : "Hi-Fi Audio Only"
        let fpsText = st.fps > 0.1 ? String(format: "%.2f fps", st.fps) : "—"
        let color = st.colorPrimaries.isEmpty ? "SDR" : "\(st.colorPrimaries) / \(st.colorGamma)"
        let hw = usingRustAudio ? "ARM64 NEON + CoreAudio" : (st.hwdecCurrent.isEmpty ? "SW" : st.hwdecCurrent)
        statsLabel.stringValue = """
        Engine: \(engineLabel)
        Media:  \(st.title)
        Video:  \(res) @ \(fpsText) · \(st.videoCodec.isEmpty ? "—" : st.videoCodec) (\(hw))
        Color:  \(color)
        Audio:  \(st.audioCodec.isEmpty ? "—" : st.audioCodec.uppercased()) · Vol \(Int(st.volume))%
        Time:   \(SakerMediaRules.formatTime(st.position)) / \(SakerMediaRules.formatTime(st.duration)) (\(String(format: "%.2f×", st.speed)))
        """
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
        win.setFrame(NSRect(x: newX, y: newY, width: targetW, height: targetH), display: true, animate: true)
    }

    private func loadAlbumArtwork(for path: String) {
        audioArtworkView.image = nil
        audioArtworkView.isHidden = true
        audioFallbackIcon.isHidden = false
        guard !path.contains("://") else { return }
        let url = URL(fileURLWithPath: path)
        Task { [weak self] in
            let asset = AVURLAsset(url: url)
            guard let metadata = try? await asset.load(.commonMetadata) else { return }
            let items = metadata.filter { $0.commonKey == .commonKeyArtwork }
            if let item = items.first,
               let data = try? await item.load(.dataValue),
               let img = NSImage(data: data) {
                await MainActor.run {
                    guard let self, self.activePlaybackState.filePath == path else { return }
                    self.audioArtworkView.image = img
                    self.audioArtworkView.isHidden = false
                    self.audioFallbackIcon.isHidden = true
                }
            }
        }
    }

    public func saveProgress() {
        let st = activePlaybackState
        guard !st.filePath.isEmpty else { return }
        HistoryStore.shared.saveProgress(
            path: st.filePath,
            title: st.title,
            position: st.position,
            duration: st.duration,
            isAudio: st.isAudioOnly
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
            guard let entries = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) else {
                return
            }
            let sorted = entries
                .map(\.path)
                .filter { isAudio ? SakerMediaRules.isAudioPath($0) : SakerMediaRules.isVideoPath($0) }
                .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
            DispatchQueue.main.async {
                guard let self, self.engine?.state.filePath == path else { return }
                self.playlistPaths = sorted.isEmpty ? [path] : sorted
                if !self.inspectorPanel.isHidden {
                    self.inspectorPanel.update(state: self.engine?.state ?? PlaybackState(), playlist: self.playlistPaths)
                }
            }
        }
    }

    private func handleDroppedURLs(_ urls: [URL]) {
        for url in urls {
            let ext = url.pathExtension.lowercased()
            if SakerMediaRules.subtitleExtensions.contains(ext) {
                engine?.addSubtitleFile(url.path)
                showOSD("Subtitle Loaded: \(url.lastPathComponent)")
            } else {
                openMedia(path: url.path)
                return
            }
        }
    }

    // MARK: - Controls

    public func togglePause() {
        if usingRustAudio {
            let next = !rustState.isPaused
            rustState.isPaused = next
            rustAudio.setPaused(next)
            floatingOSC.update(state: rustState)
            showOSD(next ? L10n.tr("已暂停", "Paused") : L10n.tr("播放中", "Playing"))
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
            floatingOSC.update(state: rustState)
        } else {
            engine?.seekRelative(delta)
        }
        showOSD(delta >= 0 ? "+\(Int(delta))s" : "\(Int(delta))s")
        wakeHUD()
    }

    public func adjustVolume(_ delta: Double) {
        let cur = activePlaybackState.volume
        let next = min(max(cur + delta, 0), 150)
        SakerPreferences.shared.volume = next
        if usingRustAudio {
            rustState.volume = next
            rustAudio.setVolume(next)
            floatingOSC.update(state: rustState)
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
            floatingOSC.update(state: rustState)
            showOSD(next ? L10n.tr("已静音", "Muted") : L10n.tr("取消静音", "Unmuted"))
        } else {
            engine?.toggleMute()
            showOSD((engine?.state.isMuted ?? false) ? L10n.tr("已静音", "Muted") : L10n.tr("取消静音", "Unmuted"))
        }
    }

    public func playPlaylistDelta(_ delta: Int) {
        let cur = activePlaybackState.filePath
        guard !cur.isEmpty,
              let idx = playlistPaths.firstIndex(of: cur) else { return }
        let nextIdx = idx + delta
        guard playlistPaths.indices.contains(nextIdx) else { return }
        openMedia(path: playlistPaths[nextIdx])
    }

    public func toggleInspector(tab: Int) {
        if !inspectorPanel.isHidden && inspectorPanel.activeTab == tab {
            inspectorPanel.isHidden = true
        } else {
            inspectorPanel.isHidden = false
            inspectorPanel.setTab(tab)
            if let st = engine?.state {
                inspectorPanel.update(state: st, playlist: playlistPaths)
            }
        }
        wakeHUD()
    }

    public func togglePiP() {
        guard let win = window else { return }
        if win.styleMask.contains(.fullScreen) {
            showOSD("Exit Fullscreen to use Picture in Picture")
            return
        }
        isPiP.toggle()
        if isPiP {
            savedNormalFrame = win.frame
            win.level = .floating
            let screenFrame = win.screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let pipRect = NSRect(x: screenFrame.maxX - 504, y: screenFrame.minY + 24, width: 480, height: 270)
            win.setFrame(pipRect, display: true, animate: true)
            showOSD("Picture in Picture")
        } else {
            win.level = .normal
            if let saved = savedNormalFrame {
                win.setFrame(saved, display: true, animate: true)
            }
            showOSD("Normal Window")
        }
    }

    public func toggleFullscreen() {
        window?.toggleFullScreen(nil)
    }

    @objc public func handleBackToWelcome() {
        saveProgress()
        rustPollTimer?.invalidate()
        rustPollTimer = nil
        rustAudio.stop()
        usingRustAudio = false
        engine?.stop()
        mediaRemote.setPreventDisplaySleep(false)
        mediaRemote.clearNowPlaying()
        inspectorPanel.isHidden = true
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

    private func promptLoadExternalSubtitle() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Load Subtitle"
        if panel.runModal() == .OK, let url = panel.url {
            engine?.addSubtitleFile(url.path)
            showOSD("Subtitle Loaded: \(url.lastPathComponent)")
        }
    }

    // MARK: - HUD Auto-Hide & OSD

    private func wakeHUD() {
        hudHideTimer?.invalidate()
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.16
            topBarView.animator().alphaValue = 1.0
            floatingOSC.animator().alphaValue = 1.0
        }
        let isAudio = activePlaybackState.isAudioOnly
        let isPaused = activePlaybackState.isPaused
        if !isAudio {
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
        osdHideTimer = Timer.scheduledTimer(withTimeInterval: 1.4, repeats: false) { [weak self] _ in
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
            if event.window == self?.window {
                self?.wakeHUD()
            }
            return event
        }

        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown]) { [weak self] event in
            guard let self, self.window?.isKeyWindow == true else { return event }
            let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            switch event.keyCode {
            case 49: // Space
                self.togglePause()
                return nil
            case 53: // Esc
                if self.window?.styleMask.contains(.fullScreen) == true {
                    self.toggleFullscreen()
                } else {
                    self.handleBackToWelcome()
                }
                return nil
            case 123: // Left
                self.seekRelative(mods.contains(.shift) ? -30 : -5)
                return nil
            case 124: // Right
                self.seekRelative(mods.contains(.shift) ? 30 : 5)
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
            if mods.isEmpty, let ch = event.charactersIgnoringModifiers?.lowercased() {
                switch ch {
                case "f": self.toggleFullscreen(); return nil
                case "p": self.togglePiP(); return nil
                case "m": self.toggleMute(); return nil
                case "i": self.toggleStatsOverlay(); return nil
                default: break
                }
            }
            return event
        }
    }

    // MARK: - NSWindowDelegate

    public func windowDidBecomeKey(_ notification: Notification) {
        videoView.videoLayer.setNeedsDisplay()
    }

    public func windowWillEnterFullScreen(_ notification: Notification) {
        backBtnLeading?.constant = 18
    }

    public func windowWillExitFullScreen(_ notification: Notification) {
        backBtnLeading?.constant = 82
    }

    public func windowDidExitFullScreen(_ notification: Notification) {
        if pendingReturnAfterExitFS {
            pendingReturnAfterExitFS = false
            window?.orderOut(nil)
            onReturnToWelcome?()
        }
    }

    public func windowDidEndLiveResize(_ notification: Notification) {
        if SakerPreferences.shared.subAutoFit, let eng = engine, !eng.state.isAudioOnly {
            let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
            _ = eng.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
        }
    }

    public func windowWillClose(_ notification: Notification) {
        saveProgress()
        rustPollTimer?.invalidate()
        rustPollTimer = nil
        rustAudio.stop()
        usingRustAudio = false
        engine?.stop()
        mediaRemote.setPreventDisplaySleep(false)
        mediaRemote.clearNowPlaying()
        inspectorPanel.isHidden = true
        onReturnToWelcome?()
    }

    // MARK: - MPVEngineDelegate

    public func mpvEngineDidLoadFile(_ engine: MPVEngine, state: PlaybackState) {
        audioStageView.isHidden = !state.isAudioOnly
        if state.isAudioOnly {
            audioTitleLabel.stringValue = state.title
            audioSubtitleLabel.stringValue = state.audioCodec.uppercased()
            loadAlbumArtwork(for: state.filePath)
        } else {
            fitWindowToVideoAspect(width: state.videoWidth, height: state.videoHeight)
            if SakerPreferences.shared.subAutoFit {
                let b = window?.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
                _ = engine.applyAutoSubtitleFit(winW: Double(b.width), winH: Double(b.height))
            }
        }
        videoView.videoLayer.setNeedsDisplay()
        refreshBadges(state.formatBadges)
        if showStats { refreshStatsText(state) }
        floatingOSC.update(state: state)
        inspectorPanel.update(state: state, playlist: playlistPaths)
        mediaRemote.setPreventDisplaySleep(!state.isAudioOnly && !state.isPaused)
        mediaRemote.updateNowPlaying(title: state.title, position: state.position, duration: state.duration, isPlaying: !state.isPaused)
        wakeHUD()
    }

    public func mpvEngineDidUpdateState(_ engine: MPVEngine, state: PlaybackState) {
        floatingOSC.update(state: state)
        if showStats { refreshStatsText(state) }
        if !inspectorPanel.isHidden {
            inspectorPanel.update(state: state, playlist: playlistPaths)
        }
        mediaRemote.setPreventDisplaySleep(!state.isAudioOnly && !state.isPaused)
        mediaRemote.updateNowPlaying(title: state.title, position: state.position, duration: state.duration, isPlaying: !state.isPaused)
    }

    public func mpvEngineDidEndFile(_ engine: MPVEngine, eofReached: Bool) {
        if eofReached {
            playPlaylistDelta(1)
        }
    }

    public func mpvEngineDidFail(_ engine: MPVEngine, message: String) {
        showOSD(message)
    }
}

private extension NSLayoutConstraint {
    func withPriority(_ p: NSLayoutConstraint.Priority) -> NSLayoutConstraint {
        self.priority = p
        return self
    }
}
