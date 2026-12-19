import AppKit
import QuartzCore

public enum RepeatMode: Int {
    case off = 0
    case all = 1
    case one = 2
}

/// Pure CoreGraphics `34×34` Falcon-Prism optical icon button (zero AppKit `.inline` bezel artifacts,
/// zero `CALayer` flip mismatch): draws hover backdrop, centered `SakerIcon` vector glyph,
/// `#F87171` soft-coral mute alert, and pixel-centered `4×4` `#FFB547` active dot `2.5pt` from bottom.
private final class OpticalIconButton: NSButton {
    var falconIcon: SakerIcon {
        didSet { if falconIcon != oldValue { needsDisplay = true } }
    }
    var iconSize: CGFloat = 17.0 {
        didSet { if abs(iconSize - oldValue) > 0.01 { needsDisplay = true } }
    }
    var activeIndicator: Bool = false {
        didSet { if activeIndicator != oldValue { needsDisplay = true } }
    }
    var mutedAlert: Bool = false {
        didSet { if mutedAlert != oldValue { needsDisplay = true } }
    }
    private var isHovered = false
    private var isPressed = false
    private var tracking: NSTrackingArea?

    init(icon: SakerIcon, size: CGFloat = 17.0, tooltip: String?, target: AnyObject?, action: Selector?) {
        self.falconIcon = icon
        self.iconSize = size
        super.init(frame: .zero)
        isBordered = false
        title = ""
        toolTip = tooltip
        self.target = target
        self.action = action
        translatesAutoresizingMaskIntoConstraints = false
    }

    required init?(coder: NSCoder) { return nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        isPressed = false
        needsDisplay = true
    }

    override func mouseDown(with event: NSEvent) {
        isPressed = true
        needsDisplay = true
        super.mouseDown(with: event)
        isPressed = false
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let rect = bounds
        if mutedAlert {
            let bgAlpha: CGFloat = isHovered ? 0.22 : 0.12
            SakerTheme.coralMuted.withAlphaComponent(bgAlpha).setFill()
            let path = NSBezierPath(roundedRect: rect.insetBy(dx: 0.5, dy: 0.5), xRadius: 8, yRadius: 8)
            path.fill()
            SakerTheme.coralMuted.withAlphaComponent(0.45).setStroke()
            path.lineWidth = 1.0
            path.stroke()
        } else if isHovered || isPressed {
            NSColor(white: 1.0, alpha: isPressed ? 0.16 : 0.10).setFill()
            NSBezierPath(roundedRect: rect, xRadius: 8, yRadius: 8).fill()
        }

        let glyphColor: NSColor
        if mutedAlert {
            glyphColor = SakerTheme.coralMuted
        } else if activeIndicator {
            glyphColor = SakerTheme.amber
        } else {
            glyphColor = NSColor(white: 1.0, alpha: 0.90)
        }

        // Shift glyph 1pt upward when active dot is shown so glyph + bottom dot balance visually inside 34×34
        let verticalShift: CGFloat = activeIndicator ? (isFlipped ? -1.5 : 1.5) : 0.0
        let iconRect = NSRect(
            x: (rect.width - iconSize) * 0.5,
            y: (rect.height - iconSize) * 0.5 + verticalShift,
            width: iconSize,
            height: iconSize
        )
        SakerIcons.draw(falconIcon, in: iconRect, color: glyphColor, isFlipped: isFlipped)

        if activeIndicator {
            let dotSize: CGFloat = 4.0
            let dotY: CGFloat = isFlipped ? (rect.height - dotSize - 2.5) : 2.5
            let dotRect = NSRect(x: (rect.width - dotSize) * 0.5, y: dotY, width: dotSize, height: dotSize)
            SakerTheme.amber.setFill()
            NSBezierPath(ovalIn: dotRect).fill()
        }
    }
}

/// Signature Windows x64 `42×42` Amber-Halo Circular Hero Play/Pause button inside a `48×48` wrapper
/// (`render_hero_play_button` in `origin/main:src/ui/mod.rs`).
/// Drawn 100% with CoreGraphics `NSBezierPath(ovalIn:)` + Falcon-Prism vector paths — ZERO AppKit
/// `.inline` bezel distortion, ZERO top/bottom clipping, exact `+1.5pt` optical play centering!
private final class HeroPlayButton: NSButton {
    private var isPausedState = true
    private var isHovered = false
    private var isPressed = false
    private var tracking: NSTrackingArea?

    init(target: AnyObject?, action: Selector?) {
        super.init(frame: .zero)
        isBordered = false
        title = ""
        self.target = target
        self.action = action
        toolTip = L10n.tr("播放 / 暂停 (空格)", "Play / Pause (Space)")
        translatesAutoresizingMaskIntoConstraints = false
    }

