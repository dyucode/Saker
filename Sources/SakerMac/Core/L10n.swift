import Foundation

public enum L10n {
    public static var isChinese: Bool {
        if let override = UserDefaults.standard.string(forKey: "saker.lang") {
            return override == "zh"
        }
        return Locale.preferredLanguages.first?.lowercased().hasPrefix("zh") ?? false
    }

    public static func tr(_ zh: String, _ en: String) -> String {
        isChinese ? zh : en
    }
}
