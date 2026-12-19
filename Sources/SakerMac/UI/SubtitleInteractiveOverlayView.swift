import AppKit

/// Apple-HIG Direct-Manipulation On-Canvas Subtitle Editor:
/// - Drag the translucent guide frame vertically to move `subPos` (50%–135%) with magnetic snap to the
///   black-bar golden line (100% text / 113% bitmap PGS) and a crisp amber alignment hairline.
/// - Drag any of the 4 corner handles, pinch-to-zoom on Trackpad, or scroll-wheel to resize `subScale` (0.45×–2.00×).
/// - Floating glass capsule toolbar above the frame offers 1-click Cinema Style chips, Bold toggle, Auto-Fit, and Done.
public final class SubtitleInteractiveOverlayView: NSView {
    public var onScaleChanged: ((Double) -> Void)?
    public var onPosChanged: ((Int) -> Void)?
    public var onStylePresetSelected: ((Int) -> Void)?
    public var onBoldToggled: ((Bool) -> Void)?
    public var onAutoBlackBar: (() -> Void)?
    public var onDismiss: (() -> Void)?

    public private(set) var currentScale: Double = 0.66
    public private(set) var currentPos: Int = 100
    public private(set) var snapTargetPos: Int = 100
    public private(set) var stylePreset: Int = 0
    public private(set) var isBold: Bool = false

    private enum DragMode: Equatable {
        case none
        case move
        case resizeCorner(signX: CGFloat, signY: CGFloat)
    }

    private var dragMode: DragMode = .none
    private var dragStartPoint: NSPoint = .zero
    private var dragStartPos: Int = 100
    private var dragStartScale: Double = 0.66
    private var isSnappedToGoldenLine = false

    private let toolbarPill = NSVisualEffectView()
    private let readoutLabel = NSTextField(labelWithString: "")
    private let styleButtons: [NSButton]
    private let boldButton: NSButton
    private let snapButton: NSButton
    private let doneButton: NSButton
    private var toolbarOriginConstraintX: NSLayoutConstraint?
    private var toolbarOriginConstraintY: NSLayoutConstraint?

    public override init(frame frameRect: NSRect) {
        let styleSpecs: [(String, NSColor)] = [
            (L10n.tr("纯白", "White"), NSColor(red: 0.97, green: 0.98, blue: 0.99, alpha: 1.0)),
            (L10n.tr("HDR柔白", "HDR Soft"), NSColor(red: 0.81, green: 0.84, blue: 0.88, alpha: 1.0)),
            (L10n.tr("暖黄", "Gold"), NSColor(red: 0.99, green: 0.88, blue: 0.28, alpha: 1.0)),
            (L10n.tr("底框", "Box"), NSColor(white: 0.55, alpha: 1.0))
        ]
        self.styleButtons = styleSpecs.enumerated().map { idx, spec in
            let b = NSButton(title: spec.0, target: nil, action: nil)
            b.tag = idx
            b.isBordered = false
            b.wantsLayer = true
            b.layer?.cornerRadius = 11
            b.layer?.borderWidth = 1
            b.font = .systemFont(ofSize: 11, weight: .semibold)
            b.contentTintColor = spec.1
            b.translatesAutoresizingMaskIntoConstraints = false
            return b
        }
        self.boldButton = NSButton(title: "B", target: nil, action: nil)
        self.snapButton = NSButton(title: L10n.tr("黑边吸附", "Black Bar"), target: nil, action: nil)
        self.doneButton = SakerTheme.pillButton(title: L10n.tr("完成", "Done"), accent: true, target: nil, action: nil)
        super.init(frame: frameRect)
        setupToolbar()
    }

    required init?(coder: NSCoder) {
        self.styleButtons = []
        self.boldButton = NSButton()
        self.snapButton = NSButton()
        self.doneButton = NSButton()
        super.init(coder: coder)
    }

