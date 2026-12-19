import Foundation

public struct MediaTrack: Identifiable, Equatable {
    public let id: Int64
    public let kind: String // "audio" or "sub"
    public let title: String
    public let lang: String
    public let codec: String
    public let selected: Bool

    public var resumeKey: String? {
        guard !lang.isEmpty || !title.isEmpty || !codec.isEmpty else { return nil }
        return [lang, title, codec].joined(separator: "\u{1f}")
    }

    public var displayLabel: String {
        var parts: [String] = []
        if !title.isEmpty { parts.append(title) }
        if !lang.isEmpty { parts.append(lang.uppercased()) }
        if !codec.isEmpty { parts.append(codec.uppercased()) }
        return parts.isEmpty ? "Track #\(id)" : parts.joined(separator: " · ")
    }
}

public struct ChapterItem: Identifiable, Equatable {
    public let id: Int
    public let title: String
    public let startSeconds: Double
}

public struct HistoryItem: Codable, Equatable, Identifiable {
    public var id: String { path }
    public let path: String
    public var title: String
    public var position: Double
    public var duration: Double
    public var lastOpened: Date
    public var isAudio: Bool
    public var audioKey: String?
    public var subtitleKey: String?
    public var subtitleDelay: Double?
}

public struct SubtitleAutoFitResult: Equatable {
    public let scale: Double
    public let pos: Int
    public let marginY: Int
}

public enum SakerMediaRules {
    public static let videoExtensions: Set<String> = [
        "mp4", "mkv", "mov", "m4v", "webm", "avi", "ts", "m2ts", "mts", "flv", "wmv", "mpg", "mpeg", "iso"
    ]
    public static let audioExtensions: Set<String> = [
        "flac", "alac", "wav", "aiff", "aif", "mp3", "m4a", "aac", "ogg", "opus", "ape", "wv", "dsf", "dff", "cue"
    ]
    public static let subtitleExtensions: Set<String> = [
        "srt", "ass", "ssa", "vtt", "sub", "sup", "idx"
    ]

    public static func isCuePath(_ path: String) -> Bool {
        URL(fileURLWithPath: path).pathExtension.lowercased() == "cue"
    }

    public static func isAudioPath(_ path: String) -> Bool {
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        return audioExtensions.contains(ext)
    }

    public static func isVideoPath(_ path: String) -> Bool {
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        return videoExtensions.contains(ext)
    }

    public static func isSubtitlePath(_ path: String) -> Bool {
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        return subtitleExtensions.contains(ext)
    }

    public static func isMediaPath(_ path: String) -> Bool {
        isVideoPath(path) || isAudioPath(path)
    }

    /// Detects whether `path` resides on a remote/network mount (SMB/NFS/AFP/WebDAV) or HTTP(S) URL.
    /// Call from background I/O queues so slow SMB mounts never stall `@MainActor`.
    public static func isNetworkVolumePath(_ path: String) -> Bool {
        if path.contains("://") { return true }
        let url = URL(fileURLWithPath: path)
        if let vals = try? url.resourceValues(forKeys: [.volumeIsLocalKey]),
           let isLocal = vals.volumeIsLocal {
            return !isLocal
        }
        return false
    }

    /// Extracts a clean human-readable fallback title (and optional artist) from a media filename,
    /// stripping file extensions (e.g. `.flac`, `.mkv`) and splitting `"Artist - Title"` patterns.
    public static func parseCleanTitleAndArtist(fromPath path: String) -> (title: String, artist: String) {
        if path.contains("://") {
            return (URL(string: path)?.lastPathComponent ?? path, "")
        }
        let stem = URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !stem.isEmpty else {
            return (URL(fileURLWithPath: path).lastPathComponent, "")
        }
        if isAudioPath(path) {
            for sep in [" - ", " – ", " — "] {
                if let range = stem.range(of: sep) {
                    let left = String(stem[..<range.lowerBound]).trimmingCharacters(in: .whitespaces)
                    let right = String(stem[range.upperBound...]).trimmingCharacters(in: .whitespaces)
                    // Ignore leading track numbers like "01 - Song" as artist
                    let leftIsNumber = !left.isEmpty && left.allSatisfy { $0.isNumber || $0 == "." }
                    if leftIsNumber && !right.isEmpty {
                        return (right, "")
                    }
                    if !left.isEmpty && !right.isEmpty {
                        return (right, left)
                    }
                }
            }
            return (stem, "")
        }
        return (cleanVideoDisplayTitle(stem), "")
    }

