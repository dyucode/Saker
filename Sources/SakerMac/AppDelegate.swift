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
        } else if CommandLine.arguments.count > 1 {
            openMediaPath(CommandLine.arguments[1])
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
        panel.prompt = "Play"
        if panel.runModal() == .OK, let url = panel.url {
            openMediaPath(url.path)
        }
    }

    @objc public func promptOpenURL() {
        let alert = NSAlert()
        alert.messageText = "Open Network Stream URL"
        alert.informativeText = "Enter an HTTP, HTTPS, RTSP, HLS (.m3u8), or SMB URL:"
        alert.addButton(withTitle: "Open")
        alert.addButton(withTitle: "Cancel")
        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 340, height: 24))
        input.placeholderString = "https://..."
        alert.accessoryView = input
        if alert.runModal() == .alertFirstButtonReturn {
            let raw = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !raw.isEmpty {
                openMediaPath(raw)
            }
        }
    }

    // MARK: - Native macOS Menu Bar (IINA-style)

    private func buildMainMenu() {
        let mainMenu = NSMenu()

        // App Menu
        let appItem = NSMenuItem()
        let appMenu = NSMenu(title: "Saker")
        appMenu.addItem(withTitle: "About Saker", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide Saker", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: "Quit Saker", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        // File Menu
        let fileItem = NSMenuItem()
        let fileMenu = NSMenu(title: "File")
        fileMenu.addItem(withTitle: "Open File…", action: #selector(promptOpenFile), keyEquivalent: "o")
        let urlItem = NSMenuItem(title: "Open URL…", action: #selector(promptOpenURL), keyEquivalent: "O")
        urlItem.keyEquivalentModifierMask = [.command, .shift]
        fileMenu.addItem(urlItem)
        fileMenu.addItem(.separator())
        fileMenu.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        fileItem.submenu = fileMenu
        mainMenu.addItem(fileItem)

        // Playback Menu
        let playItem = NSMenuItem()
        let playMenu = NSMenu(title: "Playback")
        playMenu.addItem(withTitle: "Play / Pause", action: #selector(menuTogglePause), keyEquivalent: " ")
        playMenu.addItem(withTitle: "Seek Forward 10s", action: #selector(menuSeekFwd), keyEquivalent: "")
        playMenu.addItem(withTitle: "Seek Backward 10s", action: #selector(menuSeekBack), keyEquivalent: "")
        playMenu.addItem(.separator())
        playMenu.addItem(withTitle: "Subtitles Panel", action: #selector(menuOpenSubtitles), keyEquivalent: "s")
        playMenu.addItem(withTitle: "Audio & Video Panel", action: #selector(menuOpenAV), keyEquivalent: "a")
        playMenu.addItem(withTitle: "Playlist & Chapters", action: #selector(menuOpenPlaylist), keyEquivalent: "l")
        playItem.submenu = playMenu
        mainMenu.addItem(playItem)

        // Window Menu
        let winItem = NSMenuItem()
        let winMenu = NSMenu(title: "Window")
        winMenu.addItem(withTitle: "Toggle Fullscreen", action: #selector(menuFullscreen), keyEquivalent: "f")
        winMenu.addItem(withTitle: "Picture in Picture", action: #selector(menuPiP), keyEquivalent: "p")
        winMenu.addItem(.separator())
        winMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        winItem.submenu = winMenu
        mainMenu.addItem(winItem)

        NSApp.mainMenu = mainMenu
    }

    @objc private func menuTogglePause() { playerController?.togglePause() }
    @objc private func menuSeekFwd() { playerController?.seekRelative(10) }
    @objc private func menuSeekBack() { playerController?.seekRelative(-10) }
    @objc private func menuOpenSubtitles() { playerController?.toggleInspector(tab: 0) }
    @objc private func menuOpenAV() { playerController?.toggleInspector(tab: 1) }
    @objc private func menuOpenPlaylist() { playerController?.toggleInspector(tab: 2) }
    @objc private func menuFullscreen() { playerController?.toggleFullscreen() }
    @objc private func menuPiP() { playerController?.togglePiP() }
}
