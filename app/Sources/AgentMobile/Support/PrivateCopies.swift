import Foundation
import MirrorKit
import os

/// What an agent wants to install, as it was when the person was asked. Whatever happens to the file after that, this is
/// what goes to the phone.
struct PrivateCopy: Equatable, Sendable {
    let file: URL
    fileprivate let digest: Data

    /// Every other program of this person can write to it, also one that an agent has started.
    var isUntouched: Bool { FileDigest.of(file.path) == digest }
}

/// Costs no space on the same volume, because APFS shares the blocks. To delete a large app takes a while, so not on the
/// main thread.
struct PrivateCopies: Sendable {
    /// Of every AgentMobile on this Mac. The name of each copy in it begins with the number of the process that made it.
    var folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("AgentMobile/Installing", isDirectory: true)

    /// What a crash left. Only at start: until then nothing in there is of this process, whatever its number says.
    func leftBehind() -> [URL] {
        let kind = RealPath.kind(folder.path)
        // A link goes itself. What it leads to is not ours.
        guard kind == .folder else { return kind == nil ? [] : [folder] }
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        return names.filter { !belongsToAnother($0) }.map { folder.appendingPathComponent($0, isDirectory: true) }
    }

    /// Two can be open at once, for example a build from another folder.
    private func belongsToAnother(_ name: String) -> Bool {
        guard let maker = name.split(separator: "-").first.flatMap({ pid_t($0) }), maker > 0, maker != getpid() else { return false }
        return kill(maker, 0) == 0 || errno == EPERM
    }

    func remove(_ copy: PrivateCopy) { delete(copy.file.deletingLastPathComponent()) }

    /// It keeps its name, which the person and the phone get to see.
    func make(of path: String) -> Result<PrivateCopy, ToolError> {
        guard path.hasPrefix("/") else { return refuse("INVALID_ARGUMENT", "`path` has to be an absolute path on this Mac.") }
        guard let source = RealPath.of(path) else { return refuse("NOT_FOUND", "AgentMobile finds no file at that path on this Mac.") }
        guard isPackage(source) else {
            return refuse("INVALID_ARGUMENT", "That is no app to install. It has to be an .apk file for Android, or an .ipa file or .app folder for iPhone.")
        }
        let name = (source as NSString).lastPathComponent
        // One of its own, so that nothing that is still there can be in the way.
        var place = folder.appendingPathComponent("\(getpid())-\(UUID().uuidString)", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            // The helper takes no path with a link in it.
            place = RealPath.of(place.path).map { URL(fileURLWithPath: $0, isDirectory: true) } ?? place
            try FileManager.default.copyItem(at: URL(fileURLWithPath: source), to: place.appendingPathComponent(name))
        } catch {
            delete(place)
            return refuse("INVALID_ARGUMENT", Self.words(error, name))
        }
        let copy = place.appendingPathComponent(name)
        guard isPackage(copy.path), !leadsOut(copy), let digest = FileDigest.of(copy.path) else {
            delete(place)
            return refuse("INVALID_ARGUMENT", "There are links in it that lead to other files, or things that are no files, so nobody can tell "
                + "what would be installed.")
        }
        return .success(PrivateCopy(file: copy, digest: digest))
    }

    /// By the cause and in English, because an agent reads it. What macOS says is in the language of the person.
    static func words(_ error: Error, _ name: String) -> String {
        let causes = sequence(first: error as NSError) { $0.userInfo[NSUnderlyingErrorKey] as? NSError }
        let number = causes.first { $0.domain == NSPOSIXErrorDomain }.map { Int32($0.code) }
        switch number {
        case EACCES, EPERM:
            return "AgentMobile may not read all of “\(name)”. macOS may ask the person whether AgentMobile may use that folder. "
                + "A copy in another folder also works."
        case ENOSPC, EDQUOT: return "There is no room left on this Mac for a copy of “\(name)”. Tell the person."
        default: return "AgentMobile could not read all of “\(name)”. Try again when nothing writes to it any more."
        }
    }

    /// A pipe would never end, and any other folder may hold everything.
    private func isPackage(_ path: String) -> Bool {
        switch RealPath.kind(path) {
        case .file: return true
        case .folder: return path.lowercased().hasSuffix(".app")
        default: return false
        }
    }

    private func leadsOut(_ copy: URL) -> Bool {
        guard let root = RealPath.of(copy.path) else { return true }
        let all = FileManager.default.enumerator(atPath: root)
        while let inner = all?.nextObject() as? String {
            let path = "\(root)/\(inner)"
            if RealPath.kind(path) == .link, RealPath.of(path)?.hasPrefix(root + "/") != true { return true }
        }
        return false
    }

    func delete(_ place: URL) {
        if (try? FileManager.default.removeItem(at: place)) != nil { return }
        unlock(place.path)
        try? FileManager.default.removeItem(at: place)
        guard RealPath.kind(place.path) != nil else { return }
        Logger(subsystem: "AgentMobile", category: "copies").error("a private copy could not be deleted")
    }

    /// A copy is as locked, read-only and protected as the original.
    private func unlock(_ path: String) {
        lchflags(path, 0)
        if let nothing = acl_init(0) {
            acl_set_link_np(path, ACL_TYPE_EXTENDED, nothing)
            acl_free(UnsafeMutableRawPointer(nothing))
        }
        guard RealPath.kind(path) == .folder else { return }
        chmod(path, 0o700)
        for name in (try? FileManager.default.contentsOfDirectory(atPath: path)) ?? [] { unlock("\(path)/\(name)") }
    }

    private func refuse(_ code: String, _ message: String) -> Result<PrivateCopy, ToolError> {
        .failure(ToolError(code: code, message: message))
    }
}
