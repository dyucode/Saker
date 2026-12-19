import AppKit
import Foundation
import MediaPlayer
import IOKit.pwr_mgt

public final class MediaRemoteBridge {
    public enum SleepAssertionMode: Equatable {
        case none
        case preventIdleSystemSleep // Music playback: screen may sleep, Mac/Wi-Fi/NAS stays awake
        case preventDisplaySleep    // Video playback: both screen and Mac stay awake
    }

    private var sleepAssertionID: IOPMAssertionID = 0
    private var activeSleepMode: SleepAssertionMode = .none

    public var onPlay: (() -> Void)?
    public var onPause: (() -> Void)?
    public var onTogglePlayPause: (() -> Void)?
    public var onNextTrack: (() -> Void)?
    public var onPreviousTrack: (() -> Void)?
    public var onSeekTo: ((Double) -> Void)?

    public init() {
        let center = MPRemoteCommandCenter.shared()
        center.playCommand.isEnabled = true
        center.pauseCommand.isEnabled = true
        center.togglePlayPauseCommand.isEnabled = true
        center.nextTrackCommand.isEnabled = true
        center.previousTrackCommand.isEnabled = true
        center.changePlaybackPositionCommand.isEnabled = true

        center.playCommand.addTarget { [weak self] _ in
            self?.onPlay?()
            return .success
        }
        center.pauseCommand.addTarget { [weak self] _ in
            self?.onPause?()
            return .success
        }
        center.togglePlayPauseCommand.addTarget { [weak self] _ in
            self?.onTogglePlayPause?()
            return .success
        }
        center.nextTrackCommand.addTarget { [weak self] _ in
            self?.onNextTrack?()
            return .success
        }
        center.previousTrackCommand.addTarget { [weak self] _ in
            self?.onPreviousTrack?()
            return .success
        }
        center.changePlaybackPositionCommand.addTarget { [weak self] event in
            if let posEvent = event as? MPChangePlaybackPositionCommandEvent {
                self?.onSeekTo?(posEvent.positionTime)
                return .success
            }
            return .commandFailed
        }
    }

    deinit {
        setSleepAssertion(.none)
    }

    private weak var cachedArtworkRef: NSImage?
    private var cachedArtworkItem: MPMediaItemArtwork?
    private var lastPublishedTitle: String = ""
    private var lastPublishedArtist: String = ""
    private var lastPublishedAlbum: String = ""
    private var lastPublishedDuration: Double = -1
    private var lastPublishedSpeed: Double = -1
    private var lastPublishedIsPlaying: Bool?
    private weak var lastPublishedArtworkRef: NSImage?
    private var lastPublishedPosition: Double = 0
    private var lastPublishedAt: CFAbsoluteTime = 0

    public func updateNowPlaying(
        title: String,
        artist: String = "",
        album: String = "",
        artwork: NSImage? = nil,
        position: Double,
        duration: Double,
        speed: Double = 1.0,
        isPlaying: Bool
    ) {
        let now = CFAbsoluteTimeGetCurrent()
        let sameArt = (artwork === lastPublishedArtworkRef)
        let metaChanged =
            title != lastPublishedTitle ||
            artist != lastPublishedArtist ||
            album != lastPublishedAlbum ||
            abs(duration - lastPublishedDuration) > 0.5 ||
            abs(speed - lastPublishedSpeed) > 0.01 ||
            isPlaying != lastPublishedIsPlaying ||
            !sameArt

        if !metaChanged {
            // macOS Control Center extrapolates elapsed time from `PlaybackRate`; only republish
            // on actual seek jumps (>= 1.5s drift) so we NEVER re-encode AppleJPEG artwork at 12.5 Hz!
            let expectedPos = isPlaying
                ? lastPublishedPosition + (now - lastPublishedAt) * max(0.25, speed)
                : lastPublishedPosition
            if abs(position - expectedPos) < 1.5 {
                return
            }
        }

        if artwork !== cachedArtworkRef {
            cachedArtworkRef = artwork
            if let artwork {
                let size = artwork.size.width > 8 ? artwork.size : NSSize(width: 512, height: 512)
                cachedArtworkItem = MPMediaItemArtwork(boundsSize: size) { _ in artwork }
            } else {
                cachedArtworkItem = nil
            }
        }

        var info: [String: Any] = [
            MPMediaItemPropertyTitle: title,
            MPNowPlayingInfoPropertyPlaybackRate: isPlaying ? max(0.25, speed) : 0.0,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: max(0.0, position)
        ]
        if !artist.isEmpty {
            info[MPMediaItemPropertyArtist] = artist
        }
        if !album.isEmpty {
            info[MPMediaItemPropertyAlbumTitle] = album
        }
        if duration > 0 {
            info[MPMediaItemPropertyPlaybackDuration] = duration
        }
        if let artItem = cachedArtworkItem {
            info[MPMediaItemPropertyArtwork] = artItem
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info

        lastPublishedTitle = title
        lastPublishedArtist = artist
        lastPublishedAlbum = album
        lastPublishedDuration = duration
        lastPublishedSpeed = speed
        lastPublishedIsPlaying = isPlaying
        lastPublishedArtworkRef = artwork
        lastPublishedPosition = max(0.0, position)
        lastPublishedAt = now
    }

    public func clearNowPlaying() {
        cachedArtworkRef = nil
        cachedArtworkItem = nil
        lastPublishedTitle = ""
        lastPublishedArtist = ""
        lastPublishedAlbum = ""
        lastPublishedDuration = -1
        lastPublishedSpeed = -1
        lastPublishedIsPlaying = nil
        lastPublishedArtworkRef = nil
        lastPublishedPosition = 0
        lastPublishedAt = 0
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
    }

    public func setSleepAssertion(_ mode: SleepAssertionMode) {
        guard mode != activeSleepMode else { return }
        if activeSleepMode != .none {
            IOPMAssertionRelease(sleepAssertionID)
            sleepAssertionID = 0
            activeSleepMode = .none
        }
        guard mode != .none else { return }
        let assertionType: String = (mode == .preventDisplaySleep)
            ? (kIOPMAssertionTypePreventUserIdleDisplaySleep as String)
            : (kIOPMAssertionTypePreventUserIdleSystemSleep as String)
        let reason: CFString = (mode == .preventDisplaySleep
            ? "Saker is playing video"
            : "Saker is playing lossless audio") as CFString
        var id: IOPMAssertionID = 0
        let result = IOPMAssertionCreateWithName(
            assertionType as CFString,
            IOPMAssertionLevel(kIOPMAssertionLevelOn),
            reason,
            &id
        )
        if result == kIOReturnSuccess {
            sleepAssertionID = id
            activeSleepMode = mode
        }
    }

    public func setPreventDisplaySleep(_ prevent: Bool) {
        setSleepAssertion(prevent ? .preventDisplaySleep : .none)
    }
}
