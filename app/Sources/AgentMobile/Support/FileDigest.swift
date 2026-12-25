import CryptoKit
import Foundation

/// The same for two files or folders only when they hold the same: names, links and what is in the files.
enum FileDigest {
    /// Nil: some of it cannot be read, or is no file, folder or link.
    static func of(_ path: String) -> Data? {
        var hash = SHA256()
        switch RealPath.kind(path) {
        case .file:
            hash.update(data: Data("file".utf8))
            guard read(path, into: &hash) else { return nil }
        case .folder:
            hash.update(data: Data("folder".utf8))
            guard let names = try? FileManager.default.contentsOfDirectory(atPath: path) else { return nil }
            for name in names.sorted() {
                guard let inner = of("\(path)/\(name)") else { return nil }
                hash.update(data: Data(SHA256.hash(data: Data(name.utf8))) + inner)
            }
        case .link:
            guard let place = try? FileManager.default.destinationOfSymbolicLink(atPath: path) else { return nil }
            hash.update(data: Data("link\(place)".utf8))
        default: return nil
        }
        return Data(hash.finalize())
    }

    /// Whatever is at this place by now: no link is followed, and no pipe waited for.
    private static func read(_ path: String, into hash: inout SHA256) -> Bool {
        let file = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard file >= 0 else { return false }
        defer { close(file) }
        var buffer = [UInt8](repeating: 0, count: 1 << 20)
        while true {
            let count = Darwin.read(file, &buffer, buffer.count)
            guard count > 0 else { return count == 0 }
            buffer.withUnsafeBytes { hash.update(bufferPointer: UnsafeRawBufferPointer(rebasing: $0[..<count])) }
        }
    }
}