    private func setupToolbar() {
        wantsLayer = true
        toolbarPill.material = .hudWindow
        toolbarPill.blendingMode = .withinWindow
        toolbarPill.state = .active
        toolbarPill.appearance = NSAppearance(named: .darkAqua)
        toolbarPill.wantsLayer = true
        toolbarPill.layer?.cornerRadius = 18
        toolbarPill.layer?.borderWidth = 1
        toolbarPill.layer?.borderColor = SakerTheme.borderHairline.cgColor
        toolbarPill.layer?.masksToBounds = true
        toolbarPill.translatesAutoresizingMaskIntoConstraints = false

        readoutLabel.font = .monospacedDigitSystemFont(ofSize: 11, weight: .semibold)
        readoutLabel.textColor = SakerTheme.amber
        readoutLabel.translatesAutoresizingMaskIntoConstraints = false

        for b in styleButtons {
            b.target = self
            b.action = #selector(handleStyleTap(_:))
            b.heightAnchor.constraint(equalToConstant: 22).isActive = true
            b.widthAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        }

        boldButton.isBordered = false
        boldButton.wantsLayer = true
        boldButton.layer?.cornerRadius = 11
        boldButton.layer?.borderWidth = 1
        boldButton.font = .systemFont(ofSize: 11.5, weight: .bold)
        boldButton.target = self
        boldButton.action = #selector(handleBoldTap)
        boldButton.translatesAutoresizingMaskIntoConstraints = false
        boldButton.widthAnchor.constraint(equalToConstant: 26).isActive = true
        boldButton.heightAnchor.constraint(equalToConstant: 22).isActive = true

        snapButton.isBordered = false
        snapButton.wantsLayer = true
        snapButton.layer?.cornerRadius = 11
        snapButton.layer?.borderWidth = 1
        snapButton.layer?.borderColor = SakerTheme.borderHairline.cgColor
        snapButton.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
        snapButton.font = .systemFont(ofSize: 11, weight: .medium)
        snapButton.contentTintColor = SakerTheme.textPrimary
        snapButton.target = self
        snapButton.action = #selector(handleSnapTap)
        snapButton.translatesAutoresizingMaskIntoConstraints = false
        snapButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 56).isActive = true
        snapButton.heightAnchor.constraint(equalToConstant: 22).isActive = true

        doneButton.target = self
        doneButton.action = #selector(handleDoneTap)
        doneButton.heightAnchor.constraint(equalToConstant: 24).isActive = true

