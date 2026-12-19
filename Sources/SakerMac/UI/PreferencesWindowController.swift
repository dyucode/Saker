import AppKit

/// Native macOS `Settings… (⌘,)` darkroom preferences window (`General | Video & XDR | Subtitles | Hi-Fi Audio`).
public final class PreferencesWindowController: NSWindowController {
    public var onPreferencesChanged: (() -> Void)?
    public var onRendererPreferenceChanged: ((Bool) -> Void)?
    public var onHistoryCleared: (() -> Void)?
    public var onLanguageChanged: (() -> Void)?
    public var isStatsVisibleProvider: (() -> Bool)?
    public var onToggleStatsOverlay: ((Bool) -> Void)?

    private let segControl = NSSegmentedControl(
        labels: [
            L10n.tr("通用", "General"),
            L10n.tr("视频与 XDR", "Video & XDR"),
            L10n.tr("字幕与追剧", "Subtitles"),
            L10n.tr("发烧音频", "Hi-Fi Audio")
        ],
        trackingMode: .selectOne,
        target: nil,
        action: nil
    )
    private let contentStack = NSStackView()
    private var activeTab: Int = 0
    private var audioLangField: NSTextField?
    private var subLangField: NSTextField?

    public init() {
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 560, height: 420),
            styleMask: [.titled, .closable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.title = L10n.tr("Saker 偏好设置", "Saker Settings")
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.appearance = NSAppearance(named: .darkAqua)
        win.backgroundColor = SakerTheme.obsidian
        win.isReleasedWhenClosed = false
        win.center()
        super.init(window: win)
        buildUI()
        rebuildTab()
    }

    required init?(coder: NSCoder) {
        return nil
    }

    private func buildUI() {
        guard let win = window else { return }
        let surface = DarkroomSurfaceView(topColor: SakerTheme.surfaceSlate, bottomColor: SakerTheme.canvasVoid)
        surface.appearance = NSAppearance(named: .darkAqua)

        segControl.selectedSegment = 0
        segControl.target = self
        segControl.action = #selector(handleTabChanged)
        segControl.translatesAutoresizingMaskIntoConstraints = false

        contentStack.orientation = .vertical
        contentStack.alignment = .leading
        contentStack.spacing = 12
        contentStack.translatesAutoresizingMaskIntoConstraints = false

        let flip = FlippedView()
        flip.translatesAutoresizingMaskIntoConstraints = false
        flip.addSubview(contentStack)

        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.documentView = flip
        scroll.translatesAutoresizingMaskIntoConstraints = false

        surface.addSubview(segControl)
        surface.addSubview(scroll)
        win.contentView = surface

        NSLayoutConstraint.activate([
            segControl.topAnchor.constraint(equalTo: surface.topAnchor, constant: 42),
            segControl.centerXAnchor.constraint(equalTo: surface.centerXAnchor),

            scroll.topAnchor.constraint(equalTo: segControl.bottomAnchor, constant: 18),
            scroll.leadingAnchor.constraint(equalTo: surface.leadingAnchor, constant: 26),
            scroll.trailingAnchor.constraint(equalTo: surface.trailingAnchor, constant: -26),
            scroll.bottomAnchor.constraint(equalTo: surface.bottomAnchor, constant: -20),

            flip.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            contentStack.topAnchor.constraint(equalTo: flip.topAnchor),
            contentStack.leadingAnchor.constraint(equalTo: flip.leadingAnchor),
            contentStack.trailingAnchor.constraint(equalTo: flip.trailingAnchor),
            contentStack.bottomAnchor.constraint(equalTo: flip.bottomAnchor)
        ])
    }

    public func refresh() {
        let labels = [
            L10n.tr("通用", "General"),
            L10n.tr("视频与 XDR", "Video & XDR"),
            L10n.tr("字幕与追剧", "Subtitles"),
            L10n.tr("发烧音频", "Hi-Fi Audio")
        ]
        for (i, label) in labels.enumerated() {
            segControl.setLabel(label, forSegment: i)
        }
        window?.title = L10n.tr("Saker 偏好设置", "Saker Settings")
        rebuildTab()
    }

    @objc private func handleTabChanged() {
        commitPendingTextFields()
        activeTab = segControl.selectedSegment
        rebuildTab()
    }

    private func commitPendingTextFields() {
        if let af = audioLangField {
            let v = af.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !v.isEmpty { SakerPreferences.shared.preferredAudioLangs = v }
        }
        if let sf = subLangField {
            let v = sf.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !v.isEmpty { SakerPreferences.shared.preferredSubLangs = v }
        }
    }

