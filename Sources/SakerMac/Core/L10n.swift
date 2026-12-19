import Foundation

public enum L10n {
    /// `"auto"` (follow macOS system locale), `"zh"` (Simplified Chinese), or `"en"` (English).
    public static var languageMode: String {
        get {
            let v = UserDefaults.standard.string(forKey: "saker.lang") ?? "auto"
            return (v == "zh" || v == "en") ? v : "auto"
        }
        set {
            if newValue == "zh" || newValue == "en" {
                UserDefaults.standard.set(newValue, forKey: "saker.lang")
            } else {
                UserDefaults.standard.removeObject(forKey: "saker.lang")
            }
        }
    }

    public static var isChinese: Bool {
        let mode = languageMode
        if mode == "zh" { return true }
        if mode == "en" { return false }
        return Locale.preferredLanguages.first?.lowercased().hasPrefix("zh") ?? false
    }

    public static func tr(_ zh: String, _ en: String) -> String {
        isChinese ? zh : en
    }
}
