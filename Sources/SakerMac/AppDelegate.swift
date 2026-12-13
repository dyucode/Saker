import AppKit

public final class AppDelegate: NSObject, NSApplicationDelegate {
    private var welcomeController: WelcomeWindowController?
    private var playerController: PlayerWindowController?
    private var pendingOpenURLs: [URL] = []

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.appearance = NSAppearance(named: .darkAqua)
        buildMainMenu()

        if let first = pendingOpenURLs.first {
            pendingOpenURLs.removeAll()
            openMediaPath(first.path)
        } else if let cliArg = CommandLine.arguments.dropFirst().first(where: { !$0.hasPrefix("-") }) {
            // Filter out macOS LaunchServices flags like `-psn_0_...` or `-NS*`
            openMediaPath(cliArg)
        } else {
            showWelcome()
        }
    }

    public func application(_ application: NSApplication, open urls: [URL]) {
        guard let first = urls.first else { return }
        if NSApp.isRunning {
            openMediaPath(first.path)
        } else {
            pendingOpenURLs.append(contentsOf: urls)
        }
    }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            showWelcome()
        }
        return true
    }

    public func applicationWillTerminate(_ notification: Notification) {
        playerController?.saveProgress()
        playerController?.teardownEngine()
    }

    // MARK: - Window Coordination

    public func showWelcome() {
        if welcomeController == nil {
            let wc = WelcomeWindowController()
            wc.onOpenFileRequested = { [weak self] in self?.promptOpenFile() }
            wc.onOpenURLRequested = { [weak self] in self?.promptOpenURL() }
            wc.onOpenPath = { [weak self] path in self?.openMediaPath(path) }
            welcomeController = wc
        }
        welcomeController?.reloadRecentFiles()
        welcomeController?.showWindow(nil)
        welcomeController?.window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    public func openMediaPath(_ path: String) {
        // Guard against missing local files (e.g. disconnected NAS or deleted recent entry)
        if !path.contains("://") && !FileManager.default.fileExists(atPath: path) {
            let alert = NSAlert()
            alert.alertStyle = .warning
            alert.messageText = L10n.tr("无法打开文件", "Unable to Open File")
            alert.informativeText = L10n.tr(
                "文件不存在或网络磁盘未连接：\n\(path)",
                "The file does not exist or its network volume is disconnected:\n\(path)"
            )
            alert.addButton(withTitle: L10n.tr("好", "OK"))
            alert.runModal()
            return
        }

        welcomeController?.window?.orderOut(nil)
        if playerController == nil {
            let pc = PlayerWindowController()
            pc.onReturnToWelcome = { [weak self] in self?.showWelcome() }
            playerController = pc
        }
        playerController?.openMedia(path: path)
    }

    // MARK: - Native File / URL Dialogs

    @objc public func promptOpenFile() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = L10n.tr("播放", "Play")
        if panel.runModal() == .OK, let url = panel.url {
            openMediaPath(url.path)
        }
    }

    @objc public func promptOpenURL() {
        let alert = NSAlert()
        alert.messageText = L10n.tr("打开网络串流链接", "Open Network Stream URL")
        alert.informativeText = L10n.tr(
            "输入 HTTP、HTTPS、RTSP、HLS (.m3u8) 或 SMB 链接：",
            "Enter an HTTP, HTTPS, RTSP, HLS (.m3u8), or SMB URL:"
        )
        alert.addButton(withTitle: L10n.tr("打开", "Open"))
        alert.addButton(withTitle: L10n.tr("取消", "Cancel"))
        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 340, height: 24))
        input.placeholderString = "https://..."
        alert.accessoryView = input
        alert.window.initialFirstResponder = input
        if alert.runModal() == .alertFirstButtonReturn {
            let raw = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !raw.isEmpty {
                openMediaPath(raw)
            }
        }
    }

    // MARK: - Native macOS Menu Bar (IINA-style, with standard Edit menu so Cmd+C/V/A work!)

    private func buildMainMenu() {
        let mainMenu = NSMenu()

        // 1. App Menu
        let appItem = NSMenuItem()
        let appMenu = NSMenu(title: "Saker")
        appMenu.addItem(withTitle: L10n.tr("关于 Saker", "About Saker"), action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: L10n.tr("隐藏 Saker", "Hide Saker"), action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: L10n.tr("退出 Saker", "Quit Saker"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        // 2. File Menu
        let fileItem = NSMenuItem()
        let fileMenu = NSMenu(title: L10n.tr("文件", "File"))
        fileMenu.addItem(withTitle: L10n.tr("打开文件…", "Open File…"), action: #selector(promptOpenFile), keyEquivalent: "o")
        let urlItem = NSMenuItem(title: L10n.tr("打开链接…", "Open URL…"), action: #selector(promptOpenURL), keyEquivalent: "O")
        urlItem.keyEquivalentModifierMask = [.command, .shift]
        fileMenu.addItem(urlItem)
        fileMenu.addItem(.separator())
        fileMenu.addItem(withTitle: L10n.tr("返回欢迎页", "Back to Welcome"), action: #selector(menuBackToWelcome), keyEquivalent: "")
        fileMenu.addItem(withTitle: L10n.tr("关闭窗口", "Close Window"), action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        fileItem.submenu = fileMenu
        mainMenu.addItem(fileItem)

        // 3. Standard Edit Menu (REQUIRED on macOS so Cmd+V Paste & Cmd+A Select All work in text fields!)
        let editItem = NSMenuItem()
        let editMenu = NSMenu(title: L10n.tr("编辑", "Edit"))
        editMenu.addItem(withTitle: L10n.tr("剪切", "Cut"), action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: L10n.tr("拷贝", "Copy"), action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: L10n.tr("粘贴", "Paste"), action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: L10n.tr("全选", "Select All"), action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu
        mainMenu.addItem(editItem)

        // 4. Playback Menu (no Cmd+Space Spotlight collision & no Cmd+A collision!)
        let playItem = NSMenuItem()
        let playMenu = NSMenu(title: L10n.tr("播放", "Playback"))
        playMenu.addItem(withTitle: L10n.tr("播放 / 暂停", "Play / Pause"), action: #selector(menuTogglePause), keyEquivalent: "")
        playMenu.addItem(withTitle: L10n.tr("快进 10 秒", "Seek Forward 10s"), action: #selector(menuSeekFwd), keyEquivalent: "")
        playMenu.addItem(withTitle: L10n.tr("快退 10 秒", "Seek Backward 10s"), action: #selector(menuSeekBack), keyEquivalent: "")
        playMenu.addItem(.separator())
        let subItem = NSMenuItem(title: L10n.tr("字幕设置", "Subtitles"), action: #selector(menuOpenSubtitles), keyEquivalent: "s")
        subItem.keyEquivalentModifierMask = [.command, .shift]
        playMenu.addItem(subItem)
        let avItem = NSMenuItem(title: L10n.tr("音视频设置", "Audio & Video"), action: #selector(menuOpenAV), keyEquivalent: "v")
        avItem.keyEquivalentModifierMask = [.command, .shift]
        playMenu.addItem(avItem)
        let listItem = NSMenuItem(title: L10n.tr("播放列表与章节", "Playlist & Chapters"), action: #selector(menuOpenPlaylist), keyEquivalent: "l")
        listItem.keyEquivalentModifierMask = [.command, .shift]
        playMenu.addItem(listItem)
        playMenu.addItem(.separator())
        playMenu.addItem(withTitle: L10n.tr("极客统计信息 (I)", "Stats for Nerds (I)"), action: #selector(menuToggleStats), keyEquivalent: "i")
        playItem.submenu = playMenu
        mainMenu.addItem(playItem)

        // 5. Window Menu
        let winItem = NSMenuItem()
        let winMenu = NSMenu(title: L10n.tr("窗口", "Window"))
        winMenu.addItem(withTitle: L10n.tr("切换全屏", "Toggle Fullscreen"), action: #selector(menuFullscreen), keyEquivalent: "f")
        winMenu.addItem(withTitle: L10n.tr("画中画", "Picture in Picture"), action: #selector(menuPiP), keyEquivalent: "p")
        winMenu.addItem(.separator())
        winMenu.addItem(withTitle: L10n.tr("最小化", "Minimize"), action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        winItem.submenu = winMenu
        mainMenu.addItem(winItem)

        NSApp.mainMenu = mainMenu
    }

    @objc private func menuBackToWelcome() { playerController?.handleBackToWelcome() }
    @objc private func menuTogglePause() { playerController?.togglePause() }
    @objc private func menuSeekFwd() { playerController?.seekRelative(10) }
    @objc private func menuSeekBack() { playerController?.seekRelative(-10) }
    @objc private func menuOpenSubtitles() { playerController?.toggleInspector(tab: 0) }
    @objc private func menuOpenAV() { playerController?.toggleInspector(tab: 1) }
    @objc private func menuOpenPlaylist() { playerController?.toggleInspector(tab: 2) }
    @objc private func menuToggleStats() { playerController?.toggleStatsOverlay() }
    @objc private func menuFullscreen() { playerController?.toggleFullscreen() }
    @objc private func menuPiP() { playerController?.togglePiP() }
}
