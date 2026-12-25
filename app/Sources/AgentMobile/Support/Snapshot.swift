import AppKit

/// `--snapshot`: draws the window into a PNG inside this process, so it also works on a locked or headless Mac.
@MainActor
enum Snapshot {
    static func run(_ window: NSWindow, _ model: AppModel, to file: URL) {
        window.setContentSize(model.options.snapshotSize)
        Task {
            try? await Task.sleep(for: .seconds(model.options.snapshotDelay))
            do {
                try await write(window, model, to: file)
            } catch {
                FileHandle.standardError.write(Data("snapshot failed: \(error)\n".utf8))
                exit(1)
            }
            // From the run loop, because quitting waits for work on the main queue.
            NSApp.perform(#selector(NSApplication.terminate), with: nil, afterDelay: 0)
        }
    }

    static func write(_ window: NSWindow, _ model: AppModel, to file: URL) async throws {
        // Video goes from the decoder to the window server and is missing in a drawing made here.
        if model.hasVideo { model.screen?.stillFrame = NSImage(data: try await model.pipeline.snapshotPNG()) }
        guard let frame = window.contentView?.superview,
              let bitmap = frame.bitmapImageRepForCachingDisplay(in: frame.bounds) else {
            throw CocoaError(.fileWriteUnknown)
        }
        frame.cacheDisplay(in: frame.bounds, to: bitmap)
        guard let png = bitmap.representation(using: .png, properties: [:]) else { throw CocoaError(.fileWriteUnknown) }
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try png.write(to: file)
    }
}
