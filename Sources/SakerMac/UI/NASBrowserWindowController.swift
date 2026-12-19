import AppKit

/// Darkroom Optical NAS & Network Media Server Browser supporting:
/// 1. Mounted macOS SMB/NFS/External Volumes (`/Volumes/*`) with instant folder drill-down
/// 2. WebDAV (`PROPFIND`) servers with Basic Auth
/// 3. Jellyfin / Emby REST media libraries with direct static streaming
public final class NASBrowserWindowController: NSWindowController {
    public var onOpenMediaPath: ((String) -> Void)?

    private let sidebarStack = NSStackView()
    private let listStack = NSStackView()
    private let pathLabel = NSTextField(labelWithString: "")
    private let backBtn = NSButton()
    private let statusLabel = NSTextField(labelWithString: "")

    private var pathHistory: [(label: String, pathOrURL: String, server: SavedMediaServer?)] = []
    private var activeServer: SavedMediaServer?

    public init() {
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 760, height: 500),
            styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.title = L10n.tr("NAS 与网络媒体库", "NAS & Network Media")
        win.titlebarAppearsTransparent = true
        win.appearance = NSAppearance(named: .darkAqua)
        win.backgroundColor = SakerTheme.canvasVoid
        win.minSize = NSSize(width: 580, height: 380)
        win.center()
        super.init(window: win)
        buildUI()
        refreshSources()
    }

    required init?(coder: NSCoder) { return nil }

    private func buildUI() {
        guard let win = window else { return }
        let root = DarkroomSurfaceView()
        root.translatesAutoresizingMaskIntoConstraints = false

        // Left sidebar: Mounted Volumes + Saved WebDAV/Jellyfin Servers
        let leftPane = NSView()
        leftPane.wantsLayer = true
        leftPane.layer?.backgroundColor = SakerTheme.obsidian.cgColor
        leftPane.layer?.borderWidth = 1
        leftPane.layer?.borderColor = SakerTheme.borderHairline.cgColor
        leftPane.layer?.cornerRadius = 10
        leftPane.translatesAutoresizingMaskIntoConstraints = false

        let srcHeader = NSTextField(labelWithString: L10n.tr("网络卷与服务器", "Volumes & Servers"))
        srcHeader.font = .systemFont(ofSize: 12, weight: .semibold)
        srcHeader.textColor = SakerTheme.amber
        srcHeader.translatesAutoresizingMaskIntoConstraints = false

        sidebarStack.orientation = .vertical
        sidebarStack.alignment = .leading
        sidebarStack.spacing = 6
        sidebarStack.translatesAutoresizingMaskIntoConstraints = false

        let addBtn = SakerTheme.pillButton(
            title: L10n.tr("+ 添加 WebDAV / Jellyfin", "+ Add WebDAV / Jellyfin"),
            accent: false,
            target: self,
            action: #selector(handleAddServer)
        )
        addBtn.translatesAutoresizingMaskIntoConstraints = false

        leftPane.addSubview(srcHeader)
        leftPane.addSubview(sidebarStack)
        leftPane.addSubview(addBtn)

        // Right browser pane
        let rightPane = NSView()
        rightPane.wantsLayer = true
        rightPane.layer?.backgroundColor = SakerTheme.surfaceSlate.cgColor
        rightPane.layer?.borderWidth = 1
        rightPane.layer?.borderColor = SakerTheme.borderHairline.cgColor
        rightPane.layer?.cornerRadius = 10
        rightPane.translatesAutoresizingMaskIntoConstraints = false

        backBtn.title = L10n.tr("← 返回上级", "← Up")
        backBtn.isBordered = false
        backBtn.font = .systemFont(ofSize: 12, weight: .semibold)
        backBtn.contentTintColor = SakerTheme.amber
        backBtn.target = self
        backBtn.action = #selector(handleGoUp)
        backBtn.isHidden = true
        backBtn.translatesAutoresizingMaskIntoConstraints = false

        pathLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        pathLabel.textColor = SakerTheme.textPrimary
        pathLabel.lineBreakMode = .byTruncatingMiddle
        pathLabel.translatesAutoresizingMaskIntoConstraints = false

        statusLabel.font = .systemFont(ofSize: 11.5)
        statusLabel.textColor = SakerTheme.textSecondary
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        listStack.orientation = .vertical
        listStack.alignment = .leading
        listStack.spacing = 4
        listStack.translatesAutoresizingMaskIntoConstraints = false

        let doc = FlippedView()
        doc.translatesAutoresizingMaskIntoConstraints = false
        doc.addSubview(listStack)

        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.borderType = .noBorder
        scroll.documentView = doc
        scroll.translatesAutoresizingMaskIntoConstraints = false

        rightPane.addSubview(backBtn)
        rightPane.addSubview(pathLabel)
        rightPane.addSubview(statusLabel)
        rightPane.addSubview(scroll)

        root.addSubview(leftPane)
        root.addSubview(rightPane)
        win.contentView = root

        NSLayoutConstraint.activate([
            leftPane.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 18),
            leftPane.topAnchor.constraint(equalTo: root.topAnchor, constant: 42),
            leftPane.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -18),
            leftPane.widthAnchor.constraint(equalToConstant: 218),

            srcHeader.leadingAnchor.constraint(equalTo: leftPane.leadingAnchor, constant: 14),
            srcHeader.topAnchor.constraint(equalTo: leftPane.topAnchor, constant: 12),

            sidebarStack.leadingAnchor.constraint(equalTo: leftPane.leadingAnchor, constant: 10),
            sidebarStack.trailingAnchor.constraint(equalTo: leftPane.trailingAnchor, constant: -10),
            sidebarStack.topAnchor.constraint(equalTo: srcHeader.bottomAnchor, constant: 10),

            addBtn.leadingAnchor.constraint(equalTo: leftPane.leadingAnchor, constant: 12),
            addBtn.trailingAnchor.constraint(equalTo: leftPane.trailingAnchor, constant: -12),
            addBtn.bottomAnchor.constraint(equalTo: leftPane.bottomAnchor, constant: -12),
            addBtn.heightAnchor.constraint(equalToConstant: 30),

            rightPane.leadingAnchor.constraint(equalTo: leftPane.trailingAnchor, constant: 14),
            rightPane.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
            rightPane.topAnchor.constraint(equalTo: root.topAnchor, constant: 42),
            rightPane.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -18),

            backBtn.leadingAnchor.constraint(equalTo: rightPane.leadingAnchor, constant: 14),
            backBtn.topAnchor.constraint(equalTo: rightPane.topAnchor, constant: 12),

            pathLabel.leadingAnchor.constraint(equalTo: backBtn.trailingAnchor, constant: 10),
            pathLabel.trailingAnchor.constraint(equalTo: rightPane.trailingAnchor, constant: -14),
            pathLabel.centerYAnchor.constraint(equalTo: backBtn.centerYAnchor),

            statusLabel.leadingAnchor.constraint(equalTo: rightPane.leadingAnchor, constant: 14),
            statusLabel.topAnchor.constraint(equalTo: backBtn.bottomAnchor, constant: 6),

            scroll.leadingAnchor.constraint(equalTo: rightPane.leadingAnchor, constant: 10),
            scroll.trailingAnchor.constraint(equalTo: rightPane.trailingAnchor, constant: -10),
            scroll.topAnchor.constraint(equalTo: statusLabel.bottomAnchor, constant: 8),
            scroll.bottomAnchor.constraint(equalTo: rightPane.bottomAnchor, constant: -10),

            doc.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            listStack.leadingAnchor.constraint(equalTo: doc.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: doc.trailingAnchor),
            listStack.topAnchor.constraint(equalTo: doc.topAnchor),
            listStack.bottomAnchor.constraint(equalTo: doc.bottomAnchor)
        ])
    }

    public func refreshSources() {
        for v in sidebarStack.arrangedSubviews {
            sidebarStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        let volumes = MediaServerClient.shared.listMountedVolumes()
        for vol in volumes {
            let btn = makeRowButton(title: "⛁ \(vol.name)", subtitle: vol.subtitle) { [weak self] in
                self?.openMountedFolder(vol.pathOrURL, title: vol.name, push: false)
            }
            sidebarStack.addArrangedSubview(btn)
            btn.widthAnchor.constraint(equalTo: sidebarStack.widthAnchor).isActive = true
        }
        for srv in MediaServerClient.shared.savedServers() {
            let tag = srv.kind == .jellyfin ? "Jellyfin" : "WebDAV"
            let btn = makeRowButton(title: "☁ \(srv.name)", subtitle: tag) { [weak self] in
                self?.openSavedServer(srv)
            }
            sidebarStack.addArrangedSubview(btn)
            btn.widthAnchor.constraint(equalTo: sidebarStack.widthAnchor).isActive = true
        }
        if let first = volumes.first {
            openMountedFolder(first.pathOrURL, title: first.name, push: false)
        } else {
            pathLabel.stringValue = L10n.tr("未检测到挂载卷", "No Mounted Volumes")
            statusLabel.stringValue = L10n.tr("请点击左下角添加 WebDAV / Jellyfin 服务器，或在 Finder 中连接 SMB NAS。", "Add a WebDAV / Jellyfin server below or mount an SMB share in Finder.")
        }
    }

    private func openMountedFolder(_ path: String, title: String, push: Bool) {
        activeServer = nil
        if push {
            pathHistory.append((title, path, nil))
        } else {
            pathHistory = [(title, path, nil)]
        }
        backBtn.isHidden = pathHistory.count <= 1
        pathLabel.stringValue = path
        statusLabel.stringValue = L10n.tr("正在读取目录…", "Loading directory…")
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let entries = MediaServerClient.shared.listDirectory(path: path)
            DispatchQueue.main.async {
                self?.renderEntries(entries)
            }
        }
    }

    private func openSavedServer(_ server: SavedMediaServer, subURL: String? = nil, push: Bool = false) {
        activeServer = server
        let target = subURL ?? server.baseURL
        if push {
            pathHistory.append((server.name, target, server))
        } else {
            pathHistory = [(server.name, target, server)]
        }
        backBtn.isHidden = pathHistory.count <= 1
        pathLabel.stringValue = target
        statusLabel.stringValue = L10n.tr("正在连接服务器…", "Connecting to server…")
        if server.kind == .jellyfin {
            MediaServerClient.shared.fetchJellyfinItems(server: server) { [weak self] res in
                switch res {
                case .success(let items): self?.renderEntries(items)
                case .failure(let err): self?.statusLabel.stringValue = err.localizedDescription
                }
            }
        } else {
            MediaServerClient.shared.fetchWebDAVDirectory(server: server, subPath: subURL) { [weak self] res in
                switch res {
                case .success(let items): self?.renderEntries(items)
                case .failure(let err): self?.statusLabel.stringValue = err.localizedDescription
                }
            }
        }
    }

    private func renderEntries(_ entries: [RemoteMediaEntry]) {
        for v in listStack.arrangedSubviews {
            listStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        statusLabel.stringValue = L10n.tr("共 \(entries.count) 项", "\(entries.count) items")
        for item in entries {
            let prefix = item.isDirectory ? "▸ " : "▶ "
            let btn = makeRowButton(title: "\(prefix)\(item.name)", subtitle: item.subtitle) { [weak self] in
                guard let self else { return }
                if item.isDirectory {
                    if let srv = self.activeServer {
                        self.openSavedServer(srv, subURL: item.pathOrURL, push: true)
                    } else {
                        self.openMountedFolder(item.pathOrURL, title: item.name, push: true)
                    }
                } else {
                    self.onOpenMediaPath?(item.pathOrURL)
                    self.window?.orderOut(nil)
                }
            }
            listStack.addArrangedSubview(btn)
            btn.widthAnchor.constraint(equalTo: listStack.widthAnchor).isActive = true
        }
    }

    private func makeRowButton(title: String, subtitle: String, onClick: @escaping () -> Void) -> NSView {
        let row = NASRowButton(title: title, subtitle: subtitle, onClick: onClick)
        return row
    }

    @objc private func handleGoUp() {
        guard pathHistory.count > 1 else { return }
        pathHistory.removeLast()
        if let prev = pathHistory.last {
            if let srv = prev.server {
                openSavedServer(srv, subURL: prev.pathOrURL, push: false)
            } else {
                openMountedFolder(prev.pathOrURL, title: prev.label, push: false)
            }
        }
    }

    @objc private func handleAddServer() {
        let alert = NSAlert()
        alert.messageText = L10n.tr("添加 WebDAV / Jellyfin 服务器", "Add WebDAV / Jellyfin Server")
        alert.informativeText = L10n.tr("输入服务器类型、名称、地址和凭证（Jellyfin 填 API Key）：", "Enter server kind, name, URL, and credentials:")
        alert.addButton(withTitle: L10n.tr("保存", "Save"))
        alert.addButton(withTitle: L10n.tr("取消", "Cancel"))

        let container = NSStackView()
        container.orientation = .vertical
        container.spacing = 8
        container.frame = NSRect(x: 0, y: 0, width: 340, height: 134)

        let kindSeg = NSSegmentedControl(labels: ["WebDAV", "Jellyfin / Emby"], trackingMode: .selectOne, target: nil, action: nil)
        kindSeg.selectedSegment = 0
        let nameField = NSTextField(frame: NSRect(x: 0, y: 0, width: 340, height: 24))
        nameField.placeholderString = L10n.tr("服务器名称（如：家庭 NAS）", "Display Name (e.g. Home NAS)")
        let urlField = NSTextField(frame: NSRect(x: 0, y: 0, width: 340, height: 24))
        urlField.placeholderString = "http://192.168.1.10:8096"
        let userField = NSTextField(frame: NSRect(x: 0, y: 0, width: 340, height: 24))
        userField.placeholderString = L10n.tr("用户名（Jellyfin 可留空）", "Username (optional for Jellyfin)")
        let passField = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 340, height: 24))
        passField.placeholderString = L10n.tr("密码或 Jellyfin API Token", "Password or Jellyfin API Token")

        [kindSeg, nameField, urlField, userField, passField].forEach { container.addArrangedSubview($0) }
        alert.accessoryView = container

        if alert.runModal() == .alertFirstButtonReturn {
            let urlStr = urlField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !urlStr.isEmpty else { return }
            let kind: MediaServerKind = (kindSeg.selectedSegment == 1) ? .jellyfin : .webdav
            let name = nameField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            let srv = SavedMediaServer(
                id: UUID().uuidString,
                name: name.isEmpty ? urlStr : name,
                kind: kind,
                baseURL: urlStr,
                username: userField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
                tokenOrPassword: passField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            )
            MediaServerClient.shared.addServer(srv)
            refreshSources()
            openSavedServer(srv)
        }
    }
}

