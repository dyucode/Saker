import AppKit

public final class WelcomeWindowController: NSWindowController {
    public var onOpenFileRequested: (() -> Void)?
    public var onOpenFolderRequested: (() -> Void)?
    public var onOpenURLRequested: (() -> Void)?
    public var onOpenNASRequested: (() -> Void)?
    public var onOpenPath: ((String) -> Void)?
    public var onOpenURLs: (([URL]) -> Void)?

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
            contentRect: NSRect(x: 0, y: 0, width: 720, height: 470),
            styleMask: [.titled, .closable, .miniaturizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.title = "Saker"
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.isMovableByWindowBackground = true
        win.appearance = NSAppearance(named: .darkAqua)
        win.backgroundColor = SakerTheme.canvasVoid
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
            if let handler = self?.onOpenURLs {
                handler(urls)
            } else if let first = urls.first {
                self?.onOpenPath?(first.path)
            }
        }

        let bg = DarkroomSurfaceView(topColor: SakerTheme.surfaceSlate, bottomColor: SakerTheme.canvasVoid)
        bg.translatesAutoresizingMaskIntoConstraints = false
        dropHost.addSubview(bg)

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
        logoTile.layer?.backgroundColor = SakerTheme.obsidian.cgColor
        logoTile.layer?.borderWidth = 1
        logoTile.layer?.borderColor = NSColor(white: 1.0, alpha: 0.14).cgColor
        logoTile.translatesAutoresizingMaskIntoConstraints = false

        let logoIcon = NSImageView()
        logoIcon.image = SakerIcons.image(.play, size: 32, color: SakerTheme.amber)
        logoIcon.translatesAutoresizingMaskIntoConstraints = false
        logoTile.addSubview(logoIcon)

        let titleCol = NSStackView()
        titleCol.orientation = .vertical
        titleCol.alignment = .leading
        titleCol.spacing = 4

        let nameRow = NSStackView()
        nameRow.orientation = .horizontal
        nameRow.alignment = .centerY
        nameRow.spacing = 8

        let nameLbl = NSTextField(labelWithString: "Saker")
        nameLbl.font = .systemFont(ofSize: 27, weight: .bold)
        nameLbl.textColor = SakerTheme.textPrimary