    required init?(coder: NSCoder) { return nil }

    func setPaused(_ paused: Bool) {
        guard isPausedState != paused else { return }
        isPausedState = paused
        needsDisplay = true
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        isPressed = false
        needsDisplay = true
    }

    override func mouseDown(with event: NSEvent) {
        isPressed = true
        needsDisplay = true
        super.mouseDown(with: event)
        isPressed = false
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let diameter: CGFloat = isPressed ? 40.0 : 42.0
        let circleRect = NSRect(
            x: (bounds.width - diameter) * 0.5,
            y: (bounds.height - diameter) * 0.5,
            width: diameter,
            height: diameter
        )

        // Subtle outer optical shutter ring on press (matching Windows x64 hero_play_shutter_ring!)
        if isPressed {
            let ringD: CGFloat = 46.0
            let ringRect = NSRect(
                x: (bounds.width - ringD) * 0.5,
                y: (bounds.height - ringD) * 0.5,
                width: ringD,
                height: ringD
            )
            SakerTheme.amber.withAlphaComponent(0.45).setStroke()
            let ringPath = NSBezierPath(ovalIn: ringRect)
            ringPath.lineWidth = 1.0
            ringPath.stroke()
        }

        let fillAlpha: CGFloat = isPressed ? 0.34 : (isHovered ? 0.28 : 0.16)
        let borderAlpha: CGFloat = (isHovered || isPressed) ? 1.0 : 0.60
        let circlePath = NSBezierPath(ovalIn: circleRect)
        SakerTheme.amber.withAlphaComponent(fillAlpha).setFill()
        circlePath.fill()
        SakerTheme.amber.withAlphaComponent(borderAlpha).setStroke()
        circlePath.lineWidth = 1.0
        circlePath.stroke()

        // Exact Falcon-Prism Play (+1.5pt optical right shift) or 28°-beveled CNC Pause blades
        let glyphSize: CGFloat = 19.0
        let opticalX: CGFloat = isPausedState ? 1.5 : 0.0
        let glyphRect = NSRect(
            x: (bounds.width - glyphSize) * 0.5 + opticalX,
            y: (bounds.height - glyphSize) * 0.5,
            width: glyphSize,
            height: glyphSize
        )
        SakerIcons.draw(isPausedState ? .play : .pause, in: glyphRect, color: SakerTheme.textPrimary, isFlipped: isFlipped)
    }
}

/// Pure CoreGraphics Windows x64 Speed/Seek transport button (`render_speed_transport_button`):
/// renders Twin Swept Falcon Wings (`«` / `»`) at `1.0×`, transforms into an amber-bordered speed pill
/// (`0.8×` / `1.5×` / `2.0×`) when speed != `1.0×`, and resets to `1.0×` on right-click.
private final class SpeedTransportButton: NSButton {
    var onRightClickReset: (() -> Void)?
    private let isForward: Bool
    private var activeSpeedText: String?
    private var isHovered = false
    private var tracking: NSTrackingArea?

    init(isForward: Bool, tooltip: String, target: AnyObject?, action: Selector?) {
        self.isForward = isForward
        super.init(frame: .zero)
        isBordered = false
        title = ""
        toolTip = tooltip
        self.target = target
        self.action = action
        translatesAutoresizingMaskIntoConstraints = false
    }

    required init?(coder: NSCoder) { return nil }

    func updateSpeed(_ speed: Double) {
        let showBadge = (isForward && speed > 1.03) || (!isForward && speed < 0.97)
        let nextText: String?
        if showBadge {
            if abs(speed - speed.rounded()) < 0.01 {
                nextText = String(format: "%.0f×", speed)
            } else if abs(speed * 10 - (speed * 10).rounded()) < 0.05 {
                nextText = String(format: "%.1f×", speed)
            } else {
                nextText = String(format: "%.2f×", speed)
            }
        } else {
            nextText = nil
        }
        if activeSpeedText != nextText {
            activeSpeedText = nextText
            needsDisplay = true
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        onRightClickReset?()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        if let label = activeSpeedText {
            let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 8, yRadius: 8)
            SakerTheme.amber.withAlphaComponent(isHovered ? 0.24 : 0.15).setFill()
            path.fill()
            SakerTheme.amber.withAlphaComponent(0.55).setStroke()
            path.lineWidth = 1.0
            path.stroke()

            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedDigitSystemFont(ofSize: 11.0, weight: .bold),
                .foregroundColor: SakerTheme.amber
            ]
            let ns = label as NSString
            let sz = ns.size(withAttributes: attrs)
            ns.draw(
                at: NSPoint(x: (bounds.width - sz.width) * 0.5, y: (bounds.height - sz.height) * 0.5),
                withAttributes: attrs
            )
            return
        }

