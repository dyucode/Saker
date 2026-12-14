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

    public static func isMediaPath(_ path: String) -> Bool {
        isVideoPath(path) || isAudioPath(path)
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
        get { defaults.object(forKey: "saker.metalGpuNext") as? Bool ?? false }
        set { defaults.set(newValue, forKey: "saker.metalGpuNext") }
    }
}

public final class HistoryStore {
    public static let shared = HistoryStore()
    private let fileURL: URL
    private let ioQueue = DispatchQueue(label: "saker.history.io", qos: .utility)
    public private(set) var items: [HistoryItem] = []

    private init() {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support")
        let dir = appSupport.appendingPathComponent("Saker", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        self.fileURL = dir.appendingPathComponent("history.json")
        self.load()
    }

    public func load() {
        guard let data = try? Data(contentsOf: fileURL),
              let decoded = try? JSONDecoder().decode([HistoryItem].self, from: data) else {
            return
        }
        items = decoded.sorted { $0.lastOpened > $1.lastOpened }
    }

    public func saveProgress(path: String, title: String, position: Double, duration: Double, isAudio: Bool, tracks: [MediaTrack] = [], subDelay: Double = 0) {
        guard !path.isEmpty else { return }
        let cleanPos = (duration > 15 && position > duration - 8) ? 0.0 : max(0.0, position)
        let subtitles = tracks.filter { $0.kind == "sub" }
        let selectedSub = subtitles.first(where: { $0.selected })
        let subKey = !subtitles.isEmpty && selectedSub == nil ? "" : selectedSub?.resumeKey
        items.removeAll { $0.path == path }
        items.insert(
            HistoryItem(
                path: path,
                title: title.isEmpty ? URL(fileURLWithPath: path).lastPathComponent : title,
                position: cleanPos,
                duration: max(0.0, duration),
                lastOpened: Date(),
                isAudio: isAudio,
                audioKey: tracks.first(where: { $0.kind == "audio" && $0.selected })?.resumeKey,
                subtitleKey: subKey,
                subtitleDelay: subDelay.isFinite ? subDelay : nil
            ),
            at: 0
        )
        if items.count > 25 {
            items = Array(items.prefix(25))
        }
        persist()
    }

    public func resumePosition(for path: String) -> Double? {
        guard let item = items.first(where: { $0.path == path }), item.position >= 3.0 else {
            return nil
        }
        return item.position
    }

    /// Returns exact per-file saved track preferences if present, otherwise inherits from the most
    /// recent episode in the same TV/anime series (`SakerMediaRules.extractSeriesKey`).
    public func inheritedPreferences(for path: String) -> HistoryItem? {
        if let exact = items.first(where: { $0.path == path }) {
            return exact
        }
        guard let key = SakerMediaRules.extractSeriesKey(path) else { return nil }
        return items.first { item in
            (item.audioKey != nil || item.subtitleKey != nil || (item.subtitleDelay ?? 0) != 0)
                && SakerMediaRules.extractSeriesKey(item.path) == key
        }
    }

    public func clearAll() {
        items.removeAll()
        persist()
    }

    private func persist() {
        let snapshot = items
        let url = fileURL
        ioQueue.async {
            if let data = try? JSONEncoder().encode(snapshot) {
                try? data.write(to: url, options: .atomic)
            }
        }
    }
}
