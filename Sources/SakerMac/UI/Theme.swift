import AppKit

public enum SakerTheme {
    // 1:1 Frozen Darkroom Optical Color Tokens (synced with Windows x64 `docs/DESIGN_SYSTEM_V1.md`)
    public static let canvasVoid = NSColor(red: 0.031, green: 0.039, blue: 0.059, alpha: 1.0)         // #080A0F
    public static let obsidian = NSColor(red: 0.055, green: 0.071, blue: 0.106, alpha: 1.0)           // #0E121B
    public static let surfaceSlate = NSColor(red: 0.078, green: 0.094, blue: 0.133, alpha: 1.0)       // #141822
    public static let surfaceResume = NSColor(red: 0.102, green: 0.125, blue: 0.188, alpha: 1.0)      // #1A2030
    public static let surfaceResumeHover = NSColor(red: 0.122, green: 0.153, blue: 0.220, alpha: 1.0) // #1F2738
    public static let borderHairline = NSColor(red: 0.165, green: 0.188, blue: 0.251, alpha: 1.0)     // #2A3040
    public static let glassObsidian = NSColor(red: 0.055, green: 0.071, blue: 0.106, alpha: 0.90)     // #0E121BE6
    public static let glassBorder = NSColor(white: 1.0, alpha: 0.12)                                  // #FFFFFF1F
    public static let amber = NSColor(red: 1.0, green: 0.710, blue: 0.278, alpha: 1.0)                // #FFB547
    public static let amberInk = NSColor(red: 0.122, green: 0.075, blue: 0.0, alpha: 1.0)             // #1F1300
    public static let textPrimary = NSColor(red: 0.973, green: 0.980, blue: 0.988, alpha: 1.0)        // #F8FAFC
    public static let textSecondary = NSColor(red: 0.796, green: 0.835, blue: 0.882, alpha: 1.0)      // #CBD5E1
    public static let textMuted = NSColor(red: 0.545, green: 0.580, blue: 0.620, alpha: 1.0)          // #8B949E
    public static let coralMuted = NSColor(red: 0.973, green: 0.443, blue: 0.443, alpha: 1.0)         // #F87171
    public static let hairline = borderHairline
    public static let pillBg = NSColor(white: 1.0, alpha: 0.08)                                       // #FFFFFF14

    public static func symbolButton(
        symbol: String,
        size: CGFloat = 15,
        tint: NSColor = textPrimary,
        tooltip: String? = nil,
        target: AnyObject?,
        action: Selector?
    ) -> NSButton {
        let btn = NSButton()
        btn.isBordered = false
        btn.bezelStyle = .inline
        btn.title = ""
        if let img = NSImage(systemSymbolName: symbol, accessibilityDescription: tooltip) {
            let cfg = NSImage.SymbolConfiguration(pointSize: size, weight: .medium)
            btn.image = img.withSymbolConfiguration(cfg)
        }
        btn.contentTintColor = tint
        btn.toolTip = tooltip
        btn.target = target
        btn.action = action
        btn.translatesAutoresizingMaskIntoConstraints = false
        return btn
    }

    public static func falconButton(
        icon: SakerIcon,
        size: CGFloat = 15,
        tint: NSColor = textPrimary,
        tooltip: String? = nil,
        target: AnyObject?,
        action: Selector?
    ) -> NSButton {
        let btn = FalconSymbolButton(icon: icon, size: size, tint: tint, tooltip: tooltip, target: target, action: action)
        return btn
    }

    public static func pillButton(
        title: String,
        accent: Bool = false,
        target: AnyObject?,
        action: Selector?
    ) -> NSButton {
        let btn = PaddedPillButton(title: title, target: target, action: action)
        btn.isBordered = false
        btn.wantsLayer = true
        btn.layer?.cornerRadius = 8
        btn.layer?.backgroundColor = accent ? amber.cgColor : pillBg.cgColor
        if !accent {
            btn.layer?.borderWidth = 1
            btn.layer?.borderColor = glassBorder.cgColor
        }
        btn.font = .systemFont(ofSize: 12, weight: accent ? .semibold : .medium)
        btn.attributedTitle = NSAttributedString(
            string: title,
            attributes: [
                .foregroundColor: accent ? amberInk : textPrimary,
                .font: NSFont.systemFont(ofSize: 12, weight: accent ? .semibold : .medium)
            ]
        )
        btn.translatesAutoresizingMaskIntoConstraints = false
        return btn
    }
}

/// Pure CoreGraphics Falcon-Prism vector button (zero AppKit `.inline` bezel artifacts).
public final class FalconSymbolButton: NSButton {
    public var falconIcon: SakerIcon {
        didSet { needsDisplay = true }
    }
    public var iconSize: CGFloat {
        didSet { needsDisplay = true }
    }
    public var iconTint: NSColor {
        didSet { needsDisplay = true }
    }
    private var isHovered = false
    private var tracking: NSTrackingArea?

