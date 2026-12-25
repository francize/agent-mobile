import CryptoKit
import Foundation

/// Apple's developer disk image for iPhones. The services that take touches are part of it. It is not part of the app,
/// because only Apple may hand it out: it comes from Xcode on this Mac, or is downloaded after the user agreed to it.
public struct DeveloperImage: Sendable {
    /// iOS 27 installs a cryptex. Older versions mount a disk image, which is gone after a restart.
    public enum Form: String, CaseIterable, Sendable {
        case cryptex, personalized

        public init(osVersion: String) {
            let major = osVersion.split(separator: ".").first.flatMap { Int($0) }
            self = (major ?? .max) >= 27 ? .cryptex : .personalized
        }
    }

    public struct File: Equatable, Sendable {
        let name: String
        let size: Int64
        let sha256: String

        public init(name: String, size: Int64, sha256: String) {
            self.name = name; self.size = size; self.sha256 = sha256
        }
    }

    public struct Changed: Error {}

    /// The first Xcode whose image has the touch services.
    static let oldestXcode = 27
    static let build = "27C47"
    /// A tag, which never changes. The files are those of Xcode 27.3; only their names in the manifest differ.
    static let origin = URL(string: "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/ddi-27C47.1/PersonalizedImages")!
    /// Shown to the user before the download.
    public static let source = "github.com/doronz88/DeveloperDiskImage"

    static let files: [Form: [File]] = [
        .cryptex: [
            File(name: "BuildManifest.plist", size: 804_097, sha256: "82dfaea6380c3c4e4c9f2d367b0f8524d3ccf3669ad5ce7d4a4f84b9daed61cb"),
            File(name: "Image.dmg.cryptex_info", size: 428, sha256: "d4cc2a0ac05e7df055e508a121188f046e0c811fb51df3196b47fa6d27631dfc"),
            File(name: "Image.dmg.root_hash", size: 229, sha256: "757685da3dbc0d572682359ae9fb6ddcc53bf46f9af178359d55a03c6d40f500"),
            File(name: "Image.dmg.trustcache", size: 1_983, sha256: "d679b8aba65c3b38a0effb50c6e64865bcf83501bf614e212bd1343731b540ba"),
            File(name: "Image.dmg", size: 19_717_632, sha256: "e4b0de4bdf85edaacd01da60813e19aace08c727acb4ceb0e5309c7a3d2d8cea"),
        ],
        .personalized: [
            File(name: "BuildManifest.plist", size: 800_656, sha256: "9fee1f773fae2c81f313d4e04872a756d4cce2896354d6321e6d66fbb9b91816"),
            File(name: "Image.dmg.trustcache", size: 1_983, sha256: "9a37d231c13a26745a40d5f786c57dc6b7ea9de4243fd196aba02cbd576370f5"),
            File(name: "Image.dmg", size: 19_532_800, sha256: "90e3ceb3dfb331f1336a8825a033057ca9472ed7a327bb9aedf86caf734bc51e"),
        ],
    ]

    private let xcode: URL
    private let downloads: URL
    private let origin: URL
    private let files: [Form: [File]]

    public init(xcode: URL = URL(fileURLWithPath: "/Library/Developer/DeveloperDiskImages/iOS_DDI"),
                downloads: URL = URL.applicationSupportDirectory.appendingPathComponent("AgentMobile/DeveloperImage"),
                origin: URL? = nil, files: [Form: [File]]? = nil) {
        self.xcode = xcode
        self.downloads = downloads
        self.origin = origin ?? Self.origin
        self.files = files ?? Self.files
    }

    public func size(of form: Form) -> Int64 { files[form, default: []].reduce(0) { $0 + $1.size } }

    /// The folder to install from. Nil: it has to be downloaded first.
    public func local(_ form: Form) -> URL? {
        if let own = ofXcode() { return own }
        let folder = folder(of: form)
        return files[form, default: []].allSatisfy { isKept($0, in: folder) } ? folder : nil
    }

    /// Files that are here already are not fetched again. `progress` gets the bytes that are here so far.
    public func download(_ form: Form, progress: @escaping @Sendable (Int64) -> Void) async throws -> URL {
        let folder = folder(of: form)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var done: Int64 = 0
        for file in files[form, default: []] {
            if !isKept(file, in: folder) {
                let before = done
                try await fetch(file, of: form, into: folder) { progress(before + min($0, file.size)) }
            }
            done += file.size
            progress(done)
        }
        return folder
    }

    /// Xcode unpacks it here when it is first opened.
    private func ofXcode() -> URL? {
        guard let data = try? Data(contentsOf: xcode.appendingPathComponent("version.plist")),
              let version = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let build = version["ProductBuildVersion"] as? String,
              let major = Int(build.prefix { $0.isNumber }), major >= Self.oldestXcode else { return nil }
        let restore = xcode.appendingPathComponent("Restore")
        return FileManager.default.fileExists(atPath: restore.appendingPathComponent("BuildManifest.plist").path) ? restore : nil
    }

    private func folder(of form: Form) -> URL { downloads.appendingPathComponent("\(Self.build)/\(form.rawValue)") }

    /// Only checked files get their name, so the size is enough here.
    private func isKept(_ file: File, in folder: URL) -> Bool {
        let values = try? folder.appendingPathComponent(file.name).resourceValues(forKeys: [.fileSizeKey])
        return values?.fileSize.map(Int64.init) == file.size
    }

    private func fetch(_ file: File, of form: Form, into folder: URL,
                       progress: @escaping @Sendable (Int64) -> Void) async throws {
        let name = form == .cryptex ? "Xcode_iOS_DDI_Cryptex" : "Xcode_iOS_DDI_Personalized"
        let url = origin.appendingPathComponent("\(name)/\(file.name)")
        let (temporary, _) = try await URLSession.shared.download(from: url, delegate: DownloadProgress(progress))
        defer { try? FileManager.default.removeItem(at: temporary) }
        // Also catches the error page of a server or the login page of a network.
        let data = try Data(contentsOf: temporary, options: .mappedIfSafe)
        guard SHA256.hash(data: data).map({ String(format: "%02x", $0) }).joined() == file.sha256 else { throw Changed() }
        let place = folder.appendingPathComponent(file.name)
        try? FileManager.default.removeItem(at: place)
        try FileManager.default.moveItem(at: temporary, to: place)
    }
}

/// `URLSession` tells the async download only about its task.
private final class DownloadProgress: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let report: @Sendable (Int64) -> Void
    private var observation: NSKeyValueObservation?

    init(_ report: @escaping @Sendable (Int64) -> Void) { self.report = report }

    func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
        observation = task.observe(\.countOfBytesReceived) { [report] task, _ in report(task.countOfBytesReceived) }
    }
}
