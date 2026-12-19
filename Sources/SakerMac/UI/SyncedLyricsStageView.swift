import AppKit

/// Apple Music / Saker Darkroom Optical interactive synced-lyrics scroll stage.
/// Displays bilingual synced LRC lines with active amber highlight, soft-focus neighbors,
/// smooth auto-centering, and click-to-seek on every line.
public final class SyncedLyricsStageView: NSView {
    public var onSeekToTime: ((Double) -> Void)?

    private let scrollView = NSScrollView()
    private let docView = FlippedView()
    private let stack = NSStackView()
    private var rowViews: [LyricRowView] = []
    private var lines: [SyncedLyricLine] = []
    private var activeIndex: Int = -1

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setup()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        setup()
    }

    private func setup() {
        wantsLayer = true
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder
        scrollView.translatesAutoresizingMaskIntoConstraints = false

        docView.translatesAutoresizingMaskIntoConstraints = false
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 14
        stack.edgeInsets = NSEdgeInsets(top: 64, left: 12, bottom: 84, right: 16)
        stack.translatesAutoresizingMaskIntoConstraints = false

        docView.addSubview(stack)
        scrollView.documentView = docView
        addSubview(scrollView)

        NSLayoutConstraint.activate([
            scrollView.leadingAnchor.constraint(equalTo: leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: trailingAnchor),
            scrollView.topAnchor.constraint(equalTo: topAnchor),
            scrollView.bottomAnchor.constraint(equalTo: bottomAnchor),

            docView.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor),
            stack.leadingAnchor.constraint(equalTo: docView.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: docView.trailingAnchor),
            stack.topAnchor.constraint(equalTo: docView.topAnchor),
            stack.bottomAnchor.constraint(equalTo: docView.bottomAnchor)
        ])
    }

    public func setLyrics(_ newLines: [SyncedLyricLine]) {
        guard newLines != lines else { return }
        lines = newLines
        activeIndex = -1
        for v in stack.arrangedSubviews {
            stack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        rowViews.removeAll()
        for line in newLines {
            let row = LyricRowView(line: line) { [weak self] ts in
                self?.onSeekToTime?(ts)
            }
            stack.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -28).isActive = true
            rowViews.append(row)
        }
    }

    public func updatePosition(_ posSeconds: Double) {
        guard !lines.isEmpty else { return }
        // Binary search last line with timeSeconds <= posSeconds + 0.12
        let target = posSeconds + 0.12
        var lo = 0
        var hi = lines.count
        while lo < hi {
            let mid = (lo + hi) >> 1
            if lines[mid].timeSeconds <= target {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        let nextIdx = lo > 0 ? lo - 1 : 0
        guard nextIdx != activeIndex else { return }
        if rowViews.indices.contains(activeIndex) {
            rowViews[activeIndex].setActive(false)
        }
        activeIndex = nextIdx
        if rowViews.indices.contains(activeIndex) {
            let activeRow = rowViews[activeIndex]
            activeRow.setActive(true)
            // Smoothly center active lyric row inside scrollView
            let clipH = scrollView.contentView.bounds.height
            let targetY = max(0, activeRow.frame.midY - clipH * 0.42)
            let maxY = max(0, docView.bounds.height - clipH)
            let clampedY = min(targetY, maxY)
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.28
                ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
                scrollView.contentView.animator().setBoundsOrigin(NSPoint(x: 0, y: clampedY))
            }
            scrollView.reflectScrolledClipView(scrollView.contentView)
        }
    }
}

private final class LyricRowView: NSView {
    private let line: SyncedLyricLine
    private let onClick: (Double) -> Void
    private let primaryLabel = NSTextField(wrappingLabelWithString: "")
    private let transLabel = NSTextField(wrappingLabelWithString: "")
    private var isActiveRow = false
    private var isHovered = false
    private var tracking: NSTrackingArea?

    init(line: SyncedLyricLine, onClick: @escaping (Double) -> Void) {
        self.line = line
        self.onClick = onClick
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        translatesAutoresizingMaskIntoConstraints = false

        primaryLabel.stringValue = line.text
        primaryLabel.isEditable = false
        primaryLabel.isSelectable = false
        primaryLabel.drawsBackground = false
        primaryLabel.isBezeled = false
        primaryLabel.translatesAutoresizingMaskIntoConstraints = false

        transLabel.stringValue = line.translation
        transLabel.isEditable = false
        transLabel.isSelectable = false
        transLabel.drawsBackground = false
        transLabel.isBezeled = false
        transLabel.isHidden = line.translation.isEmpty
        transLabel.translatesAutoresizingMaskIntoConstraints = false

        let st = NSStackView(views: [primaryLabel, transLabel])
        st.orientation = .vertical
        st.alignment = .leading
        st.spacing = 3
        st.detachesHiddenViews = true
        st.translatesAutoresizingMaskIntoConstraints = false
        addSubview(st)

        NSLayoutConstraint.activate([
            st.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            st.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            st.topAnchor.constraint(equalTo: topAnchor, constant: 6),
            st.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6)
        ])
        refreshStyle()
    }

    required init?(coder: NSCoder) { return nil }

    func setActive(_ active: Bool) {
        guard active != isActiveRow else { return }
        isActiveRow = active
        refreshStyle()
    }

    private func refreshStyle() {
        if isActiveRow {
            primaryLabel.font = .systemFont(ofSize: 20, weight: .bold)
            primaryLabel.textColor = SakerTheme.amber
            transLabel.font = .systemFont(ofSize: 13.5, weight: .medium)
            transLabel.textColor = NSColor(white: 1.0, alpha: 0.80)
            layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.06).cgColor
        } else {
            primaryLabel.font = .systemFont(ofSize: 16.5, weight: .semibold)
            primaryLabel.textColor = NSColor(white: 1.0, alpha: isHovered ? 0.85 : 0.44)
            transLabel.font = .systemFont(ofSize: 12.5, weight: .regular)
            transLabel.textColor = NSColor(white: 1.0, alpha: isHovered ? 0.62 : 0.30)
            layer?.backgroundColor = isHovered ? NSColor(white: 1.0, alpha: 0.04).cgColor : NSColor.clear.cgColor
        }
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
        refreshStyle()
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        refreshStyle()
    }

    override func mouseDown(with event: NSEvent) {
        onClick(line.timeSeconds)
    }
}