    /// Cleans scene-release video filenames (e.g. `Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR`)
    /// into Apple TV-style human titles (`Batman vs Superman Dawn Of Justice (2016)`), while leaving
    /// short/clean titles and episode markers (`S01E01`, `第01集`) completely intact.
    public static func cleanVideoDisplayTitle(_ rawStem: String) -> String {
        let trimmed = rawStem.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return rawStem }
        // Only normalize dots/underscores when the filename actually looks like a scene/dot-delimited release
        let dotCount = trimmed.filter { $0 == "." }.count
        let normalized: String
        if dotCount >= 2 || trimmed.contains("_") {
            normalized = trimmed
                .replacingOccurrences(of: ".", with: " ")
                .replacingOccurrences(of: "_", with: " ")
        } else {
            normalized = trimmed
        }
        let tokens = normalized.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard tokens.count >= 3 else { return trimmed }

        let techNoisePrefixes = [
            "2160p", "1080p", "720p", "480p", "4k", "8k", "uhd", "ultrahd",
            "bluray", "blu-ray", "bdrip", "bdremux", "remux", "web-dl", "webdl", "webrip",
            "hdr", "hdr10", "hdr10+", "dv", "dovi", "dolby", "hlg", "sdr",
            "atmos", "truehd", "dts", "dts-hd", "ddp", "dd+", "eac3", "ac3", "flac", "aac",
            "x265", "x264", "h265", "h264", "hevc", "av1", "10bit", "8bit"
        ]
        var kept: [String] = []
        for tok in tokens {
            let low = tok.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]()"))
            let isTech = techNoisePrefixes.contains { low == $0 || low.hasPrefix($0) && low.count <= $0.count + 4 && low.dropFirst($0.count).allSatisfy { $0.isNumber || $0 == "." || $0 == "+" || $0 == "-" } }
            if isTech {
                // Stop once technical release tags begin (as long as we already have a real title!)
                if !kept.isEmpty { break }
                continue
            }
            if kept.count >= 1, low.count == 4, let yr = Int(low), (1920...2099).contains(yr) {
                kept.append("(\(yr))")
                // Keep any trailing episode tag (`S01E02`) right after year, drop technical release suffix
                continue
            }
            kept.append(tok)
        }
        let result = kept.joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines)
        return result.isEmpty ? trimmed : result
    }

    /// Expands one or more file/folder URLs (from `NSOpenPanel`, Finder multi-open, or drag-and-drop)
    /// into a naturally sorted list of playable media paths.
    public static func expandMediaURLs(_ urls: [URL]) -> [String] {
        var collected: [String] = []
        let fm = FileManager.default
        for url in urls {
            if !url.isFileURL {
                collected.append(url.absoluteString)
                continue
            }
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: url.path, isDirectory: &isDir) else { continue }
            if isDir.boolValue {
                let folderItems = collectMediaInDirectory(url, maxDepth: 2)
                collected.append(contentsOf: folderItems)
            } else if isMediaPath(url.path) {
                collected.append(url.path)
            }
        }
        // Deduplicate while preserving order (symlink-normalized)
        var seen = Set<String>()
        return collected.filter {
            let canonical = URL(fileURLWithPath: $0).resolvingSymlinksInPath().path
            return seen.insert(canonical).inserted
        }
    }

    private static func collectMediaInDirectory(_ dir: URL, maxDepth: Int) -> [String] {
        guard maxDepth >= 0,
              let entries = try? FileManager.default.contentsOfDirectory(
                  at: dir,
                  includingPropertiesForKeys: [.isDirectoryKey],
                  options: [.skipsHiddenFiles]
              ) else {
            return []
        }
        let sorted = entries.sorted { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
        let directCues = sorted.filter { isCuePath($0.path) }
        // If a CD rip folder has a single `.cue` image + single lossless file, prefer the `.cue` entry
        var cueAudioTargets = Set<String>()
        for cueURL in directCues {
            if let sheet = RustCoreBridge.parseCueFile(cueURL.path) {
                cueAudioTargets.insert(sheet.audioPath)
                cueAudioTargets.insert(URL(fileURLWithPath: sheet.audioPath).resolvingSymlinksInPath().path)
            }
        }

        var result: [String] = []
        for entry in sorted {
            let isSubDir = (try? entry.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) ?? false
            if isSubDir {
                if maxDepth > 0 {
                    result.append(contentsOf: collectMediaInDirectory(entry, maxDepth: maxDepth - 1))
                }
            } else {
                let resolvedEntry = entry.resolvingSymlinksInPath().path
                if isMediaPath(entry.path)
                    && !cueAudioTargets.contains(entry.path)
                    && !cueAudioTargets.contains(resolvedEntry) {
                    result.append(entry.path)
                }
            }
        }
        return result
    }

    public static func isBitmapSubtitleCodec(_ codec: String) -> Bool {
        let lower = codec.lowercased()
        return lower.contains("pgs")
            || lower.contains("dvd_subtitle")
            || lower.contains("vobsub")
            || lower.contains("dvb_subtitle")
            || lower.contains("xsub")
            || lower.contains("bitmap")
            || lower.contains("sup")
    }

    /// Cinema-calibrated subtitle auto-fit powered directly by Saker's shared Pure-Rust Core
    /// (`saker_core_compute_sub_autofit` in `libsaker_core.a`) so Windows & macOS stay 100% identical.
    public static func computeAutoLetterboxSubtitle(
        winW: Double,
        winH: Double,
        vidW: Int,
        vidH: Int,
        isBitmapSub: Bool
    ) -> SubtitleAutoFitResult {
        return RustCoreBridge.computeAutoLetterboxSubtitle(
            winW: winW,
            winH: winH,
            vidW: vidW,
            vidH: vidH,
            isBitmapSub: isBitmapSub
        )
    }

    public static func formatTime(_ seconds: Double) -> String {
        guard seconds.isFinite && seconds >= 0 else { return "00:00" }
        let total = Int(seconds.rounded(.down))
        let h = total / 3600
        let m = (total % 3600) / 60
        let s = total % 60
        if h > 0 {
            return String(format: "%d:%02d:%02d", h, m, s)
        }
        return String(format: "%02d:%02d", m, s)
    }

    public static func isCommentaryTrack(_ label: String) -> Bool {
        let low = label.lowercased()
        return low.contains("commentary")
            || low.contains("audio description")
            || low.contains("descriptive")
            || low.contains("visually impaired")
            || label.contains("评论")
            || label.contains("导评")
            || label.contains("解说")
            || label.contains("旁白")
    }

    private static func hasAsciiToken(_ lower: String, _ targets: Set<String>) -> Bool {
        lower.split { !$0.isLetter && !$0.isNumber }.contains { targets.contains(String($0)) }
    }

    public static func isSimplifiedSubVariant(_ label: String) -> Bool {
        let low = label.lowercased()
        return low.contains("zh-cn") || low.contains("zh_cn")
            || hasAsciiToken(low, ["chs", "hans", "sc", "gb"])
            || label.contains("简")
    }

    public static func isTraditionalSubVariant(_ label: String) -> Bool {
        let low = label.lowercased()
        return low.contains("zh-tw") || low.contains("zh_tw")
            || low.contains("zh-hk") || low.contains("zh_hk")
            || hasAsciiToken(low, ["cht", "hant", "tc", "big5"])
            || label.contains("繁")
    }

    public static func trackLanguageFamily(_ label: String) -> String? {
        if label.contains("中文") || label.contains("简体") || label.contains("繁體")
            || label.contains("繁体") || label.contains("国语") || label.contains("粤语")
            || label.contains("中字") {
            return "zh"
        }
        if label.contains("日语") || label.contains("日文") || label.contains("日本語") { return "ja" }
        if label.contains("英语") || label.contains("英文") { return "en" }
        if label.contains("韩语") || label.contains("韩文") || label.contains("한국어") { return "ko" }

        let tokens = label.lowercased().split { !$0.isLetter && !$0.isNumber }
        for tok in tokens {
            switch String(tok) {
            case "zh", "chi", "zho", "chs", "cht", "hans", "hant", "chinese", "mandarin", "cantonese":
                return "zh"
            case "ja", "jpn", "jp", "japanese":
                return "ja"
            case "en", "eng", "english":
                return "en"
            case "ko", "kor", "korean":
                return "ko"
            case "fr", "fre", "fra", "french":
                return "fr"
            case "de", "ger", "deu", "german":
                return "de"
            case "es", "spa", "spanish":
                return "es"
            default:
                break
            }
        }
        return nil
    }

    /// Extracts a normalized `(parent_dir::series_title)` key for episodic TV/anime filenames
    /// (`S01E02`, `01x02`, `EP02`, `E02`, `第02集/话`, ` - 02`). Returns `nil` for standalone movies.
    public static func extractSeriesKey(_ path: String) -> String? {
        let url = URL(fileURLWithPath: path)
        let stem = url.deletingPathExtension().lastPathComponent
        let patterns = [
            #"(?i)(?:^|[^a-z0-9])s\d{1,2}e\d{1,3}(?:[^a-z0-9]|$)"#,
            #"(?i)(?:^|[^a-z0-9])ep?\d{2,3}(?:[^a-z0-9]|$)"#,
            #"(?i)(?:^|[^a-z0-9])\d{1,2}x\d{2,3}(?:[^a-z0-9]|$)"#,
            #"第\d{1,3}[集话話期回]"#,
            #" - \d{2,3}(?:[^0-9]|$)"#
        ]
        var prefix: String?
        for pat in patterns {
            if let range = stem.range(of: pat, options: .regularExpression) {
                prefix = String(stem[..<range.lowerBound])
                break
            }
        }
        guard let rawPrefix = prefix else { return nil }
        let normalized = rawPrefix
            .lowercased()
            .map { ($0.isLetter || $0.isNumber) ? $0 : " " }
        let cleanTitle = String(normalized)
            .split(separator: " ")
            .joined(separator: " ")
        guard !cleanTitle.isEmpty else { return nil }
        let parent = url.deletingLastPathComponent().path.lowercased()
        return "\(parent)::\(cleanTitle)"
    }

    /// Resolves a saved track `resumeKey` across reloads or subsequent episodes in the same series.
    /// 1. Exact unique `resumeKey` match takes top priority (duplicate ambiguous keys return `nil`).
    /// 2. Falls back to language-family match while strictly avoiding commentary/AD tracks.
    public static func resolveTrackID(in tracks: [MediaTrack], kind: String, savedKey: String?) -> Int64? {
        guard let key = savedKey else { return nil }
        if kind == "sub" && key.isEmpty {
            return tracks.contains(where: { $0.kind == "sub" }) ? -1 : nil
        }
        guard !key.isEmpty else { return nil }

        let exact = tracks.filter { $0.kind == kind && $0.resumeKey == key }
        if !exact.isEmpty {
            return exact.count == 1 ? exact.first?.id : nil
        }

        let readableSaved = key.replacingOccurrences(of: "\u{1f}", with: " ")
        guard let targetLang = trackLanguageFamily(readableSaved) else { return nil }
        let wantCommentary = isCommentaryTrack(readableSaved)
        let wantSC = isSimplifiedSubVariant(readableSaved)
        let wantTC = isTraditionalSubVariant(readableSaved)

        let candidates = tracks.filter { t in
            guard t.kind == kind else { return false }
            let text = "\(t.lang) \(t.title) \(t.codec)"
            return trackLanguageFamily(text) == targetLang && isCommentaryTrack(text) == wantCommentary
        }
        if candidates.count == 1, let only = candidates.first {
            let onlyText = "\(only.lang) \(only.title)"
            if targetLang == "zh"
                && ((wantSC && isTraditionalSubVariant(onlyText))
                    || (wantTC && isSimplifiedSubVariant(onlyText))) {
                return nil
            }
            return only.id
        }
        if candidates.count > 1 && targetLang == "zh" {
            if wantSC {
                let sc = candidates.filter { isSimplifiedSubVariant("\($0.lang) \($0.title)") }
                if sc.count == 1 { return sc.first?.id }
            } else if wantTC {
                let tc = candidates.filter { isTraditionalSubVariant("\($0.lang) \($0.title)") }
                if tc.count == 1 { return tc.first?.id }
            }
        }
        return nil
    }
}

