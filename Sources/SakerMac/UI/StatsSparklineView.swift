import AppKit

/// Compact 60-sample Darkroom Optical live area sparkline for Stats for Nerds
/// (Bitrate Mbps in Cinema Amber `#FFB547` + Cache Buffer Seconds in Emerald `#34D399`).
public final class StatsSparklineView: NSView {
    private var bitrateSamples: [Double] = []
    private var cacheSamples: [Double] = []
    private let maxSamples = 60

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.cornerRadius = 4
        layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.04).cgColor
    }

    required init?(coder: NSCoder) { return nil }

    public func pushSample(bitrateMbps: Double, cacheSeconds: Double) {
        bitrateSamples.append(max(0.0, bitrateMbps))
        cacheSamples.append(max(0.0, cacheSeconds))
        if bitrateSamples.count > maxSamples { bitrateSamples.removeFirst() }
        if cacheSamples.count > maxSamples { cacheSamples.removeFirst() }
        needsDisplay = true
    }

    public func reset() {
        bitrateSamples.removeAll()
        cacheSamples.removeAll()
        needsDisplay = true
    }

    public override func draw(_ dirtyRect: NSRect) {
        let rect = bounds.insetBy(dx: 4, dy: 4)
        guard rect.width > 16, rect.height > 10 else { return }

        // Subtle mid grid line
        NSColor(white: 1.0, alpha: 0.08).setStroke()
        let grid = NSBezierPath()
        grid.move(to: NSPoint(x: rect.minX, y: rect.midY))
        grid.line(to: NSPoint(x: rect.maxX, y: rect.midY))
        grid.lineWidth = 0.75
        grid.stroke()

        drawSeries(cacheSamples, maxFloor: 15.0, rect: rect, stroke: NSColor(red: 0.204, green: 0.827, blue: 0.600, alpha: 0.85), fillAlpha: 0.14)
        drawSeries(bitrateSamples, maxFloor: 20.0, rect: rect, stroke: SakerTheme.amber, fillAlpha: 0.20)
    }

    private func drawSeries(_ values: [Double], maxFloor: Double, rect: NSRect, stroke: NSColor, fillAlpha: CGFloat) {
        guard values.count >= 2 else { return }
        let peak = max(values.max() ?? 1.0, maxFloor)
        let stepX = rect.width / CGFloat(maxSamples - 1)
        let startX = rect.maxX - stepX * CGFloat(values.count - 1)

        let linePath = NSBezierPath()
        let fillPath = NSBezierPath()
        for (i, v) in values.enumerated() {
            let x = startX + CGFloat(i) * stepX
            let y = rect.minY + rect.height * CGFloat(min(max(v / peak, 0.0), 1.0))
            if i == 0 {
                linePath.move(to: NSPoint(x: x, y: y))
                fillPath.move(to: NSPoint(x: x, y: rect.minY))
                fillPath.line(to: NSPoint(x: x, y: y))
            } else {
                linePath.line(to: NSPoint(x: x, y: y))
                fillPath.line(to: NSPoint(x: x, y: y))
            }
        }
        fillPath.line(to: NSPoint(x: rect.maxX, y: rect.minY))
        fillPath.close()

        stroke.withAlphaComponent(fillAlpha).setFill()
        fillPath.fill()
        stroke.setStroke()
        linePath.lineWidth = 1.4
        linePath.stroke()
    }
}
