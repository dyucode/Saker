import AppKit

public final class AppDelegate: NSObject, NSApplicationDelegate {
    private let openIOQueue = DispatchQueue(label: "saker.app.open", qos: .userInitiated)
    private var welcomeController: WelcomeWindowController?
    private var playerController: PlayerWindowController?
    private var preferencesController: PreferencesWindowController?
    private var nasBrowserController: NASBrowserWindowController?
    private var pendingOpenURLs: [URL] = []

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.appearance = NSAppearance(named: .darkAqua)
        buildMainMenu()

        if !pendingOpenURLs.isEmpty {
            let urls = pendingOpenURLs
            pendingOpenURLs.removeAll()
            openMediaURLs(urls)
        } else {
            // Filter out macOS LaunchServices / XCTest flags like `-psn_0_...` or `-NS*`
            let cliPaths = CommandLine.arguments.dropFirst().filter { !$0.hasPrefix("-") }
            if !cliPaths.isEmpty {
                openMediaPaths(cliPaths)
            } else {
                showWelcome()
            }
        }
    }

    public func application(_ application: NSApplication, open urls: [URL]) {
        guard !urls.isEmpty else { return }
        if NSApp.isRunning {
            openMediaURLs(urls)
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
            wc.onOpenFolderRequested = { [weak self] in self?.promptOpenFolder() }
            wc.onOpenURLRequested = { [weak self] in self?.promptOpenURL() }
            wc.onOpenNASRequested = { [weak self] in self?.showNASBrowser() }
            wc.onOpenPath = { [weak self] path in self?.openMediaPath(path) }
            wc.onOpenURLs = { [weak self] urls in self?.openMediaURLs(urls) }
            welcomeController = wc
        }
        welcomeController?.reloadRecentFiles()
        welcomeController?.showWindow(nil)
        welcomeController?.window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc public func showNASBrowser() {
        if nasBrowserController == nil {
            let nb = NASBrowserWindowController()
            nb.onOpenMediaPath = { [weak self] path in
                self?.openMediaPath(path)
            }
            nasBrowserController = nb
        }
        nasBrowserController?.refreshSources()
        nasBrowserController?.showWindow(nil)
        nasBrowserController?.window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc public func showPreferences() {
        if preferencesController == nil {
            let pref = PreferencesWindowController()
            pref.onPreferencesChanged = { [weak self] in
                self?.playerController?.applyUpdatedPreferences()
            }
            pref.onRendererPreferenceChanged = { [weak self] preferMetal in
                self?.playerController?.setMetalRendererEnabled(preferMetal)
            }
            pref.onHistoryCleared = { [weak self] in
                self?.welcomeController?.reloadRecentFiles()
            }
            pref.onLanguageChanged = { [weak self] in
                self?.buildMainMenu()
                self?.welcomeController?.reloadRecentFiles()
            }
            pref.isStatsVisibleProvider = { [weak self] in
                self?.playerController?.isStatsOverlayVisible ?? false
            }
            pref.onToggleStatsOverlay = { [weak self] visible in
                self?.playerController?.setStatsOverlayVisible(visible)
            }
            preferencesController = pref
        }
        preferencesController?.refresh()
        preferencesController?.showWindow(nil)
        preferencesController?.window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    public func openMediaURLs(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        let subURLs = urls.filter { SakerMediaRules.isSubtitlePath($0.path) }
        let mediaCandidates = urls.filter { !SakerMediaRules.isSubtitlePath($0.path) }

        if !subURLs.isEmpty && mediaCandidates.isEmpty {
            // Route dropped/selected subtitle files to the active player instead of opening `.srt` as media!
            for sub in subURLs {
                playerController?.addExternalSubtitle(sub.path)
            }
            return
        }

        openIOQueue.async { [weak self] in
            let expanded = SakerMediaRules.expandMediaURLs(mediaCandidates)
            DispatchQueue.main.async {
                guard let self else { return }
                if !expanded.isEmpty {
                    self.openMediaPaths(expanded)
                    for sub in subURLs {
                        self.playerController?.addExternalSubtitle(sub.path)
                    }
                } else if let first = mediaCandidates.first, !first.isFileURL {
                    self.openMediaPath(first.absoluteString)
                }
            }
        }
    }

    public func openMediaPaths(_ paths: [String]) {
        let clean = paths.filter { !SakerMediaRules.isSubtitlePath($0) }
        for sub in paths where SakerMediaRules.isSubtitlePath(sub) {
            playerController?.addExternalSubtitle(sub)
        }
        guard let first = clean.first else { return }
        if clean.count == 1 && !first.contains("://") {
            openIOQueue.async { [weak self] in
                var isDir: ObjCBool = false
                if FileManager.default.fileExists(atPath: first, isDirectory: &isDir), isDir.boolValue {
                    let expanded = SakerMediaRules.expandMediaURLs([URL(fileURLWithPath: first)])
                    DispatchQueue.main.async {
                        guard let self else { return }
                        if !expanded.isEmpty {
                            self.openMediaPath(expanded[0], explicitPlaylist: expanded.count > 1 ? expanded : nil)
                        }
                    }
                } else {
                    DispatchQueue.main.async {
                        self?.openMediaPath(first)
                    }
                }
            }
            return
        }
        openMediaPath(first, explicitPlaylist: clean.count > 1 ? clean : nil)
    }

    public func openMediaPath(_ path: String, explicitPlaylist: [String]? = nil) {
        if SakerMediaRules.isSubtitlePath(path) {
            playerController?.addExternalSubtitle(path)
            return
        }
        welcomeController?.window?.orderOut(nil)
        if playerController == nil {
            let pc = PlayerWindowController()
            pc.onReturnToWelcome = { [weak self] in self?.showWelcome() }
            playerController = pc
        }
        playerController?.openMedia(path: path, explicitPlaylist: explicitPlaylist)
    }

    // MARK: - Native File / Folder / URL Dialogs

    @objc public func promptOpenFile() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.prompt = L10n.tr("播放", "Play")
        if panel.runModal() == .OK, !panel.urls.isEmpty {
            openMediaURLs(panel.urls)
        }
    }

    @objc public func promptOpenFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.prompt = L10n.tr("播放文件夹", "Play Folder")
        if panel.runModal() == .OK, !panel.urls.isEmpty {
            openMediaURLs(panel.urls)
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

    // MARK: - Native macOS Menu Bar (IINA-parity with Settings Cmd+, Edit menu, and Playback/Window controls)

    private func makeDelegateMenuItem(
        title: String,
        action: Selector,
        keyEquivalent: String,
        modifiers: NSEvent.ModifierFlags? = nil
    ) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: keyEquivalent)
        item.target = self
        if let modifiers {
            item.keyEquivalentModifierMask = modifiers
        }
        return item
    }

    private func buildMainMenu() {
        let mainMenu = NSMenu()

        // 1. App Menu
        let appItem = NSMenuItem()
        let appMenu = NSMenu(title: "Saker")
        appMenu.addItem(withTitle: L10n.tr("关于 Saker", "About Saker"), action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(makeDelegateMenuItem(title: L10n.tr("偏好设置…", "Settings…"), action: #selector(showPreferences), keyEquivalent: ","))
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: L10n.tr("隐藏 Saker", "Hide Saker"), action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: L10n.tr("退出 Saker", "Quit Saker"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        // 2. File Menu
        let fileItem = NSMenuItem()
        let fileMenu = NSMenu(title: L10n.tr("文件", "File"))
        fileMenu.addItem(makeDelegateMenuItem(title: L10n.tr("打开文件…", "Open File…"), action: #selector(promptOpenFile), keyEquivalent: "o"))
        fileMenu.addItem(makeDelegateMenuItem(title: L10n.tr("打开文件夹…", "Open Folder…"), action: #selector(promptOpenFolder), keyEquivalent: "o", modifiers: [.command, .option]))
        fileMenu.addItem(makeDelegateMenuItem(title: L10n.tr("打开链接…", "Open URL…"), action: #selector(promptOpenURL), keyEquivalent: "O", modifiers: [.command, .shift]))
        fileMenu.addItem(.separator())
        fileMenu.addItem(makeDelegateMenuItem(title: L10n.tr("保存视频截图", "Save Screenshot"), action: #selector(menuTakeScreenshot), keyEquivalent: "s"))
        fileMenu.addItem(.separator())
        fileMenu.addItem(makeDelegateMenuItem(title: L10n.tr("返回欢迎页", "Back to Welcome"), action: #selector(menuBackToWelcome), keyEquivalent: ""))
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

        // 4. View Menu (Standard Apple HIG home for Stats for Nerds, Inspector, Fullscreen & Zoom)
        let viewItem = NSMenuItem()
        let viewMenu = NSMenu(title: L10n.tr("视图", "View"))
        viewMenu.addItem(makeDelegateMenuItem(title: L10n.tr("极客统计 / 音频信号链路", "Stats for Nerds / Signal Path"), action: #selector(menuToggleStats), keyEquivalent: "i", modifiers: [.command]))
        viewMenu.addItem(.separator())
        viewMenu.addItem(makeDelegateMenuItem(title: L10n.tr("字幕检查器", "Subtitles Inspector"), action: #selector(menuOpenSubtitles), keyEquivalent: "s", modifiers: [.command, .shift]))
        viewMenu.addItem(makeDelegateMenuItem(title: L10n.tr("音视频与均衡器检查器", "Audio, Video & PEQ Inspector"), action: #selector(menuOpenAV), keyEquivalent: "v", modifiers: [.command, .shift]))
        viewMenu.addItem(makeDelegateMenuItem(title: L10n.tr("播放列表、章节与 CUE", "Playlist, Chapters & CUE"), action: #selector(menuOpenPlaylist), keyEquivalent: "l", modifiers: [.command, .shift]))
        viewMenu.addItem(.separator())
        viewMenu.addItem(makeDelegateMenuItem(title: L10n.tr("进入 / 退出全屏", "Toggle Fullscreen"), action: #selector(menuFullscreen), keyEquivalent: "f", modifiers: [.command, .control]))
        viewMenu.addItem(makeDelegateMenuItem(title: L10n.tr("悬浮小窗 (跨桌面)", "Floating Mini-Player"), action: #selector(menuPiP), keyEquivalent: "p", modifiers: [.command, .option]))
        viewItem.submenu = viewMenu
        mainMenu.addItem(viewItem)

        // 5. Playback Menu
        let playItem = NSMenuItem()
        let playMenu = NSMenu(title: L10n.tr("播放", "Playback"))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("播放 / 暂停", "Play / Pause"), action: #selector(menuTogglePause), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("快进 10 秒", "Seek Forward 10s"), action: #selector(menuSeekFwd), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("快退 10 秒", "Seek Backward 10s"), action: #selector(menuSeekBack), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("上一曲 / 上一集", "Previous Track / Episode"), action: #selector(menuPrevTrack), keyEquivalent: "\u{F702}", modifiers: [.command]))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("下一曲 / 下一集", "Next Track / Episode"), action: #selector(menuNextTrack), keyEquivalent: "\u{F703}", modifiers: [.command]))
        playMenu.addItem(.separator())
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("切换音轨", "Cycle Audio Track"), action: #selector(menuCycleAudio), keyEquivalent: "a", modifiers: [.control]))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("切换字幕", "Cycle Subtitle Track"), action: #selector(menuCycleSub), keyEquivalent: "s", modifiers: [.control]))
        playMenu.addItem(.separator())
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("下一帧 (.)", "Step Forward Frame (.)"), action: #selector(menuFrameStepFwd), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("上一帧 (,)", "Step Backward Frame (,)"), action: #selector(menuFrameStepBack), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("设置 / 清除 A-B 循环 (B)", "Cycle A-B Loop (B)"), action: #selector(menuABLoop), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("切换画面比例 (A)", "Cycle Aspect Ratio (A)"), action: #selector(menuCycleAspect), keyEquivalent: ""))
        playMenu.addItem(makeDelegateMenuItem(title: L10n.tr("顺时针旋转 90° (R)", "Rotate 90° Clockwise (R)"), action: #selector(menuRotateVideo), keyEquivalent: ""))
        playItem.submenu = playMenu
        mainMenu.addItem(playItem)

        // 6. Window Menu
        let winItem = NSMenuItem()
        let winMenu = NSMenu(title: L10n.tr("窗口", "Window"))
        winMenu.addItem(makeDelegateMenuItem(title: L10n.tr("欢迎中心", "Welcome Hub"), action: #selector(menuShowWelcome), keyEquivalent: "0", modifiers: [.command, .shift]))
        winMenu.addItem(.separator())
        winMenu.addItem(makeDelegateMenuItem(title: L10n.tr("视频尺寸 50%", "Half Size (50%)"), action: #selector(menuZoomHalf), keyEquivalent: "0"))
        winMenu.addItem(makeDelegateMenuItem(title: L10n.tr("视频原始尺寸 100%", "Actual Size (100%)"), action: #selector(menuZoomActual), keyEquivalent: "1"))
        winMenu.addItem(makeDelegateMenuItem(title: L10n.tr("视频双倍尺寸 200%", "Double Size (200%)"), action: #selector(menuZoomDouble), keyEquivalent: "2"))
        winMenu.addItem(.separator())
        winMenu.addItem(withTitle: L10n.tr("最小化", "Minimize"), action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        winItem.submenu = winMenu
        mainMenu.addItem(winItem)

        NSApp.mainMenu = mainMenu
        NSApp.windowsMenu = winMenu
    }

    @objc private func menuShowWelcome() { showWelcome() }

    @objc private func menuBackToWelcome() { playerController?.handleBackToWelcome() }
    @objc private func menuTogglePause() { playerController?.togglePause() }
    @objc private func menuSeekFwd() { playerController?.seekRelative(10) }
    @objc private func menuSeekBack() { playerController?.seekRelative(-10) }
    @objc private func menuPrevTrack() { playerController?.playPlaylistDelta(-1) }
    @objc private func menuNextTrack() { playerController?.playPlaylistDelta(1) }
    @objc private func menuCycleAudio() { playerController?.cycleAudioTrack() }
    @objc private func menuCycleSub() { playerController?.cycleSubtitleTrack() }
    @objc private func menuTakeScreenshot() { playerController?.takeVideoScreenshot() }
    @objc private func menuOpenSubtitles() { playerController?.toggleInspector(tab: 0) }
    @objc private func menuOpenAV() { playerController?.toggleInspector(tab: 1) }
    @objc private func menuOpenPlaylist() { playerController?.toggleInspector(tab: 2) }
    @objc private func menuToggleStats() { playerController?.toggleStatsOverlay() }
    @objc private func menuFullscreen() { playerController?.toggleFullscreen() }
    @objc private func menuPiP() { playerController?.togglePiP() }
    @objc private func menuZoomHalf() { playerController?.scaleWindowToVideo(factor: 0.5) }
    @objc private func menuZoomActual() { playerController?.scaleWindowToVideo(factor: 1.0) }
    @objc private func menuZoomDouble() { playerController?.scaleWindowToVideo(factor: 2.0) }
    @objc private func menuFrameStepFwd() { playerController?.frameStep(forward: true) }
    @objc private func menuFrameStepBack() { playerController?.frameStep(forward: false) }
    @objc private func menuABLoop() { playerController?.cycleABLoop() }
    @objc private func menuCycleAspect() { playerController?.cycleAspectRatio() }
    @objc private func menuRotateVideo() { playerController?.rotateVideoClockwise() }
}