public final class SakerPreferences {
    public static let shared = SakerPreferences()
    private let defaults = UserDefaults.standard

    public var subAutoFit: Bool {
        get { defaults.object(forKey: "saker.subAutoFit") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "saker.subAutoFit") }
    }
    public var subScale: Double {
        get { defaults.object(forKey: "saker.subScale") as? Double ?? 0.66 }
        set { defaults.set(min(max(newValue, 0.45), 2.0), forKey: "saker.subScale") }
    }
    public var subPos: Int {
        get { defaults.object(forKey: "saker.subPos") as? Int ?? 100 }
        set { defaults.set(min(max(newValue, 50), 135), forKey: "saker.subPos") }
    }
    /// Cinema subtitle style preset:
    /// `0` = Cinema White (`#F8FAFC`), `1` = HDR Soft (`#CFD6E0`, 1000-nit XDR eye-safe),
    /// `2` = Cinema Gold (`#FDE047`), `3` = Translucent Glass Box (`#78000000` backdrop).
    public var subStylePreset: Int {
        get { defaults.object(forKey: "saker.subStylePreset") as? Int ?? 0 }
        set { defaults.set(min(max(newValue, 0), 3), forKey: "saker.subStylePreset") }
    }
    public var subBold: Bool {
        get { defaults.object(forKey: "saker.subBold") as? Bool ?? false }
        set { defaults.set(newValue, forKey: "saker.subBold") }
    }
    public var hwdecEnabled: Bool {
        get { defaults.object(forKey: "saker.hwdecEnabled") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "saker.hwdecEnabled") }
    }
    public var debandEnabled: Bool {
        get { defaults.object(forKey: "saker.debandEnabled") as? Bool ?? false }
        set { defaults.set(newValue, forKey: "saker.debandEnabled") }
    }
    public var volume: Double {
        get { defaults.object(forKey: "saker.volume") as? Double ?? 100.0 }
        set { defaults.set(min(max(newValue, 0.0), 150.0), forKey: "saker.volume") }
    }
    public var peqPreset: Int {
        get { defaults.object(forKey: "saker.peqPreset") as? Int ?? 0 }
        set { defaults.set(min(max(newValue, 0), 3), forKey: "saker.peqPreset") }
    }
    public var crossfeedEnabled: Bool {
        get { defaults.object(forKey: "saker.crossfeed") as? Bool ?? false }
        set { defaults.set(newValue, forKey: "saker.crossfeed") }
    }
    public var dacExclusiveMode: Bool {
        get { defaults.object(forKey: "saker.dacExclusiveMode") as? Bool ?? false }
        set { defaults.set(newValue, forKey: "saker.dacExclusiveMode") }
    }
    public var autoEqProfilePath: String {
        get { defaults.string(forKey: "saker.autoEqProfilePath") ?? "" }
        set { defaults.set(newValue, forKey: "saker.autoEqProfilePath") }
    }
    public var metalGpuNextEnabled: Bool {
        get { defaults.object(forKey: "saker.metalGpuNext") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "saker.metalGpuNext") }
    }
    /// `0 = Off (Bit-Exact eligible)`, `1 = Track`, `2 = Album`
    public var replayGainMode: Int {
        get { defaults.object(forKey: "saker.replayGainMode") as? Int ?? 0 }
        set { defaults.set(min(max(newValue, 0), 2), forKey: "saker.replayGainMode") }
    }
    public var visualizerEnabled: Bool {
        get { defaults.object(forKey: "saker.visualizerEnabled") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "saker.visualizerEnabled") }
    }
    public var resumePlaybackEnabled: Bool {
        get { defaults.object(forKey: "saker.resumePlayback") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "saker.resumePlayback") }
    }
    public var preferredAudioLangs: String {
        get { defaults.string(forKey: "saker.preferredAudioLangs") ?? "zh,zh-CN,chi,zho,jpn,ja,en" }
        set { defaults.set(newValue, forKey: "saker.preferredAudioLangs") }
    }
    public var preferredSubLangs: String {
        get { defaults.string(forKey: "saker.preferredSubLangs") ?? "zh,zh-CN,chi,zho,chs,sc,en" }
        set { defaults.set(newValue, forKey: "saker.preferredSubLangs") }
    }
}