        let isSakerBundle = Bundle.main.bundleIdentifier == "com.dyucode.saker"
        let ver = (isSakerBundle ? (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) : nil) ?? "1.5.1"
        let verPill = NSTextField(labelWithString: " v\(ver) ")
        verPill.font = .monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold)
        verPill.textColor = SakerTheme.textMuted
        verPill.wantsLayer = true
        verPill.layer?.cornerRadius = 5
        verPill.layer?.backgroundColor = SakerTheme.obsidian.cgColor
        verPill.layer?.borderWidth = 1
        verPill.layer?.borderColor = SakerTheme.borderHairline.cgColor

        nameRow.addArrangedSubview(nameLbl)
        nameRow.addArrangedSubview(verPill)

        let subLbl = NSTextField(labelWithString: L10n.tr("暗室光学 · 8K HDR 与无损 Hi-Fi 影院播放器", "Darkroom Optical · 8K HDR & Hi-Fi Cinema Player"))
        subLbl.font = .systemFont(ofSize: 12.5, weight: .medium)
        subLbl.textColor = SakerTheme.textMuted

        titleCol.addArrangedSubview(nameRow)
        titleCol.addArrangedSubview(subLbl)

        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)

        let openBtn = SakerTheme.pillButton(title: L10n.tr("打开文件…", "Open File…"), accent: true, target: self, action: #selector(handleOpenFile))
        let folderBtn = SakerTheme.pillButton(title: L10n.tr("文件夹…", "Folder…"), accent: false, target: self, action: #selector(handleOpenFolder))
        let urlBtn = SakerTheme.pillButton(title: L10n.tr("链接…", "URL…"), accent: false, target: self, action: #selector(handleOpenURL))
        let nasBtn = SakerTheme.pillButton(title: "NAS", accent: false, target: self, action: #selector(handleOpenNAS))

        header.addArrangedSubview(logoTile)
        header.addArrangedSubview(titleCol)
        header.addArrangedSubview(spacer)
        header.addArrangedSubview(openBtn)
        header.addArrangedSubview(folderBtn)
        header.addArrangedSubview(urlBtn)
        header.addArrangedSubview(nasBtn)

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
            bg.leadingAnchor.constraint(equalTo: dropHost.leadingAnchor),
            bg.trailingAnchor.constraint(equalTo: dropHost.trailingAnchor),
            bg.topAnchor.constraint(equalTo: dropHost.topAnchor),
            bg.bottomAnchor.constraint(equalTo: dropHost.bottomAnchor),

            logoTile.widthAnchor.constraint(equalToConstant: 62),
            logoTile.heightAnchor.constraint(equalToConstant: 62),
            logoIcon.centerXAnchor.constraint(equalTo: logoTile.centerXAnchor, constant: 2.0),
            logoIcon.centerYAnchor.constraint(equalTo: logoTile.centerYAnchor),

            openBtn.widthAnchor.constraint(equalToConstant: 82),
            openBtn.heightAnchor.constraint(equalToConstant: 32),
            folderBtn.widthAnchor.constraint(equalToConstant: 72),
            folderBtn.heightAnchor.constraint(equalToConstant: 32),
            urlBtn.widthAnchor.constraint(equalToConstant: 64),
            urlBtn.heightAnchor.constraint(equalToConstant: 32),
            nasBtn.widthAnchor.constraint(equalToConstant: 56),
            nasBtn.heightAnchor.constraint(equalToConstant: 32),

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

        for (idx, item) in items.prefix(15).enumerated() {
            let isResumeHero = (idx == 0 && item.position >= 3.0)
            let row = RecentRowButton(
                item: item,
                isResumeHighlight: isResumeHero,
                onClick: { [weak self] path in
                    self?.onOpenPath?(path)
                },
                onRemove: { [weak self] path in
                    HistoryStore.shared.removeItem(path: path)
                    self?.reloadRecentFiles()
                }
            )
            recentStack.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: recentStack.widthAnchor).isActive = true
        }
    }

    @objc private func handleOpenFile() { onOpenFileRequested?() }
    @objc private func handleOpenFolder() { onOpenFolderRequested?() }
    @objc private func handleOpenURL() { onOpenURLRequested?() }
    @objc private func handleOpenNAS() { onOpenNASRequested?() }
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
    private let isResumeHighlight: Bool
    private let onClick: (String) -> Void
    private let onRemove: ((String) -> Void)?
    private var tracking: NSTrackingArea?
    private var isHovered = false
    private let removeBtn = NSButton()

    private var idleBgColor: CGColor {
        isResumeHighlight
            ? NSColor(red: 0.102, green: 0.125, blue: 0.188, alpha: 0.92).cgColor // #1A2030 SURFACE_RESUME
            : NSColor(white: 1.0, alpha: 0.05).cgColor
    }

    private var hoverBgColor: CGColor {
        isResumeHighlight
            ? NSColor(red: 0.122, green: 0.153, blue: 0.220, alpha: 0.96).cgColor // #1F2738 SURFACE_RESUME_HOVER
            : NSColor(white: 1.0, alpha: 0.11).cgColor
    }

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
        layer?.backgroundColor = hoverBgColor
        removeBtn.alphaValue = 0.85
        if !isHovered {
            isHovered = true
            NSCursor.pointingHand.push()
        }
    }

    override func mouseExited(with event: NSEvent) {
        layer?.backgroundColor = idleBgColor
        removeBtn.alphaValue = 0.0
        if isHovered {
            isHovered = false
            NSCursor.pop()
        }
    }

    init(item: HistoryItem, isResumeHighlight: Bool = false, onClick: @escaping (String) -> Void, onRemove: ((String) -> Void)? = nil) {
        self.path = item.path
        self.isResumeHighlight = isResumeHighlight
        self.onClick = onClick
        self.onRemove = onRemove
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = isResumeHighlight ? 10 : 8
        layer?.backgroundColor = idleBgColor
        if isResumeHighlight {
            layer?.borderWidth = 1
            layer?.borderColor = SakerTheme.amber.withAlphaComponent(0.32).cgColor
        }
        translatesAutoresizingMaskIntoConstraints = false

        let icon = NSImageView()
        let falconSym: SakerIcon = isResumeHighlight ? .history : (item.isAudio ? .music : .film)
        icon.image = SakerIcons.image(falconSym, size: 15.0, color: SakerTheme.amber)
        icon.translatesAutoresizingMaskIntoConstraints = false

        let resumeTag = NSTextField(labelWithString: L10n.tr("继续播放", "Resume"))
        resumeTag.font = .systemFont(ofSize: 10.5, weight: .bold)
        resumeTag.textColor = SakerTheme.amber
        resumeTag.isHidden = !isResumeHighlight
        resumeTag.setContentHuggingPriority(.required, for: .horizontal)
        resumeTag.translatesAutoresizingMaskIntoConstraints = false

        let displayTitle: String = {
            let low = item.title.lowercased()
            if item.isAudio, SakerMediaRules.audioExtensions.contains(where: { low.hasSuffix(".\($0)") }) {
                let parsed = SakerMediaRules.parseCleanTitleAndArtist(fromPath: item.path)
                return parsed.artist.isEmpty ? parsed.title : "\(parsed.artist) — \(parsed.title)"
            }
            if !item.isAudio {
                return SakerMediaRules.cleanVideoDisplayTitle(item.title)
            }
            return item.title
        }()
        let titleLbl = NSTextField(labelWithString: displayTitle)
        titleLbl.font = .systemFont(ofSize: 13, weight: isResumeHighlight ? .semibold : .medium)
        titleLbl.textColor = SakerTheme.textPrimary
        titleLbl.lineBreakMode = .byTruncatingMiddle
        titleLbl.translatesAutoresizingMaskIntoConstraints = false

        let timeText = item.position >= 3.0 ? SakerMediaRules.formatTime(item.position) : ""
        let timeLbl = NSTextField(labelWithString: timeText)
        timeLbl.font = .monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        timeLbl.textColor = isResumeHighlight ? SakerTheme.amber.withAlphaComponent(0.88) : SakerTheme.textSecondary
        timeLbl.setContentHuggingPriority(.required, for: .horizontal)
        timeLbl.translatesAutoresizingMaskIntoConstraints = false

        removeBtn.isBordered = false
        removeBtn.bezelStyle = .inline
        removeBtn.title = ""
        removeBtn.image = SakerIcons.image(.close, size: 11.0, color: SakerTheme.textMuted)
        removeBtn.toolTip = L10n.tr("从最近播放移除", "Remove from Recent")
        removeBtn.target = self
        removeBtn.action = #selector(handleRemove)
        removeBtn.alphaValue = 0.0
        removeBtn.translatesAutoresizingMaskIntoConstraints = false

        addSubview(icon)
        addSubview(resumeTag)
        addSubview(titleLbl)
        addSubview(timeLbl)
        addSubview(removeBtn)

        let titleLeading: NSLayoutConstraint = isResumeHighlight
            ? titleLbl.leadingAnchor.constraint(equalTo: resumeTag.trailingAnchor, constant: 8)
            : titleLbl.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 10)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: isResumeHighlight ? 42 : 36),
            icon.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            icon.centerYAnchor.constraint(equalTo: centerYAnchor),
            resumeTag.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 8),
            resumeTag.centerYAnchor.constraint(equalTo: centerYAnchor),
            titleLeading,
            titleLbl.centerYAnchor.constraint(equalTo: centerYAnchor),
            titleLbl.trailingAnchor.constraint(lessThanOrEqualTo: timeLbl.leadingAnchor, constant: -10),
            timeLbl.trailingAnchor.constraint(equalTo: removeBtn.leadingAnchor, constant: -8),
            timeLbl.centerYAnchor.constraint(equalTo: centerYAnchor),
            removeBtn.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            removeBtn.centerYAnchor.constraint(equalTo: centerYAnchor),
            removeBtn.widthAnchor.constraint(equalToConstant: 18),
            removeBtn.heightAnchor.constraint(equalToConstant: 18)
        ])
    }

    required init?(coder: NSCoder) { return nil }

    override func mouseDown(with event: NSEvent) {
        onClick(path)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let m = NSMenu()
        if !path.contains("://") {
            let reveal = NSMenuItem(title: L10n.tr("在 Finder 中显示", "Show in Finder"), action: #selector(handleReveal), keyEquivalent: "")
            reveal.target = self
            m.addItem(reveal)
        }
        let remove = NSMenuItem(title: L10n.tr("从最近播放移除", "Remove from Recent"), action: #selector(handleRemove), keyEquivalent: "")
        remove.target = self
        m.addItem(remove)
        return m
    }

    @objc private func handleReveal() {
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }

    @objc private func handleRemove() {
        onRemove?(path)
    }
}
