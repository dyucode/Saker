import AppKit

/// IINA-style Slide-Over Frosted Sidebar (`Subtitles` | `Audio & Video` | `Playlist & CUE`).
public final class InspectorPanelView: NSVisualEffectView {
    public override var mouseDownCanMoveWindow: Bool { false }
    public var onSelectSubTrack: ((Int64) -> Void)?
    public var onSelectSecondarySubTrack: ((Int64) -> Void)?
    public var onSelectAudioTrack: ((Int64) -> Void)?
    public var onToggleAutoSubFit: ((Bool) -> Void)?
    public var onSetSubScale: ((Double) -> Void)?
    public var onSetSubPos: ((Int) -> Void)?
    public var onSnapSubBlackBar: (() -> Void)?
    public var onAdjustSubDelay: ((Double) -> Void)?
    public var onLoadExternalSub: (() -> Void)?
    public var onOpenInteractiveSubEditor: (() -> Void)?
    public var onSetSubStylePreset: ((Int) -> Void)?
    public var onToggleSubBold: ((Bool) -> Void)?
    public var onSetShaderPreset: ((Int) -> Void)?
    public var onSetSpeed: ((Double) -> Void)?
    public var onToggleHwdec: ((Bool) -> Void)?
    public var onToggleDeband: ((Bool) -> Void)?
    public var onToggleMetalRenderer: ((Bool) -> Void)?
    public var onSetAspectRatio: ((String) -> Void)?
    public var onRotateVideo: (() -> Void)?
    public var onCycleABLoop: (() -> Void)?
    public var onFrameStep: ((Bool) -> Void)?
    public var onSetVideoColorEQ: ((Int, Int, Int, Int) -> Void)?
    public var onAdjustAudioDelay: ((Double) -> Void)?
    public var onToggleDacExclusive: ((Bool) -> Void)?
    public var onSetReplayGainMode: ((Int) -> Void)?
    public var onToggleVisualizer: ((Bool) -> Void)?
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
    private var usingRustAudioEngine: Bool = false
    private var bitExactActive: Bool = false
    private var audioRouteStatus: String = ""
    private var videoRendererStatus: String = ""
    private var peqValueLabels: [Int: NSTextField] = [:]
    private var colorEqSliders: [Int: NSSlider] = [:]
    private var colorEqLabels: [Int: NSTextField] = [:]
    private var speedHeaderLabel: NSTextField?
    private var audioDelayHeaderLabel: NSTextField?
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
        material = .hudWindow
        blendingMode = .withinWindow
        state = .inactive
        appearance = NSAppearance(named: .darkAqua)
        wantsLayer = true
        layer?.backgroundColor = SakerTheme.obsidian.withAlphaComponent(0.95).cgColor
        layer?.borderWidth = 1
        layer?.borderColor = SakerTheme.borderHairline.cgColor
        translatesAutoresizingMaskIntoConstraints = false

        segControl.selectedSegment = 0
        segControl.target = self
        segControl.action = #selector(handleTabChange)
        segControl.translatesAutoresizingMaskIntoConstraints = false

        let closeBtn = SakerTheme.falconButton(icon: .close, size: 13, tint: SakerTheme.textMuted, tooltip: "Close", target: self, action: #selector(handleClose))
        closeBtn.widthAnchor.constraint(equalToConstant: 24).isActive = true
        closeBtn.heightAnchor.constraint(equalToConstant: 24).isActive = true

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
        usingRustAudio: Bool = false,
        bitExact: Bool = false,
        audioRoute: String = "",
        rendererStatus: String = ""
    ) {
        let changed = state.filePath != latestState.filePath
            || state.tracks != latestState.tracks
            || state.secondarySubId != latestState.secondarySubId
            || state.chapters != latestState.chapters
            || abs(state.speed - latestState.speed) > 0.001
            || abs(state.subDelay - latestState.subDelay) > 0.001
            || abs(state.audioDelay - latestState.audioDelay) > 0.001
            || state.aspectOverride != latestState.aspectOverride
            || state.videoRotate != latestState.videoRotate
            || state.abLoopA != latestState.abLoopA
            || state.abLoopB != latestState.abLoopB
            || state.brightness != latestState.brightness
            || state.contrast != latestState.contrast
            || state.saturation != latestState.saturation
            || state.gamma != latestState.gamma
            || playlist != playlistPaths
            || peq != peqState
            || cue != cueSheet
            || activeCueTrack != activeCueTrackNumber
            || usingRustAudio != usingRustAudioEngine
            || bitExact != bitExactActive
            || audioRoute != audioRouteStatus
            || rendererStatus != videoRendererStatus
        self.latestState = state
        self.playlistPaths = playlist
        if let peq { self.peqState = peq }
        self.cueSheet = cue
        self.activeCueTrackNumber = activeCueTrack
        self.usingRustAudioEngine = usingRustAudio
        self.bitExactActive = bitExact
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
        colorEqSliders.removeAll()
        colorEqLabels.removeAll()
        speedHeaderLabel = nil
        audioDelayHeaderLabel = nil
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
        let lbl = NSTextField(wrappingLabelWithString: text)
        lbl.font = .monospacedSystemFont(ofSize: 10.5, weight: .regular)
        lbl.textColor = SakerTheme.textSecondary
        lbl.maximumNumberOfLines = 3
        lbl.preferredMaxLayoutWidth = 278
        lbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return lbl
    }

