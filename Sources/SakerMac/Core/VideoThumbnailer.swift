import AppKit
import AVFoundation
import Foundation

/// Bounded, off-main-thread video frame thumbnail extractor (`160×90` @2x Retina = `320×180`).
/// Uses Apple `AVAssetImageGenerator` for MP4/MOV/M4V and fast keyframe `ffmpeg` pipe fallback
/// for MKV/TS/Blu-ray Remuxes, with latest-request coalescing and a strict 40-frame LRU cache.
public final class VideoThumbnailer {
    private let workQueue = DispatchQueue(label: "saker.thumbnailer", qos: .utility)
    private let stateLock = NSLock()
    private var currentPath: String = ""
    private var requestToken: UInt64 = 0
    private var cache: [Int: NSImage] = [:]
    private var cacheOrder: [Int] = []
    private let maxCachedFrames = 40
    private var avGenerator: AVAssetImageGenerator?
    private var activeFFmpegProcess: Process?

    public init() {}

    public func setMediaPath(_ path: String) {
        stateLock.lock()
        let changed = (path != currentPath)
        currentPath = path
        requestToken &+= 1
        if changed {
            cache.removeAll()
            cacheOrder.removeAll()
            avGenerator?.cancelAllCGImageGeneration()
            avGenerator = nil
            activeFFmpegProcess?.terminate()
            activeFFmpegProcess = nil
        }
        stateLock.unlock()

        guard changed, !path.isEmpty, !path.contains("://") else { return }
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        if ["mp4", "mov", "m4v"].contains(ext) {
            let asset = AVURLAsset(url: URL(fileURLWithPath: path))
            let gen = AVAssetImageGenerator(asset: asset)
            gen.appliesPreferredTrackTransform = true
            gen.maximumSize = CGSize(width: 320, height: 180)
            gen.requestedTimeToleranceBefore = CMTime(seconds: 1.5, preferredTimescale: 600)
            gen.requestedTimeToleranceAfter = CMTime(seconds: 1.5, preferredTimescale: 600)
            stateLock.lock()
            if currentPath == path {
                avGenerator = gen
            }
            stateLock.unlock()
        }
    }

    public func cancelAll() {
        stateLock.lock()
        requestToken &+= 1
        avGenerator?.cancelAllCGImageGeneration()
        activeFFmpegProcess?.terminate()
        activeFFmpegProcess = nil
        stateLock.unlock()
    }

    /// Requests a thumbnail near `seconds` (quantized to 2s buckets). Calls `completion` on main thread.
    public func requestThumbnail(at seconds: Double, completion: @escaping (Double, NSImage?) -> Void) {
        let bucket = max(0, Int((seconds / 2.0).rounded()))
        stateLock.lock()
        let path = currentPath
        if let hit = cache[bucket] {
            stateLock.unlock()
            DispatchQueue.main.async { completion(seconds, hit) }
            return
        }
        requestToken &+= 1
        let myToken = requestToken
        let gen = avGenerator
        stateLock.unlock()

        guard !path.isEmpty, !path.contains("://") else {
            DispatchQueue.main.async { completion(seconds, nil) }
            return
        }

        workQueue.async { [weak self] in
            guard let self else { return }
            guard self.isTokenCurrent(myToken) else { return }

            let targetSec = Double(bucket * 2)
            var resultImage: NSImage?

            if let gen {
                let cm = CMTime(seconds: targetSec, preferredTimescale: 600)
                if let cg = try? gen.copyCGImage(at: cm, actualTime: nil) {
                    resultImage = NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
                }
            }

            if resultImage == nil && self.isTokenCurrent(myToken) {
                resultImage = self.extractViaFFmpeg(path: path, seconds: targetSec, token: myToken)
            }

            guard self.isTokenCurrent(myToken) else { return }
            if let img = resultImage {
                self.storeInCache(bucket: bucket, image: img, expectedPath: path)
            }
            DispatchQueue.main.async {
                completion(seconds, resultImage)
            }
        }
    }

    private func isTokenCurrent(_ token: UInt64) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return token == requestToken
    }

    private func storeInCache(bucket: Int, image: NSImage, expectedPath: String) {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard currentPath == expectedPath else { return }
        if cache[bucket] == nil {
            cacheOrder.append(bucket)
            if cacheOrder.count > maxCachedFrames {
                let oldest = cacheOrder.removeFirst()
                cache.removeValue(forKey: oldest)
            }
        }
        cache[bucket] = image
    }

    private static let ffmpegPath: String? = {
        let candidates = [
            "/opt/homebrew/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/usr/bin/ffmpeg"
        ]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }()

    private func extractViaFFmpeg(path: String, seconds: Double, token: UInt64) -> NSImage? {
        guard let bin = Self.ffmpegPath else { return nil }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: bin)
        proc.arguments = [
            "-hide_banner", "-loglevel", "error",
            "-ss", String(format: "%.2f", max(0.0, seconds)),
            "-i", path,
            "-an", "-sn", "-dn",
            "-frames:v", "1",
            "-vf", "scale=320:180:force_original_aspect_ratio=decrease",
            "-q:v", "6",
            "-f", "image2pipe",
            "-vcodec", "mjpeg",
            "pipe:1"
        ]
        let outPipe = Pipe()
        proc.standardOutput = outPipe
        proc.standardError = FileHandle.nullDevice

        stateLock.lock()
        guard token == requestToken else {
            stateLock.unlock()
            return nil
        }
        activeFFmpegProcess = proc
        stateLock.unlock()

        defer {
            stateLock.lock()
            if activeFFmpegProcess === proc {
                activeFFmpegProcess = nil
            }
            stateLock.unlock()
        }

        let doneSem = DispatchSemaphore(value: 0)
        let dataLock = NSLock()
        var buffer = Data()
        let reader = outPipe.fileHandleForReading
        reader.readabilityHandler = { handle in
            let chunk = handle.availableData
            if chunk.isEmpty {
                handle.readabilityHandler = nil
                doneSem.signal()
            } else {
                dataLock.lock()
                buffer.append(chunk)
                dataLock.unlock()
            }
        }
        proc.terminationHandler = { _ in
            doneSem.signal()
        }

        do {
            try proc.run()
        } catch {
            reader.readabilityHandler = nil
            try? reader.close()
            return nil
        }

        // Wait up to 2.5s total (polling cancellation every 100ms) — NEVER blocks indefinitely!
        let deadline = Date().addingTimeInterval(2.5)
        while proc.isRunning && Date() < deadline && isTokenCurrent(token) {
            if doneSem.wait(timeout: .now() + 0.1) == .success && !proc.isRunning {
                break
            }
        }
        if proc.isRunning {
            proc.terminate()
            _ = doneSem.wait(timeout: .now() + 0.25)
            if proc.isRunning {
                kill(proc.processIdentifier, SIGKILL)
            }
            proc.waitUntilExit()
        }
        reader.readabilityHandler = nil
        // Drain any remaining bytes already buffered in pipe before closing
        if !proc.isRunning, proc.terminationStatus == 0 {
            let tail = reader.availableData
            if !tail.isEmpty {
                dataLock.lock()
                buffer.append(tail)
                dataLock.unlock()
            }
        }
        try? reader.close()
        guard !proc.isRunning, proc.terminationStatus == 0 else { return nil }
        dataLock.lock()
        let finalData = buffer
        dataLock.unlock()
        guard !finalData.isEmpty else { return nil }
        return NSImage(data: finalData)
    }
}