        let stack = NSStackView(views: [readoutLabel] + styleButtons + [boldButton, snapButton, doneButton])
        stack.orientation = .horizontal
        stack.alignment = .centerY
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        toolbarPill.addSubview(stack)
        addSubview(toolbarPill)

        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: toolbarPill.leadingAnchor, constant: 12),
            stack.trailingAnchor.constraint(equalTo: toolbarPill.trailingAnchor, constant: -10),
            stack.topAnchor.constraint(equalTo: toolbarPill.topAnchor, constant: 6),
            stack.bottomAnchor.constraint(equalTo: toolbarPill.bottomAnchor, constant: -6),
            toolbarPill.heightAnchor.constraint(equalToConstant: 36)
        ])

        let cx = toolbarPill.centerXAnchor.constraint(equalTo: centerXAnchor)
        let cy = toolbarPill.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -140)
        toolbarOriginConstraintX = cx
        toolbarOriginConstraintY = cy
        NSLayoutConstraint.activate([cx, cy])
    }

    public func syncState(scale: Double, pos: Int, snapPos: Int, style: Int, bold: Bool) {
        currentScale = min(max(scale, 0.45), 2.0)
        currentPos = min(max(pos, 50), 135)
        snapTargetPos = snapPos
        stylePreset = min(max(style, 0), 3)
        isBold = bold
        isSnappedToGoldenLine = (currentPos == snapTargetPos)
        refreshChrome()
        needsDisplay = true
    }

    private func refreshChrome() {
        readoutLabel.stringValue = String(format: "%.2f× · %d%%", currentScale, currentPos)
        for b in styleButtons {
            let active = (b.tag == stylePreset)
            b.layer?.backgroundColor = active
                ? SakerTheme.amber.withAlphaComponent(0.22).cgColor
                : NSColor(white: 1.0, alpha: 0.06).cgColor
            b.layer?.borderColor = active
                ? SakerTheme.amber.cgColor
                : SakerTheme.borderHairline.cgColor
        }
        boldButton.contentTintColor = isBold ? SakerTheme.amber : SakerTheme.textSecondary
        boldButton.layer?.backgroundColor = isBold
            ? SakerTheme.amber.withAlphaComponent(0.22).cgColor
            : NSColor(white: 1.0, alpha: 0.06).cgColor
        boldButton.layer?.borderColor = isBold
            ? SakerTheme.amber.cgColor
            : SakerTheme.borderHairline.cgColor

        positionToolbarRelativeToBox()
    }

    /// Maps `subPos` (50..135, where 100 = bottom edge of video) and `subScale` (0.45..2.0)
    /// into an intuitive on-canvas bounding box in AppKit coordinates (origin bottom-left).
    public func guideBoxRect() -> NSRect {
        let w = max(bounds.width, 320)
        let h = max(bounds.height, 240)
        let boxW = min(max(w * 0.48 * CGFloat(currentScale / 0.85), 220), w - 64)
        let boxH = min(max(52.0 * CGFloat(currentScale / 0.85), 38), h * 0.34)
        // Map subPos: 50 -> mid-frame (50% from bottom), 100 -> near bottom (~12% from bottom), 135 -> very bottom (~4%)
        let normFromTop = CGFloat(currentPos) / 100.0
        let bottomMargin = max(18.0, min(h - boxH - 56.0, h * (1.0 - normFromTop * 0.88) - boxH * 0.5))
        return NSRect(x: (w - boxW) * 0.5, y: bottomMargin, width: boxW, height: boxH)
    }

    private func cornerHandles(for rect: NSRect) -> [(NSPoint, CGFloat, CGFloat)] {
        [
            (NSPoint(x: rect.minX, y: rect.minY), -1, -1),
            (NSPoint(x: rect.maxX, y: rect.minY), 1, -1),
            (NSPoint(x: rect.minX, y: rect.maxY), -1, 1),
            (NSPoint(x: rect.maxX, y: rect.maxY), 1, 1)
        ]
    }

    private func positionToolbarRelativeToBox() {
        let box = guideBoxRect()
        let h = max(bounds.height, 240)
        let aboveY = box.maxY + 14
        let targetBottomFromSuperBottom: CGFloat
        if aboveY + 42 < h - 16 {
            targetBottomFromSuperBottom = aboveY
        } else {
            targetBottomFromSuperBottom = max(16, box.minY - 48)
        }
        toolbarOriginConstraintY?.constant = -targetBottomFromSuperBottom
    }

    public override func layout() {
        super.layout()
        positionToolbarRelativeToBox()
        needsDisplay = true
    }

    public override func draw(_ dirtyRect: NSRect) {
        // Subtle cinema dimming scrim around the interactive guide
        NSColor(white: 0.0, alpha: 0.16).setFill()
        bounds.fill()

        let box = guideBoxRect()

        // Magnetic black-bar golden alignment hairline when snapped
        if isSnappedToGoldenLine {
            let lineY = box.midY
            let snapPath = NSBezierPath()
            snapPath.move(to: NSPoint(x: 24, y: lineY))
            snapPath.line(to: NSPoint(x: bounds.width - 24, y: lineY))
            snapPath.lineWidth = 1.0
            let dash: [CGFloat] = [4, 4]
            snapPath.setLineDash(dash, count: 2, phase: 0)
            SakerTheme.amber.withAlphaComponent(0.75).setStroke()
            snapPath.stroke()
        }

        // Translucent dashed guide box
        let fillAlpha: CGFloat = (dragMode != .none) ? 0.14 : 0.08
        SakerTheme.amber.withAlphaComponent(fillAlpha).setFill()
        let boxPath = NSBezierPath(roundedRect: box, xRadius: 10, yRadius: 10)
        boxPath.fill()

        let dash: [CGFloat] = [6, 4]
        boxPath.setLineDash(dash, count: 2, phase: 0)
        boxPath.lineWidth = 1.5
        SakerTheme.amber.withAlphaComponent(0.92).setStroke()
        boxPath.stroke()

        // Centered subtle interaction hint inside box
        let hint = L10n.tr("上下拖动调整位置 · 拖拽四角或双指捏合缩放", "Drag to Move · Drag Corners or Pinch to Resize")
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 11.5, weight: .medium),
            .foregroundColor: NSColor(white: 1.0, alpha: 0.72)
        ]
        let sz = hint.size(withAttributes: attrs)
        hint.draw(at: NSPoint(x: box.midX - sz.width * 0.5, y: box.midY - sz.height * 0.5), withAttributes: attrs)

        // 4 crisp corner resize handles
        for (pt, _, _) in cornerHandles(for: box) {
            let r: CGFloat = 5.5
            let hr = NSRect(x: pt.x - r, y: pt.y - r, width: r * 2, height: r * 2)
            let oval = NSBezierPath(ovalIn: hr)
            NSColor.white.setFill()
            oval.fill()
            SakerTheme.amber.setStroke()
            oval.lineWidth = 1.5
            oval.stroke()
        }
    }

    // MARK: - Direct Mouse, Trackpad Pinch & Scroll Manipulation

    public override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        // Let clicks inside the floating toolbar pill reach its buttons
        if toolbarPill.frame.contains(pt) {
            super.mouseDown(with: event)
            return
        }
        let box = guideBoxRect()
        for (hpt, sx, sy) in cornerHandles(for: box) {
            if hypot(pt.x - hpt.x, pt.y - hpt.y) <= 16.0 {
                dragMode = .resizeCorner(signX: sx, signY: sy)
                dragStartPoint = pt
                dragStartScale = currentScale
                needsDisplay = true
                return
            }
        }
        if box.insetBy(dx: -10, dy: -10).contains(pt) {
            dragMode = .move
            dragStartPoint = pt
            dragStartPos = currentPos
            needsDisplay = true
            return
        }
        // Clicking empty video canvas cleanly finishes subtitle editing
        onDismiss?()
    }

    public override func mouseDragged(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        switch dragMode {
        case .none:
            return
        case .move:
            let h = max(bounds.height, 240)
            // Dragging down increases `subPos` (closer to bottom), dragging up decreases `subPos`
            let dy = dragStartPoint.y - pt.y
            let deltaPos = Int((dy / (h * 0.85) * 100.0).rounded())
            var nextPos = min(max(dragStartPos + deltaPos, 50), 135)
            // Magnetic snap within ±2% of the black-bar golden position!
            if abs(nextPos - snapTargetPos) <= 2 {
                nextPos = snapTargetPos
                isSnappedToGoldenLine = true
            } else {
                isSnappedToGoldenLine = false
            }
            if nextPos != currentPos {
                currentPos = nextPos
                refreshChrome()
                needsDisplay = true
                onPosChanged?(nextPos)
            }
        case .resizeCorner(let signX, let signY):
            let dx = (pt.x - dragStartPoint.x) * signX
            let dy = (pt.y - dragStartPoint.y) * signY
            let delta = Double((dx * 0.45 + dy * 0.9) / 140.0)
            let nextScale = min(max(((dragStartScale + delta) * 100.0).rounded() / 100.0, 0.45), 2.0)
            if abs(nextScale - currentScale) >= 0.01 {
                currentScale = nextScale
                refreshChrome()
                needsDisplay = true
                onScaleChanged?(nextScale)
            }
        }
    }

    public override func mouseUp(with event: NSEvent) {
        dragMode = .none
        needsDisplay = true
    }

    public override func magnify(with event: NSEvent) {
        let next = min(max(((currentScale * (1.0 + Double(event.magnification))) * 100.0).rounded() / 100.0, 0.45), 2.0)
        if abs(next - currentScale) >= 0.01 {
            currentScale = next
            refreshChrome()
            needsDisplay = true
            onScaleChanged?(next)
        }
    }

    public override func scrollWheel(with event: NSEvent) {
        let dy = Double(event.scrollingDeltaY)
        guard abs(dy) > 0.1 else { return }
        let factor = event.hasPreciseScrollingDeltas ? 0.0025 : 0.03
        let next = min(max(((currentScale + dy * factor) * 100.0).rounded() / 100.0, 0.45), 2.0)
        if abs(next - currentScale) >= 0.01 {
            currentScale = next
            refreshChrome()
            needsDisplay = true
            onScaleChanged?(next)
        }
    }

    @objc private func handleStyleTap(_ sender: NSButton) {
        stylePreset = sender.tag
        refreshChrome()
        onStylePresetSelected?(sender.tag)
    }

    @objc private func handleBoldTap() {
        isBold.toggle()
        refreshChrome()
        onBoldToggled?(isBold)
    }

    @objc private func handleSnapTap() {
        currentPos = snapTargetPos
        isSnappedToGoldenLine = true
        refreshChrome()
        needsDisplay = true
        onAutoBlackBar?()
    }

    @objc private func handleDoneTap() {
        onDismiss?()
    }
}
