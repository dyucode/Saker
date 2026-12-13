import XCTest
@testable import SakerMac

final class SakerMacTests: XCTestCase {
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
}