    private func buildSubtitlesTab() {
        let prefs = SakerPreferences.shared

        let interactiveBtn = SakerTheme.pillButton(
            title: L10n.tr("在画面上直接拖动 / 缩放字幕…", "Adjust Subtitles Directly on Video…"),
            accent: true,
            target: self,
            action: #selector(handleOpenInteractiveSubEditor)
        )
        interactiveBtn.heightAnchor.constraint(equalToConstant: 30).isActive = true
        contentStack.addArrangedSubview(interactiveBtn)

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
        let scaleSlider = NSSlider(value: prefs.subScale, minValue: 0.45, maxValue: 2.0, target: self, action: #selector(handleSubScaleSlider(_:)))
        scaleSlider.isContinuous = true
        contentStack.addArrangedSubview(scaleSlider)

        let posHdr = sectionHeader("\(L10n.tr("字幕位置", "Subtitle Position")) (\(prefs.subPos)%)")
        subPosHeaderLabel = posHdr
        let snapBtn = makeMiniBtn(L10n.tr("黑边", "Black Bar"), tag: 0, action: #selector(handleBlackBarSnap))
        let posHdrRow = NSStackView(views: [posHdr, NSView(), snapBtn])
        posHdrRow.orientation = .horizontal
        posHdrRow.alignment = .centerY
        contentStack.addArrangedSubview(posHdrRow)
        let posSlider = NSSlider(value: Double(prefs.subPos), minValue: 50, maxValue: 135, target: self, action: #selector(handleSubPosSlider(_:)))
        posSlider.isContinuous = true
        contentStack.addArrangedSubview(posSlider)

        let delayHdr = sectionHeader(String(format: L10n.tr("字幕延迟 (%+.1fs)", "Subtitle Delay (%+.1fs)"), latestState.subDelay))
        subDelayHeaderLabel = delayHdr
        contentStack.addArrangedSubview(delayHdr)
        let delayRow = NSStackView(views: [
            makeMiniBtn("-0.5s", tag: -5, action: #selector(handleSubDelay(_:))),
            makeMiniBtn("-0.1s", tag: -1, action: #selector(handleSubDelay(_:))),
            makeMiniBtn("0.0s", tag: 0, action: #selector(handleSubDelay(_:))),
            makeMiniBtn("+0.1s", tag: 1, action: #selector(handleSubDelay(_:))),
            makeMiniBtn("+0.5s", tag: 5, action: #selector(handleSubDelay(_:)))
        ])
        delayRow.orientation = .horizontal
        delayRow.spacing = 4
        contentStack.addArrangedSubview(delayRow)

        contentStack.addArrangedSubview(sectionHeader(L10n.tr("影院字幕外观 (PingFang SC)", "Cinema Subtitle Style")))
        let styleNames = [
            L10n.tr("影院纯白", "White"),
            L10n.tr("HDR 柔白", "HDR Soft"),
            L10n.tr("电影暖黄", "Gold"),
            L10n.tr("底框", "Box")
        ]
        let styleRow = NSStackView(views: styleNames.enumerated().map { idx, title in
            let b = makeMiniBtn(title, tag: idx, action: #selector(handleSubStylePreset(_:)))
            if prefs.subStylePreset == idx {
                b.contentTintColor = SakerTheme.amber
                b.layer?.borderColor = SakerTheme.amber.withAlphaComponent(0.75).cgColor
            }
            return b
        })
        styleRow.orientation = .horizontal
        styleRow.spacing = 4
        contentStack.addArrangedSubview(styleRow)

        let boldBtn = NSButton(
            checkboxWithTitle: L10n.tr("字幕加粗 (高对比清晰度)", "Bold Subtitle Typography"),
            target: self,
            action: #selector(handleSubBoldToggle(_:))
        )
        boldBtn.state = prefs.subBold ? .on : .off
        contentStack.addArrangedSubview(boldBtn)

        let loadBtn = SakerTheme.pillButton(title: L10n.tr("加载外挂字幕…", "Load External Subtitle…"), accent: false, target: self, action: #selector(handleLoadExtSub))
        loadBtn.heightAnchor.constraint(equalToConstant: 28).isActive = true
        contentStack.addArrangedSubview(loadBtn)
        contentStack.addArrangedSubview(captionLabel(L10n.tr(
            "支持直接拖入 .srt / .ass / .ssa / .vtt / .sup，自动识别 UTF-8 / GBK / Big5 编码。",
            "Drag & drop .srt / .ass / .ssa / .vtt / .sup; auto-detects UTF-8 / GBK / Big5."
        )))

        contentStack.addArrangedSubview(sectionHeader(L10n.tr("主字幕轨道", "Primary Subtitle")))
        let subTracks = latestState.tracks.filter { $0.kind == "sub" }
        let offBtn = makeTrackButton(title: L10n.tr("关闭主字幕", "Off"), selected: subTracks.allSatisfy { !$0.selected }, tag: 0, action: #selector(handleSelectSub(_:)))
        contentStack.addArrangedSubview(offBtn)
        for t in subTracks {
            let b = makeTrackButton(title: t.displayLabel, selected: t.selected, tag: Int(t.id), action: #selector(handleSelectSub(_:)))
            contentStack.addArrangedSubview(b)
        }

        if subTracks.count >= 2 {
            contentStack.addArrangedSubview(sectionHeader(L10n.tr("双语副字幕 (顶部同屏)", "Secondary Subtitle (Dual)")))
            let secOff = makeTrackButton(
                title: L10n.tr("关闭副字幕", "Off"),
                selected: latestState.secondarySubId <= 0,
                tag: 0,
                action: #selector(handleSelectSecondarySub(_:))
            )
            contentStack.addArrangedSubview(secOff)
            for t in subTracks {
                let b = makeTrackButton(
                    title: t.displayLabel,
                    selected: latestState.secondarySubId == t.id,
                    tag: Int(t.id),
                    action: #selector(handleSelectSecondarySub(_:))
                )
                contentStack.addArrangedSubview(b)
            }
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

        let metalBtn = NSButton(checkboxWithTitle: L10n.tr("XDR 扩展动态范围输出 (16-bit EDR)", "Extended Dynamic Range (16-bit EDR)"), target: self, action: #selector(handleMetalToggle(_:)))
        metalBtn.state = prefs.metalGpuNextEnabled ? .on : .off
        contentStack.addArrangedSubview(metalBtn)
        if !videoRendererStatus.isEmpty {
            contentStack.addArrangedSubview(captionLabel(videoRendererStatus))
        }

        // Video Transforms, Frame Step, A-B Loop, Audio Delay & Color EQ (Windows x64 Parity)
        if !usingRustAudioEngine && !latestState.isAudioOnly {
            contentStack.addArrangedSubview(sectionHeader(L10n.tr("画面比例、旋转与逐帧 / A-B 循环", "Aspect, Rotate, Frame & A-B Loop")))
            let aspectOpts: [(String, Int)] = [(L10n.tr("自动", "Auto"), 0), ("16:9", 1), ("2.39", 2), ("4:3", 3), ("1:1", 4)]
            let aspectRow = NSStackView(views: aspectOpts.map { makeMiniBtn($0.0, tag: $0.1, action: #selector(handleAspect(_:))) })
            aspectRow.orientation = .horizontal
            aspectRow.spacing = 4
            contentStack.addArrangedSubview(aspectRow)

            let abLabel: String = {
                if latestState.abLoopA != nil && latestState.abLoopB != nil { return "A-B ✓" }
                if latestState.abLoopA != nil { return "A → ?" }
                return "A-B"
            }()
            let toolRow = NSStackView(views: [
                makeMiniBtn(L10n.tr("旋转 \(latestState.videoRotate)°", "Rot \(latestState.videoRotate)°"), tag: 0, action: #selector(handleRotate)),
                makeMiniBtn(abLabel, tag: 0, action: #selector(handleABLoop)),
                makeMiniBtn(L10n.tr("上一帧", "◀ Frame"), tag: -1, action: #selector(handleFrameStep(_:))),
                makeMiniBtn(L10n.tr("下一帧", "Frame ▶"), tag: 1, action: #selector(handleFrameStep(_:)))
            ])
            toolRow.orientation = .horizontal
            toolRow.spacing = 4
            contentStack.addArrangedSubview(toolRow)

            let aDelayHdr = sectionHeader(String(format: L10n.tr("音频延迟 (%+.1fs)", "Audio Delay (%+.1fs)"), latestState.audioDelay))
            audioDelayHeaderLabel = aDelayHdr
            contentStack.addArrangedSubview(aDelayHdr)
            let aDelayRow = NSStackView(views: [
                makeMiniBtn("-0.1s", tag: -1, action: #selector(handleAudioDelay(_:))),
                makeMiniBtn("0.0s", tag: 0, action: #selector(handleAudioDelay(_:))),
                makeMiniBtn("+0.1s", tag: 1, action: #selector(handleAudioDelay(_:)))
            ])
            aDelayRow.orientation = .horizontal
            aDelayRow.spacing = 6
            contentStack.addArrangedSubview(aDelayRow)

            let eqHdrRow = NSStackView()
            eqHdrRow.orientation = .horizontal
            eqHdrRow.alignment = .centerY
            eqHdrRow.spacing = 8
            eqHdrRow.addArrangedSubview(sectionHeader(L10n.tr("视频色彩调节 (Color EQ)", "Video Color EQ")))
            let resetEqBtn = makeMiniBtn(L10n.tr("重置", "Reset"), tag: 0, action: #selector(handleResetColorEQ))
            eqHdrRow.addArrangedSubview(resetEqBtn)
            contentStack.addArrangedSubview(eqHdrRow)

            let colorParams: [(String, Int, Int)] = [
                (L10n.tr("亮度", "Bright"), 0, latestState.brightness),
                (L10n.tr("对比", "Contr"), 1, latestState.contrast),
                (L10n.tr("饱和", "Satur"), 2, latestState.saturation),
                (L10n.tr("伽马", "Gamma"), 3, latestState.gamma)
            ]
            for (label, tag, val) in colorParams {
                let nameLbl = NSTextField(labelWithString: label)
                nameLbl.font = .systemFont(ofSize: 10.5, weight: .medium)
                nameLbl.textColor = SakerTheme.textSecondary
                nameLbl.alignment = .right
                nameLbl.translatesAutoresizingMaskIntoConstraints = false
                nameLbl.widthAnchor.constraint(equalToConstant: 42).isActive = true

                let sl = NSSlider(value: Double(val), minValue: -50, maxValue: 50, target: self, action: #selector(handleColorEQSlider(_:)))
                sl.tag = tag
                sl.controlSize = .mini
                sl.isContinuous = true
                sl.translatesAutoresizingMaskIntoConstraints = false
                sl.widthAnchor.constraint(equalToConstant: 158).isActive = true
                colorEqSliders[tag] = sl

                let valLbl = NSTextField(labelWithString: String(format: "%+d", val))
                valLbl.font = .monospacedDigitSystemFont(ofSize: 10, weight: .regular)
                valLbl.textColor = val != 0 ? SakerTheme.amber : SakerTheme.textSecondary
                valLbl.alignment = .right
                valLbl.translatesAutoresizingMaskIntoConstraints = false
                valLbl.widthAnchor.constraint(equalToConstant: 36).isActive = true
                colorEqLabels[tag] = valLbl

                let row = NSStackView(views: [nameLbl, sl, valLbl])
                row.orientation = .horizontal
                row.alignment = .centerY
                row.spacing = 6
                contentStack.addArrangedSubview(row)
            }

            contentStack.addArrangedSubview(sectionHeader(L10n.tr("实时视频锐化 / 超分滤镜", "Video Sharpen / Upscale Filter")))
            let shaderRow = NSStackView(views: [
                makeMiniBtn(L10n.tr("关闭", "Off"), tag: 0, action: #selector(handleShaderPreset(_:))),
                makeMiniBtn(L10n.tr("影院锐化", "Cinema"), tag: 1, action: #selector(handleShaderPreset(_:))),
                makeMiniBtn("Anime", tag: 2, action: #selector(handleShaderPreset(_:)))
            ])
            shaderRow.orientation = .horizontal
            shaderRow.spacing = 6
            contentStack.addArrangedSubview(shaderRow)
        }

        // CoreAudio HAL USB DAC Exclusive Mode (P2)
        contentStack.addArrangedSubview(sectionHeader(L10n.tr("纯 Rust 发烧音频输出 (CoreAudio HAL)", "Pure-Rust Hi-Fi Output (CoreAudio HAL)")))
        let exclBtn = NSButton(
            checkboxWithTitle: L10n.tr("USB DAC 独占 / 自动匹配硬件采样率", "USB DAC Exclusive / Auto Hardware Rate"),
            target: self,
            action: #selector(handleDacExclusive(_:))
        )
        exclBtn.state = prefs.dacExclusiveMode ? .on : .off
        exclBtn.isEnabled = usingRustAudioEngine || latestState.filePath.isEmpty
        contentStack.addArrangedSubview(exclBtn)
        if !usingRustAudioEngine && !latestState.filePath.isEmpty {
            contentStack.addArrangedSubview(captionLabel(L10n.tr("当前为视频 / libmpv 音轨（纯 Rust 独占与交叉馈送仅无损音乐生效）", "Video / libmpv stream (Rust Exclusive & Crossfeed apply to lossless music)")))
        } else if !audioRouteStatus.isEmpty {
            contentStack.addArrangedSubview(captionLabel(audioRouteStatus))
        }

        let rgSeg = NSSegmentedControl(
            labels: [
                L10n.tr("RG 关", "RG Off"),
                L10n.tr("单曲增益", "Track RG"),
                L10n.tr("专辑增益", "Album RG")
            ],
            trackingMode: .selectOne,
            target: self,
            action: #selector(handleReplayGainSeg(_:))
        )
        rgSeg.selectedSegment = min(max(prefs.replayGainMode, 0), 2)
        rgSeg.controlSize = .small
        rgSeg.isEnabled = usingRustAudioEngine || latestState.filePath.isEmpty
        contentStack.addArrangedSubview(rgSeg)

        let visBtn = NSButton(
            checkboxWithTitle: L10n.tr("24 段实时 FFT 频谱与 VU 表", "24-Band Live FFT Spectrum & VU Meter"),
            target: self,
            action: #selector(handleVisualizerToggle(_:))
        )
        visBtn.state = prefs.visualizerEnabled ? .on : .off
        visBtn.isEnabled = usingRustAudioEngine || latestState.filePath.isEmpty
        contentStack.addArrangedSubview(visBtn)

        // Pure-Rust 64-Bit 10-Band PEQ + AutoEQ Importer (also bridged to libmpv video audio!)
        let activePeqName: String = {
            if let st = peqState, st.enabled {
                let name = st.presetName.isEmpty ? "Custom" : st.presetName
                return String(format: "%@ · Preamp %+.1f dB", name, st.preampDb)
            }
            if usingRustAudioEngine && bitExactActive {
                return L10n.tr("均衡器关闭 · 真独占 Bit-Exact 1:1", "PEQ Off · Verified Bit-Exact 1:1")
            }
            if usingRustAudioEngine {
                return L10n.tr("均衡器关闭 · 系统混音软件直通", "PEQ Off · Direct Software Passthrough")
            }
            return L10n.tr("均衡器关闭 (PEQ Off)", "Equalizer Off")
        }()
        contentStack.addArrangedSubview(sectionHeader(L10n.tr("10 段参数均衡器 (PEQ · 音乐与视频通用)", "10-Band Parametric EQ (Music & Video)")))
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
        cfBtn.isEnabled = usingRustAudioEngine || latestState.filePath.isEmpty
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
    @objc private func handleOpenInteractiveSubEditor() { onOpenInteractiveSubEditor?() }
    @objc private func handleSubScaleSlider(_ sender: NSSlider) {
        let next = min(max((sender.doubleValue * 100.0).rounded() / 100.0, 0.45), 2.0)
        SakerPreferences.shared.subScale = next
        subScaleHeaderLabel?.stringValue = String(format: L10n.tr("字幕大小 (%.2f×)", "Subtitle Size (%.2f×)"), next)
        onSetSubScale?(next)
    }
    @objc private func handleSubPosSlider(_ sender: NSSlider) {
        let next = min(max(Int(sender.doubleValue.rounded()), 50), 135)
        SakerPreferences.shared.subPos = next
        subPosHeaderLabel?.stringValue = "\(L10n.tr("字幕位置", "Subtitle Position")) (\(next)%)"
        onSetSubPos?(next)
    }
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
    @objc private func handleSelectSecondarySub(_ sender: NSButton) { onSelectSecondarySubTrack?(Int64(sender.tag)) }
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
    @objc private func handleAspect(_ sender: NSButton) {
        let ratios = ["-1", "16:9", "2.39:1", "4:3", "1:1"]
        let r = ratios.indices.contains(sender.tag) ? ratios[sender.tag] : "-1"
        latestState.aspectOverride = r
        onSetAspectRatio?(r)
    }
    @objc private func handleRotate() { onRotateVideo?() }
    @objc private func handleABLoop() { onCycleABLoop?() }
    @objc private func handleFrameStep(_ sender: NSButton) { onFrameStep?(sender.tag > 0) }
    @objc private func handleAudioDelay(_ sender: NSButton) {
        let next = sender.tag == 0 ? 0.0 : (latestState.audioDelay + Double(sender.tag) * 0.1)
        latestState.audioDelay = next
        audioDelayHeaderLabel?.stringValue = String(format: L10n.tr("音频延迟 (%+.1fs)", "Audio Delay (%+.1fs)"), next)
        onAdjustAudioDelay?(next)
    }
    @objc private func handleColorEQSlider(_ sender: NSSlider) {
        let v = Int(sender.doubleValue.rounded())
        switch sender.tag {
        case 0: latestState.brightness = v
        case 1: latestState.contrast = v
        case 2: latestState.saturation = v
        default: latestState.gamma = v
        }
        if let lbl = colorEqLabels[sender.tag] {
            lbl.stringValue = String(format: "%+d", v)
            lbl.textColor = v != 0 ? SakerTheme.amber : SakerTheme.textSecondary
        }
        onSetVideoColorEQ?(latestState.brightness, latestState.contrast, latestState.saturation, latestState.gamma)
    }
    @objc private func handleResetColorEQ() {
        latestState.brightness = 0
        latestState.contrast = 0
        latestState.saturation = 0
        latestState.gamma = 0
        for tag in 0...3 {
            colorEqSliders[tag]?.doubleValue = 0
            colorEqLabels[tag]?.stringValue = "+0"
            colorEqLabels[tag]?.textColor = SakerTheme.textSecondary
        }
        onSetVideoColorEQ?(0, 0, 0, 0)
    }
    @objc private func handleDacExclusive(_ sender: NSButton) {
        let on = sender.state == .on
        SakerPreferences.shared.dacExclusiveMode = on
        onToggleDacExclusive?(on)
    }
    @objc private func handleReplayGainSeg(_ sender: NSSegmentedControl) {
        let mode = sender.selectedSegment
        SakerPreferences.shared.replayGainMode = mode
        onSetReplayGainMode?(mode)
    }
    @objc private func handleVisualizerToggle(_ sender: NSButton) {
        let on = sender.state == .on
        SakerPreferences.shared.visualizerEnabled = on
        onToggleVisualizer?(on)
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
    @objc private func handleSubStylePreset(_ sender: NSButton) {
        SakerPreferences.shared.subStylePreset = sender.tag
        onSetSubStylePreset?(sender.tag)
        rebuildContent()
    }
    @objc private func handleSubBoldToggle(_ sender: NSButton) {
        let on = sender.state == .on
        SakerPreferences.shared.subBold = on
        onToggleSubBold?(on)
    }
    @objc private func handleShaderPreset(_ sender: NSButton) {
        onSetShaderPreset?(sender.tag)
    }
}
