import AppKit

/// IINA-style Slide-Over Frosted Sidebar (`Subtitles` | `Audio & Video` | `Playlist & CUE`).
public final class InspectorPanelView: NSVisualEffectView {
    public override var mouseDownCanMoveWindow: Bool { false }
    public var onSelectSubTrack: ((Int64) -> Void)?
    public var onSelectAudioTrack: ((Int64) -> Void)?
    public var onToggleAutoSubFit: ((Bool) -> Void)?
    public var onSetSubScale: ((Double) -> Void)?
    public var onSetSubPos: ((Int) -> Void)?
    public var onSnapSubBlackBar: (() -> Void)?
    public var onAdjustSubDelay: ((Double) -> Void)?
    public var onLoadExternalSub: (() -> Void)?
    public var onSetSpeed: ((Double) -> Void)?
    public var onToggleHwdec: ((Bool) -> Void)?
    public var onToggleDeband: ((Bool) -> Void)?
    public var onToggleMetalRenderer: ((Bool) -> Void)?
    public var onToggleDacExclusive: ((Bool) -> Void)?
    public var onSetPeqPreset: ((Int) -> Void)?
    public var onSetPeqBand: ((Int, Float) -> Void)?
    public var onImportAutoEq: (() -> Void)?
    public var onToggleCrossfeed: ((Bool) -> Void)?
    public var onOpenPlaylistItem: ((String) -> Void)?
    public var onSeekChapter: ((Double) -> Void)?
    public var onSelectCueTrack: ((CueTrackItem) -> Void)?
    public var onClose: (() -> Void)?

    public private(set) var activeTab: Int = 0
    private var latestState = PlaybackState()
    private var playlistPaths: [String] = []
    private var peqState: RustPeqState?
    private var cueSheet: CueSheetData?
    private var activeCueTrackNumber: UInt32 = 0
    private var audioRouteStatus: String = ""
    private var videoRendererStatus: String = ""
    private var peqValueLabels: [Int: NSTextField] = [:]
    private var speedHeaderLabel: NSTextField?
    private var subScaleHeaderLabel: NSTextField?
    private var subPosHeaderLabel: NSTextField?
    private var subDelayHeaderLabel: NSTextField?