public final class HistoryStore {
    public static let shared = HistoryStore()
    private let fileURL: URL
    private let seriesFileURL: URL
    private let storeLock = NSLock()
    private let ioQueue = DispatchQueue(label: "saker.history.io", qos: .utility)
    private var _items: [HistoryItem] = []
    private var _seriesMap: [String: HistoryItem] = [:]
    private var writeGeneration: UInt64 = 0

    public var items: [HistoryItem] {
        storeLock.lock()
        defer { storeLock.unlock() }
        return _items
    }

    public init(directoryURL: URL? = nil) {
        let dir: URL
        if let directoryURL {
            dir = directoryURL
        } else {
            let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
                ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support")
            dir = appSupport.appendingPathComponent("Saker", isDirectory: true)
        }
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        self.fileURL = dir.appendingPathComponent("history.json")
        self.seriesFileURL = dir.appendingPathComponent("series_prefs.json")
        self.load()
    }

    public func load() {
        let decodedItems: [HistoryItem]? = {
            guard let data = try? Data(contentsOf: fileURL) else { return nil }
            return try? JSONDecoder().decode([HistoryItem].self, from: data)
        }()
        let decodedSeries: [String: HistoryItem]? = {
            guard let data = try? Data(contentsOf: seriesFileURL) else { return nil }
            return try? JSONDecoder().decode([String: HistoryItem].self, from: data)
        }()
        storeLock.lock()
        if let decodedItems {
            _items = decodedItems
                .filter { !SakerMediaRules.isSubtitlePath($0.path) }
                .sorted { $0.lastOpened > $1.lastOpened }
        }
        if let decodedSeries {
            _seriesMap = decodedSeries
        }
        storeLock.unlock()
    }

