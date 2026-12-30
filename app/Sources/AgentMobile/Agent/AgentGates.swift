import MirrorKit
import SwiftUI

extension AppModel {
    /// Drives a popover or sheet. Dismissing it closes the gate.
    func presents(_ wanted: AgentGate) -> Binding<Bool> {
        Binding(get: { self.gate == wanted },
                set: { if !$0, self.gate == wanted { self.gate = nil } })
    }

    /// Only touch that is unavailable has a message above the phone. Otherwise there is nothing to do but wait.
    var touchGateText: (title: String, detail: String) {
        guard isLive else { return (L("gate.touch.title"), phoneText("gate.touch.noVideo", android: "gate.touch.noVideo.android")) }
        if case .unavailable = control { return (L("gate.touch.title"), phoneText("gate.touch.detail", android: "gate.touch.detail.android")) }
        return (L("hint.touchConnecting"), L("gate.touch.connecting"))
    }

    var signInText: String {
        switch signIn {
        case .idle, .opening: return L("signin.opening")
        case .waiting: return L("signin.waiting")
        case .failed: return L("signin.failed")
        }
    }

    /// From the helper, always English. Only fit for a tooltip.
    var signInDiagnosis: String {
        if case .failed(let message) = signIn { return message }
        return ""
    }
}

/// Skydive's own requirement. Everything else in the app works on older systems.
struct MacOSGateView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L("gate.macos.title", SkydiveRequirement.minimumMacOS)).font(.system(size: 13, weight: .semibold))
            Text(L("gate.macos.detail", SkydiveRequirement.minimumMacOS))
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(L("gate.ok")) { model.gate = nil }
                Button(L("gate.macos.update")) {
                    model.openSystemSettings("com.apple.Software-Update-Settings.extension")
                    model.gate = nil
                }
                .buttonStyle(.borderedProminent)
            }
            .padding(.top, 4)
        }
        .padding(16)
        .frame(width: 300)
    }
}

struct TouchGateView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let text = model.touchGateText
        VStack(alignment: .leading, spacing: 6) {
            Text(text.title).font(.system(size: 13, weight: .semibold))
            Text(text.detail)
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(16)
        .frame(width: 260, alignment: .leading)
    }
}

struct SignInSheet: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        GateSheet(symbol: "person.crop.circle", title: L("signin.title"), detail: model.signInText,
                  diagnosis: model.signInDiagnosis) {
            switch model.signIn {
            case .idle, .opening: ProgressView().controlSize(.small)
            case .waiting:
                ProgressView().controlSize(.small)
                Button(L("signin.reopen")) { model.openSignInPage() }
            case .failed:
                Button(L("card.tryAgain")) { model.startSignIn() }.buttonStyle(.borderedProminent)
            }
        }
    }
}

struct ConsentSheet: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        GateSheet(symbol: "sparkles", title: model.isVirtual ? L("desktop.share") : model.phoneText("consent.title", android: "consent.title.android"),
                  detail: model.isVirtual ? L("desktop.share.detail", model.selectedDevice?.name ?? "") + (model.borrowsFocus ? "\n\n" + L("desktop.borrow.share") : "") : model.phoneText("consent.detail", android: "consent.detail.android")) {
            Button(L("consent.continue")) { model.giveConsent() }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
        }
    }
}

private struct GateSheet<Actions: View>: View {
    @Environment(AppModel.self) private var model
    let symbol: String
    let title: String
    let detail: String
    var diagnosis = ""
    @ViewBuilder let actions: Actions

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Image(systemName: symbol).font(.system(size: 26)).foregroundStyle(Theme.accent)
            Text(title).font(.system(size: 15, weight: .semibold))
            Text(detail)
                .font(.system(size: 13))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .help(diagnosis)
            HStack(spacing: 10) {
                Spacer()
                Button(L("gate.cancel")) { model.cancelSignIn() }.keyboardShortcut(.cancelAction)
                actions
            }
            .padding(.top, 6)
        }
        .padding(24)
        .frame(width: 380)
        .tint(Theme.accent)
    }
}
