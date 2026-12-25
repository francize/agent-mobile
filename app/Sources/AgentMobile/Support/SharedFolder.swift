import Foundation
import MirrorKit

/// The folder on this Mac from which and to which agents may copy files. An agent may be able to write in there and
/// nowhere else, so neither a link in it nor ".." leads out.
struct SharedFolder: Equatable {
    /// Without links. Whatever is in the folder has a real path that starts with this one.
    let path: String

    init?(_ url: URL) {
        guard let path = RealPath.of(url.path), RealPath.kind(path) == .folder else { return nil }
        self.path = path
    }

    var name: String { (path as NSString).lastPathComponent }

    /// Real path of a file that is there.
    func source(_ given: String) throws -> String {
        guard let real = RealPath.of(join(given)) else { throw missing(given) }
        try hold(real, given)
        guard RealPath.kind(real) == .file else { throw refusal("INVALID_ARGUMENT", "“\(given)” is not a file. Copy one file at a time.") }
        return real
    }

    /// Real path of a file that may not be there yet. Its folder has to be.
    func target(_ given: String) throws -> String {
        let place = join(given) as NSString
        let name = place.lastPathComponent
        guard !given.isEmpty, !given.hasSuffix("/"), ![".", ".."].contains(name) else { throw noName(given) }
        guard let folder = RealPath.of(place.deletingLastPathComponent) else { throw missing(given) }
        try hold(folder, given)
        let real = "\(folder)/\(name)"
        switch RealPath.kind(real) {
        case nil, .file: return real
        case .folder: throw noName(given)
        default: throw refusal("NOT_PERMITTED", "“\(given)” is a link or a device. Take another name.")
        }
    }

    private func join(_ given: String) -> String { given.hasPrefix("/") ? given : "\(path)/\(given)" }

    private func hold(_ real: String, _ given: String) throws {
        let isInside = real == path || real.hasPrefix(path == "/" ? path : path + "/")
        guard isInside else {
            throw refusal("NOT_PERMITTED", "“\(given)” is not in the folder that the person chose, \(path). Only files in there can be copied.")
        }
    }

    private func missing(_ given: String) -> ToolError {
        refusal("NOT_FOUND", "“\(given)” is not in the folder that the person chose, \(path).")
    }

    private func noName(_ given: String) -> ToolError {
        refusal("INVALID_ARGUMENT", "“\(given)” is a folder. Add the name of the file.")
    }

    private func refusal(_ code: String, _ message: String) -> ToolError {
        ToolError(code: code, message: "\(message) Nothing was copied.")
    }
}
