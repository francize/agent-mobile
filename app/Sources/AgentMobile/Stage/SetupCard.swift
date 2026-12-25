import MirrorKit
import SwiftUI

/// What stands in the way of a picture. One problem, one next step.
enum SetupCard: Equatable {
    case helper(AppModel.HelperProblem)
    case noDevice
    case adb(AppModel.AdbState)
    /// Too old to be mirrored.
    case android
    case androidDebugging, androidFailed
    case trust(DeviceTrust, isWaiting: Bool)
    case askingForCamera, cameraDenied, cameraRestricted
    case captureFailed(CaptureFailure)
    case sameName
    /// Nothing is in the way. The user has not asked for the picture yet.
    case ready
}

extension AppModel {
    /// Nil while there is a picture or it is on its way.
    var setupCard: SetupCard? {
        if hasVideo { return nil }
        if case .failed(let problem) = helperStatus { return .helper(problem) }
        guard let device = selectedDevice else {
            return helperStatus == .starting ? nil : adb.map(SetupCard.adb) ?? .noDevice
        }
        if device.platform == .android {
            if let card = androidCard(device) { return card }
        } else if !isCapturing, let card = trustCard(device.trust) {
            return card
        }
        guard wantsMirror else { return .ready }
        switch capture {
        case .failed(.cameraDenied): return .cameraDenied
        case .failed(.cameraRestricted): return .cameraRestricted
        case .failed(.deviceNotFound) where hasNamesake(device): return .sameName
        case .failed(let failure): return .captureFailed(failure)
        default: return askingForCamera ? .askingForCamera : nil
        }
    }

    private func androidCard(_ device: Device) -> SetupCard? {
        if !canMirror { return .android }
        if !isCapturing, device.trust == .untrusted { return .androidDebugging }
        if case .failed = capture { return .androidFailed }
        return nil
    }

    private func trustCard(_ trust: DeviceTrust) -> SetupCard? {
        switch trust {
        case .trusted, .unknown: return nil
        case .pending: return .trust(.pending, isWaiting: true)
        case .untrusted, .denied, .locked: return .trust(trust, isWaiting: isPairing)
        }
    }

    func perform(_ card: SetupCard) {
        switch card {
        case .helper: restartHelper()
        case .adb: adbClicked()
        case .trust where wantsMirror: pair()
        case .trust, .ready: selectedID.map(connect)
        case .cameraDenied: openSystemSettings("com.apple.preference.security?Privacy_Camera")
        case .captureFailed, .sameName, .androidFailed: reconnect()
        case .noDevice, .android, .androidDebugging, .askingForCamera, .cameraRestricted: break
        }
    }
}

extension SetupCard {
    var symbol: String {
        switch self {
        case .helper, .captureFailed, .sameName, .androidFailed, .adb(.failed): return "exclamationmark.triangle"
        case .noDevice, .adb(.stopped), .adb(.starting): return "cable.connector"
        case .adb(.notInstalled): return "arrow.down.circle"
        case .android: return "clock"
        case .trust(.locked, _): return "lock"
        case .trust, .androidDebugging: return "hand.raised"
        case .askingForCamera, .cameraDenied, .cameraRestricted: return "video"
        case .ready: return "play.rectangle"
        }
    }

    private var key: String {
        switch self {
        case .helper(.missing): return "card.helper.missing"
        case .helper(.crashed): return "card.helper.crashed"
        case .helper(.incompatible): return "card.helper.incompatible"
        case .noDevice: return "card.noDevice"
        case .adb(.stopped): return "card.adb.stopped"
        case .adb(.starting): return "card.adb.starting"
        case .adb(.notInstalled): return "card.adb.notInstalled"
        case .adb(.failed): return "card.adb.failed"
        case .android: return "card.android"
        case .androidDebugging: return "card.android.debugging"
        case .androidFailed: return "card.android.failed"
        case .trust(_, isWaiting: true): return "card.trust.waiting"
        case .trust(.denied, _): return "card.trust.denied"
        case .trust(.locked, _): return "card.trust.locked"
        case .trust: return "card.trust"
        case .askingForCamera: return "card.camera.asking"
        case .cameraDenied: return "card.camera.denied"
        case .cameraRestricted: return "card.camera.restricted"
        case .captureFailed(.deviceNotFound): return "card.capture.notFound"
        case .captureFailed: return "card.capture.failed"
        case .sameName: return "card.capture.sameName"
        case .ready: return "card.ready"
        }
    }

    var title: String { L("\(key).title") }
    var detail: String { L("\(key).detail") }

    /// Nil when the next step is not on this Mac.
    var button: String? {
        switch self {
        case .helper(.crashed): return L("card.restart")
        case .adb(.stopped): return L("card.adb.start")
        case .adb(.notInstalled): return L("card.adb.install")
        case .trust(_, isWaiting: true): return nil
        case .trust(.untrusted, _): return L("card.pair")
        case .trust, .captureFailed, .sameName, .androidFailed, .adb(.failed): return L("card.tryAgain")
        case .cameraDenied: return L("card.openPrivacy")
        case .ready: return L("menu.connect")
        case .helper, .noDevice, .adb(.starting), .android, .androidDebugging, .askingForCamera, .cameraRestricted: return nil
        }
    }

    var isWaiting: Bool {
        if case .trust(_, isWaiting: true) = self { return true }
        return self == .androidDebugging || self == .adb(.starting)
    }
}

struct SetupCardView: View {
    @Environment(AppModel.self) private var model
    let card: SetupCard

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: card.symbol)
                .font(.system(size: 28, weight: .light))
                .foregroundStyle(Theme.secondary)
                .frame(height: 40)
            Text(card.title).font(.system(size: 15, weight: .semibold)).foregroundStyle(Theme.text)
            Text(card.detail)
                .font(.system(size: 13))
                .foregroundStyle(Theme.secondary)
                .fixedSize(horizontal: false, vertical: true)
            footer.padding(.top, 6)
        }
        .multilineTextAlignment(.center)
        .padding(28)
        .frame(width: 360)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Theme.card)
            .strokeBorder(Color.white.opacity(0.08)))
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private var footer: some View {
        if card.isWaiting {
            ProgressView().controlSize(.small)
        } else if let button = card.button {
            PillButton(title: button, color: Theme.accent) { model.perform(card) }
                .keyboardShortcut(.defaultAction)
        }
    }
}
