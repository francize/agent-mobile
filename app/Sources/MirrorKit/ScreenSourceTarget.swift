/// Decides which of the screens macOS offers belongs to the wanted phone.
///
/// Touches go to a UDID, so a wrong choice would show one phone and control another. If in doubt, there is no choice.
struct ScreenSourceTarget: Equatable {
    struct Source: Equatable {
        /// `AVCaptureDevice.uniqueID`. A random UUID on macOS 27, so it cannot be compared with a UDID there.
        var id: String
        var name: String
    }

    let udid: String
    let name: String?
    private var chosen: String?

    init(udid: String, name: String?) {
        self.udid = udid
        self.name = name
    }

    /// The first choice is kept: after a gap, only the same source counts.
    mutating func pick(_ sources: [Source]) -> String? {
        if let chosen { return sources.first { $0.id == chosen }?.id }
        chosen = first(sources)
        return chosen
    }

    func isChosen(_ id: String) -> Bool { id == chosen }

    private func first(_ sources: [Source]) -> String? {
        let wanted = Self.normalized(udid)
        guard !wanted.isEmpty else { return nil }
        if let exact = sources.first(where: { Self.normalized($0.id) == wanted }) { return exact.id }
        guard let name, !name.isEmpty else { return nil }
        let named = sources.filter { $0.name == name }
        return named.count == 1 ? named[0].id : nil
    }

    /// The two APIs differ in dashes and letter case.
    private static func normalized(_ id: String) -> String {
        id.filter { $0 != "-" }.lowercased()
    }
}