        if isHovered {
            NSColor(white: 1.0, alpha: 0.10).setFill()
            NSBezierPath(roundedRect: bounds, xRadius: 8, yRadius: 8).fill()
        }
        let iconSize: CGFloat = 16.5
        let iconRect = NSRect(
            x: (bounds.width - iconSize) * 0.5,
            y: (bounds.height - iconSize) * 0.5,
            width: iconSize,
            height: iconSize
        )
        SakerIcons.draw(isForward ? .forward : .rewind, in: iconRect, color: NSColor(white: 1.0, alpha: 0.90), isFlipped: isFlipped)
    }
}

/// 100% Pure Transparent 2-Row Edge-to-Edge Bottom Control Bar — 1:1 visual & icon parity with Windows x64:
/// - **Row 1 (Top)**: Edge-to-edge Cinema Amber `#FFB547` seekbar (`4→6pt`, `12pt` thumb) with tabular timestamps, chapter notches & emerald A–B loop span.
/// - **Row 2 (Bottom)**:
///   - **Video Mode** (`src/ui/cinema.rs`): Left `[42×42 Hero Play · « · » · Mute + 92pt White Vol]` | Right `[CC · A/V · List · Stats · PiP · Fullscreen]`
///   - **Music Mode** (`src/ui/music.rs`): Left `[DSP · Stats]` | Center `[Shuffle · Prev · « · 42×42 Hero Play · » · Next · Repeat]` | Right `[Queue · Mute + 92pt White Vol · Fullscreen]`
public final class FloatingOSCView: NSView {
    public override var mouseDownCanMoveWindow: Bool { false }
    public override func hitTest(_ point: NSPoint) -> NSView? {
        alphaValue < 0.05 || isHidden ? nil : super.hitTest(point)
    }

    public var onTogglePause: (() -> Void)?
    public var onSeekRelative: ((Double) -> Void)?
    public var onTapRewind: (() -> Void)?
    public var onTapForward: (() -> Void)?
    public var onResetSpeed: (() -> Void)?
    public var onPrevTrack: (() -> Void)?
    public var onNextTrack: (() -> Void)?
    public var onToggleShuffle: (() -> Void)?
    public var onCycleRepeat: (() -> Void)?
    public var onScrubTo: ((Double, Bool) -> Void)?
    public var onVolumeChanged: ((Double) -> Void)?
    public var onToggleMute: (() -> Void)?
    public var onToggleInspectorTab: ((Int) -> Void)?
    public var onToggleStats: (() -> Void)?
    public var onTogglePiP: (() -> Void)?
    public var onToggleFullscreen: (() -> Void)?
    public var onSeekbarHover: ((Double?, String, CGFloat?) -> Void)?

    private var activeRangeStart: Double = 0.0
    private var activeChapters: [ChapterItem] = []
    private var isMusicMode: Bool = false
    private var isPiPMode: Bool = false

    private let vignetteLayer = CAGradientLayer()

    // Row 1: Edge-to-Edge Seekbar
    private let elapsedLabel = NSTextField(labelWithString: "00:00")
    private let remainingLabel = NSTextField(labelWithString: "-00:00")
    private let progressSlider = SakerScrubBar()
    private var seekLeadingConstraint: NSLayoutConstraint?
    private var seekTrailingConstraint: NSLayoutConstraint?

    // Row 2A: Video Deck
    private let videoRow = NSView()
    private var vidPlayBtn: HeroPlayButton!
    private var vidRewBtn: SpeedTransportButton!
    private var vidFwdBtn: SpeedTransportButton!
    private var vidMuteBtn: OpticalIconButton!
    private let vidVolSlider = SakerScrubBar()
    private var vidSubBtn: OpticalIconButton!
    private var vidAvBtn: OpticalIconButton!
    private var vidListBtn: OpticalIconButton!
    private var vidPipBtn: OpticalIconButton!
    private var vidFsBtn: OpticalIconButton!