    public init(icon: SakerIcon, size: CGFloat, tint: NSColor, tooltip: String?, target: AnyObject?, action: Selector?) {
        self.falconIcon = icon
        self.iconSize = size
        self.iconTint = tint
        super.init(frame: .zero)
        isBordered = false
        title = ""
        toolTip = tooltip
        self.target = target
        self.action = action
        translatesAutoresizingMaskIntoConstraints = false
    }

    required init?(coder: NSCoder) { return nil }

    public override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
    }

    public override func mouseEntered(with event: NSEvent) {
        isHovered = true
        needsDisplay = true
    }

    public override func mouseExited(with event: NSEvent) {
        isHovered = false
        needsDisplay = true
    }

    public override func draw(_ dirtyRect: NSRect) {
        if isHovered {
            NSColor(white: 1.0, alpha: 0.10).setFill()
            NSBezierPath(roundedRect: bounds, xRadius: 7, yRadius: 7).fill()
        }
        let iconRect = NSRect(
            x: (bounds.width - iconSize) * 0.5,
            y: (bounds.height - iconSize) * 0.5,
            width: iconSize,
            height: iconSize
        )
        SakerIcons.draw(falconIcon, in: iconRect, color: iconTint, isFlipped: isFlipped)
    }
}

/// Deep Darkroom Optical background gradient (`#141822` → `#080A0F`) matching Windows x64 Welcome & Settings.
public final class DarkroomSurfaceView: NSView {
    private let gradLayer = CAGradientLayer()

    public init(topColor: NSColor = SakerTheme.surfaceSlate, bottomColor: NSColor = SakerTheme.canvasVoid) {
        super.init(frame: .zero)
        wantsLayer = true
        gradLayer.colors = [topColor.cgColor, bottomColor.cgColor]
        gradLayer.startPoint = CGPoint(x: 0.2, y: 1.0)
        gradLayer.endPoint = CGPoint(x: 0.8, y: 0.0)
        layer?.addSublayer(gradLayer)
    }

    required init?(coder: NSCoder) { return nil }

    public override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        gradLayer.frame = bounds
        CATransaction.commit()
    }
}

private final class PaddedPillButton: NSButton {
    override var intrinsicContentSize: NSSize {
        let base = super.intrinsicContentSize
        return NSSize(width: base.width + 26, height: max(base.height + 8, 28))
    }
}

/// Flipped AppKit container (`isFlipped = true`) so `NSScrollView` lists anchor cleanly at top-left.
public final class FlippedView: NSView {
    public override var isFlipped: Bool { true }
}

/// Sleek Cinema Amber / Pure White progress & volume bar with anti-snap-back settle guard,
/// chapter ticks, emerald A-B loop span markers, and hover time/chapter preview tooltip.
public final class SakerScrubBar: NSControl {
    public override var mouseDownCanMoveWindow: Bool { false }
    public var minValue: Double = 0.0
    public var maxValue: Double = 1.0
    public var doubleVal: Double = 0.0 {
        didSet {
            guard !isDragging else { return }
            let span = max(maxValue - minValue, 0.0001)
            let w = max(bounds.width - trackInsetX * 2, 100.0)
            let oldPx = ((oldValue - minValue) / span) * Double(w)
            let newPx = ((doubleVal - minValue) / span) * Double(w)
            if abs(newPx - oldPx) >= 0.45 {
                needsDisplay = true
            }
        }
    }
    public var trackHeight: CGFloat = 4.0
    public var activeTrackHeight: CGFloat = 6.0
    public var trackInsetX: CGFloat = 5.0
    public var thumbDiameter: CGFloat = 12.0
    public var fillColor: NSColor = SakerTheme.amber
    public var trackColor: NSColor = NSColor(white: 1.0, alpha: 0.20)
    public var alwaysShowThumb: Bool = false
    public var markerFractions: [CGFloat] = [] {
        didSet { if markerFractions != oldValue { needsDisplay = true } }
    }
    /// Optional A-B loop overlay rendered in `#34D399` emerald (matching Windows x64 `cinema.rs`).
    public var abLoopFractions: (a: CGFloat, b: CGFloat?)? {
        didSet {
            let same = oldValue?.a == abLoopFractions?.a && oldValue?.b == abLoopFractions?.b
            if !same { needsDisplay = true }
        }
    }
    public var hoverFormatter: ((Double) -> String)?
    public var onHoverChanged: ((Double?, CGFloat?) -> Void)? // (seconds, localX)
    public var onScrubChanged: ((Double, Bool) -> Void)? // (value, isFinal)

