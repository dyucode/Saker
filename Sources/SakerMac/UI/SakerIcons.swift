import AppKit
import CoreGraphics

/// Saker "Falcon-Prism Solid + Negative-Slit" unified vector iconography (`24×24` grid),
/// ported 1:1 from Windows x64 (`origin/main:src/icons.rs`).
///
/// Architectural rules enforced identically to Windows x64:
/// - Zero rounded linecaps (`CGLineCap.butt` + `CGLineJoin.miter` everywhere).
/// - Exact 60° Falcon-tail recessed prism Play, 28° top-beveled CNC Pause blades,
///   aerodynamic twin Falcon wings (`«` / `»`), Leica 4-corner viewfinder Fullscreen brackets,
///   solid negative-slit Subtitles, and razor-sharp oscilloscope Stats icon.
public enum SakerIcon: CaseIterable {
    case play
    case pause
    case prev
    case next
    case rewind
    case forward
    case volHigh
    case volLow
    case volMute
    case subtitles
    case subtitlesOn
    case audioLines
    case chapters
    case pipEnter
    case pipExit
    case fsEnter
    case fsExit
    case shuffle
    case repeatAll
    case repeatOne
    case activity
    case film
    case music
    case history
    case close
}

public enum SakerIcons {
    /// Renders any `SakerIcon` directly into a CoreGraphics context centered inside `rect`
    /// using an explicit `24×24` coordinate grid (supports both flipped and non-flipped views!).
    public static func draw(_ icon: SakerIcon, in rect: CGRect, color: NSColor, isFlipped: Bool) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.saveGState()
        defer { ctx.restoreGState() }

        let side = min(rect.width, rect.height)
        let ox = rect.minX + (rect.width - side) * 0.5
        let oy = rect.minY + (rect.height - side) * 0.5
        let scale = side / 24.0

        // Normalize into standard SVG top-down 24×24 coordinate space!
        if isFlipped {
            ctx.translateBy(x: ox, y: oy)
            ctx.scaleBy(x: scale, y: scale)
        } else {
            ctx.translateBy(x: ox, y: oy + side)
            ctx.scaleBy(x: scale, y: -scale)
        }

        ctx.setFillColor(color.cgColor)
        ctx.setStrokeColor(color.cgColor)
        ctx.setLineCap(.butt)
        ctx.setLineJoin(.miter)
        ctx.setMiterLimit(4.0)