private final class NASRowButton: NSView {
    private let onClick: () -> Void
    private var isHovered = false
    private var tracking: NSTrackingArea?

    init(title: String, subtitle: String, onClick: @escaping () -> Void) {
        self.onClick = onClick
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 6
        translatesAutoresizingMaskIntoConstraints = false

        let tLbl = NSTextField(labelWithString: title)
        tLbl.font = .systemFont(ofSize: 12.5, weight: .medium)
        tLbl.textColor = SakerTheme.textPrimary
        tLbl.lineBreakMode = .byTruncatingMiddle
        tLbl.translatesAutoresizingMaskIntoConstraints = false

        let sLbl = NSTextField(labelWithString: subtitle)
        sLbl.font = .monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
        sLbl.textColor = SakerTheme.textMuted
        sLbl.translatesAutoresizingMaskIntoConstraints = false

        addSubview(tLbl)
        addSubview(sLbl)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 32),
            tLbl.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            tLbl.centerYAnchor.constraint(equalTo: centerYAnchor),
            tLbl.trailingAnchor.constraint(lessThanOrEqualTo: sLbl.leadingAnchor, constant: -8),
            sLbl.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            sLbl.centerYAnchor.constraint(equalTo: centerYAnchor)
        ])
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
        layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        layer?.backgroundColor = NSColor.clear.cgColor
    }

    override func mouseDown(with event: NSEvent) {
        onClick()
    }
}