    private var isDragging = false
    private var settleTarget: Double?
    private var settleDeadline: CFAbsoluteTime = 0
    private var hoverX: CGFloat?
    private var hoverValue: Double?
    private var tracking: NSTrackingArea?

    /// Updates live playback value while respecting both active drags and the post-release
    /// anti-snap-back settle window (up to 2.5s for high-bitrate NAS seeks; releases immediately once landed).
    public func updateLiveValue(_ live: Double) {
        if isDragging { return }
        if let target = settleTarget {
            let now = CFAbsoluteTimeGetCurrent()
            let tol = max(2.5, (maxValue - minValue) * 0.015)
            if abs(live - target) <= tol || now >= settleDeadline {
                settleTarget = nil
            } else {
                return
            }
        }
        doubleVal = live
    }

    public func clearSettleGuard() {
        settleTarget = nil
        settleDeadline = 0
    }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = false
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        wantsLayer = true
        layer?.masksToBounds = false
    }

    public override var intrinsicContentSize: NSSize {
        NSSize(width: NSView.noIntrinsicMetric, height: 22)
    }

    public override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        tracking = area
    }

    private var fraction: CGFloat {
        let span = maxValue - minValue
        guard span > 0.0001 else { return 0 }
        return CGFloat(min(max((doubleVal - minValue) / span, 0.0), 1.0))
    }

    public override func draw(_ dirtyRect: NSRect) {
        let pad: CGFloat = trackInsetX
        let trackW = max(1, bounds.width - pad * 2)
        let cy: CGFloat = bounds.height * 0.5
        let isHoveredOrDragging = isDragging || hoverX != nil
        let th = isHoveredOrDragging ? activeTrackHeight : trackHeight
        let trackRect = NSRect(x: pad, y: cy - th / 2, width: trackW, height: th)

        trackColor.setFill()
        NSBezierPath(roundedRect: trackRect, xRadius: th / 2, yRadius: th / 2).fill()

        let fillW = trackW * fraction
        if fillW > 0.5 {
            let fillRect = NSRect(x: pad, y: cy - th / 2, width: fillW, height: th)
            fillColor.setFill()
            NSBezierPath(roundedRect: fillRect, xRadius: th / 2, yRadius: th / 2).fill()
        }

        // Chapter / CUE boundary notches (Windows x64 dark ticks)
        if !markerFractions.isEmpty {
            NSColor(white: 0.0, alpha: 0.72).setFill()
            for mf in markerFractions where mf > 0.008 && mf < 0.992 {
                let mx = pad + trackW * mf
                NSBezierPath(rect: NSRect(x: mx - 1.0, y: cy - th / 2, width: 2.0, height: th)).fill()
            }
        }

        // Emerald A-B loop span & pins (`#34D399`, Windows x64 parity)
        if let ab = abLoopFractions {
            let emerald = NSColor(red: 0.204, green: 0.827, blue: 0.600, alpha: 1.0)
            let ax = pad + trackW * min(max(ab.a, 0), 1)
            if let bFrac = ab.b {
                let bx = pad + trackW * min(max(bFrac, ab.a), 1)
                if bx > ax + 1 {
                    emerald.withAlphaComponent(0.35).setFill()
                    NSBezierPath(roundedRect: NSRect(x: ax, y: cy - th / 2 - 1, width: bx - ax, height: th + 2), xRadius: 2, yRadius: 2).fill()
                }
                emerald.setFill()
                NSBezierPath(roundedRect: NSRect(x: bx - 1.25, y: cy - th / 2 - 3, width: 2.5, height: th + 6), xRadius: 1.2, yRadius: 1.2).fill()
            }
            emerald.setFill()
            NSBezierPath(roundedRect: NSRect(x: ax - 1.25, y: cy - th / 2 - 3, width: 2.5, height: th + 6), xRadius: 1.2, yRadius: 1.2).fill()
        }

        if alwaysShowThumb || isHoveredOrDragging {
            let thumbR: CGFloat = (isDragging ? (thumbDiameter + 1.0) : thumbDiameter) * 0.5
            let thumbX = pad + fillW
            let thumbRect = NSRect(x: thumbX - thumbR, y: cy - thumbR, width: thumbR * 2, height: thumbR * 2)
            NSColor.white.setFill()
            NSBezierPath(ovalIn: thumbRect).fill()
        }
    }

    private func valueForEvent(_ event: NSEvent) -> (Double, CGFloat) {
        let pt = convert(event.locationInWindow, from: nil)
        let pad: CGFloat = trackInsetX
        let trackW = max(1, bounds.width - pad * 2)
        let frac = min(max(Double((pt.x - pad) / trackW), 0.0), 1.0)
        return (minValue + frac * (maxValue - minValue), min(max(pt.x, pad), pad + trackW))
    }

    public override func mouseEntered(with event: NSEvent) {
        let (v, x) = valueForEvent(event)
        hoverX = x
        hoverValue = v
        needsDisplay = true
        onHoverChanged?(v, x)
    }

    public override func mouseMoved(with event: NSEvent) {
        let (v, x) = valueForEvent(event)
        hoverX = x
        hoverValue = v
        needsDisplay = true
        onHoverChanged?(v, x)
    }

    public override func mouseExited(with event: NSEvent) {
        if hoverX != nil {
            hoverX = nil
            hoverValue = nil
            needsDisplay = true
            onHoverChanged?(nil, nil)
        }
    }

    public override func mouseDown(with event: NSEvent) {
        isDragging = true
        settleTarget = nil
        let (v, x) = valueForEvent(event)
        hoverX = x
        hoverValue = v
        doubleVal = v
        needsDisplay = true
        onHoverChanged?(v, x)
        onScrubChanged?(v, false)
    }

    public override func mouseDragged(with event: NSEvent) {
        guard isDragging else { return }
        let (v, x) = valueForEvent(event)
        hoverX = x
        hoverValue = v
        doubleVal = v
        needsDisplay = true
        onHoverChanged?(v, x)
        onScrubChanged?(v, false)
    }

    public override func mouseUp(with event: NSEvent) {
        guard isDragging else { return }
        isDragging = false
        let (v, x) = valueForEvent(event)
        hoverX = x
        hoverValue = v
        doubleVal = v
        settleTarget = v
        settleDeadline = CFAbsoluteTimeGetCurrent() + 2.5
        needsDisplay = true
        onHoverChanged?(v, x)
        onScrubChanged?(v, true)
    }
}

