import AppKit

public final class WelcomeWindowController: NSWindowController {
    public var onOpenFileRequested: (() -> Void)?
    public var onOpenURLRequested: (() -> Void)?
    public var onOpenPath: ((String) -> Void)?

    private let recentStack = NSStackView()
    private let emptyLabel = NSTextField(
        labelWithString: L10n.tr(
            "拖入任意 4K/8K 视频或无损音乐文件到此处即可播放",
            "Drag & drop any 4K/8K video or lossless audio file here"
        )
    )
    private let clearBtn = NSButton(title: L10n.tr("清除记录", "Clear"), target: nil, action: nil)

    public init() {
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 680, height: 470),
            styleMask: [.titled, .closable, .miniaturizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.title = "Saker"
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.isMovableByWindowBackground = true
        win.appearance = NSAppearance(named: .darkAqua)
        win.backgroundColor = .clear
        win.center()
        super.init(window: win)
        buildUI()
        reloadRecentFiles()
    }

    required init?(coder: NSCoder) {
        return nil
    }

    private func buildUI() {
        guard let win = window else { return }

        let dropHost = DropContainerView()
        dropHost.onFilesDropped = { [weak self] urls in
            if let first = urls.first {
                self?.onOpenPath?(first.path)
            }
        }

        let blur = NSVisualEffectView()
        blur.material = .underWindowBackground
        blur.blendingMode = .behindWindow
        blur.state = .active
        blur.translatesAutoresizingMaskIntoConstraints = false
        dropHost.addSubview(blur)

        let root = NSStackView()
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 18
        root.translatesAutoresizingMaskIntoConstraints = false
        dropHost.addSubview(root)

        // Header row: Saker branding + Open buttons
        let header = NSStackView()
        header.orientation = .horizontal
        header.alignment = .centerY
        header.spacing = 16
        header.translatesAutoresizingMaskIntoConstraints = false

        let logoTile = NSView()
        logoTile.wantsLayer = true
        logoTile.layer?.cornerRadius = 16
        logoTile.layer?.backgroundColor = NSColor(red: 0.08, green: 0.10, blue: 0.15, alpha: 0.95).cgColor
        logoTile.layer?.borderWidth = 1
        logoTile.layer?.borderColor = SakerTheme.hairline.cgColor
        logoTile.translatesAutoresizingMaskIntoConstraints = false

        let logoIcon = NSImageView()
        if let sym = NSImage(systemSymbolName: "play.fill", accessibilityDescription: "Saker") {
            logoIcon.image = sym.withSymbolConfiguration(.init(pointSize: 26, weight: .bold))
        }
        logoIcon.contentTintColor = SakerTheme.amber
        logoIcon.translatesAutoresizingMaskIntoConstraints = false
        logoTile.addSubview(logoIcon)

        let titleCol = NSStackView()
        titleCol.orientation = .vertical
        titleCol.alignment = .leading
        titleCol.spacing = 3

        let nameLbl = NSTextField(labelWithString: "Saker")
        nameLbl.font = .systemFont(ofSize: 28, weight: .bold)
        nameLbl.textColor = SakerTheme.textPrimary

        let subLbl = NSTextField(labelWithString: L10n.tr("原生 macOS 8K HDR 与无损影院播放器", "Native macOS 8K HDR & Hi-Fi Cinema Player"))
        subLbl.font = .systemFont(ofSize: 12.5, weight: .medium)
        subLbl.textColor = SakerTheme.textSecondary

        titleCol.addArrangedSubview(nameLbl)
        titleCol.addArrangedSubview(subLbl)

        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)