    private func rebuildTab() {
        audioLangField = nil
        subLangField = nil
        for v in contentStack.arrangedSubviews {
            contentStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        switch activeTab {
        case 0: buildGeneralTab()
        case 1: buildVideoTab()
        case 2: buildSubtitlesTab()
        default: buildAudioTab()
        }
    }

    private func headerLabel(_ text: String) -> NSTextField {
        let lbl = NSTextField(labelWithString: text)
        lbl.font = .systemFont(ofSize: 12.5, weight: .semibold)
        lbl.textColor = SakerTheme.amber
        return lbl
    }

    private func noteLabel(_ text: String) -> NSTextField {
        let lbl = NSTextField(wrappingLabelWithString: text)
        lbl.font = .systemFont(ofSize: 11.5)
        lbl.textColor = SakerTheme.textSecondary
        return lbl
    }

    private func buildGeneralTab() {
        let prefs = SakerPreferences.shared
        contentStack.addArrangedSubview(headerLabel(L10n.tr("播放与续播", "Playback & Resume")))

        let resumeBtn = NSButton(
            checkboxWithTitle: L10n.tr("重新打开影片或音乐时自动从上次位置续播", "Automatically resume playback where you left off"),
            target: self,
            action: #selector(handleToggleResume(_:))
        )
        resumeBtn.state = prefs.resumePlaybackEnabled ? .on : .off
        contentStack.addArrangedSubview(resumeBtn)

        let statsBtn = NSButton(
            checkboxWithTitle: L10n.tr("显示极客统计悬浮窗 (Stats for Nerds)", "Show Stats for Nerds Overlay"),
            target: self,
            action: #selector(handleToggleStats(_:))
        )
        statsBtn.state = (isStatsVisibleProvider?() == true) ? .on : .off
        contentStack.addArrangedSubview(statsBtn)
        contentStack.addArrangedSubview(noteLabel(L10n.tr(
            "跨剧集音轨、简/繁字幕偏好与字幕延迟独立保存在专用剧集记忆库中，听再多音乐也不会冲掉追剧记忆（历史上限 300 条）。",
            "Cross-episode soundtrack, Simplified/Traditional subtitle preference, and delay are stored in a dedicated series table (300-item history)."
        )))

        let clearBtn = SakerTheme.pillButton(
            title: L10n.tr("清空播放历史与剧集记忆", "Clear Playback History & Series Memory"),
            accent: false,
            target: self,
            action: #selector(handleClearHistory)
        )
        clearBtn.heightAnchor.constraint(equalToConstant: 28).isActive = true
        contentStack.addArrangedSubview(clearBtn)

        contentStack.addArrangedSubview(headerLabel(L10n.tr("界面语言 (Language)", "Interface Language")))
        let langSeg = NSSegmentedControl(
            labels: [L10n.tr("跟随系统", "System Auto"), "简体中文", "English"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(handleLanguageChanged(_:))
        )
        let curLang = L10n.languageMode
        langSeg.selectedSegment = curLang == "zh" ? 1 : (curLang == "en" ? 2 : 0)
        contentStack.addArrangedSubview(langSeg)

        contentStack.addArrangedSubview(headerLabel(L10n.tr("常用快捷键速查", "Keyboard Shortcuts")))
        contentStack.addArrangedSubview(noteLabel(L10n.tr(
            "空格 播放/暂停 · ←/→ 快退/快进 5s (Shift 30s) · ,/. 逐帧步进 · B A-B 循环\n[ / ] 减速/加速 0.1× · ⌫ 恢复 1.0× · A 画面比例 · R 旋转 90° · ⌃A 音轨 · ⌃S 字幕\n⌘←/⌘→ 上下曲/集 · ⌘S 截图 · F 全屏 · P 悬浮小窗 · ⌘I 极客统计 · ⌘0/1/2 缩放",
            "Space Play/Pause · ←/→ Seek 5s (Shift 30s) · ,/. Frame Step · B A-B Loop\n[ / ] Speed ±0.1× · ⌫ Reset 1.0× · A Aspect · R Rotate 90° · ⌃A Audio · ⌃S Sub\n⌘←/⌘→ Prev/Next · ⌘S Screenshot · F Fullscreen · P Mini-Player · ⌘I Stats · ⌘0/1/2 Zoom"
        )))
    }

    private func buildVideoTab() {
        let prefs = SakerPreferences.shared
        contentStack.addArrangedSubview(headerLabel(L10n.tr("Apple Silicon 视频解码与 XDR 渲染", "Apple Silicon Decode & XDR Rendering")))

        let hwBtn = NSButton(
            checkboxWithTitle: L10n.tr("启用 Apple VideoToolbox 零拷贝硬件解码 (4K/8K HEVC · AV1 · ProRes)", "Enable Apple VideoToolbox Hardware Decode"),
            target: self,
            action: #selector(handleToggleHwdec(_:))
        )
        hwBtn.state = prefs.hwdecEnabled ? .on : .off
        contentStack.addArrangedSubview(hwBtn)

        let metalBtn = NSButton(
            checkboxWithTitle: L10n.tr("启用 XDR 扩展动态范围输出 (16-bit 浮点 · BT.2100 PQ / HLG)", "Enable Extended Dynamic Range Output (16-bit Float · BT.2100 PQ / HLG)"),
            target: self,
            action: #selector(handleToggleMetal(_:))
        )
        metalBtn.state = prefs.metalGpuNextEnabled ? .on : .off
        contentStack.addArrangedSubview(metalBtn)
        contentStack.addArrangedSubview(noteLabel(L10n.tr(
            "全部视频画面 100% 内嵌于 Saker 原生窗口渲染，播放 HDR10 / 杜比视界 / HLG 时在 MacBook Pro Liquid Retina XDR 显示屏上自动切换至 ITU-R BT.2100 PQ/HLG 扩展动态范围并联动屏幕实时峰值余量；SDR 与非 XDR 显示器自动匹配标准 Display P3 sRGB 色域。",
            "Renders 100% embedded inside Saker's native window. HDR10/DoVi/HLG automatically engage ITU-R BT.2100 PQ/HLG XDR output synced to NSScreen EDR headroom; SDR content uses reference Display P3 sRGB."
        )))

        let debBtn = NSButton(
            checkboxWithTitle: L10n.tr("开启色带平滑滤波 (Deband，适合低码率流媒体暗部)", "Enable Debanding Filter"),
            target: self,
            action: #selector(handleToggleDeband(_:))
        )
        debBtn.state = prefs.debandEnabled ? .on : .off
        contentStack.addArrangedSubview(debBtn)
    }

    private func buildSubtitlesTab() {
        let prefs = SakerPreferences.shared
        contentStack.addArrangedSubview(headerLabel(L10n.tr("黑边防遮挡与首选语言", "Black-Bar Auto-Fit & Preferred Languages")))

        let fitBtn = NSButton(
            checkboxWithTitle: L10n.tr("宽银幕黑边自动适配 (SRT / ASS / 蓝光 PGS 自动沉入底部黑边)", "Auto-Fit Subtitles into Cinema Scope Black Bar"),
            target: self,
            action: #selector(handleToggleSubFit(_:))
        )
        fitBtn.state = prefs.subAutoFit ? .on : .off
        contentStack.addArrangedSubview(fitBtn)

        contentStack.addArrangedSubview(headerLabel(L10n.tr("首选音轨语言列表 (alang)", "Preferred Audio Languages (alang)")))
        let aField = NSTextField(string: prefs.preferredAudioLangs)
        aField.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        aField.target = self
        aField.action = #selector(handleLangEdited)
        aField.translatesAutoresizingMaskIntoConstraints = false
        audioLangField = aField
        contentStack.addArrangedSubview(aField)
        aField.leadingAnchor.constraint(equalTo: contentStack.leadingAnchor).isActive = true
        aField.trailingAnchor.constraint(equalTo: contentStack.trailingAnchor).isActive = true

        contentStack.addArrangedSubview(headerLabel(L10n.tr("首选字幕语言列表 (slang)", "Preferred Subtitle Languages (slang)")))
        let sField = NSTextField(string: prefs.preferredSubLangs)
        sField.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        sField.target = self
        sField.action = #selector(handleLangEdited)
        sField.translatesAutoresizingMaskIntoConstraints = false
        subLangField = sField
        contentStack.addArrangedSubview(sField)
        sField.leadingAnchor.constraint(equalTo: contentStack.leadingAnchor).isActive = true
        sField.trailingAnchor.constraint(equalTo: contentStack.trailingAnchor).isActive = true
        contentStack.addArrangedSubview(noteLabel(L10n.tr(
            "播放中可在右侧「字幕」面板同时开启主字幕与副字幕（双语同屏），或加载 GBK/UTF-8 外挂字幕。",
            "Use the Subtitles sidebar during playback to enable primary + secondary dual subtitles."
        )))
    }

    private func buildAudioTab() {
        let prefs = SakerPreferences.shared
        contentStack.addArrangedSubview(headerLabel(L10n.tr("纯 Rust ARM64 NEON + CoreAudio HAL 输出", "Pure-Rust ARM64 NEON + CoreAudio HAL")))

        let exclBtn = NSButton(
            checkboxWithTitle: L10n.tr("USB DAC 独占与硬件采样率自动跟随 (退出/停止后 100% 恢复原系统采样率)", "USB DAC Exclusive & Hardware Auto Sample-Rate"),
            target: self,
            action: #selector(handleToggleExclusive(_:))
        )
        exclBtn.state = prefs.dacExclusiveMode ? .on : .off
        contentStack.addArrangedSubview(exclBtn)

        contentStack.addArrangedSubview(headerLabel(L10n.tr("ReplayGain 响度均衡策略", "ReplayGain Loudness Policy")))
        let rgSeg = NSSegmentedControl(
            labels: [
                L10n.tr("关闭 (Bit-Exact 直通)", "Off (Bit-Exact)"),
                L10n.tr("单曲增益 (Track)", "Track Gain"),
                L10n.tr("专辑增益 (Album)", "Album Gain")
            ],
            trackingMode: .selectOne,
            target: self,
            action: #selector(handleReplayGainChanged(_:))
        )
        rgSeg.selectedSegment = min(max(prefs.replayGainMode, 0), 2)
        contentStack.addArrangedSubview(rgSeg)
        contentStack.addArrangedSubview(noteLabel(L10n.tr(
            "当 ReplayGain 关闭、音量 100%、PEQ 与 Crossfeed 关闭且硬件采样率 1:1 匹配时，自动旁路软限幅器进入零修改 Bit-Exact 1:1 位透明直通。",
            "When ReplayGain is Off, volume is 100%, PEQ/Crossfeed are Off, and sample rates match 1:1, Saker bypasses the limiter for true Bit-Exact output."
        )))

        let visBtn = NSButton(
            checkboxWithTitle: L10n.tr("音乐暗房显示实时 24 段 FFT 频谱与立体声 VU 电平表 (关闭时 0% CPU)", "Show 24-Band FFT Spectrum & Stereo VU Meter in Music Stage"),
            target: self,
            action: #selector(handleToggleVisualizer(_:))
        )
        visBtn.state = prefs.visualizerEnabled ? .on : .off
        contentStack.addArrangedSubview(visBtn)
    }

    @objc private func handleToggleResume(_ s: NSButton) {
        SakerPreferences.shared.resumePlaybackEnabled = (s.state == .on)
        onPreferencesChanged?()
    }
    @objc private func handleToggleStats(_ s: NSButton) {
        onToggleStatsOverlay?(s.state == .on)
    }
    @objc private func handleClearHistory() {
        HistoryStore.shared.clearAll()
        onHistoryCleared?()
    }
    @objc private func handleLanguageChanged(_ s: NSSegmentedControl) {
        let modes = ["auto", "zh", "en"]
        L10n.languageMode = modes.indices.contains(s.selectedSegment) ? modes[s.selectedSegment] : "auto"
        refresh()
        onLanguageChanged?()
    }
    @objc private func handleToggleHwdec(_ s: NSButton) {
        SakerPreferences.shared.hwdecEnabled = (s.state == .on)
        onPreferencesChanged?()
    }
    @objc private func handleToggleMetal(_ s: NSButton) {
        let on = (s.state == .on)
        SakerPreferences.shared.metalGpuNextEnabled = on
        onRendererPreferenceChanged?(on)
    }
    @objc private func handleToggleDeband(_ s: NSButton) {
        SakerPreferences.shared.debandEnabled = (s.state == .on)
        onPreferencesChanged?()
    }
    @objc private func handleToggleSubFit(_ s: NSButton) {
        SakerPreferences.shared.subAutoFit = (s.state == .on)
        onPreferencesChanged?()
    }
    @objc private func handleLangEdited() {
        commitPendingTextFields()
        onPreferencesChanged?()
    }
    @objc private func handleToggleExclusive(_ s: NSButton) {
        SakerPreferences.shared.dacExclusiveMode = (s.state == .on)
        onPreferencesChanged?()
    }
    @objc private func handleReplayGainChanged(_ s: NSSegmentedControl) {
        SakerPreferences.shared.replayGainMode = s.selectedSegment
        onPreferencesChanged?()
    }
    @objc private func handleToggleVisualizer(_ s: NSButton) {
        SakerPreferences.shared.visualizerEnabled = (s.state == .on)
        onPreferencesChanged?()
    }
}