    private let segControl = NSSegmentedControl(
        labels: [L10n.tr("字幕", "Subtitles"), L10n.tr("音视频", "Audio & Video"), L10n.tr("列表", "Playlist")],
        trackingMode: .selectOne,
        target: nil,
        action: nil
    )
    private let contentStack = NSStackView()

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        configure()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        configure()
    }

    private func configure() {
        material = .sidebar
        blendingMode = .withinWindow
        state = .active
        appearance = NSAppearance(named: .darkAqua)
        wantsLayer = true
        layer?.borderWidth = 1
        layer?.borderColor = SakerTheme.hairline.cgColor
        translatesAutoresizingMaskIntoConstraints = false

        segControl.selectedSegment = 0
        segControl.target = self
        segControl.action = #selector(handleTabChange)
        segControl.translatesAutoresizingMaskIntoConstraints = false

        let closeBtn = SakerTheme.symbolButton(symbol: "xmark", size: 12, tint: SakerTheme.textSecondary, tooltip: "Close", target: self, action: #selector(handleClose))

        contentStack.orientation = .vertical
        contentStack.alignment = .leading
        contentStack.spacing = 10
        contentStack.translatesAutoresizingMaskIntoConstraints = false

        let flipDoc = FlippedView()
        flipDoc.translatesAutoresizingMaskIntoConstraints = false
        flipDoc.addSubview(contentStack)

        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.documentView = flipDoc
        scroll.translatesAutoresizingMaskIntoConstraints = false

        addSubview(segControl)
        addSubview(closeBtn)
        addSubview(scroll)

        NSLayoutConstraint.activate([
            segControl.topAnchor.constraint(equalTo: topAnchor, constant: 46),
            segControl.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            segControl.trailingAnchor.constraint(equalTo: closeBtn.leadingAnchor, constant: -8),

            closeBtn.centerYAnchor.constraint(equalTo: segControl.centerYAnchor),
            closeBtn.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),

            scroll.topAnchor.constraint(equalTo: segControl.bottomAnchor, constant: 14),
            scroll.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            scroll.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
            scroll.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -16),
            flipDoc.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            contentStack.topAnchor.constraint(equalTo: flipDoc.topAnchor),
            contentStack.leadingAnchor.constraint(equalTo: flipDoc.leadingAnchor),
            contentStack.trailingAnchor.constraint(equalTo: flipDoc.trailingAnchor),
            contentStack.bottomAnchor.constraint(equalTo: flipDoc.bottomAnchor)
        ])
    }

    public func setTab(_ index: Int) {
        activeTab = min(max(index, 0), 2)
        segControl.selectedSegment = activeTab
        rebuildContent()
    }

    public func update(
        state: PlaybackState,
        playlist: [String],
        peq: RustPeqState? = nil,
        cue: CueSheetData? = nil,
        activeCueTrack: UInt32 = 0,
        audioRoute: String = "",
        rendererStatus: String = ""
    ) {
        let changed = state.filePath != latestState.filePath
            || state.tracks != latestState.tracks
            || state.chapters != latestState.chapters
            || abs(state.speed - latestState.speed) > 0.001
            || abs(state.subDelay - latestState.subDelay) > 0.001
            || playlist != playlistPaths
            || peq != peqState
            || cue != cueSheet
            || activeCueTrack != activeCueTrackNumber
            || audioRoute != audioRouteStatus
            || rendererStatus != videoRendererStatus
        self.latestState = state
        self.playlistPaths = playlist
        if let peq { self.peqState = peq }
        self.cueSheet = cue
        self.activeCueTrackNumber = activeCueTrack
        self.audioRouteStatus = audioRoute
        self.videoRendererStatus = rendererStatus
        if changed && !isHidden {
            rebuildContent()
        }
    }

    public func refreshPeqDisplay(_ peq: RustPeqState) {
        self.peqState = peq
        if !isHidden && activeTab == 1 {
            rebuildContent()
        }
    }

    private func rebuildContent() {
        peqValueLabels.removeAll()
        speedHeaderLabel = nil
        subScaleHeaderLabel = nil
        subPosHeaderLabel = nil
        subDelayHeaderLabel = nil
        for v in contentStack.arrangedSubviews {
            contentStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        switch activeTab {
        case 0: buildSubtitlesTab()
        case 1: buildAVTab()
        default: buildPlaylistTab()
        }
    }

    private func sectionHeader(_ text: String) -> NSTextField {
        let lbl = NSTextField(labelWithString: text)
        lbl.font = .systemFont(ofSize: 11.5, weight: .semibold)
        lbl.textColor = SakerTheme.amber
        return lbl
    }

    private func captionLabel(_ text: String) -> NSTextField {
        let lbl = NSTextField(labelWithString: text)
        lbl.font = .monospacedSystemFont(ofSize: 10.5, weight: .regular)
        lbl.textColor = SakerTheme.textSecondary
        lbl.lineBreakMode = .byTruncatingMiddle
        return lbl
    }

    private func buildSubtitlesTab() {
        let prefs = SakerPreferences.shared

        let autoBtn = NSButton(
            checkboxWithTitle: L10n.tr("黑边自动适配 (SRT / ASS / 蓝光 PGS)", "Auto-Fit Black Bar (SRT / ASS / Blu-ray PGS)"),
            target: self,
            action: #selector(handleAutoFitToggle(_:))
        )
        autoBtn.state = prefs.subAutoFit ? .on : .off
        contentStack.addArrangedSubview(autoBtn)

        let scaleHdr = sectionHeader(String(format: L10n.tr("字幕大小 (%.2f×)", "Subtitle Size (%.2f×)"), prefs.subScale))
        subScaleHeaderLabel = scaleHdr
        contentStack.addArrangedSubview(scaleHdr)
        let sizeRow = NSStackView(views: [
            makeMiniBtn("-", tag: -1, action: #selector(handleSubScaleStep(_:))),
            makeMiniBtn(L10n.tr("小", "S"), tag: 66, action: #selector(handleSubScalePreset(_:))),
            makeMiniBtn(L10n.tr("中", "M"), tag: 86, action: #selector(handleSubScalePreset(_:))),
            makeMiniBtn(L10n.tr("大", "L"), tag: 115, action: #selector(handleSubScalePreset(_:))),
            makeMiniBtn("+", tag: 1, action: #selector(handleSubScaleStep(_:)))
        ])
        sizeRow.orientation = .horizontal
        sizeRow.spacing = 6
        contentStack.addArrangedSubview(sizeRow)

        let posHdr = sectionHeader("\(L10n.tr("字幕位置", "Subtitle Position")) (\(prefs.subPos)%)")
        subPosHeaderLabel = posHdr
        contentStack.addArrangedSubview(posHdr)
        let posRow = NSStackView(views: [
            makeMiniBtn("↑", tag: -2, action: #selector(handleSubPosStep(_:))),
            makeMiniBtn("100%", tag: 100, action: #selector(handleSubPosPreset(_:))),
            makeMiniBtn("↓", tag: 2, action: #selector(handleSubPosStep(_:))),
            makeMiniBtn(L10n.tr("黑边", "Black Bar"), tag: 0, action: #selector(handleBlackBarSnap))
        ])
        posRow.orientation = .horizontal
        posRow.spacing = 6
        contentStack.addArrangedSubview(posRow)

        let delayHdr = sectionHeader(String(format: L10n.tr("字幕延迟 (%+.1fs)", "Subtitle Delay (%+.1fs)"), latestState.subDelay))
        subDelayHeaderLabel = delayHdr
        contentStack.addArrangedSubview(delayHdr)
        let delayRow = NSStackView(views: [
            makeMiniBtn("-0.1s", tag: -1, action: #selector(handleSubDelay(_:))),
            makeMiniBtn("0.0s", tag: 0, action: #selector(handleSubDelay(_:))),
            makeMiniBtn("+0.1s", tag: 1, action: #selector(handleSubDelay(_:)))
        ])
        delayRow.orientation = .horizontal
        delayRow.spacing = 6
        contentStack.addArrangedSubview(delayRow)

        let loadBtn = SakerTheme.pillButton(title: L10n.tr("加载外挂字幕…", "Load External Subtitle…"), accent: false, target: self, action: #selector(handleLoadExtSub))
        loadBtn.heightAnchor.constraint(equalToConstant: 28).isActive = true
        contentStack.addArrangedSubview(loadBtn)

        contentStack.addArrangedSubview(sectionHeader(L10n.tr("字幕轨道", "Subtitle Tracks")))
        let subTracks = latestState.tracks.filter { $0.kind == "sub" }
        let offBtn = makeTrackButton(title: L10n.tr("关闭字幕", "Off"), selected: subTracks.allSatisfy { !$0.selected }, tag: 0, action: #selector(handleSelectSub(_:)))
        contentStack.addArrangedSubview(offBtn)
        for t in subTracks {
            let b = makeTrackButton(title: t.displayLabel, selected: t.selected, tag: Int(t.id), action: #selector(handleSelectSub(_:)))
            contentStack.addArrangedSubview(b)
        }
    }

    private func buildAVTab() {
        let prefs = SakerPreferences.shared

        let spdHdr = sectionHeader(String(format: L10n.tr("播放倍速 (%.2f×)", "Playback Speed (%.2f×)"), latestState.speed))
        speedHeaderLabel = spdHdr
        contentStack.addArrangedSubview(spdHdr)
        let speeds: [(String, Int)] = [("0.5×", 50), ("0.75×", 75), ("1.0×", 100), ("1.25×", 125), ("1.5×", 150), ("2.0×", 200)]
        let speedRow = NSStackView(views: speeds.map { makeMiniBtn($0.0, tag: $0.1, action: #selector(handleSpeed(_:))) })
        speedRow.orientation = .horizontal
        speedRow.spacing = 4
        contentStack.addArrangedSubview(speedRow)

        // Video Engine & Metal EDR Toggle (P3)
        contentStack.addArrangedSubview(sectionHeader(L10n.tr("视频解码与渲染引擎", "Video Decode & GPU Engine")))
        let hwBtn = NSButton(checkboxWithTitle: L10n.tr("硬件解码 (Apple VideoToolbox)", "Hardware Decode (Apple VideoToolbox)"), target: self, action: #selector(handleHwdec(_:)))
        hwBtn.state = prefs.hwdecEnabled ? .on : .off
        contentStack.addArrangedSubview(hwBtn)

        let debBtn = NSButton(checkboxWithTitle: L10n.tr("去色带滤波 (Deband)", "Debanding Filter"), target: self, action: #selector(handleDeband(_:)))
        debBtn.state = prefs.debandEnabled ? .on : .off
        contentStack.addArrangedSubview(debBtn)

        let metalBtn = NSButton(checkboxWithTitle: L10n.tr("Metal EDR 渲染 (gpu-next · XDR HDR)", "Metal EDR Engine (gpu-next · XDR HDR)"), target: self, action: #selector(handleMetalToggle(_:)))
        metalBtn.state = prefs.metalGpuNextEnabled ? .on : .off
        contentStack.addArrangedSubview(metalBtn)
        if !videoRendererStatus.isEmpty {
            contentStack.addArrangedSubview(captionLabel(videoRendererStatus))
        }

        // CoreAudio HAL USB DAC Exclusive Mode (P2)
        contentStack.addArrangedSubview(sectionHeader(L10n.tr("纯 Rust 发烧音频输出 (CoreAudio HAL)", "Pure-Rust Hi-Fi Output (CoreAudio HAL)")))
        let exclBtn = NSButton(
            checkboxWithTitle: L10n.tr("USB DAC 独占模式 (Bit-Perfect / 自动采样率)", "USB DAC Exclusive (Bit-Perfect / Auto-Rate)"),
            target: self,
            action: #selector(handleDacExclusive(_:))
        )
        exclBtn.state = prefs.dacExclusiveMode ? .on : .off
        contentStack.addArrangedSubview(exclBtn)
        if !audioRouteStatus.isEmpty {
            contentStack.addArrangedSubview(captionLabel(audioRouteStatus))
        }

        // Pure-Rust 64-Bit 10-Band PEQ + AutoEQ Importer (P1)
        let activePeqName: String = {
            if let st = peqState, st.enabled {
                let name = st.presetName.isEmpty ? "Custom" : st.presetName
                return String(format: "%@ · Preamp %+.1f dB", name, st.preampDb)
            }
            return L10n.tr("直通 (Bit-Exact)", "Bypass (Bit-Exact)")
        }()
        contentStack.addArrangedSubview(sectionHeader(L10n.tr("纯 Rust 64 位 10 段均衡器 (PEQ)", "Pure-Rust 64-bit 10-Band PEQ")))
        contentStack.addArrangedSubview(captionLabel(activePeqName))

        let peqPresets: [(String, Int)] = [
            (L10n.tr("关闭", "Off"), 0),
            ("Harman", 1),
            (L10n.tr("暖声", "Bass"), 2),
            (L10n.tr("人声", "Vocal"), 3)
        ]
        let peqRow = NSStackView(views: peqPresets.map { label, idx in
            let isSelected = (prefs.peqPreset == idx && prefs.autoEqProfilePath.isEmpty)
            let btn = SakerTheme.pillButton(title: label, accent: isSelected, target: self, action: #selector(handlePeqPreset(_:)))
            btn.tag = idx
            btn.heightAnchor.constraint(equalToConstant: 26).isActive = true
            btn.widthAnchor.constraint(greaterThanOrEqualToConstant: 56).isActive = true
            return btn
        })
        peqRow.orientation = .horizontal
        peqRow.spacing = 6
        contentStack.addArrangedSubview(peqRow)

        let autoEqBtn = SakerTheme.pillButton(
            title: L10n.tr("导入 AutoEQ / EqualizerAPO (.txt)…", "Import AutoEQ Profile (.txt)…"),
            accent: !prefs.autoEqProfilePath.isEmpty,
            target: self,
            action: #selector(handleImportAutoEq)
        )
        autoEqBtn.heightAnchor.constraint(equalToConstant: 26).isActive = true
        contentStack.addArrangedSubview(autoEqBtn)

        // Compact Live 10-Band Custom PEQ Sliders
        let defaultFreqs: [Float] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]
        let freqs = (peqState?.bandFreqs.count == 10) ? (peqState?.bandFreqs ?? defaultFreqs) : defaultFreqs
        let gains = (peqState?.bandGains.count == 10) ? (peqState?.bandGains ?? [Float](repeating: 0, count: 10)) : [Float](repeating: 0, count: 10)

        for idx in 0..<10 {
            let f = freqs[idx]
            let freqText = f >= 1000 ? String(format: "%.0fk", f / 1000.0) : String(format: "%.0f", f)
            let fLbl = NSTextField(labelWithString: freqText)
            fLbl.font = .monospacedSystemFont(ofSize: 10, weight: .medium)
            fLbl.textColor = SakerTheme.textSecondary
            fLbl.alignment = .right
            fLbl.translatesAutoresizingMaskIntoConstraints = false
            fLbl.widthAnchor.constraint(equalToConstant: 32).isActive = true

            let slider = NSSlider(value: Double(gains[idx]), minValue: -12.0, maxValue: 12.0, target: self, action: #selector(handlePeqSlider(_:)))
            slider.tag = idx
            slider.controlSize = .mini
            slider.isContinuous = true
            slider.translatesAutoresizingMaskIntoConstraints = false
            slider.widthAnchor.constraint(equalToConstant: 162).isActive = true

            let gLbl = NSTextField(labelWithString: String(format: "%+.1f", gains[idx]))
            gLbl.font = .monospacedSystemFont(ofSize: 10, weight: .regular)
            gLbl.textColor = abs(gains[idx]) > 0.05 ? SakerTheme.amber : SakerTheme.textSecondary
            gLbl.alignment = .right
            gLbl.translatesAutoresizingMaskIntoConstraints = false
            gLbl.widthAnchor.constraint(equalToConstant: 42).isActive = true
            peqValueLabels[idx] = gLbl

            let row = NSStackView(views: [fLbl, slider, gLbl])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 6
            contentStack.addArrangedSubview(row)
        }

        let cfBtn = NSButton(checkboxWithTitle: L10n.tr("Bauer 耳机交叉馈送 (Crossfeed)", "Bauer Headphone Crossfeed"), target: self, action: #selector(handleCrossfeed(_:)))
        cfBtn.state = prefs.crossfeedEnabled ? .on : .off
        contentStack.addArrangedSubview(cfBtn)

        contentStack.addArrangedSubview(sectionHeader(L10n.tr("音频轨道", "Audio Tracks")))
        let audioTracks = latestState.tracks.filter { $0.kind == "audio" }
        if audioTracks.isEmpty {
            contentStack.addArrangedSubview(captionLabel(L10n.tr("未检测到多音轨 / 当前使用纯 Rust 音频内核", "Single stream / Pure-Rust Audio Kernel")))
        } else {
            for t in audioTracks {
                let b = makeTrackButton(title: t.displayLabel, selected: t.selected, tag: Int(t.id), action: #selector(handleSelectAudio(_:)))
                contentStack.addArrangedSubview(b)
            }
        }
    }

    private func buildPlaylistTab() {
        // P1: Red Book CUE Sheet Album Track Browser (Pure-Rust parser)
        if let cue = cueSheet, !cue.tracks.isEmpty {
            let albumHeader = cue.albumTitle.isEmpty
                ? L10n.tr("CUE 专辑分轨", "CUE Album Tracks")
                : "\(L10n.tr("CUE 分轨", "CUE")) · \(cue.albumTitle)"
            contentStack.addArrangedSubview(sectionHeader("\(albumHeader) (\(cue.tracks.count))"))
            if !cue.albumPerformer.isEmpty {
                contentStack.addArrangedSubview(captionLabel(cue.albumPerformer))
            }
            for (idx, tr) in cue.tracks.enumerated() {
                let label = String(format: "%02d  %@  %@", tr.number, SakerMediaRules.formatTime(tr.startSeconds), tr.title)
                let isSelected = (tr.number == activeCueTrackNumber)
                let b = makeTrackButton(title: label, selected: isSelected, tag: idx, action: #selector(handleCueTrack(_:)))
                contentStack.addArrangedSubview(b)
            }
        }

        if !latestState.chapters.isEmpty {
            contentStack.addArrangedSubview(sectionHeader("\(L10n.tr("章节", "Chapters")) (\(latestState.chapters.count))"))
            for ch in latestState.chapters.prefix(30) {
                let title = "\(SakerMediaRules.formatTime(ch.startSeconds))  \(ch.title)"
                let b = makeTrackButton(title: title, selected: false, tag: ch.id, action: #selector(handleChapter(_:)))
                contentStack.addArrangedSubview(b)
            }
        }

        contentStack.addArrangedSubview(sectionHeader("\(L10n.tr("目录播放列表", "Folder Playlist")) (\(playlistPaths.count))"))
        for (idx, p) in playlistPaths.prefix(50).enumerated() {
            let name = URL(fileURLWithPath: p).lastPathComponent
            let isCurrent = (p == latestState.filePath)
            let b = makeTrackButton(title: name, selected: isCurrent, tag: idx, action: #selector(handlePlaylist(_:)))
            contentStack.addArrangedSubview(b)
        }
    }

    private func makeMiniBtn(_ title: String, tag: Int, action: Selector) -> NSButton {
        let btn = SakerTheme.pillButton(title: title, accent: false, target: self, action: action)
        btn.tag = tag
        btn.heightAnchor.constraint(equalToConstant: 26).isActive = true
        btn.widthAnchor.constraint(greaterThanOrEqualToConstant: 36).isActive = true
        return btn
    }

    private func makeTrackButton(title: String, selected: Bool, tag: Int, action: Selector) -> NSButton {
        let btn = NSButton(title: (selected ? "✓ " : "   ") + title, target: self, action: action)
        btn.tag = tag
        btn.isBordered = false
        btn.alignment = .left
        btn.lineBreakMode = .byTruncatingMiddle
        btn.font = .systemFont(ofSize: 12, weight: selected ? .semibold : .regular)
        btn.contentTintColor = selected ? SakerTheme.amber : SakerTheme.textPrimary
        btn.translatesAutoresizingMaskIntoConstraints = false
        return btn
    }

    @objc private func handleTabChange() { setTab(segControl.selectedSegment) }
    @objc private func handleClose() { onClose?() }
    @objc private func handleAutoFitToggle(_ sender: NSButton) { onToggleAutoSubFit?(sender.state == .on) }
    @objc private func handleSubScaleStep(_ sender: NSButton) {
        let next = min(max(SakerPreferences.shared.subScale + (sender.tag > 0 ? 0.06 : -0.06), 0.45), 2.0)
        SakerPreferences.shared.subScale = next
        subScaleHeaderLabel?.stringValue = String(format: L10n.tr("字幕大小 (%.2f×)", "Subtitle Size (%.2f×)"), next)
        onSetSubScale?(next)
    }
    @objc private func handleSubScalePreset(_ sender: NSButton) {
        let next = Double(sender.tag) / 100.0
        SakerPreferences.shared.subScale = next
        subScaleHeaderLabel?.stringValue = String(format: L10n.tr("字幕大小 (%.2f×)", "Subtitle Size (%.2f×)"), next)
        onSetSubScale?(next)
    }
    @objc private func handleSubPosStep(_ sender: NSButton) {
        let next = min(max(SakerPreferences.shared.subPos + sender.tag, 50), 135)
        SakerPreferences.shared.subPos = next
        subPosHeaderLabel?.stringValue = "\(L10n.tr("字幕位置", "Subtitle Position")) (\(next)%)"
        onSetSubPos?(next)
    }
    @objc private func handleSubPosPreset(_ sender: NSButton) {
        SakerPreferences.shared.subPos = sender.tag
        subPosHeaderLabel?.stringValue = "\(L10n.tr("字幕位置", "Subtitle Position")) (\(sender.tag)%)"
        onSetSubPos?(sender.tag)
    }
    @objc private func handleBlackBarSnap() {
        onSnapSubBlackBar?()
        subPosHeaderLabel?.stringValue = "\(L10n.tr("字幕位置", "Subtitle Position")) (\(SakerPreferences.shared.subPos)%)"
    }
    @objc private func handleSubDelay(_ sender: NSButton) {
        let next = sender.tag == 0 ? 0.0 : (latestState.subDelay + Double(sender.tag) * 0.1)
        latestState.subDelay = next
        subDelayHeaderLabel?.stringValue = String(format: L10n.tr("字幕延迟 (%+.1fs)", "Subtitle Delay (%+.1fs)"), next)
        onAdjustSubDelay?(next)
    }
    @objc private func handleLoadExtSub() { onLoadExternalSub?() }
    @objc private func handleSelectSub(_ sender: NSButton) { onSelectSubTrack?(Int64(sender.tag)) }
    @objc private func handleSelectAudio(_ sender: NSButton) { onSelectAudioTrack?(Int64(sender.tag)) }
    @objc private func handleSpeed(_ sender: NSButton) {
        let spd = Double(sender.tag) / 100.0
        latestState.speed = spd
        speedHeaderLabel?.stringValue = String(format: L10n.tr("播放倍速 (%.2f×)", "Playback Speed (%.2f×)"), spd)
        onSetSpeed?(spd)
    }
    @objc private func handleHwdec(_ sender: NSButton) { onToggleHwdec?(sender.state == .on) }
    @objc private func handleDeband(_ sender: NSButton) { onToggleDeband?(sender.state == .on) }
    @objc private func handleMetalToggle(_ sender: NSButton) {
        let on = sender.state == .on
        SakerPreferences.shared.metalGpuNextEnabled = on
        onToggleMetalRenderer?(on)
    }
    @objc private func handleDacExclusive(_ sender: NSButton) {
        let on = sender.state == .on
        SakerPreferences.shared.dacExclusiveMode = on
        onToggleDacExclusive?(on)
    }
    @objc private func handlePeqPreset(_ sender: NSButton) {
        SakerPreferences.shared.autoEqProfilePath = ""
        SakerPreferences.shared.peqPreset = sender.tag
        onSetPeqPreset?(sender.tag)
    }
    @objc private func handleImportAutoEq() {
        onImportAutoEq?()
    }
    @objc private func handlePeqSlider(_ sender: NSSlider) {
        let idx = sender.tag
        let snapped = Float((sender.doubleValue * 2.0).rounded() / 2.0)
        if let lbl = peqValueLabels[idx] {
            lbl.stringValue = String(format: "%+.1f", snapped)
            lbl.textColor = abs(snapped) > 0.05 ? SakerTheme.amber : SakerTheme.textSecondary
        }
        SakerPreferences.shared.autoEqProfilePath = ""
        onSetPeqBand?(idx, snapped)
    }
    @objc private func handleCrossfeed(_ sender: NSButton) {
        let on = sender.state == .on
        SakerPreferences.shared.crossfeedEnabled = on
        onToggleCrossfeed?(on)
    }
    @objc private func handleCueTrack(_ sender: NSButton) {
        if let tracks = cueSheet?.tracks, tracks.indices.contains(sender.tag) {
            onSelectCueTrack?(tracks[sender.tag])
        }
    }
    @objc private func handleChapter(_ sender: NSButton) {
        if let ch = latestState.chapters.first(where: { $0.id == sender.tag }) {
            onSeekChapter?(ch.startSeconds)
        }
    }
    @objc private func handlePlaylist(_ sender: NSButton) {
        if playlistPaths.indices.contains(sender.tag) {
            onOpenPlaylistItem?(playlistPaths[sender.tag])
        }
    }
}
