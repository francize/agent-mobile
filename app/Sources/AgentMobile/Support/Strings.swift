import Foundation

/// Localised string for `key`, with optional `String(format:)` arguments.
func L(_ key: String, _ arguments: CVarArg...) -> String {
    let format = Strings.table.localizedString(forKey: key, value: nil, table: nil)
    return arguments.isEmpty ? format : String(format: format, arguments: arguments)
}

extension AppModel {
    /// One sentence for each kind of phone.
    func phoneText(_ iPhone: String, android: String) -> String { L(isAndroid ? android : iPhone) }
}

enum Strings {
    /// Set once at launch, before the first lookup.
    nonisolated(unsafe) static var language: String?

    private static let name: String = {
        let wanted = language.map { [$0] } ?? Locale.preferredLanguages
        return Bundle.preferredLocalizations(from: resources.localizations, forPreferences: wanted).first ?? "en"
    }()

    static let table: Bundle =
        resources.path(forResource: name, ofType: "lproj").flatMap(Bundle.init(path:)) ?? resources

    /// For dates inside our sentences: the language of the sentence, with the habits of the user if they fit.
    static let locale: Locale = {
        let own = Locale(identifier: name)
        return Locale.current.language.languageCode == own.language.languageCode ? .current : own
    }()

    /// SwiftPM's `Bundle.module` looks next to the executable, not in Contents/Resources of an app bundle.
    private static let resources: Bundle = {
        let own = Bundle(for: BundleToken.self)
        let folders = [Bundle.main.resourceURL, Bundle.main.bundleURL, own.resourceURL, own.bundleURL.deletingLastPathComponent()]
        let found = folders.compactMap { $0?.appendingPathComponent("AgentMobile_AgentMobile.bundle") }
            .lazy.compactMap(Bundle.init(url:)).first
        return found ?? .main
    }()

    private final class BundleToken {}
}