    // Row 2B: Music 3-Zone Symmetric Deck
    private let musicRow = NSView()
    private var musDspBtn: OpticalIconButton!
    private var musShuffleBtn: OpticalIconButton!
    private var musPrevBtn: OpticalIconButton!
    private var musRewBtn: SpeedTransportButton!
    private var musPlayBtn: HeroPlayButton!
    private var musFwdBtn: SpeedTransportButton!
    private var musNextBtn: OpticalIconButton!
    private var musRepeatBtn: OpticalIconButton!
    private var musQueueBtn: OpticalIconButton!
    private var musMuteBtn: OpticalIconButton!
    private let musVolSlider = SakerScrubBar()
    private var musFsBtn: OpticalIconButton!

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        configure()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        configure()
    }

    private func configure() {
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false

        // Subtle darkroom bottom vignette in Video Mode (`#080A0F` 0% → 68%, zero hard top edge!)
        vignetteLayer.colors = [
            SakerTheme.canvasVoid.withAlphaComponent(0.0).cgColor,
            SakerTheme.canvasVoid.withAlphaComponent(0.45).cgColor,
            SakerTheme.canvasVoid.withAlphaComponent(0.72).cgColor
        ]
        vignetteLayer.locations = [0.0, 0.55, 1.0]
        vignetteLayer.startPoint = CGPoint(x: 0.5, y: 1.0)
        vignetteLayer.endPoint = CGPoint(x: 0.5, y: 0.0)
        layer?.addSublayer(vignetteLayer)

        // --- Row 1: Full-Width Edge-to-Edge Seekbar ---
        elapsedLabel.font = .monospacedDigitSystemFont(ofSize: 12.0, weight: .medium)
        elapsedLabel.textColor = SakerTheme.textPrimary.withAlphaComponent(0.90)
        elapsedLabel.alignment = .right
        elapsedLabel.translatesAutoresizingMaskIntoConstraints = false

        remainingLabel.font = .monospacedDigitSystemFont(ofSize: 12.0, weight: .medium)
        remainingLabel.textColor = SakerTheme.textMuted
        remainingLabel.alignment = .left
        remainingLabel.translatesAutoresizingMaskIntoConstraints = false

        progressSlider.minValue = 0
        progressSlider.maxValue = 1
        progressSlider.trackHeight = 4.0
        progressSlider.activeTrackHeight = 6.0
        progressSlider.trackInsetX = 6.0
        progressSlider.thumbDiameter = 12.0
        progressSlider.fillColor = SakerTheme.amber
        progressSlider.trackColor = NSColor(white: 1.0, alpha: 0.18)
        progressSlider.alwaysShowThumb = false
        progressSlider.translatesAutoresizingMaskIntoConstraints = false
        progressSlider.hoverFormatter = { [weak self] relVal in
            guard let self else { return "" }
            let timeStr = SakerMediaRules.formatTime(relVal)
            let absVal = self.activeRangeStart + relVal
            if let chap = self.activeChapters.last(where: { $0.startSeconds <= absVal + 0.1 }), !chap.title.isEmpty {
                let short = chap.title.count > 22 ? String(chap.title.prefix(22)) + "…" : chap.title
                return "\(timeStr) · \(short)"
            }
            return timeStr
        }
        progressSlider.onScrubChanged = { [weak self] val, isFinal in
            guard let self else { return }
            self.elapsedLabel.stringValue = SakerMediaRules.formatTime(val)
            let rem = max(0, self.progressSlider.maxValue - val)
            self.remainingLabel.stringValue = "-\(SakerMediaRules.formatTime(rem))"
            self.onScrubTo?(self.activeRangeStart + val, isFinal)
        }
        progressSlider.onHoverChanged = { [weak self] relVal, localX in
            guard let self else { return }
            if let relVal, let localX {
                let xInOSC = self.progressSlider.convert(NSPoint(x: localX, y: 0), to: self).x
                let label = self.progressSlider.hoverFormatter?(relVal) ?? SakerMediaRules.formatTime(relVal)
                self.onSeekbarHover?(self.activeRangeStart + relVal, label, xInOSC)
            } else {
                self.onSeekbarHover?(nil, "", nil)
            }
        }

        let seekRow = NSStackView(views: [elapsedLabel, progressSlider, remainingLabel])
        seekRow.orientation = .horizontal
        seekRow.spacing = 10
        seekRow.alignment = .centerY
        seekRow.detachesHiddenViews = true
        seekRow.translatesAutoresizingMaskIntoConstraints = false
        addSubview(seekRow)

        buildVideoRow()
        addSubview(videoRow)

        buildMusicRow()
        musicRow.isHidden = true
        addSubview(musicRow)

        let sLead = seekRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24)
        let sTrail = seekRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24)
        seekLeadingConstraint = sLead
        seekTrailingConstraint = sTrail

        NSLayoutConstraint.activate([
            elapsedLabel.widthAnchor.constraint(equalToConstant: 54),
            remainingLabel.widthAnchor.constraint(equalToConstant: 56),

            seekRow.topAnchor.constraint(equalTo: topAnchor, constant: 20),
            sLead,
            sTrail,
            seekRow.heightAnchor.constraint(equalToConstant: 22),

            videoRow.topAnchor.constraint(equalTo: seekRow.bottomAnchor, constant: 6),
            videoRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24),
            videoRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24),
            videoRow.heightAnchor.constraint(equalToConstant: 48),
            videoRow.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -12),

            musicRow.topAnchor.constraint(equalTo: seekRow.bottomAnchor, constant: 6),
            musicRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24),
            musicRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24),
            musicRow.heightAnchor.constraint(equalToConstant: 48),
            musicRow.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -12)
        ])
    }

    private func configureVolumeBar(_ bar: SakerScrubBar) {
        bar.minValue = 0
        bar.maxValue = 150
        bar.doubleVal = SakerPreferences.shared.volume
        bar.trackHeight = 3.5
        bar.activeTrackHeight = 5.5
        bar.trackInsetX = 5.0 // 102pt total - 2*5pt inset = exact 92pt painted track (Windows x64 VOL_TRACK_W)!
        bar.thumbDiameter = 10.0
        bar.fillColor = SakerTheme.textPrimary // #F8FAFC pure white
        bar.trackColor = NSColor(white: 1.0, alpha: 0.22)
        bar.alwaysShowThumb = false
        bar.translatesAutoresizingMaskIntoConstraints = false
        bar.onScrubChanged = { [weak self] val, _ in
            self?.onVolumeChanged?(val)
        }
    }

    private func pinSquare(_ v: NSView, _ size: CGFloat) {
        v.widthAnchor.constraint(equalToConstant: size).isActive = true
        v.heightAnchor.constraint(equalToConstant: size).isActive = true
    }

    private func buildVideoRow() {
        videoRow.translatesAutoresizingMaskIntoConstraints = false

        vidPlayBtn = HeroPlayButton(target: self, action: #selector(handlePlayPause))
        vidRewBtn = SpeedTransportButton(
            isForward: false,
            tooltip: L10n.tr("快退 10 秒 / 连按减速 / 右键恢复 1.0×", "Back 10s / Rapid tap slower / Right-click 1.0×"),
            target: self,
            action: #selector(handleRewind)
        )
        vidRewBtn.onRightClickReset = { [weak self] in self?.onResetSpeed?() }
        vidFwdBtn = SpeedTransportButton(
            isForward: true,
            tooltip: L10n.tr("快进 10 秒 / 连按倍速 / 右键恢复 1.0×", "Forward 10s / Rapid tap faster / Right-click 1.0×"),
            target: self,
            action: #selector(handleForward)
        )
        vidFwdBtn.onRightClickReset = { [weak self] in self?.onResetSpeed?() }
        vidMuteBtn = OpticalIconButton(icon: .volHigh, size: 17.0, tooltip: L10n.tr("静音 (M)", "Mute (M)"), target: self, action: #selector(handleMute))
        configureVolumeBar(vidVolSlider)

        vidSubBtn = OpticalIconButton(icon: .subtitles, size: 17.0, tooltip: L10n.tr("字幕设置 (⇧⌘S)", "Subtitles (⇧⌘S)"), target: self, action: #selector(handleSubTab))
        vidAvBtn = OpticalIconButton(icon: .audioLines, size: 16.5, tooltip: L10n.tr("音视频与均衡器 (⇧⌘V)", "Audio, Video & PEQ (⇧⌘V)"), target: self, action: #selector(handleAVTab))
        vidListBtn = OpticalIconButton(icon: .chapters, size: 17.0, tooltip: L10n.tr("播放列表与章节 (⇧⌘L)", "Playlist & Chapters (⇧⌘L)"), target: self, action: #selector(handlePlaylistTab))
        vidPipBtn = OpticalIconButton(icon: .pipEnter, size: 17.0, tooltip: L10n.tr("悬浮小窗 (P)", "Floating Mini-Player (P)"), target: self, action: #selector(handlePiP))
        vidFsBtn = OpticalIconButton(icon: .fsEnter, size: 16.5, tooltip: L10n.tr("全屏 (F)", "Fullscreen (F)"), target: self, action: #selector(handleFS))

        pinSquare(vidPlayBtn, 48) // 48pt wrapper for crisp 42pt circle + 46pt shutter ring!
        pinSquare(vidRewBtn, 34)
        pinSquare(vidFwdBtn, 34)
        pinSquare(vidMuteBtn, 32)
        pinSquare(vidSubBtn, 34)
        pinSquare(vidAvBtn, 34)
        pinSquare(vidListBtn, 34)
        pinSquare(vidPipBtn, 34)
        pinSquare(vidFsBtn, 34)

        let leftStack = NSStackView(views: [vidPlayBtn, vidRewBtn, vidFwdBtn, vidMuteBtn, vidVolSlider])
        leftStack.orientation = .horizontal
        leftStack.spacing = 6
        leftStack.alignment = .centerY
        leftStack.detachesHiddenViews = true
        leftStack.setCustomSpacing(10, after: vidFwdBtn)
        leftStack.translatesAutoresizingMaskIntoConstraints = false

        let rightStack = NSStackView(views: [vidSubBtn, vidAvBtn, vidListBtn, vidPipBtn, vidFsBtn])
        rightStack.orientation = .horizontal
        rightStack.spacing = 4
        rightStack.alignment = .centerY
        rightStack.detachesHiddenViews = true
        rightStack.translatesAutoresizingMaskIntoConstraints = false

        videoRow.addSubview(leftStack)
        videoRow.addSubview(rightStack)

        let vidVolW = vidVolSlider.widthAnchor.constraint(equalToConstant: 102)
        vidVolW.priority = .defaultLow
        let vidGap = leftStack.trailingAnchor.constraint(lessThanOrEqualTo: rightStack.leadingAnchor, constant: -10)
        vidGap.priority = .defaultLow

        NSLayoutConstraint.activate([
            vidVolSlider.widthAnchor.constraint(lessThanOrEqualToConstant: 102),
            vidVolW,
            leftStack.leadingAnchor.constraint(equalTo: videoRow.leadingAnchor),
            leftStack.centerYAnchor.constraint(equalTo: videoRow.centerYAnchor),
            rightStack.trailingAnchor.constraint(equalTo: videoRow.trailingAnchor),
            rightStack.centerYAnchor.constraint(equalTo: videoRow.centerYAnchor),
            vidGap
        ])
    }

    private func buildMusicRow() {
        musicRow.translatesAutoresizingMaskIntoConstraints = false

        musDspBtn = OpticalIconButton(icon: .audioLines, size: 16.5, tooltip: L10n.tr("发烧 DSP 与 10 段均衡器 (⇧⌘V)", "Audiophile DSP & 10-Band PEQ (⇧⌘V)"), target: self, action: #selector(handleAVTab))

        musShuffleBtn = OpticalIconButton(icon: .shuffle, size: 15.5, tooltip: L10n.tr("随机播放", "Shuffle"), target: self, action: #selector(handleShuffle))
        musPrevBtn = OpticalIconButton(icon: .prev, size: 16.0, tooltip: L10n.tr("上一曲 (⌘←)", "Previous Track (⌘←)"), target: self, action: #selector(handlePrevTrack))
        musRewBtn = SpeedTransportButton(
            isForward: false,
            tooltip: L10n.tr("快退 10 秒 / 连按减速 / 右键恢复 1.0×", "Back 10s / Rapid tap slower / Right-click 1.0×"),
            target: self,
            action: #selector(handleRewind)
        )
        musRewBtn.onRightClickReset = { [weak self] in self?.onResetSpeed?() }
        musPlayBtn = HeroPlayButton(target: self, action: #selector(handlePlayPause))
        musFwdBtn = SpeedTransportButton(
            isForward: true,
            tooltip: L10n.tr("快进 10 秒 / 连按倍速 / 右键恢复 1.0×", "Forward 10s / Rapid tap faster / Right-click 1.0×"),
            target: self,
            action: #selector(handleForward)
        )
        musFwdBtn.onRightClickReset = { [weak self] in self?.onResetSpeed?() }
        musNextBtn = OpticalIconButton(icon: .next, size: 16.0, tooltip: L10n.tr("下一曲 (⌘→)", "Next Track (⌘→)"), target: self, action: #selector(handleNextTrack))
        musRepeatBtn = OpticalIconButton(icon: .repeatAll, size: 15.5, tooltip: L10n.tr("循环模式 (关 / 列表 / 单曲)", "Repeat (Off / All / One)"), target: self, action: #selector(handleRepeat))

        musQueueBtn = OpticalIconButton(icon: .chapters, size: 16.5, tooltip: L10n.tr("播放队列与 CUE 分轨 (⇧⌘L)", "Queue & CUE Tracks (⇧⌘L)"), target: self, action: #selector(handlePlaylistTab))
        musMuteBtn = OpticalIconButton(icon: .volHigh, size: 16.5, tooltip: L10n.tr("静音 (M)", "Mute (M)"), target: self, action: #selector(handleMute))
        configureVolumeBar(musVolSlider)
        musFsBtn = OpticalIconButton(icon: .fsEnter, size: 16.0, tooltip: L10n.tr("全屏 (F)", "Fullscreen (F)"), target: self, action: #selector(handleFS))

        for b in [musDspBtn!, musShuffleBtn!, musPrevBtn!, musRewBtn!, musFwdBtn!, musNextBtn!, musRepeatBtn!, musQueueBtn!, musFsBtn!] {
            pinSquare(b, 34)
        }
        pinSquare(musPlayBtn, 48) // 48pt wrapper for crisp 42pt circle + 46pt shutter ring!
        pinSquare(musMuteBtn, 32)

        let leftZone = NSStackView(views: [musDspBtn])
        leftZone.orientation = .horizontal
        leftZone.spacing = 6
        leftZone.alignment = .centerY
        leftZone.detachesHiddenViews = true
        leftZone.translatesAutoresizingMaskIntoConstraints = false

        let centerZone = NSStackView(views: [musShuffleBtn, musPrevBtn, musRewBtn, musPlayBtn, musFwdBtn, musNextBtn, musRepeatBtn])
        centerZone.orientation = .horizontal
        centerZone.spacing = 6
        centerZone.alignment = .centerY
        centerZone.detachesHiddenViews = true
        centerZone.translatesAutoresizingMaskIntoConstraints = false

        let rightZone = NSStackView(views: [musQueueBtn, musMuteBtn, musVolSlider, musFsBtn])
        rightZone.orientation = .horizontal
        rightZone.spacing = 6
        rightZone.alignment = .centerY
        rightZone.detachesHiddenViews = true
        rightZone.translatesAutoresizingMaskIntoConstraints = false

        musicRow.addSubview(leftZone)
        musicRow.addSubview(centerZone)
        musicRow.addSubview(rightZone)

        let centerX = centerZone.centerXAnchor.constraint(equalTo: musicRow.centerXAnchor)
        centerX.priority = .defaultLow
        let musVolW = musVolSlider.widthAnchor.constraint(equalToConstant: 102)
        musVolW.priority = .defaultLow
        let leftGap = centerZone.leadingAnchor.constraint(greaterThanOrEqualTo: leftZone.trailingAnchor, constant: 8)
        leftGap.priority = .defaultLow
        let rightGap = centerZone.trailingAnchor.constraint(lessThanOrEqualTo: rightZone.leadingAnchor, constant: -8)
        rightGap.priority = .defaultLow

        NSLayoutConstraint.activate([
            musVolSlider.widthAnchor.constraint(lessThanOrEqualToConstant: 102),
            musVolW,

            leftZone.leadingAnchor.constraint(equalTo: musicRow.leadingAnchor),
            leftZone.centerYAnchor.constraint(equalTo: musicRow.centerYAnchor),

            centerX,
            centerZone.centerYAnchor.constraint(equalTo: musicRow.centerYAnchor),
            leftGap,
            rightGap,

            rightZone.trailingAnchor.constraint(equalTo: musicRow.trailingAnchor),
            rightZone.centerYAnchor.constraint(equalTo: musicRow.centerYAnchor)
        ])
    }

    public override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        vignetteLayer.frame = bounds
        vignetteLayer.isHidden = isMusicMode
        CATransaction.commit()
        applyResponsiveVisibility()
    }

    private func applyResponsiveVisibility() {
        let w = bounds.width > 1 ? bounds.width : 1000
        let padX: CGFloat = isPiPMode ? 12 : 24
        seekLeadingConstraint?.constant = padX
        seekTrailingConstraint?.constant = -padX
        elapsedLabel.isHidden = isPiPMode
        remainingLabel.isHidden = isPiPMode

        vidRewBtn.isHidden = isPiPMode || w < 440
        vidFwdBtn.isHidden = isPiPMode || w < 440
        vidMuteBtn.isHidden = isPiPMode
        vidVolSlider.isHidden = isPiPMode || w < 520
        vidSubBtn.isHidden = isPiPMode
        vidAvBtn.isHidden = isPiPMode
        vidListBtn.isHidden = isPiPMode
        vidPipBtn.isHidden = isPiPMode || w < 480
        vidFsBtn.isHidden = isPiPMode

        musRewBtn.isHidden = w < 650
        musFwdBtn.isHidden = w < 650
        musVolSlider.isHidden = w < 550
        musFsBtn.isHidden = w < 480
    }

    public func clearSeekSettleGuard() {
        progressSlider.clearSettleGuard()
    }

    public func update(
        state: PlaybackState,
        segmentStart: Double = 0.0,
        segmentDuration: Double? = nil,
        statsActive: Bool = false,
        inspectorTabOpen: Int? = nil,
        dspActive: Bool = false,
        shuffleEnabled: Bool = false,
        repeatMode: RepeatMode = .off,
        isFullscreen: Bool = false,
        isPiP: Bool = false,
        abLoop: (a: Double, b: Double?)? = nil
    ) {
        isMusicMode = state.isAudioOnly
        isPiPMode = isPiP && !isMusicMode
        videoRow.isHidden = isMusicMode
        musicRow.isHidden = !isMusicMode
        vignetteLayer.isHidden = isMusicMode
        applyResponsiveVisibility()

        vidPlayBtn.setPaused(state.isPaused)
        musPlayBtn.setPaused(state.isPaused)

        vidRewBtn.updateSpeed(state.speed)
        vidFwdBtn.updateSpeed(state.speed)
        musRewBtn.updateSpeed(state.speed)
        musFwdBtn.updateSpeed(state.speed)

        let volIcon: SakerIcon
        if state.isMuted || state.volume <= 0.5 {
            volIcon = .volMute
        } else if state.volume < 50.0 {
            volIcon = .volLow
        } else {
            volIcon = .volHigh
        }
        vidMuteBtn.falconIcon = volIcon
        vidMuteBtn.mutedAlert = state.isMuted
        musMuteBtn.falconIcon = volIcon
        musMuteBtn.mutedAlert = state.isMuted
        let shownVol = state.isMuted ? 0 : state.volume
        vidVolSlider.updateLiveValue(shownVol)
        musVolSlider.updateLiveValue(shownVol)

        let hasActiveSub = state.tracks.contains { $0.kind == "sub" && $0.selected }
        vidSubBtn.falconIcon = hasActiveSub ? .subtitlesOn : .subtitles
        vidSubBtn.activeIndicator = hasActiveSub || inspectorTabOpen == 0
        vidAvBtn.activeIndicator = inspectorTabOpen == 1 || dspActive
        vidListBtn.activeIndicator = inspectorTabOpen == 2
        vidFsBtn.falconIcon = isFullscreen ? .fsExit : .fsEnter
        vidFsBtn.activeIndicator = isFullscreen

        musDspBtn.activeIndicator = dspActive || inspectorTabOpen == 1
        musShuffleBtn.activeIndicator = shuffleEnabled
        musRepeatBtn.falconIcon = (repeatMode == .one) ? .repeatOne : .repeatAll
        musRepeatBtn.activeIndicator = repeatMode != .off
        musQueueBtn.activeIndicator = inspectorTabOpen == 2
        musFsBtn.falconIcon = isFullscreen ? .fsExit : .fsEnter
        musFsBtn.activeIndicator = isFullscreen

        activeRangeStart = max(0.0, segmentStart)
        activeChapters = state.chapters
        let effDuration = max(segmentDuration ?? max(0.0, state.duration - activeRangeStart), 0.0)
        let relPos = min(max(state.position - activeRangeStart, 0.0), max(effDuration, 0.0))

        progressSlider.maxValue = max(effDuration, 1.0)
        progressSlider.updateLiveValue(relPos)
        if effDuration > 1.0 && segmentStart == 0.0 && !state.chapters.isEmpty {
            progressSlider.markerFractions = state.chapters.map { CGFloat($0.startSeconds / effDuration) }
        } else {
            progressSlider.markerFractions = []
        }
        if let ab = abLoop, effDuration > 1.0 {
            let aFrac = CGFloat(min(max((ab.a - activeRangeStart) / effDuration, 0.0), 1.0))
            let bFrac = ab.b.map { CGFloat(min(max(($0 - activeRangeStart) / effDuration, 0.0), 1.0)) }
            progressSlider.abLoopFractions = (aFrac, bFrac)
        } else {
            progressSlider.abLoopFractions = nil
        }

        let shownRel = progressSlider.doubleVal
        let elapsedStr = SakerMediaRules.formatTime(shownRel)
        if elapsedLabel.stringValue != elapsedStr {
            elapsedLabel.stringValue = elapsedStr
        }
        let rem = max(0, effDuration - shownRel)
        let remStr = "-\(SakerMediaRules.formatTime(rem))"
        if remainingLabel.stringValue != remStr {
            remainingLabel.stringValue = remStr
        }
    }

    @objc private func handlePlayPause() { onTogglePause?() }
    @objc private func handlePrevTrack() { onPrevTrack?() }
    @objc private func handleNextTrack() { onNextTrack?() }
    @objc private func handleRewind() {
        if let tap = onTapRewind { tap() } else { onSeekRelative?(-10) }
    }
    @objc private func handleForward() {
        if let tap = onTapForward { tap() } else { onSeekRelative?(10) }
    }
    @objc private func handleShuffle() { onToggleShuffle?() }
    @objc private func handleRepeat() { onCycleRepeat?() }
    @objc private func handleMute() { onToggleMute?() }
    @objc private func handleSubTab() { onToggleInspectorTab?(0) }
    @objc private func handleAVTab() { onToggleInspectorTab?(1) }
    @objc private func handlePlaylistTab() { onToggleInspectorTab?(2) }
    @objc private func handleStats() { onToggleStats?() }
    @objc private func handlePiP() { onTogglePiP?() }
    @objc private func handleFS() { onToggleFullscreen?() }
}
