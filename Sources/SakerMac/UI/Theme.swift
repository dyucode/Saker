import AppKit

public enum SakerTheme {
    public static let amber = NSColor(red: 1.0, green: 0.71, blue: 0.28, alpha: 1.0) // #FFB547
    public static let obsidian = NSColor(red: 0.043, green: 0.055, blue: 0.086, alpha: 1.0) // #0B0E16
    public static let textPrimary = NSColor(white: 0.96, alpha: 1.0)
    public static let textSecondary = NSColor(white: 0.68, alpha: 1.0)
    public static let hairline = NSColor(white: 1.0, alpha: 0.14)
    public static let pillBg = NSColor(white: 1.0, alpha: 0.09)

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

    public static func pillButton(
        title: String,
        accent: Bool = false,
        target: AnyObject?,
        action: Selector?
    ) -> NSButton {
        let btn = NSButton(title: title, target: target, action: action)
        btn.isBordered = false
        btn.wantsLayer = true
        btn.layer?.cornerRadius = 7
        btn.layer?.backgroundColor = accent ? amber.cgColor : pillBg.cgColor
        btn.font = .systemFont(ofSize: 12, weight: accent ? .semibold : .medium)
        btn.attributedTitle = NSAttributedString(
            string: title,
            attributes: [
                .foregroundColor: accent ? NSColor(red: 0.10, green: 0.06, blue: 0.0, alpha: 1.0) : textPrimary,
                .font: NSFont.systemFont(ofSize: 12, weight: accent ? .semibold : .medium)
            ]
        )
        btn.translatesAutoresizingMaskIntoConstraints = false
        return btn
    }
}

/// Flipped AppKit container (`isFlipped = true`) so `NSScrollView` lists anchor cleanly at top-left.
public final class FlippedView: NSView {
    public override var isFlipped: Bool { true }
}

/// Sleek Cinema Amber progress/volume bar with zero legacy blue AppKit chrome.
public final class SakerScrubBar: NSControl {
    public override var mouseDownCanMoveWindow: Bool { false }
    public var minValue: Double = 0.0
    public var maxValue: Double = 1.0
    public var doubleVal: Double = 0.0 {
        didSet { needsDisplay = true }
    }
    public var trackHeight: CGFloat = 4.0
    public var onScrubChanged: ((Double, Bool) -> Void)? // (value, isFinal)

    private var isDragging = false

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        wantsLayer = true
    }

    public override var intrinsicContentSize: NSSize {
        NSSize(width: NSView.noIntrinsicMetric, height: 18)
    }

    private var fraction: CGFloat {
        let span = maxValue - minValue
        guard span > 0.0001 else { return 0 }
        return CGFloat(min(max((doubleVal - minValue) / span, 0.0), 1.0))
    }

    public override func draw(_ dirtyRect: NSRect) {
        let pad: CGFloat = 6.0
        let trackW = max(1, bounds.width - pad * 2)
        let cy = bounds.midY
        let th = isDragging ? trackHeight + 1.5 : trackHeight
        let trackRect = NSRect(x: pad, y: cy - th / 2, width: trackW, height: th)

        NSColor(white: 1.0, alpha: 0.22).setFill()
        NSBezierPath(roundedRect: trackRect, xRadius: th / 2, yRadius: th / 2).fill()

        let fillW = trackW * fraction
        if fillW > 0.5 {
            let fillRect = NSRect(x: pad, y: cy - th / 2, width: fillW, height: th)
            SakerTheme.amber.setFill()
            NSBezierPath(roundedRect: fillRect, xRadius: th / 2, yRadius: th / 2).fill()
        }

        let thumbR: CGFloat = isDragging ? 6.5 : 4.5
        let thumbX = pad + fillW
        let thumbRect = NSRect(x: thumbX - thumbR, y: cy - thumbR, width: thumbR * 2, height: thumbR * 2)
        NSColor.white.setFill()
        NSBezierPath(ovalIn: thumbRect).fill()
    }

    private func valueForEvent(_ event: NSEvent) -> Double {
        let pt = convert(event.locationInWindow, from: nil)
        let pad: CGFloat = 6.0
        let trackW = max(1, bounds.width - pad * 2)
        let frac = min(max(Double((pt.x - pad) / trackW), 0.0), 1.0)
        return minValue + frac * (maxValue - minValue)
    }

    public override func mouseDown(with event: NSEvent) {
        isDragging = true
        let v = valueForEvent(event)
        doubleVal = v
        onScrubChanged?(v, false)
    }

    public override func mouseDragged(with event: NSEvent) {
        guard isDragging else { return }
        let v = valueForEvent(event)
        doubleVal = v
        onScrubChanged?(v, false)
    }

    public override func mouseUp(with event: NSEvent) {
        guard isDragging else { return }
        isDragging = false
        let v = valueForEvent(event)
        doubleVal = v
        onScrubChanged?(v, true)
    }
}
