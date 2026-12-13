import XCTest
import AppKit
@testable import SakerMac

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
        inspector.update(state: mockState, playlist: ["/Movies/Test.mkv", "/Movies/Test2.mkv"])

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
        inspector.onOpenPlaylistItem = { _ in callbackCount += 1 }
        inspector.onSeekChapter = { _ in callbackCount += 1 }
        inspector.onClose = { callbackCount += 1 }
        // Keep modal dialog callback safe (non-blocking in unit test)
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
    func testWelcomeAndScrubBarNativeProperties() {
        _ = NSApplication.shared
        let wc = WelcomeWindowController()
        XCTAssertNotNil(wc.window)
        let buttons = Self.collectButtons(in: wc.window!.contentView!)
        XCTAssertGreaterThanOrEqual(buttons.count, 2)

        let scrub = SakerScrubBar(frame: NSRect(x: 0, y: 0, width: 400, height: 18))
        XCTAssertFalse(scrub.mouseDownCanMoveWindow)
        scrub.minValue = 0
        scrub.maxValue = 100
        scrub.doubleVal = 42
        XCTAssertEqual(scrub.doubleVal, 42)
    }
}
