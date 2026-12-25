import Foundation
import MirrorKit

/// Between the click on Install or Replace and working touch.
enum ImageSetup: Equatable {
    enum Problem: Equatable { case download, install(SetupError) }

    /// Bytes that are here so far.
    case downloading(Int64)
    case installing
    case failed(Problem)
}

/// The developer disk image and the Developer Mode switch of an iPhone. Nothing here starts without a click.
extension AppModel {
    // MARK: Image

    var imageSize: Int64 { developerImage.size(of: imageForm) }

    private var imageForm: DeveloperImage.Form { .init(osVersion: selectedDevice?.osVersion ?? "") }

    /// Install, Replace and Retry in the banner. Asks first if something has to be downloaded.
    func installImage() {
        switch imageSetup {
        case .downloading, .installing: return
        case nil, .failed: break
        }
        guard let folder = developerImage.local(imageForm) else { return asksForDownload = true }
        putImage(from: folder)
    }

    /// The answer to that question.
    func downloadImage() {
        imageSetup = .downloading(0)
        let (image, form) = (developerImage, imageForm)
        let progress: @Sendable (Int64) -> Void = { [weak self] bytes in
            onMain { [weak self] in self?.imageArrives(bytes) }
        }
        imageDownload = Task { [weak self] in
            let folder = try? await image.download(form, progress: progress)
            guard !Task.isCancelled else { return }
            self?.imageDownloadEnded(folder)
        }
    }

    /// Cancel in the banner, and whenever the phone leaves the stage. What the helper has begun, it finishes.
    func cancelImageSetup() {
        imageDownload?.cancel()
        imageDownload = nil
        imageSetup = nil
        asksForDownload = false
    }

    private func imageArrives(_ bytes: Int64) {
        guard case .downloading = imageSetup else { return }
        imageSetup = .downloading(bytes)
    }

    private func imageDownloadEnded(_ folder: URL?) {
        imageDownload = nil
        guard let folder else { return imageFailed(.download) }
        putImage(from: folder)
    }

    private func putImage(from folder: URL) {
        // Touch may work by now, or be connecting again.
        guard case .unavailable(let reason, _) = control, let id = selectedID else { return imageSetup = nil }
        imageSetup = .installing
        send(.installImage(udid: id, folder: folder.path, replace: reason == .ddiOutdated))
    }

    func imageInstalled(on id: String, error: SetupError?) {
        guard id == selectedID else { return }
        guard let error else {
            imageSetup = nil
            if control != .ready { recheckControl() }
            return
        }
        if imageSetup == .installing { imageFailed(.install(error)) }
    }

    private func imageFailed(_ problem: ImageSetup.Problem) {
        imageSetup = .failed(problem)
        controlBannerHidden = false
    }

    // MARK: Developer Mode

    func revealDeveloperMode() {
        guard let id = selectedID else { return }
        send(.revealDeveloperMode(udid: id))
    }

    func developerModeRevealed(_ error: SetupError?) {
        switch error {
        case nil: show(Toast(message: L("toast.developerMode")))
        case .locked: show(Toast(message: L("toast.developerMode.locked"), isError: true))
        default: show(Toast(message: L("toast.developerMode.failed"), isError: true))
        }
    }

    // MARK: Words

    /// What the banner says about touch that does not work, or about what is being done for it.
    func bannerTexts(for reason: ControlUnavailable) -> (title: String, step: String) {
        switch imageSetup {
        case nil: return (reason.title, step(for: reason))
        case .downloading(let bytes):
            return (L("image.downloading"), L("image.progress", Self.megabytes(bytes), Self.megabytes(imageSize)))
        case .installing: return (L("image.installing"), L("image.installing.step"))
        case .failed(let problem): return (L("image.failed"), problem.step)
        }
    }

    var imageQuestion: String { L("image.ask.detail", Self.megabytes(imageSize), DeveloperImage.source) }

    private static func megabytes(_ bytes: Int64) -> String {
        let number = (Double(bytes) / 1_000_000).formatted(.number.precision(.fractionLength(1)).locale(Strings.locale))
        return "\(number) MB"
    }
}

private extension ImageSetup.Problem {
    var step: String {
        switch self {
        case .download: return L("image.failed.download")
        case .install(.signing): return L("image.failed.signing")
        case .install(.locked): return L("image.failed.locked")
        case .install(.deviceGone): return L("image.failed.device")
        case .install(.other): return L("image.failed.other")
        }
    }
}