        let openBtn = SakerTheme.pillButton(title: L10n.tr("打开文件…", "Open File…"), accent: true, target: self, action: #selector(handleOpenFile))
        let urlBtn = SakerTheme.pillButton(title: L10n.tr("打开链接…", "Open URL…"), accent: false, target: self, action: #selector(handleOpenURL))

        header.addArrangedSubview(logoTile)
        header.addArrangedSubview(titleCol)
        header.addArrangedSubview(spacer)
        header.addArrangedSubview(openBtn)
        header.addArrangedSubview(urlBtn)

        let divider = NSBox()
        divider.boxType = .separator
        divider.translatesAutoresizingMaskIntoConstraints = false

        let recentHeader = NSStackView()
        recentHeader.orientation = .horizontal
        recentHeader.alignment = .centerY
        recentHeader.translatesAutoresizingMaskIntoConstraints = false

        let recentTitle = NSTextField(labelWithString: L10n.tr("最近播放", "Recent Files"))
        recentTitle.font = .systemFont(ofSize: 12, weight: .semibold)
        recentTitle.textColor = SakerTheme.textSecondary

        let rhSpacer = NSView()
        rhSpacer.setContentHuggingPriority(.defaultLow, for: .horizontal)

        clearBtn.isBordered = false
        clearBtn.font = .systemFont(ofSize: 11.5, weight: .medium)
        clearBtn.contentTintColor = SakerTheme.textSecondary
        clearBtn.target = self
        clearBtn.action = #selector(handleClearRecent)

        recentHeader.addArrangedSubview(recentTitle)
        recentHeader.addArrangedSubview(rhSpacer)
        recentHeader.addArrangedSubview(clearBtn)

        recentStack.orientation = .vertical
        recentStack.alignment = .leading
        recentStack.spacing = 6
        recentStack.translatesAutoresizingMaskIntoConstraints = false

        emptyLabel.font = .systemFont(ofSize: 13)
        emptyLabel.textColor = SakerTheme.textSecondary

        let flipDoc = FlippedView()
        flipDoc.translatesAutoresizingMaskIntoConstraints = false
        flipDoc.addSubview(recentStack)

        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.documentView = flipDoc
        scroll.translatesAutoresizingMaskIntoConstraints = false

        root.addArrangedSubview(header)
        root.addArrangedSubview(divider)
        root.addArrangedSubview(recentHeader)
        root.addArrangedSubview(scroll)

        win.contentView = dropHost

        NSLayoutConstraint.activate([
            blur.leadingAnchor.constraint(equalTo: dropHost.leadingAnchor),
            blur.trailingAnchor.constraint(equalTo: dropHost.trailingAnchor),
            blur.topAnchor.constraint(equalTo: dropHost.topAnchor),
            blur.bottomAnchor.constraint(equalTo: dropHost.bottomAnchor),

            logoTile.widthAnchor.constraint(equalToConstant: 56),
            logoTile.heightAnchor.constraint(equalToConstant: 56),
            logoIcon.centerXAnchor.constraint(equalTo: logoTile.centerXAnchor),
            logoIcon.centerYAnchor.constraint(equalTo: logoTile.centerYAnchor),

            openBtn.widthAnchor.constraint(equalToConstant: 96),
            openBtn.heightAnchor.constraint(equalToConstant: 32),
            urlBtn.widthAnchor.constraint(equalToConstant: 96),
            urlBtn.heightAnchor.constraint(equalToConstant: 32),

            root.leadingAnchor.constraint(equalTo: dropHost.leadingAnchor, constant: 32),
            root.trailingAnchor.constraint(equalTo: dropHost.trailingAnchor, constant: -32),
            root.topAnchor.constraint(equalTo: dropHost.topAnchor, constant: 48),
            root.bottomAnchor.constraint(equalTo: dropHost.bottomAnchor, constant: -26),

            header.widthAnchor.constraint(equalTo: root.widthAnchor),
            divider.widthAnchor.constraint(equalTo: root.widthAnchor),
            recentHeader.widthAnchor.constraint(equalTo: root.widthAnchor),
            scroll.widthAnchor.constraint(equalTo: root.widthAnchor),
            flipDoc.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            recentStack.topAnchor.constraint(equalTo: flipDoc.topAnchor),
            recentStack.leadingAnchor.constraint(equalTo: flipDoc.leadingAnchor),
            recentStack.trailingAnchor.constraint(equalTo: flipDoc.trailingAnchor),
            recentStack.bottomAnchor.constraint(equalTo: flipDoc.bottomAnchor)
        ])
    }

    public func reloadRecentFiles() {
        HistoryStore.shared.load()
        for view in recentStack.arrangedSubviews {
            recentStack.removeArrangedSubview(view)
            view.removeFromSuperview()
        }

        let items = HistoryStore.shared.items
        clearBtn.isHidden = items.isEmpty
        if items.isEmpty {
            recentStack.addArrangedSubview(emptyLabel)
            return
        }

        for item in items.prefix(10) {
            let row = RecentRowButton(item: item) { [weak self] path in
                self?.onOpenPath?(path)
            }
            recentStack.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: recentStack.widthAnchor).isActive = true
        }
    }

