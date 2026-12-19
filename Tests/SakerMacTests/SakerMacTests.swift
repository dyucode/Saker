import XCTest
import AppKit
import AVFoundation
@testable import SakerMac

private final class LiveEngineObserver: MPVEngineDelegate {
    var onLoaded: ((PlaybackState) -> Void)?
    func mpvEngineDidLoadFile(_ engine: MPVEngine, state: PlaybackState) {
        onLoaded?(state)
    }
    func mpvEngineDidUpdateState(_ engine: MPVEngine, state: PlaybackState) {}
    func mpvEngineDidEndFile(_ engine: MPVEngine, eofReached: Bool) {}
    func mpvEngineDidFail(_ engine: MPVEngine, message: String) {}
}

final class SakerMacTests: XCTestCase {
    private static func collectButtons(in view: NSView) -> [NSButton] {
        var result: [NSButton] = []
        if let btn = view as? NSButton {
            result.append(btn)
        }
        for sub in view.subviews {
            result.append(contentsOf: collectButtons(in: sub))
        }
        return result
    }

    func testAutoLetterboxSubtitleFitsTextAndBluRayPGS() {
        let textWide = SakerMediaRules.computeAutoLetterboxSubtitle(
            winW: 1920, winH: 1080, vidW: 3840, vidH: 1600, isBitmapSub: false
        )
        XCTAssertTrue((0.60...0.74).contains(textWide.scale))
        XCTAssertEqual(textWide.pos, 100)
        XCTAssertEqual(textWide.marginY, 8)

        let pgsBD = SakerMediaRules.computeAutoLetterboxSubtitle(
            winW: 1920, winH: 1080, vidW: 3840, vidH: 2160, isBitmapSub: true
        )
        XCTAssertTrue((0.58...0.68).contains(pgsBD.scale))
        XCTAssertTrue((111...115).contains(pgsBD.pos))
        XCTAssertEqual(pgsBD.marginY, 8)
    }

    func testBitmapSubtitleCodecDetection() {
        XCTAssertTrue(SakerMediaRules.isBitmapSubtitleCodec("hdmv_pgs_subtitle"))
        XCTAssertTrue(SakerMediaRules.isBitmapSubtitleCodec("dvd_subtitle"))
        XCTAssertFalse(SakerMediaRules.isBitmapSubtitleCodec("subrip"))
        XCTAssertFalse(SakerMediaRules.isBitmapSubtitleCodec("ass"))
    }

    func testMediaExtensionAndTimeFormat() {
        XCTAssertTrue(SakerMediaRules.isVideoPath("/Movies/Dune.2160p.HDR10.mkv"))
        XCTAssertTrue(SakerMediaRules.isAudioPath("/Music/Nocturne.flac"))
        XCTAssertTrue(SakerMediaRules.isSubtitlePath("/Volumes/Movie/E04 (high).Chinese_2.srt"))
        XCTAssertFalse(SakerMediaRules.isMediaPath("/Volumes/Movie/E04 (high).Chinese_2.srt"))
        let parsed = SakerMediaRules.parseCleanTitleAndArtist(fromPath: "/Volumes/Music/周杰伦 - 一点点.flac")
        XCTAssertEqual(parsed.title, "一点点")
        XCTAssertEqual(parsed.artist, "周杰伦")
        let movieParsed = SakerMediaRules.parseCleanTitleAndArtist(
            fromPath: "/Volumes/Movie/Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv"
        )
        XCTAssertEqual(movieParsed.title, "Batman vs Superman Dawn Of Justice (2016)")
        XCTAssertEqual(movieParsed.artist, "")
        XCTAssertEqual(SakerMediaRules.formatTime(65), "01:05")
        XCTAssertEqual(SakerMediaRules.formatTime(3661), "1:01:01")
    }

    @MainActor
    func testEveryFloatingOSCButtonClicksCleanlyWithLowLatency() {
        _ = NSApplication.shared
        let osc = FloatingOSCView(frame: NSRect(x: 0, y: 0, width: 1080, height: 106))
        XCTAssertFalse(osc.mouseDownCanMoveWindow, "OSC must never steal scrub drags to move window")

        var hits = 0
        osc.onTogglePause = { hits += 1 }
        osc.onPrevTrack = { hits += 1 }
        osc.onNextTrack = { hits += 1 }
        osc.onSeekRelative = { _ in hits += 1 }
        osc.onTapRewind = { hits += 1 }
        osc.onTapForward = { hits += 1 }
        osc.onToggleShuffle = { hits += 1 }
        osc.onCycleRepeat = { hits += 1 }
        osc.onToggleMute = { hits += 1 }
        osc.onToggleInspectorTab = { _ in hits += 1 }
        osc.onToggleStats = { hits += 1 }
        osc.onTogglePiP = { hits += 1 }
        osc.onToggleFullscreen = { hits += 1 }

        // 1. Video Mode edge-to-edge deck (10 buttons: Play, Rew, Fwd, Mute, Sub, AV, List, Stats, PiP, FS)
        var videoState = PlaybackState()
        videoState.isAudioOnly = false
        osc.update(state: videoState, statsActive: true)
        osc.layoutSubtreeIfNeeded()
        let videoVisible = Self.collectButtons(in: osc).filter { !$0.isHidden && !($0.superview?.isHidden ?? false) && !($0.superview?.superview?.isHidden ?? false) }
        XCTAssertEqual(videoVisible.count, 9, "Minimalist Video deck should expose all 9 visible controls at 1080pt")

        // 2. Music Mode symmetric 3-zone deck (12 buttons: DSP, Stats, Shuffle, Prev, Rew, Play, Fwd, Next, Repeat, Queue, Mute, FS)
        var musicState = PlaybackState()
        musicState.isAudioOnly = true
        osc.update(state: musicState, statsActive: true, dspActive: true, shuffleEnabled: true, repeatMode: .all)
        osc.layoutSubtreeIfNeeded()
        let musicVisible = Self.collectButtons(in: osc).filter { !$0.isHidden && !($0.superview?.isHidden ?? false) && !($0.superview?.superview?.isHidden ?? false) }
        XCTAssertEqual(musicVisible.count, 11, "Minimalist Music 3-zone deck should expose all 11 visible controls at 1080pt")

        // Click every button across both decks and assert <100ms latency
        let allButtons = Self.collectButtons(in: osc)
        XCTAssertEqual(allButtons.count, 20, "Expected 9 video + 11 music OSC buttons")
        let t0 = CFAbsoluteTimeGetCurrent()
        for btn in allButtons {
            btn.performClick(nil)
        }
        let elapsedMs = (CFAbsoluteTimeGetCurrent() - t0) * 1000.0
        XCTAssertEqual(hits, allButtons.count, "Every OSC button must fire its action")
        XCTAssertLessThan(elapsedMs, 100.0, "All OSC button clicks should complete in <100ms, got \(elapsedMs)ms")
    }