/// Real-time 24-band logarithmic FFT spectrum + Stereo L/R VU bar powered by `libsaker_core.a`.
public final class AudioSpectrumView: NSView {
    private var bands: [Float] = [Float](repeating: 0, count: 24)
    private var vuL: Float = 0
    private var vuR: Float = 0

    public func update(snapshot: RustVisualizerSnapshot) {
        if snapshot.bands.count == 24 {
            bands = snapshot.bands
        }
        vuL = snapshot.vuLeft
        vuR = snapshot.vuRight
        needsDisplay = true
    }

    public func reset() {
        bands = [Float](repeating: 0, count: 24)
        vuL = 0
        vuR = 0
        needsDisplay = true
    }

    public override func draw(_ dirtyRect: NSRect) {
        let count = bands.count
        guard count > 0, bounds.width > 20, bounds.height > 10 else { return }
        let gap: CGFloat = 3.5
        let barAreaH = max(8, bounds.height - 8)
        let totalGap = gap * CGFloat(count - 1)
        let barW = max(2.0, (bounds.width - totalGap) / CGFloat(count))

        for i in 0..<count {
            let level = CGFloat(min(max(bands[i], 0.0), 1.0))
            let h = max(2.5, barAreaH * max(0.06, level))
            let x = CGFloat(i) * (barW + gap)
            let rect = NSRect(x: x, y: 6, width: barW, height: h)
            let alpha = 0.28 + 0.72 * level
            SakerTheme.amber.withAlphaComponent(alpha).setFill()
            NSBezierPath(roundedRect: rect, xRadius: barW / 2, yRadius: barW / 2).fill()
        }

        // Subtle dual stereo VU meter strips along the baseline
        let halfW = (bounds.width - 6) * 0.5
        let lW = halfW * CGFloat(min(max(vuL, 0.0), 1.0))
        let rW = halfW * CGFloat(min(max(vuR, 0.0), 1.0))
        NSColor(white: 1.0, alpha: 0.12).setFill()
        NSBezierPath(roundedRect: NSRect(x: 0, y: 0, width: halfW, height: 2.5), xRadius: 1.2, yRadius: 1.2).fill()
        NSBezierPath(roundedRect: NSRect(x: halfW + 6, y: 0, width: halfW, height: 2.5), xRadius: 1.2, yRadius: 1.2).fill()
        if lW > 1 {
            SakerTheme.amber.withAlphaComponent(0.85).setFill()
            NSBezierPath(roundedRect: NSRect(x: halfW - lW, y: 0, width: lW, height: 2.5), xRadius: 1.2, yRadius: 1.2).fill()
        }
        if rW > 1 {
            SakerTheme.amber.withAlphaComponent(0.85).setFill()
            NSBezierPath(roundedRect: NSRect(x: halfW + 6, y: 0, width: rW, height: 2.5), xRadius: 1.2, yRadius: 1.2).fill()
        }
    }
}