    @objc private func handleOpenFile() { onOpenFileRequested?() }
    @objc private func handleOpenURL() { onOpenURLRequested?() }
    @objc private func handleClearRecent() {
        HistoryStore.shared.clearAll()
        reloadRecentFiles()
    }
}

private final class DropContainerView: NSView {
    var onFilesDropped: (([URL]) -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL])
    }
    required init?(coder: NSCoder) {
        super.init(coder: coder)
        registerForDraggedTypes([.fileURL])
    }
    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation { .copy }
    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        guard let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self]) as? [URL],
              !urls.isEmpty else { return false }
        onFilesDropped?(urls)
        return true
    }
}

private final class RecentRowButton: NSView {
    override var mouseDownCanMoveWindow: Bool { false }
    private let path: String
    private let onClick: (String) -> Void
    private var tracking: NSTrackingArea?
    private var isHovered = false

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if newWindow == nil && isHovered {
            isHovered = false
            NSCursor.pop()
        }
    }

    override func mouseEntered(with event: NSEvent) {
        layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.12).cgColor
        if !isHovered {
            isHovered = true
            NSCursor.pointingHand.push()
        }
    }

    override func mouseExited(with event: NSEvent) {
        layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.05).cgColor
        if isHovered {
            isHovered = false
            NSCursor.pop()
        }
    }

    init(item: HistoryItem, onClick: @escaping (String) -> Void) {
        self.path = item.path
        self.onClick = onClick
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.05).cgColor
        translatesAutoresizingMaskIntoConstraints = false

        let icon = NSImageView()
        let sym = item.isAudio ? "music.note" : "film"
        icon.image = NSImage(systemSymbolName: sym, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 13, weight: .medium))
        icon.contentTintColor = SakerTheme.amber
        icon.translatesAutoresizingMaskIntoConstraints = false

        let titleLbl = NSTextField(labelWithString: item.title)
        titleLbl.font = .systemFont(ofSize: 13, weight: .medium)
        titleLbl.textColor = SakerTheme.textPrimary
        titleLbl.lineBreakMode = .byTruncatingMiddle
        titleLbl.translatesAutoresizingMaskIntoConstraints = false

        let timeText = item.position >= 3.0 ? SakerMediaRules.formatTime(item.position) : ""
        let timeLbl = NSTextField(labelWithString: timeText)
        timeLbl.font = .monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        timeLbl.textColor = SakerTheme.textSecondary
        timeLbl.translatesAutoresizingMaskIntoConstraints = false

        addSubview(icon)
        addSubview(titleLbl)
        addSubview(timeLbl)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 36),
            icon.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            icon.centerYAnchor.constraint(equalTo: centerYAnchor),
            titleLbl.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 10),
            titleLbl.centerYAnchor.constraint(equalTo: centerYAnchor),
            titleLbl.trailingAnchor.constraint(lessThanOrEqualTo: timeLbl.leadingAnchor, constant: -10),
            timeLbl.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            timeLbl.centerYAnchor.constraint(equalTo: centerYAnchor)
        ])
    }

    required init?(coder: NSCoder) { return nil }

    override func mouseDown(with event: NSEvent) {
        onClick(path)
    }
}