    public func saveProgress(path: String, title: String, position: Double, duration: Double, isAudio: Bool, tracks: [MediaTrack] = [], subDelay: Double = 0) {
        guard !path.isEmpty, !SakerMediaRules.isSubtitlePath(path) else { return }
        let cleanPos = (duration > 15 && position > duration - 8) ? 0.0 : max(0.0, position)
        let subtitles = tracks.filter { $0.kind == "sub" }
        let selectedSub = subtitles.first(where: { $0.selected })
        let subKey = !subtitles.isEmpty && selectedSub == nil ? "" : selectedSub?.resumeKey
        let entry = HistoryItem(
            path: path,
            title: title.isEmpty ? URL(fileURLWithPath: path).lastPathComponent : title,
            position: cleanPos,
            duration: max(0.0, duration),
            lastOpened: Date(),
            isAudio: isAudio,
            audioKey: tracks.first(where: { $0.kind == "audio" && $0.selected })?.resumeKey,
            subtitleKey: subKey,
            subtitleDelay: subDelay.isFinite ? subDelay : nil
        )

        storeLock.lock()
        _items.removeAll { $0.path == path }
        _items.insert(entry, at: 0)
        if _items.count > 300 {
            _items = Array(_items.prefix(300))
        }
        // Persist series-level track/subtitle preferences in a dedicated dictionary so playing
        // hundreds of music files never evicts TV/anime cross-episode preferences!
        if !isAudio,
           let sKey = SakerMediaRules.extractSeriesKey(path),
           (entry.audioKey != nil || entry.subtitleKey != nil || (entry.subtitleDelay ?? 0) != 0) {
            _seriesMap[sKey] = entry
        }
        writeGeneration &+= 1
        let gen = writeGeneration
        let snapItems = _items
        let snapSeries = _seriesMap
        storeLock.unlock()

        persist(items: snapItems, series: snapSeries, generation: gen)
    }

