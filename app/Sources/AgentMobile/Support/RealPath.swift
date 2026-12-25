import Darwin

enum RealPath {
    enum Kind { case file, folder, link, other }

    /// Without links, "." and "..". Nil when nothing is there.
    static func of(_ path: String) -> String? {
        guard !path.utf8.contains(0), let real = realpath(path, nil) else { return nil }
        defer { free(real) }
        return String(cString: real)
    }

    /// Of what is at this place itself, not of what a link leads to.
    static func kind(_ path: String) -> Kind? {
        var about = stat()
        guard lstat(path, &about) == 0 else { return nil }
        switch about.st_mode & S_IFMT {
        case S_IFREG: return .file
        case S_IFDIR: return .folder
        case S_IFLNK: return .link
        default: return .other
        }
    }
}