    @MainActor
    func testEveryInspectorTabAndButtonClicksCleanlyWithZeroCrashes() {
        _ = NSApplication.shared
        let inspector = InspectorPanelView(frame: NSRect(x: 0, y: 0, width: 310, height: 600))
        XCTAssertFalse(inspector.mouseDownCanMoveWindow)

        var mockState = PlaybackState()
        mockState.filePath = "/Movies/Test.mkv"
        mockState.tracks = [
            MediaTrack(id: 1, kind: "audio", title: "Atmos", lang: "en", codec: "truehd", selected: true),
            MediaTrack(id: 1, kind: "sub", title: "Chinese PGS", lang: "chi", codec: "hdmv_pgs_subtitle", selected: true),
            MediaTrack(id: 2, kind: "sub", title: "English SRT", lang: "eng", codec: "subrip", selected: false)
        ]
        mockState.chapters = [
            ChapterItem(id: 0, title: "Opening", startSeconds: 0.0),
            ChapterItem(id: 1, title: "Act I", startSeconds: 120.0)
        ]
        let mockCue = CueSheetData(
            albumTitle: "The Dark Side of the Moon",
            albumPerformer: "Pink Floyd",
            audioPath: "/Music/Album.flac",
            tracks: [
                CueTrackItem(id: 1, title: "Speak to Me", performer: "Pink Floyd", startSeconds: 0.0),
                CueTrackItem(id: 2, title: "Breathe", performer: "Pink Floyd", startSeconds: 67.49)
            ]
        )
        inspector.update(
            state: mockState,
            playlist: ["/Movies/Test.mkv", "/Movies/Test2.mkv"],
            cue: mockCue,
            activeCueTrack: 1,
            usingRustAudio: true,
            bitExact: true,
            audioRoute: "FLAC · 96.0 kHz → 96.0 kHz · Bit-Exact 1:1",
            rendererStatus: "Metal EDR (gpu-next · macvk) · EDR 2.0×"
        )

        var callbackCount = 0
        inspector.onSelectSubTrack = { _ in callbackCount += 1 }
        inspector.onSelectSecondarySubTrack = { _ in callbackCount += 1 }
        inspector.onSelectAudioTrack = { _ in callbackCount += 1 }
        inspector.onToggleAutoSubFit = { _ in callbackCount += 1 }
        inspector.onSetSubScale = { _ in callbackCount += 1 }
        inspector.onSetSubPos = { _ in callbackCount += 1 }
        inspector.onSnapSubBlackBar = { callbackCount += 1 }
        inspector.onAdjustSubDelay = { _ in callbackCount += 1 }
        inspector.onSetSpeed = { _ in callbackCount += 1 }
        inspector.onToggleHwdec = { _ in callbackCount += 1 }
        inspector.onToggleDeband = { _ in callbackCount += 1 }
        inspector.onToggleMetalRenderer = { _ in callbackCount += 1 }
        inspector.onSetAspectRatio = { _ in callbackCount += 1 }
        inspector.onRotateVideo = { callbackCount += 1 }
        inspector.onCycleABLoop = { callbackCount += 1 }
        inspector.onFrameStep = { _ in callbackCount += 1 }
        inspector.onAdjustAudioDelay = { _ in callbackCount += 1 }
        inspector.onSetVideoColorEQ = { _, _, _, _ in callbackCount += 1 }
        inspector.onToggleDacExclusive = { _ in callbackCount += 1 }
        inspector.onSetReplayGainMode = { _ in callbackCount += 1 }
        inspector.onToggleVisualizer = { _ in callbackCount += 1 }
        inspector.onSetPeqPreset = { _ in callbackCount += 1 }
        inspector.onSetPeqBand = { _, _ in callbackCount += 1 }
        inspector.onImportAutoEq = { callbackCount += 1 }
        inspector.onToggleCrossfeed = { _ in callbackCount += 1 }
        inspector.onSelectCueTrack = { _ in callbackCount += 1 }
        inspector.onOpenPlaylistItem = { _ in callbackCount += 1 }
        inspector.onSeekChapter = { _ in callbackCount += 1 }
        inspector.onClose = { callbackCount += 1 }
        inspector.onLoadExternalSub = { callbackCount += 1 }

        for tab in 0...2 {
            inspector.setTab(tab)
            let buttons = Self.collectButtons(in: inspector)
            XCTAssertGreaterThan(buttons.count, 2, "Tab \(tab) should render interactive buttons")
            let t0 = CFAbsoluteTimeGetCurrent()
            for btn in buttons {
                btn.performClick(nil)
            }
            let elapsedMs = (CFAbsoluteTimeGetCurrent() - t0) * 1000.0
            XCTAssertLessThan(elapsedMs, 150.0, "Tab \(tab) button torture exceeded latency budget: \(elapsedMs)ms")
        }
        XCTAssertGreaterThan(callbackCount, 20, "All inspector buttons across 3 tabs should dispatch cleanly")
    }

