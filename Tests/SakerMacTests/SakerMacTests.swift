import XCTest
import AppKit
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
        XCTAssertEqual(SakerMediaRules.formatTime(65), "01:05")
        XCTAssertEqual(SakerMediaRules.formatTime(3661), "1:01:01")
    }

    @MainActor
    func testEveryFloatingOSCButtonClicksCleanlyWithLowLatency() {
        _ = NSApplication.shared
        let osc = FloatingOSCView(frame: NSRect(x: 0, y: 0, width: 640, height: 80))
        XCTAssertFalse(osc.mouseDownCanMoveWindow, "OSC must never steal scrub drags to move window")

        var hits = 0
        osc.onTogglePause = { hits += 1 }
        osc.onSeekRelative = { _ in hits += 1 }
        osc.onToggleMute = { hits += 1 }
        osc.onToggleInspectorTab = { _ in hits += 1 }
        osc.onTogglePiP = { hits += 1 }
        osc.onToggleFullscreen = { hits += 1 }

        let buttons = Self.collectButtons(in: osc)
        XCTAssertGreaterThanOrEqual(buttons.count, 9, "Expected all 9 OSC buttons")

        let t0 = CFAbsoluteTimeGetCurrent()
        for btn in buttons {
            btn.performClick(nil)
        }
        let elapsedMs = (CFAbsoluteTimeGetCurrent() - t0) * 1000.0
        XCTAssertEqual(hits, buttons.count, "Every OSC button must fire its action")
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
            MediaTrack(id: 1, kind: "sub", title: "Chinese PGS", lang: "chi", codec: "hdmv_pgs_subtitle", selected: true)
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
            audioRoute: "FLAC · 96.0 kHz → 96.0 kHz · Bit-Exact 1:1",
            rendererStatus: "OpenGL Core · EDR 1.0×"
        )

        var callbackCount = 0
        inspector.onSelectSubTrack = { _ in callbackCount += 1 }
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
        inspector.onToggleDacExclusive = { _ in callbackCount += 1 }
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
        var returnedToWelcome = false
        pc.onReturnToWelcome = { returnedToWelcome = true }
        pc.toggleStatsOverlay()
        pc.toggleStatsOverlay()
        pc.toggleInspector(tab: 0)
        pc.toggleInspector(tab: 1)
        pc.toggleInspector(tab: 2)
        pc.toggleInspector(tab: 2)
        pc.togglePiP()
        pc.togglePiP()
        pc.handleBackToWelcome()
        XCTAssertTrue(returnedToWelcome, "Back button must return cleanly to Welcome window")
        pc.teardownEngine()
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

        // P2: Exercise CoreAudio HAL USB DAC Exclusive mode live toggle (must never crash on headless CI)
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

        // Verify fallback factory gracefully resolves either Metal EDR `gpu-next` or `OpenGL Core` without crashing
        let best = try MPVEngine.createBestAvailable(
            metalLayerPtr: vv.metalLayerPointer,
            preferMetal: true,
            ao: "null"
        )
        XCTAssertNotNil(best.handle)
        XCTAssertFalse(best.rendererLabel.isEmpty)
        best.destroyHandle()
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
}
