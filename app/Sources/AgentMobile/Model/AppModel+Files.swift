import AppKit
import MirrorKit

struct Toast: Equatable {
    var message: String
    var isError = false
    var isWaiting = false
    /// Shows a Reveal button.
    var file: URL?
}

struct Recording: Equatable {
    var file: URL
    /// It ended by itself, and what came after that is missing.
    var isPartial = false
}

/// Screenshots, recordings, messages and what the window shows.
extension AppModel {
    static let toastSeconds: TimeInterval = 5
    static let zoomSteps: [CGFloat] = [0.5, 0.67, 0.75, 0.9, 1, 1.25, 1.5, 2]

    // MARK: Screenshot

    func takeScreenshot() {
        guard isLive, !switchingDisplay else { return }
        Task {
            do {
                let png = try await pipeline.snapshotPNG()
                let file = try output.file(extension: "png")
                try png.write(to: file, options: .atomic)
                show(Toast(message: L("toast.screenshot"), file: file))
            } catch {
                showFailure("toast.screenshot.failed", error)
            }
        }
    }

    // MARK: Recording

    var isRecording: Bool { recordingSeconds != nil }

    func toggleRecording() {
        if isRecording {
            Task { await finishRecording() }
            return
        }
        beginRecording()
    }

    /// `agent`: the connection of the one that asked for it, if it was not the person.
    func beginRecording(for agent: Int? = nil) {
        guard isLive, !switchingDisplay else { return }
        do {
            try pipeline.startRecording(to: output.file(extension: "mov"))
            recordingOwner = agent
            if agent != nil { agentRecording = nil }
            startRecordingClock()
        } catch {
            showFailure("toast.recording.failed", error)
        }
    }

    /// Returns when the file is complete, also if somebody else has just ended the recording.
    func finishRecording() async {
        guard isRecording else { return await recordingEnd?.value ?? () }
        recordingClock?.invalidate()
        recordingClock = nil
        recordingSeconds = nil
        let owner = recordingOwner
        recordingOwner = nil
        let end = Task {
            let made = await saveRecording()
            if let owner { agentRecording = AgentRecording(owner: owner, made: made) }
        }
        recordingEnd = end
        await end.value
    }

    private func saveRecording() async -> Recording? {
        do {
            let file = try await pipeline.stopRecording()
            show(Toast(message: L("toast.recording"), file: file))
            return Recording(file: file)
        } catch ScreenRecorderError.partial(let file) {
            show(Toast(message: L("toast.recording.partial"), isError: true, file: file))
            return Recording(file: file, isPartial: true)
        } catch {
            showFailure("toast.recording.failed", error)
            return nil
        }
    }

    private func startRecordingClock() {
        let started = Date()
        recordingSeconds = 0
        let clock = Timer(timeInterval: 0.25, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                let seconds = Int(Date().timeIntervalSince(started))
                if self?.recordingSeconds != seconds { self?.recordingSeconds = seconds }
            }
        }
        // Common modes keep the clock running while the window is resized.
        RunLoop.main.add(clock, forMode: .common)
        recordingClock = clock
    }

    // MARK: Messages

    func show(_ toast: Toast) {
        self.toast = toast
        toastTimer = Deadline(after: Self.toastSeconds) { [weak self] in self?.toast = nil }
    }

    func revealToastFile() {
        guard let file = toast?.file else { return }
        NSWorkspace.shared.activateFileViewerSelecting([file])
        toast = nil
    }

    private func showFailure(_ key: String, _ error: Error) {
        logger.error("\(key, privacy: .public): \(String(describing: error), privacy: .private)")
        show(Toast(message: L(key), isError: true))
    }

    // MARK: Window

    var inspectorIsVisible: Bool { isNarrow ? showsInspectorPopover : showsInspector }

    func toggleInspector() {
        if isNarrow { showsInspectorPopover.toggle() } else { showsInspector.toggle() }
    }

    func showInspector(_ tab: InspectorTab) {
        inspectorTab = tab
        if !inspectorIsVisible { toggleInspector() }
    }

    func setNarrow(_ narrow: Bool) {
        guard narrow != isNarrow else { return }
        isNarrow = narrow
        showsInspectorPopover = false
    }

    // MARK: Zoom

    var currentScale: CGFloat { zoom ?? fitScale }
    var largerZoom: CGFloat? { Self.zoomSteps.first { $0 > currentScale + 0.01 } }
    var smallerZoom: CGFloat? { Self.zoomSteps.last { $0 < currentScale - 0.01 } }

    func zoomIn() { if let largerZoom { zoom = largerZoom } }
    func zoomOut() { if let smallerZoom { zoom = smallerZoom } }
}

struct OutputFolder {
    static let name = "AgentMobile"
    var folder = FileManager.default.urls(for: .picturesDirectory, in: .userDomainMask)[0]
        .appendingPathComponent(name, isDirectory: true)

    /// ~/Pictures/AgentMobile/AgentMobile 2026-01-31 at 09.41.00.png, never an existing file.
    func file(extension type: String, date: Date = Date()) throws -> URL {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd 'at' HH.mm.ss"
        let base = "\(Self.name) \(formatter.string(from: date))"
        let candidates = [base] + (2...99).map { "\(base) (\($0))" }
        let free = candidates.lazy.map { folder.appendingPathComponent($0).appendingPathExtension(type) }
            .first { !FileManager.default.fileExists(atPath: $0.path) }
        guard let free else { throw CocoaError(.fileWriteFileExists) }
        return free
    }
}