    @MainActor
    func testWelcomeAndPlayerWindowLifecycleControls() {
        _ = NSApplication.shared
        let wc = WelcomeWindowController()
        guard let wContent = wc.window?.contentView else {
            XCTFail("WelcomeWindowController missing contentView")
            return
        }
        let wButtons = Self.collectButtons(in: wContent)
        XCTAssertGreaterThanOrEqual(wButtons.count, 2)

        let scrub = SakerScrubBar(frame: NSRect(x: 0, y: 0, width: 400, height: 18))
        XCTAssertFalse(scrub.mouseDownCanMoveWindow)
        scrub.minValue = 0
        scrub.maxValue = 100
        scrub.doubleVal = 42
        XCTAssertEqual(scrub.doubleVal, 42)

        let pc = PlayerWindowController()
        XCTAssertEqual(pc.window?.acceptsMouseMovedEvents, true, "Window MUST accept mouseMoved events to wake auto-hidden HUD")
        // Verify AutoLayout NEVER clamps macOS Fullscreen width (regression test for 919pt pillarbox clamp!)
        if let win = pc.window {
            win.setFrame(NSRect(x: 0, y: 0, width: 1512, height: 982), display: true)
            win.contentView?.layoutSubtreeIfNeeded()
            XCTAssertEqual(win.contentView?.bounds.width ?? 0, 1512, accuracy: 2.0, "Player window must expand edge-to-edge to full 1512pt MacBook Pro width")
            XCTAssertEqual(win.contentView?.bounds.height ?? 0, 982, accuracy: 2.0, "Player window must expand edge-to-edge to full 982pt height")
        }
        XCTAssertTrue(
            NSApp.windows.allSatisfy { !$0.title.hasSuffix("- mpv") },
            "Embedded vo=libmpv MUST NEVER spawn a rogue standalone mpv NSWindow!"
        )
        var returnedToWelcome = false
        pc.onReturnToWelcome = { returnedToWelcome = true }
        // Verify narrow minSize (420x240) with Inspector open produces zero collapsed HUD / layout conflicts
        if let win = pc.window {
            win.setFrame(NSRect(x: 0, y: 0, width: 420, height: 240), display: true)
            pc.toggleInspector(tab: 1)
            win.contentView?.layoutSubtreeIfNeeded()
            XCTAssertEqual(win.contentView?.bounds.width ?? 0, 420, accuracy: 2.0)
            pc.toggleInspector(tab: 1)
        }
        pc.toggleStatsOverlay()
        pc.toggleStatsOverlay()
        pc.toggleShuffle()
        pc.cycleRepeatMode()
        pc.cycleRepeatMode()
        pc.cycleRepeatMode()
        pc.handleSmartTransportTap(forward: true)
        pc.setPlaybackSpeed(1.0)
        pc.cycleABLoop()
        pc.cycleABLoop()
        pc.cycleAspectRatio()
        pc.rotateVideoClockwise()
        pc.frameStep(forward: true)
        pc.frameStep(forward: false)
        pc.setAudioDelay(0.1)
        pc.setAudioDelay(0.0)
        pc.toggleInspector(tab: 0)
        pc.toggleInspector(tab: 1)
        pc.toggleInspector(tab: 2)
        pc.toggleInspector(tab: 2)
        pc.togglePiP()
        pc.togglePiP()
        pc.handleBackToWelcome()
        XCTAssertTrue(returnedToWelcome, "Back button must return cleanly to Welcome window")
        pc.teardownEngine()

        let prefsWin = PreferencesWindowController()
        XCTAssertNotNil(prefsWin.window?.contentView)
        prefsWin.refresh()
    }