        switch icon {
        case .play:
            // M6.4 3.9 L20.6 12 L6.4 20.1 L8.6 12 Z
            fillPolygon(ctx, [(6.4, 3.9), (20.6, 12.0), (6.4, 20.1), (8.6, 12.0)])

        case .pause:
            // Dual solid CNC-machined vertical blades with 28° top optical bevel
            fillPolygon(ctx, [(5.8, 5.2), (10.2, 4.0), (10.2, 20.0), (5.8, 20.0)])
            fillPolygon(ctx, [(13.8, 5.2), (18.2, 4.0), (18.2, 20.0), (13.8, 20.0)])

        case .prev:
            ctx.fill(CGRect(x: 4.8, y: 4.8, width: 2.4, height: 14.4))
            fillPolygon(ctx, [(19.2, 4.4), (8.2, 12.0), (19.2, 19.6), (17.4, 12.0)])

        case .next:
            ctx.fill(CGRect(x: 16.8, y: 4.8, width: 2.4, height: 14.4))
            fillPolygon(ctx, [(4.8, 4.4), (15.8, 12.0), (4.8, 19.6), (6.6, 12.0)])

        case .rewind:
            // Twin solid aerodynamic swept Falcon wings («)
            fillPolygon(ctx, [(11.8, 5.0), (3.6, 12.0), (11.8, 19.0), (10.2, 12.0)])
            fillPolygon(ctx, [(19.8, 5.0), (11.6, 12.0), (19.8, 19.0), (18.2, 12.0)])

        case .forward:
            // Twin solid aerodynamic swept Falcon wings (»)
            fillPolygon(ctx, [(4.2, 5.0), (12.4, 12.0), (4.2, 19.0), (5.8, 12.0)])
            fillPolygon(ctx, [(12.2, 5.0), (20.4, 12.0), (12.2, 19.0), (13.8, 12.0)])

        case .volHigh:
            fillPolygon(ctx, [(11.4, 4.6), (6.2, 8.8), (2.8, 8.8), (2.8, 15.2), (6.2, 15.2), (11.4, 19.4)])
            strokePolyline(ctx, width: 1.95, points: [(15.2, 8.6), (17.0, 12.0), (15.2, 15.4)])
            strokePolyline(ctx, width: 1.95, points: [(18.4, 5.8), (21.4, 12.0), (18.4, 18.2)])

        case .volLow:
            fillPolygon(ctx, [(11.4, 4.6), (6.2, 8.8), (2.8, 8.8), (2.8, 15.2), (6.2, 15.2), (11.4, 19.4)])
            strokePolyline(ctx, width: 1.95, points: [(15.4, 8.6), (17.2, 12.0), (15.4, 15.4)])

        case .volMute:
            ctx.saveGState()
            ctx.setFillColor(color.withAlphaComponent(0.65).cgColor)
            fillPolygon(ctx, [(11.4, 4.6), (6.2, 8.8), (2.8, 8.8), (2.8, 15.2), (6.2, 15.2), (11.4, 19.4)])
            ctx.restoreGState()
            strokeSegments(ctx, width: 2.0, segments: [((15.2, 9.0), (20.8, 15.0)), ((20.8, 9.0), (15.2, 15.0))])

        case .subtitles:
            ctx.setLineWidth(1.8)
            ctx.stroke(CGRect(x: 2.8, y: 4.8, width: 18.4, height: 14.4))
            strokeSegments(ctx, width: 1.8, segments: [
                ((6.2, 12.2), (10.6, 12.2)),
                ((12.2, 12.2), (17.8, 12.2)),
                ((6.2, 15.6), (13.8, 15.6))
            ])

        case .subtitlesOn:
            // High-contrast solid optical block with even-odd negative-space dialogue slits
            let path = CGMutablePath()
            path.addRect(CGRect(x: 2.6, y: 4.6, width: 18.8, height: 14.8))
            path.addRect(CGRect(x: 6.2, y: 11.6, width: 4.6, height: 1.8))
            path.addRect(CGRect(x: 12.4, y: 11.6, width: 5.4, height: 1.8))
            path.addRect(CGRect(x: 6.2, y: 15.0, width: 8.0, height: 1.8))
            path.addRect(CGRect(x: 15.6, y: 15.0, width: 2.2, height: 1.8))
            ctx.addPath(path)
            ctx.fillPath(using: .evenOdd)

        case .audioLines:
            strokeSegments(ctx, width: 2.0, segments: [
                ((4.0, 9.5), (4.0, 14.5)),
                ((8.0, 6.0), (8.0, 18.0)),
                ((12.0, 3.5), (12.0, 20.5)),
                ((16.0, 7.0), (16.0, 17.0)),
                ((20.0, 10.0), (20.0, 14.0))
            ])

        case .chapters:
            for cy in [6.6, 12.0, 17.4] as [CGFloat] {
                fillPolygon(ctx, [(4.8, cy - 1.8), (6.6, cy), (4.8, cy + 1.8), (3.0, cy)])
            }
            strokeSegments(ctx, width: 1.95, segments: [
                ((8.8, 6.6), (20.8, 6.6)),
                ((8.8, 12.0), (20.8, 12.0)),
                ((8.8, 17.4), (20.8, 17.4))
            ])

        case .pipEnter:
            ctx.setLineWidth(1.8)
            ctx.stroke(CGRect(x: 2.8, y: 4.8, width: 18.4, height: 14.4))
            ctx.fill(CGRect(x: 11.2, y: 10.8, width: 7.8, height: 6.2))

        case .pipExit:
            ctx.setLineWidth(1.85)
            ctx.stroke(CGRect(x: 2.8, y: 4.8, width: 18.4, height: 14.4))
            strokeSegments(ctx, width: 1.85, segments: [((14.4, 14.8), (8.2, 8.6))])
            strokePolyline(ctx, width: 1.85, points: [(8.2, 13.4), (8.2, 8.6), (13.0, 8.6)])

        case .fsEnter:
            // Leica optical viewfinder 4-corner framing brackets
            strokePolyline(ctx, width: 2.0, points: [(4.0, 9.5), (4.0, 4.0), (9.5, 4.0)])
            strokePolyline(ctx, width: 2.0, points: [(14.5, 4.0), (20.0, 4.0), (20.0, 9.5)])
            strokePolyline(ctx, width: 2.0, points: [(20.0, 14.5), (20.0, 20.0), (14.5, 20.0)])
            strokePolyline(ctx, width: 2.0, points: [(9.5, 20.0), (4.0, 20.0), (4.0, 14.5)])

        case .fsExit:
            strokePolyline(ctx, width: 2.0, points: [(9.5, 4.0), (9.5, 9.5), (4.0, 9.5)])
            strokePolyline(ctx, width: 2.0, points: [(20.0, 9.5), (14.5, 9.5), (14.5, 4.0)])
            strokePolyline(ctx, width: 2.0, points: [(14.5, 20.0), (14.5, 14.5), (20.0, 14.5)])
            strokePolyline(ctx, width: 2.0, points: [(4.0, 14.5), (9.5, 14.5), (9.5, 20.0)])

        case .shuffle:
            strokePolyline(ctx, width: 1.85, points: [(16.2, 4.5), (20.5, 4.5), (20.5, 8.8)])
            strokePolyline(ctx, width: 1.85, points: [(3.5, 18.5), (7.3, 18.5), (16.8, 4.5), (20.5, 4.5)])
            strokePolyline(ctx, width: 1.85, points: [(20.5, 15.2), (20.5, 19.5), (16.2, 19.5)])
            strokePolyline(ctx, width: 1.85, points: [(3.5, 5.5), (7.3, 5.5), (10.0, 9.5)])
            strokePolyline(ctx, width: 1.85, points: [(14.0, 14.5), (16.8, 18.5), (20.5, 18.5)])

        case .repeatAll:
            strokePolyline(ctx, width: 1.85, points: [(16.8, 3.2), (20.2, 6.5), (16.8, 9.8)])
            strokePolyline(ctx, width: 1.85, points: [(3.8, 11.0), (3.8, 6.5), (20.0, 6.5)])
            strokePolyline(ctx, width: 1.85, points: [(7.2, 20.8), (3.8, 17.5), (7.2, 14.2)])
            strokePolyline(ctx, width: 1.85, points: [(20.2, 13.0), (20.2, 17.5), (4.0, 17.5)])

        case .repeatOne:
            strokePolyline(ctx, width: 1.85, points: [(16.8, 3.2), (20.2, 6.5), (16.8, 9.8)])
            strokePolyline(ctx, width: 1.85, points: [(3.8, 11.0), (3.8, 6.5), (20.0, 6.5)])
            strokePolyline(ctx, width: 1.85, points: [(7.2, 20.8), (3.8, 17.5), (7.2, 14.2)])
            strokePolyline(ctx, width: 1.85, points: [(20.2, 13.0), (20.2, 17.5), (4.0, 17.5)])
            strokePolyline(ctx, width: 1.85, points: [(10.8, 10.2), (12.3, 9.0), (12.3, 15.0)])

        case .activity:
            // Razor-sharp oscilloscope pulse trace (Windows x64 Stats for Nerds icon!)
            strokePolyline(ctx, width: 1.9, points: [
                (2.5, 12.0), (6.7, 12.0), (9.3, 5.2), (14.3, 18.8), (17.1, 12.0), (21.5, 12.0)
            ])

        case .film:
            ctx.setLineWidth(1.8)
            ctx.stroke(CGRect(x: 2.8, y: 4.8, width: 18.4, height: 14.4))
            fillPolygon(ctx, [(9.6, 8.4), (16.0, 12.0), (9.6, 15.6), (10.5, 12.0)])

        case .music:
            strokePolyline(ctx, width: 1.85, points: [(9.0, 17.0), (9.0, 5.4), (19.5, 3.4), (19.5, 15.2)])
            ctx.fill(CGRect(x: 4.0, y: 14.8, width: 5.2, height: 4.2))
            ctx.fill(CGRect(x: 14.5, y: 12.8, width: 5.2, height: 4.2))

        case .history:
            ctx.setLineWidth(1.8)
            ctx.addArc(center: CGPoint(x: 12.0, y: 12.0), radius: 8.4, startAngle: -0.78 * .pi, endAngle: 1.0 * .pi, clockwise: false)
            ctx.strokePath()
            strokePolyline(ctx, width: 1.8, points: [(3.5, 3.8), (3.5, 8.4), (8.1, 8.4)])
            strokePolyline(ctx, width: 1.8, points: [(12.0, 7.6), (12.0, 12.2), (15.2, 14.2)])

        case .close:
            strokeSegments(ctx, width: 1.9, segments: [((6.2, 6.2), (17.8, 17.8)), ((17.8, 6.2), (6.2, 17.8))])
        }
    }

    /// Renders a Retina-crisp template `NSImage` for standard AppKit image views (e.g. Welcome rows & logo tile).
    public static func image(_ icon: SakerIcon, size: CGFloat, color: NSColor) -> NSImage {
        let img = NSImage(size: NSSize(width: size, height: size), flipped: true) { rect in
            draw(icon, in: rect, color: color, isFlipped: true)
            return true
        }
        img.isTemplate = false
        return img
    }

    private static func fillPolygon(_ ctx: CGContext, _ pts: [(CGFloat, CGFloat)]) {
        guard let first = pts.first else { return }
        ctx.beginPath()
        ctx.move(to: CGPoint(x: first.0, y: first.1))
        for p in pts.dropFirst() {
            ctx.addLine(to: CGPoint(x: p.0, y: p.1))
        }
        ctx.closePath()
        ctx.fillPath()
    }

    private static func strokePolyline(_ ctx: CGContext, width: CGFloat, points: [(CGFloat, CGFloat)]) {
        guard let first = points.first else { return }
        ctx.setLineWidth(width)
        ctx.beginPath()
        ctx.move(to: CGPoint(x: first.0, y: first.1))
        for p in points.dropFirst() {
            ctx.addLine(to: CGPoint(x: p.0, y: p.1))
        }
        ctx.strokePath()
    }

    private static func strokeSegments(_ ctx: CGContext, width: CGFloat, segments: [((CGFloat, CGFloat), (CGFloat, CGFloat))]) {
        ctx.setLineWidth(width)
        ctx.beginPath()
        for (a, b) in segments {
            ctx.move(to: CGPoint(x: a.0, y: a.1))
            ctx.addLine(to: CGPoint(x: b.0, y: b.1))
        }
        ctx.strokePath()
    }
}