    public func removeItem(path: String) {
        storeLock.lock()
        _items.removeAll { $0.path == path }
        writeGeneration &+= 1
        let gen = writeGeneration
        let snapItems = _items
        let snapSeries = _seriesMap
        storeLock.unlock()
        persist(items: snapItems, series: snapSeries, generation: gen)
    }

    public func resumePosition(for path: String) -> Double? {
        guard SakerPreferences.shared.resumePlaybackEnabled else { return nil }
        storeLock.lock()
        let item = _items.first(where: { $0.path == path })
        storeLock.unlock()
        guard let item, item.position >= 3.0 else {
            return nil
        }
        return item.position
    }

    /// Returns exact per-file saved track preferences if present, otherwise inherits from the most
    /// recent episode in the same TV/anime series (`SakerMediaRules.extractSeriesKey`).
    public func inheritedPreferences(for path: String) -> HistoryItem? {
        storeLock.lock()
        defer { storeLock.unlock() }
        if let exact = _items.first(where: { $0.path == path }) {
            return exact
        }
        guard let key = SakerMediaRules.extractSeriesKey(path) else { return nil }
        if let dedicated = _seriesMap[key] {
            return dedicated
        }
        return _items.first { item in
            (item.audioKey != nil || item.subtitleKey != nil || (item.subtitleDelay ?? 0) != 0)
                && SakerMediaRules.extractSeriesKey(item.path) == key
        }
    }

    public func clearAll() {
        storeLock.lock()
        _items.removeAll()
        _seriesMap.removeAll()
        writeGeneration &+= 1
        let gen = writeGeneration
        storeLock.unlock()
        persist(items: [], series: [:], generation: gen)
    }

    private func persist(items: [HistoryItem], series: [String: HistoryItem], generation: UInt64) {
        let url = fileURL
        let sUrl = seriesFileURL
        ioQueue.async { [weak self] in
            if let self {
                self.storeLock.lock()
                let latestGen = self.writeGeneration
                self.storeLock.unlock()
                if generation < latestGen { return }
            }
            if let data = try? JSONEncoder().encode(items) {
                try? data.write(to: url, options: .atomic)
            }
            if let sData = try? JSONEncoder().encode(series) {
                try? sData.write(to: sUrl, options: .atomic)
            }
        }
    }
}
