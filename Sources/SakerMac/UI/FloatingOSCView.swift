import AppKit

/// IINA-inspired Floating Frosted-Glass On-Screen Controller (`NSVisualEffectView .hudWindow`).
public final class FloatingOSCView: NSVisualEffectView {
    public override var mouseDownCanMoveWindow: Bool { false }
    public var onTogglePause: (() -> Void)?
    public var onSeekRelative: ((Double) -> Void)?
    public var onScrubTo: ((Double, Bool) -> Void)?
    public var onVolumeChanged: ((Double) -> Void)?
    public var onToggleMute: (() -> Void)?
    public var onToggleInspectorTab: ((Int) -> Void)?
    public var onTogglePiP: (() -> Void)?
    public var onToggleFullscreen: (() -> Void)?

    private var playPauseBtn: NSButton = NSButton()
    private var muteBtn: NSButton = NSButton()
    private var volumeSlider = SakerScrubBar()
    private var progressSlider = SakerScrubBar()
    private let elapsedLabel = NSTextField(labelWithString: "00:00")
    private let remainingLabel = NSTextField(labelWithString: "-00:00")

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        configure()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        configure()
    }

    private func configure() {
        material = .hudWindow
        blendingMode = .withinWindow
        state = .active
        appearance = NSAppearance(named: .darkAqua)
        wantsLayer = true
        layer?.cornerRadius = 14
        layer?.borderWidth = 1
        layer?.borderColor = SakerTheme.hairline.cgColor
        translatesAutoresizingMaskIntoConstraints = false

        // Row 1: Volume | Transport | Utility
        muteBtn = SakerTheme.symbolButton(symbol: "speaker.wave.2.fill", size: 14, tooltip: L10n.tr("静音 (M)", "Mute (M)"), target: self, action: #selector(handleMute))
        volumeSlider.minValue = 0
        volumeSlider.maxValue = 150
        volumeSlider.doubleVal = SakerPreferences.shared.volume
        volumeSlider.trackHeight = 3.5
        volumeSlider.translatesAutoresizingMaskIntoConstraints = false
        volumeSlider.onScrubChanged = { [weak self] val, _ in
            self?.onVolumeChanged?(val)
        }

        let back10Btn = SakerTheme.symbolButton(symbol: "gobackward.10", size: 16, tooltip: L10n.tr("快退 10 秒 (←)", "Back 10s (←)"), target: self, action: #selector(handleBack10))
        playPauseBtn = SakerTheme.symbolButton(symbol: "play.fill", size: 22, tint: SakerTheme.amber, tooltip: L10n.tr("播放 / 暂停 (空格)", "Play / Pause (Space)"), target: self, action: #selector(handlePlayPause))
        let fwd10Btn = SakerTheme.symbolButton(symbol: "goforward.10", size: 16, tooltip: L10n.tr("快进 10 秒 (→)", "Forward 10s (→)"), target: self, action: #selector(handleFwd10))

        let subBtn = SakerTheme.symbolButton(symbol: "captions.bubble", size: 15, tooltip: L10n.tr("字幕设置", "Subtitles"), target: self, action: #selector(handleSubTab))
        let avBtn = SakerTheme.symbolButton(symbol: "slider.horizontal.3", size: 15, tooltip: L10n.tr("音视频设置", "Audio & Video Settings"), target: self, action: #selector(handleAVTab))
        let listBtn = SakerTheme.symbolButton(symbol: "list.bullet", size: 15, tooltip: L10n.tr("播放列表与章节", "Playlist & Chapters"), target: self, action: #selector(handlePlaylistTab))
        let pipBtn = SakerTheme.symbolButton(symbol: "pip.enter", size: 15, tooltip: L10n.tr("画中画 (P)", "Picture in Picture (P)"), target: self, action: #selector(handlePiP))
        let fsBtn = SakerTheme.symbolButton(symbol: "arrow.up.left.and.arrow.down.right", size: 14, tooltip: L10n.tr("全屏 (F)", "Fullscreen (F)"), target: self, action: #selector(handleFS))

        let leftVol = NSStackView(views: [muteBtn, volumeSlider])
        leftVol.orientation = .horizontal
        leftVol.spacing = 6
        leftVol.alignment = .centerY

        let centerTransport = NSStackView(views: [back10Btn, playPauseBtn, fwd10Btn])
        centerTransport.orientation = .horizontal
        centerTransport.spacing = 18
        centerTransport.alignment = .centerY

        let rightTools = NSStackView(views: [subBtn, avBtn, listBtn, pipBtn, fsBtn])
        rightTools.orientation = .horizontal
        rightTools.spacing = 12
        rightTools.alignment = .centerY

        let topRow = NSView()
        topRow.translatesAutoresizingMaskIntoConstraints = false
        for v in [leftVol, centerTransport, rightTools] {
            v.translatesAutoresizingMaskIntoConstraints = false
            topRow.addSubview(v)
        }

        // Row 2: Scrub bar with tabular timestamps
        elapsedLabel.font = .monospacedDigitSystemFont(ofSize: 11.5, weight: .medium)
        elapsedLabel.textColor = SakerTheme.textSecondary
        elapsedLabel.alignment = .right
        elapsedLabel.translatesAutoresizingMaskIntoConstraints = false

        remainingLabel.font = .monospacedDigitSystemFont(ofSize: 11.5, weight: .medium)
        remainingLabel.textColor = SakerTheme.textSecondary
        remainingLabel.alignment = .left
        remainingLabel.translatesAutoresizingMaskIntoConstraints = false

        progressSlider.minValue = 0
        progressSlider.maxValue = 1
        progressSlider.trackHeight = 4.0
        progressSlider.translatesAutoresizingMaskIntoConstraints = false
        progressSlider.onScrubChanged = { [weak self] val, isFinal in
            self?.onScrubTo?(val, isFinal)
        }

        let bottomRow = NSStackView(views: [elapsedLabel, progressSlider, remainingLabel])
        bottomRow.orientation = .horizontal
        bottomRow.spacing = 10
        bottomRow.alignment = .centerY
        bottomRow.translatesAutoresizingMaskIntoConstraints = false

        addSubview(topRow)
        addSubview(bottomRow)

        NSLayoutConstraint.activate([
            volumeSlider.widthAnchor.constraint(equalToConstant: 78),
            elapsedLabel.widthAnchor.constraint(equalToConstant: 52),
            remainingLabel.widthAnchor.constraint(equalToConstant: 58),

            topRow.topAnchor.constraint(equalTo: topAnchor, constant: 10),
            topRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            topRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16),
            topRow.heightAnchor.constraint(equalToConstant: 28),

            leftVol.leadingAnchor.constraint(equalTo: topRow.leadingAnchor),
            leftVol.centerYAnchor.constraint(equalTo: topRow.centerYAnchor),

            centerTransport.centerXAnchor.constraint(equalTo: topRow.centerXAnchor),
            centerTransport.centerYAnchor.constraint(equalTo: topRow.centerYAnchor),

            rightTools.trailingAnchor.constraint(equalTo: topRow.trailingAnchor),
            rightTools.centerYAnchor.constraint(equalTo: topRow.centerYAnchor),

            bottomRow.topAnchor.constraint(equalTo: topRow.bottomAnchor, constant: 6),
            bottomRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            bottomRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16),
            bottomRow.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -10)
        ])
    }

    public func update(state: PlaybackState) {
        let playSym = state.isPaused ? "play.fill" : "pause.fill"
        playPauseBtn.image = NSImage(systemSymbolName: playSym, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 22, weight: .medium))

        let volSym = (state.isMuted || state.volume <= 0.5) ? "speaker.slash.fill" : "speaker.wave.2.fill"
        muteBtn.image = NSImage(systemSymbolName: volSym, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 14, weight: .medium))

        volumeSlider.doubleVal = state.isMuted ? 0 : state.volume
        progressSlider.maxValue = max(state.duration, 1.0)
        progressSlider.doubleVal = state.position
        elapsedLabel.stringValue = SakerMediaRules.formatTime(state.position)
        let rem = max(0, state.duration - state.position)
        remainingLabel.stringValue = "-\(SakerMediaRules.formatTime(rem))"
    }

    @objc private func handlePlayPause() { onTogglePause?() }
    @objc private func handleBack10() { onSeekRelative?(-10) }
    @objc private func handleFwd10() { onSeekRelative?(10) }
    @objc private func handleMute() { onToggleMute?() }
    @objc private func handleSubTab() { onToggleInspectorTab?(0) }
    @objc private func handleAVTab() { onToggleInspectorTab?(1) }
    @objc private func handlePlaylistTab() { onToggleInspectorTab?(2) }
    @objc private func handlePiP() { onTogglePiP?() }
    @objc private func handleFS() { onToggleFullscreen?() }
}
