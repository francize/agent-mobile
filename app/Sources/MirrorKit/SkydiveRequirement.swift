import Foundation

public enum SkydiveRequirement {
    /// For display. See `isMet` for why it is not compared directly.
    public static let minimumMacOS = 26

    /// macOS 26 may call itself 16 to an app built with an older SDK, as this one is.
    /// No release between 15 and 26 exists, so anything after 15 is new enough.
    public static func isMet(
        _ v: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion
    ) -> Bool {
        v.majorVersion > 15
    }
}