    func testGbkCueDecodingFolderExpansionAndDedicatedSeriesMemory() throws {
        let tmpDir = URL(fileURLWithPath: NSTemporaryDirectory())
            .resolvingSymlinksInPath()
            .appendingPathComponent("saker_gbk_suite_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let flacURL = tmpDir.appendingPathComponent("Fantasy.flac")
        try Data("fLaC".utf8).write(to: flacURL)

        let cueText = """
        PERFORMER "周杰伦"
        TITLE "范特西"
        FILE "Fantasy.wav" WAVE
          TRACK 01 AUDIO
            TITLE "爱在西元前"
            INDEX 01 00:00:00
          TRACK 02 AUDIO
            TITLE "简单爱"
            INDEX 01 04:30:00
        """
        let enc = CFStringConvertEncodingToNSStringEncoding(CFStringEncoding(CFStringEncodings.GB_18030_2000.rawValue))
        guard let gbkData = cueText.data(using: String.Encoding(rawValue: enc)) else {
            XCTFail("Failed to encode GB18030 test string")
            return
        }
        let cueURL = tmpDir.appendingPathComponent("Fantasy.cue")
        try gbkData.write(to: cueURL)

        guard let parsed = RustCoreBridge.parseCueFile(cueURL.path) else {
            XCTFail("RustCoreBridge.parseCueFile failed on GBK Chinese CUE file")
            return
        }
        XCTAssertEqual(parsed.albumPerformer, "周杰伦")
        XCTAssertEqual(parsed.albumTitle, "范特西")
        XCTAssertEqual(parsed.tracks.count, 2)
        XCTAssertEqual(parsed.tracks[0].title, "爱在西元前")
        XCTAssertEqual(parsed.tracks[1].title, "简单爱")
        XCTAssertEqual(parsed.audioPath, flacURL.path, "CUE stem fallback should resolve .wav -> .flac")

        // Verify folder drag/open expansion deduplicates companion FLAC behind its CUE sheet
        let expanded = SakerMediaRules.expandMediaURLs([tmpDir])
        XCTAssertEqual(
            expanded.map { URL(fileURLWithPath: $0).resolvingSymlinksInPath().path },
            [cueURL.resolvingSymlinksInPath().path]
        )

        // Verify dedicated series_prefs table survives recent-history item removal
        let isolatedStore = HistoryStore(directoryURL: tmpDir.appendingPathComponent("store", isDirectory: true))
        let ep1 = "/Volumes/NAS/Anime/Shogun/Shogun.S01E01.mkv"
        let ep2 = "/Volumes/NAS/Anime/Shogun/Shogun.S01E02.mkv"
        isolatedStore.saveProgress(
            path: ep1,
            title: "Shogun S01E01",
            position: 120.0,
            duration: 3600.0,
            isAudio: false,
            tracks: [
                MediaTrack(id: 2, kind: "audio", title: "Japanese", lang: "jpn", codec: "flac", selected: true),
                MediaTrack(id: 5, kind: "sub", title: "简体中文", lang: "chi", codec: "ass", selected: true)
            ],
            subDelay: -0.25
        )
        isolatedStore.removeItem(path: ep1)
        XCTAssertTrue(isolatedStore.items.isEmpty)
        let inherited = isolatedStore.inheritedPreferences(for: ep2)
        XCTAssertNotNil(inherited, "Series preferences should survive recent-item eviction/removal")
        XCTAssertEqual(inherited?.subtitleDelay ?? 0, -0.25, accuracy: 1e-6)
    }

    func testLiveMpvEndToEndVideoDecodeSeekSubtitlesAndTeardown() throws {
        let testVideo = "/tmp/saker_e2e_test.mp4"
        let testSub = "/tmp/saker_e2e_test.srt"
        guard FileManager.default.fileExists(atPath: testVideo) else {
            throw XCTSkip("Live E2E media fixture not present at \(testVideo)")
        }

        // 1. Verify production `vo=libmpv` initializes cleanly on Apple Silicon
        let prodEngine = try MPVEngine(vo: "libmpv", ao: "null")
        XCTAssertNotNil(prodEngine.handle)
        prodEngine.destroyHandle()

        // 2. Run headless real 1080p MP4 + AAC + SRT E2E decode/seek/control regression (`vo=null, ao=null`)
        let engine = try MPVEngine(vo: "null", ao: "null")
        defer { engine.destroyHandle() }

        let loadedExp = expectation(description: "libmpv loaded real 1080p MP4")
        let observer = LiveEngineObserver()
        var loadedSnap: PlaybackState?
        observer.onLoaded = { snap in
            loadedSnap = snap
            loadedExp.fulfill()
        }
        engine.delegate = observer
        engine.loadFile(testVideo, startSeconds: nil)

        wait(for: [loadedExp], timeout: 8.0)

        guard let snap = loadedSnap else {
            XCTFail("Expected PlaybackState snapshot on file load")
            return
        }
        XCTAssertEqual(snap.videoWidth, 1920, "Real 1080p video width should decode to 1920")
        XCTAssertEqual(snap.videoHeight, 1080, "Real 1080p video height should decode to 1080")
        XCTAssertGreaterThan(snap.duration, 1.0, "Real test video duration should be > 1.0s")

        // Exercise live async controls rapidly (must never deadlock or crash)
        let t0 = CFAbsoluteTimeGetCurrent()
        engine.togglePause()
        engine.togglePause()
        engine.seek(to: 0.8, exact: true)
        engine.seekRelative(0.2)
        engine.setVolume(80)
        engine.toggleMute()
        engine.toggleMute()
        engine.setSpeed(1.25)
        engine.setSpeed(1.0)
        if FileManager.default.fileExists(atPath: testSub) {
            engine.addSubtitleFile(testSub, winW: 1920, winH: 1080)
        }
        let fit = engine.applyAutoSubtitleFit(winW: 1920, winH: 1080)
        XCTAssertEqual(fit.marginY, 8)
        let elapsedMs = (CFAbsoluteTimeGetCurrent() - t0) * 1000.0
        XCTAssertLessThan(elapsedMs, 250.0, "Live async control burst should stay low-latency, got \(elapsedMs)ms")
    }

    func testPureRustNeonFlacLyricsPeqCrossfeedEndToEnd() throws {
        XCTAssertTrue(RustCoreBridge.versionString.contains("Rust"), "Expected Pure-Rust core version string")
        XCTAssertTrue(RustCoreBridge.supportsAudioPath("/Music/Test.flac"))
        XCTAssertTrue(RustCoreBridge.supportsAudioPath("/Music/Audiophile.dsf"))
        XCTAssertFalse(RustCoreBridge.supportsAudioPath("/Movies/Dune.mkv"))

        let testFlac = "/tmp/saker_e2e_96k.flac"
        guard FileManager.default.fileExists(atPath: testFlac) else {
            throw XCTSkip("Live 96kHz FLAC fixture not present at \(testFlac)")
        }

        let rustAudio = RustAudioController()
        defer { rustAudio.destroy() }

        rustAudio.setPeqPreset(1) // Harman Reference 64-bit 10-band PEQ
        rustAudio.setCrossfeed(true) // Bauer Crossfeed
        rustAudio.setVolume(85.0)
        rustAudio.load(path: testFlac, startSeconds: 0.0)

        var readySnap: RustAudioSnapshot?
        for _ in 0..<40 {
            if let s = rustAudio.pollSnapshot(), s.active, s.sampleRate == 96_000 {
                readySnap = s
                break
            }
            Thread.sleep(forTimeInterval: 0.05)
        }

        guard let snap = readySnap else {
            XCTFail("Pure-Rust NEON engine failed to decode 96kHz FLAC fixture")
            return
        }
        XCTAssertEqual(snap.sampleRate, 96_000)
        XCTAssertGreaterThan(snap.duration, 1.0)
        XCTAssertEqual(snap.codec, "FLAC")

        // Exercise live seek, PEQ presets, crossfeed, pause/resume & bilingual LRC lookup
        rustAudio.seek(to: 0.5)
        Thread.sleep(forTimeInterval: 0.12)
        if let lyricSnap = rustAudio.pollSnapshot() {
            XCTAssertFalse(lyricSnap.lyricLine.isEmpty, "Expected Rust synced LRC primary lyric line at 0.5s")
            XCTAssertFalse(lyricSnap.lyricTranslation.isEmpty, "Expected Rust synced LRC bilingual translation at 0.5s")
        }
        for preset in 0...3 {
            rustAudio.setPeqPreset(preset)
        }

        // P1: Exercise custom 10-band PEQ slider update + AutoEQ .txt import + CUE sheet FFI
        rustAudio.setPeqBand(0, gainDb: 4.5)
        if let customPeq = rustAudio.peqState() {
            XCTAssertTrue(customPeq.enabled)
            XCTAssertEqual(customPeq.bandGains.count, 10)
            XCTAssertEqual(Double(customPeq.bandGains[0]), 4.5, accuracy: 0.05)
            XCTAssertLessThanOrEqual(customPeq.preampDb, -4.0)
        } else {
            XCTFail("Expected non-nil RustPeqState after custom band edit")
        }

        let autoEqTmp = "/tmp/saker_e2e_hd800s.txt"
        let autoEqContent = "Preamp: -6.1 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.8 dB Q 0.71\nFilter 2: ON PK Fc 6000 Hz Gain -3.5 dB Q 2.20\n"
        try autoEqContent.write(toFile: autoEqTmp, atomically: true, encoding: .utf8)
        let loadedProfile = rustAudio.loadAutoEqFile(autoEqTmp)
        XCTAssertEqual(loadedProfile, "saker_e2e_hd800s")
        if let autoEqState = rustAudio.peqState() {
            XCTAssertTrue(autoEqState.enabled)
            XCTAssertEqual(Double(autoEqState.preampDb), -6.1, accuracy: 0.05)
            XCTAssertEqual(Double(autoEqState.bandFreqs[0]), 105.0, accuracy: 0.5)
        }

        let testCue = "/tmp/saker_e2e_96k.cue"
        if FileManager.default.fileExists(atPath: testCue) {
            guard let cue = RustCoreBridge.parseCueFile(testCue) else {
                XCTFail("RustCoreBridge.parseCueFile failed on valid CUE fixture")
                return
            }
            XCTAssertEqual(cue.albumTitle, "Saker Reference Session")
            XCTAssertEqual(cue.tracks.count, 2)
            XCTAssertTrue(cue.audioPath.hasSuffix("saker_e2e_96k.flac"))
            XCTAssertEqual(cue.tracks[1].startSeconds, 1.0, accuracy: 0.02)
        }

        // P2: Exercise ReplayGain mode, 24-band Visualizer FFI & CoreAudio HAL Exclusive mode
        rustAudio.setReplayGainMode(1)
        XCTAssertEqual(rustAudio.replayGainMode(), 1)
        rustAudio.setReplayGainMode(0)
        XCTAssertEqual(rustAudio.replayGainMode(), 0)
        rustAudio.setVisualizerEnabled(true)
        Thread.sleep(forTimeInterval: 0.08)
        let visSnap = rustAudio.pollVisualizer()
        XCTAssertEqual(visSnap?.bands.count, 24)
        rustAudio.setVisualizerEnabled(false)

        rustAudio.setExclusive(true)
        Thread.sleep(forTimeInterval: 0.10)
        rustAudio.setExclusive(false)
        Thread.sleep(forTimeInterval: 0.08)

        rustAudio.setCrossfeed(false)
        rustAudio.setPaused(true)
        rustAudio.stop()
    }

    @MainActor
    func testMetalEDRVideoViewAndFallbackEngineFactory() throws {
        _ = NSApplication.shared
        let vv = MPVVideoView(frame: NSRect(x: 0, y: 0, width: 1280, height: 720))
        XCTAssertEqual(vv.metalLayer.pixelFormat, .rgba16Float)
        XCTAssertTrue(vv.metalLayer.wantsExtendedDynamicRangeContent)
        XCTAssertNotEqual(vv.metalLayerPointer, 0)

        vv.setRendererMode(useMetal: true)
        XCTAssertTrue(vv.isUsingMetalLayer)
        vv.setRendererMode(useMetal: false)
        XCTAssertFalse(vv.isUsingMetalLayer)

        // Verify fallback factory gracefully resolves either Metal EDR `gpu-next` or `OpenGL Core`
        // AND tears down cleanly on `@MainActor` even after loading a live video frame (zero macvk deadlock)
        vv.prepareMetalHostBeforeInit()
        let best = try MPVEngine.createBestAvailable(
            metalLayerPtr: vv.metalLayerPointer,
            preferMetal: true,
            ao: "null"
        )
        XCTAssertNotNil(best.handle)
        XCTAssertFalse(best.rendererLabel.isEmpty)
        if FileManager.default.fileExists(atPath: "/tmp/saker_e2e_test.mp4") {
            best.loadFile("/tmp/saker_e2e_test.mp4", startSeconds: nil)
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        _ = vv.recycleMetalLayer()
        best.destroyHandle()
        RunLoop.current.run(until: Date().addingTimeInterval(0.15))
    }

    func testCrossEpisodeSeriesInheritanceAndCommentaryAvoidance() throws {
        let ep1 = "/Volumes/NAS/Series/Shogun/Shogun.S01E01.2160p.mkv"
        let ep2 = "/Volumes/NAS/Series/Shogun/Shogun.S01E02.2160p.mkv"
        let movie = "/Volumes/NAS/Movies/Inception.2010.2160p.mkv"

        XCTAssertNotNil(SakerMediaRules.extractSeriesKey(ep1))
        XCTAssertEqual(SakerMediaRules.extractSeriesKey(ep1), SakerMediaRules.extractSeriesKey(ep2))
        XCTAssertNil(SakerMediaRules.extractSeriesKey(movie))

        let cn1 = "/Volumes/NAS/Anime/进击的巨人/进击的巨人 第01集.mkv"
        let cn2 = "/Volumes/NAS/Anime/进击的巨人/进击的巨人 第02集.mkv"
        XCTAssertNotNil(SakerMediaRules.extractSeriesKey(cn1))
        XCTAssertEqual(SakerMediaRules.extractSeriesKey(cn1), SakerMediaRules.extractSeriesKey(cn2))

        let ep2Tracks = [
            MediaTrack(id: 1, kind: "audio", title: "Dub", lang: "eng", codec: "eac3", selected: true),
            MediaTrack(id: 2, kind: "audio", title: "Director Commentary", lang: "jpn", codec: "aac", selected: false),
            MediaTrack(id: 3, kind: "audio", title: "Stereo", lang: "jpn", codec: "eac3", selected: false),
            MediaTrack(id: 10, kind: "sub", title: "繁體中文", lang: "chi", codec: "srt", selected: false),
            MediaTrack(id: 11, kind: "sub", title: "简体中文", lang: "chi", codec: "srt", selected: false)
        ]

        let savedAudioKey = "jpn\u{1f}Main\u{1f}flac"
        let savedSubKey = "chi\u{1f}简体中文\u{1f}ass"
        XCTAssertEqual(SakerMediaRules.resolveTrackID(in: ep2Tracks, kind: "audio", savedKey: savedAudioKey), 3)
        XCTAssertEqual(SakerMediaRules.resolveTrackID(in: ep2Tracks, kind: "sub", savedKey: savedSubKey), 11)
        XCTAssertEqual(SakerMediaRules.resolveTrackID(in: ep2Tracks, kind: "sub", savedKey: ""), -1)

        // Guard against Codex-flagged edge cases
        XCTAssertNil(SakerMediaRules.extractSeriesKey("/Volumes/NAS/Movies/Dune.1920x1080.BluRay.mkv"))
        XCTAssertNil(SakerMediaRules.extractSeriesKey("/Volumes/NAS/Movies/Dune.3840x2160.HDR.mkv"))
        XCTAssertFalse(SakerMediaRules.isCommentaryTrack("eng Director's Cut TrueHD"))
        XCTAssertFalse(SakerMediaRules.isSimplifiedSubVariant("English (Script) Disc 1"))
        XCTAssertFalse(SakerMediaRules.isTraditionalSubVariant("English (Pitch) Match"))
        let tcOnly = [MediaTrack(id: 20, kind: "sub", title: "繁體中文 CHT", lang: "chi", codec: "srt", selected: false)]
        XCTAssertNil(SakerMediaRules.resolveTrackID(in: tcOnly, kind: "sub", savedKey: savedSubKey))

        // 20-round full JSON restart persistence check
        let encoder = JSONEncoder()
        let decoder = JSONDecoder()
        for round in 1...20 {
            let item = HistoryItem(
                path: ep1,
                title: "Shogun S01E01",
                position: Double(round) * 42.5,
                duration: 3600.0,
                lastOpened: Date(),
                isAudio: false,
                audioKey: savedAudioKey,
                subtitleKey: savedSubKey,
                subtitleDelay: Double(round) * -0.1
            )
            let data = try encoder.encode([item])
            let decoded = try decoder.decode([HistoryItem].self, from: data)
            XCTAssertEqual(decoded.first?.position ?? 0, item.position, accuracy: 1e-6)
            XCTAssertEqual(decoded.first?.audioKey, savedAudioKey)
            XCTAssertEqual(decoded.first?.subtitleDelay ?? 0, item.subtitleDelay ?? 0, accuracy: 1e-6)
        }
    }

    func testNativeMKVSampleBufferEngineAudioVideoSeekAndControls() throws {
        // Prefer real NAS 4K HDR10 TrueHD MKV if mounted; otherwise synthesize a 2-second H.264+AAC MKV via ffmpeg.
        let nasMKV = "/Volumes/Movie/Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv"
        var testMKV = nasMKV
        var cleanupTemp = false
        if !FileManager.default.fileExists(atPath: nasMKV) {
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("saker_native_mkv_e2e.mkv").path
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/opt/homebrew/bin/ffmpeg")
            proc.arguments = [
                "-y", "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "testsrc=duration=2:size=640x360:rate=24",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=2",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k",
                tmp
            ]
            if (try? proc.run()) == nil {
                throw XCTSkip("Neither NAS MKV nor /opt/homebrew/bin/ffmpeg available")
            }
            proc.waitUntilExit()
            guard proc.terminationStatus == 0, FileManager.default.fileExists(atPath: tmp) else {
                throw XCTSkip("Could not synthesize MKV fixture")
            }
            testMKV = tmp
            cleanupTemp = true
        }
        defer {
            if cleanupTemp { try? FileManager.default.removeItem(atPath: testMKV) }
        }

        XCTAssertTrue(NativeMKVSampleBufferEngine.canAttemptFastPath(for: testMKV))

        final class MKVObserver: NativeMKVSampleBufferEngineDelegate {
            var loaded: PlaybackState?
            var updated: PlaybackState?
            var fallbackReason: String?
            let loadExp: XCTestExpectation
            let tickExp: XCTestExpectation
            var ticked = false
            init(loadExp: XCTestExpectation, tickExp: XCTestExpectation) {
                self.loadExp = loadExp
                self.tickExp = tickExp
            }
            func nativeMKVEngineDidLoadFile(_ engine: NativeMKVSampleBufferEngine, state: PlaybackState) {
                loaded = state
                loadExp.fulfill()
            }
            func nativeMKVEngineDidUpdateState(_ engine: NativeMKVSampleBufferEngine, state: PlaybackState) {
                updated = state
                if !ticked && state.position > 0.05 {
                    ticked = true
                    tickExp.fulfill()
                }
            }
            func nativeMKVEngineDidEndFile(_ engine: NativeMKVSampleBufferEngine) {}
            func nativeMKVEngineShouldFallbackToMpv(_ engine: NativeMKVSampleBufferEngine, path: String, atSeconds: Double, reason: String) {
                fallbackReason = reason
            }
        }

        let layer = AVSampleBufferDisplayLayer()
        let engine = NativeMKVSampleBufferEngine(displayLayer: layer)
        defer { engine.stop() }
        engine.setVolume(0.0) // silent CI/automated test

        let loadExp = expectation(description: "NativeMKV loaded MKV metadata")
        let tickExp = expectation(description: "NativeMKV playback clock advanced with healthy audio+video renderers")
        let obs = MKVObserver(loadExp: loadExp, tickExp: tickExp)
        engine.delegate = obs

        engine.loadFile(testMKV, startSeconds: nil, isNetworkVolume: testMKV == nasMKV)
        wait(for: [loadExp, tickExp], timeout: 10.0)

        XCTAssertNil(obs.fallbackReason, "NativeMKV unexpectedly fell back: \(obs.fallbackReason ?? "")")
        XCTAssertGreaterThan(obs.loaded?.videoWidth ?? 0, 0)
        XCTAssertGreaterThan(obs.loaded?.audioSampleRate ?? 0, 0)
        XCTAssertFalse(obs.loaded?.audioCodec.isEmpty ?? true)
        XCTAssertNotEqual(layer.status, .failed, "AVSampleBufferDisplayLayer entered failed state")

        // Exercise core transport controls: pause, resume, seek, speed, mute, A-B loop
        engine.togglePause()
        XCTAssertTrue(engine.state.isPaused)
        engine.togglePause()
        XCTAssertFalse(engine.state.isPaused)
        engine.setSpeed(1.25)
        XCTAssertEqual(engine.state.speed, 1.25, accuracy: 0.01)
        engine.setSpeed(1.0)
        engine.toggleMute()
        XCTAssertTrue(engine.state.isMuted)
        engine.toggleMute()
        engine.seek(to: 1.0)
        _ = engine.cycleABLoop()
        XCTAssertNotNil(engine.state.abLoopA)
        engine.stop()
    }

    func testScrubBarAntiSnapBackAndMinimalistHDRBadges() {
        // 1. SakerScrubBar anti-snap-back settle guard: stale pre-seek values must NEVER snap bar back!
        let bar = SakerScrubBar(frame: NSRect(x: 0, y: 0, width: 600, height: 22))
        bar.minValue = 0
        bar.maxValue = 7200 // 2-hour movie
        bar.updateLiveValue(100.0)
        XCTAssertEqual(bar.doubleVal, 100.0, accuracy: 0.01)

        // Simulate user dragging from 100s -> 3600s and releasing
        var lastScrub: (Double, Bool)?
        bar.onScrubChanged = { val, final in lastScrub = (val, final) }
        bar.doubleVal = 3600.0
        // Trigger mouseUp-equivalent settle guard via real synthetic mouseDown/mouseUp at 50% width
        let down = NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: NSPoint(x: 300, y: 11),
            modifierFlags: [],
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            eventNumber: 1,
            clickCount: 1,
            pressure: 1.0
        )
        let up = NSEvent.mouseEvent(
            with: .leftMouseUp,
            location: NSPoint(x: 300, y: 11),
            modifierFlags: [],
            timestamp: 0.05,
            windowNumber: 0,
            context: nil,
            eventNumber: 2,
            clickCount: 1,
            pressure: 0.0
        )
        if let down, let up {
            bar.mouseDown(with: down)
            bar.mouseUp(with: up)
            XCTAssertEqual(lastScrub?.1, true)
            let target = bar.doubleVal
            // Stale pre-seek engine tick at 100s must be ignored during settle window!
            bar.updateLiveValue(100.0)
            XCTAssertEqual(bar.doubleVal, target, accuracy: 1.0, "ScrubBar snapped back to stale pre-seek timestamp!")
            // Once engine lands near target, settle guard unlocks immediately
            bar.updateLiveValue(target + 0.5)
            XCTAssertEqual(bar.doubleVal, target + 0.5, accuracy: 0.01)
        }

        // 2. Minimalist top-right HDR badge invariants: ONLY active HDR/DoVi/HLG badges, ZERO for SDR
        var sdr = PlaybackState()
        sdr.videoWidth = 3840
        sdr.videoHeight = 2160
        sdr.colorGamma = "bt.1886"
        sdr.audioCodec = "TRUEHD"
        XCTAssertTrue(sdr.formatBadges.isEmpty, "SDR video must not show cluttered top-right badges")

        var hdr10 = sdr
        hdr10.colorGamma = "pq"
        XCTAssertEqual(hdr10.formatBadges, ["HDR10"])

        var hlg = sdr
        hlg.colorGamma = "hlg"
        XCTAssertEqual(hlg.formatBadges, ["HLG"])

        var dovi = sdr
        dovi.colorGamma = "dovi"
        XCTAssertEqual(dovi.formatBadges, ["Dolby Vision"])
    }

    func testOpeningMissingPathStopsActivePlaybackCleanly() {
        let ctrl = PlayerWindowController()
        defer { ctrl.teardownEngine() }
        // Opening a nonexistent file must never crash or throw and must stop any prior active state
        ctrl.openMedia(path: "/nonexistent/saker_regression_missing_file.mkv")
        XCTAssertFalse(ctrl.isStatsOverlayVisible)
        ctrl.setStatsOverlayVisible(true)
        XCTAssertTrue(ctrl.isStatsOverlayVisible)
        ctrl.setStatsOverlayVisible(false)
        XCTAssertFalse(ctrl.isStatsOverlayVisible)
    }

    func testInteractiveSubtitleOverlayDirectManipulation() {
        let overlay = SubtitleInteractiveOverlayView(frame: NSRect(x: 0, y: 0, width: 1280, height: 720))
        overlay.syncState(scale: 0.80, pos: 95, snapPos: 100, style: 0, bold: false)
        let boxBefore = overlay.guideBoxRect()
        XCTAssertGreaterThan(boxBefore.width, 200)
        XCTAssertGreaterThan(boxBefore.height, 36)

        var lastPos: Int?
        var lastScale: Double?
        var dismissed = false
        overlay.onPosChanged = { lastPos = $0 }
        overlay.onScaleChanged = { lastScale = $0 }
        overlay.onDismiss = { dismissed = true }

        // 1. Drag inside box downward to trigger magnetic snap to golden line (100%)
        let startPt = NSPoint(x: boxBefore.midX, y: boxBefore.midY)
        let endPt = NSPoint(x: boxBefore.midX, y: boxBefore.midY - 30)
        if let down = NSEvent.mouseEvent(with: .leftMouseDown, location: startPt, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, eventNumber: 1, clickCount: 1, pressure: 1),
           let drag = NSEvent.mouseEvent(with: .leftMouseDragged, location: endPt, modifierFlags: [], timestamp: 0.05, windowNumber: 0, context: nil, eventNumber: 2, clickCount: 1, pressure: 1),
           let up = NSEvent.mouseEvent(with: .leftMouseUp, location: endPt, modifierFlags: [], timestamp: 0.1, windowNumber: 0, context: nil, eventNumber: 3, clickCount: 1, pressure: 0) {
            overlay.mouseDown(with: down)
            overlay.mouseDragged(with: drag)
            overlay.mouseUp(with: up)
            XCTAssertEqual(lastPos, 100, "Dragging near black-bar golden line should magnetically snap to 100%")
        }

        // 2. Drag top-right corner handle outward to scale up
        let boxAfterMove = overlay.guideBoxRect()
        let cornerStart = NSPoint(x: boxAfterMove.maxX, y: boxAfterMove.maxY)
        let cornerEnd = NSPoint(x: boxAfterMove.maxX + 60, y: boxAfterMove.maxY + 40)
        if let down = NSEvent.mouseEvent(with: .leftMouseDown, location: cornerStart, modifierFlags: [], timestamp: 0.2, windowNumber: 0, context: nil, eventNumber: 4, clickCount: 1, pressure: 1),
           let drag = NSEvent.mouseEvent(with: .leftMouseDragged, location: cornerEnd, modifierFlags: [], timestamp: 0.25, windowNumber: 0, context: nil, eventNumber: 5, clickCount: 1, pressure: 1),
           let up = NSEvent.mouseEvent(with: .leftMouseUp, location: cornerEnd, modifierFlags: [], timestamp: 0.3, windowNumber: 0, context: nil, eventNumber: 6, clickCount: 1, pressure: 0) {
            overlay.mouseDown(with: down)
            overlay.mouseDragged(with: drag)
            overlay.mouseUp(with: up)
            XCTAssertGreaterThan(lastScale ?? 0, 0.90, "Dragging corner handle outward should scale subtitle up")
        }

        // 3. Clicking empty canvas dismisses editor cleanly
        if let clickEmpty = NSEvent.mouseEvent(with: .leftMouseDown, location: NSPoint(x: 40, y: 650), modifierFlags: [], timestamp: 0.4, windowNumber: 0, context: nil, eventNumber: 7, clickCount: 1, pressure: 1) {
            overlay.mouseDown(with: clickEmpty)
            XCTAssertTrue(dismissed)
        }
    }
}
