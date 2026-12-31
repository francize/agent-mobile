import AppKit
import MirrorKit
import SwiftUI

struct InfoTab: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        if let device = model.inspectedDevice {
            VStack(spacing: 0) {
                ScrollView {
                    VStack(spacing: 14) {
                        deviceSection(device)
                        if device.id == model.selectedID && model.isVirtual {
                            InspectorSection(title: L("desktop.virtual"), footnote: model.desktopInputNote + (model.borrowsFocus ? "" : "\n" + L("desktop.input"))) {
                                VStack(alignment: .leading, spacing: 10) {
                                    if model.isDesktopHome {
                                        TextField(L("desktop.search"), text: $model.desktopFilter)
                                            .textFieldStyle(.roundedBorder)
                                            .onSubmit { model.changeDisplay("find:" + model.desktopFilter.prefix(48)) }
                                        Text(L("desktop.pin")).font(.system(size: 11)).foregroundStyle(Theme.secondary)
                                        if model.hasDisplayConflict {
                                            Button(L("desktop.move")) { model.changeDisplay("move") }
                                        }
                                        Button(L("desktop.wallpaper")) { model.changeDisplay("wallpaper") }
                                    }
                                    if model.canWriteVirtual {
                                        TextField(L("desktop.placeholder"), text: $model.desktopText)
                                            .textFieldStyle(.roundedBorder)
                                        Button(L("desktop.write")) { model.writeVirtual() }
                                            .disabled(model.desktopText.isEmpty || model.desktopText.utf16.count > 256
                                                || model.desktopText.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains))
                                    }
                                    keyboardButton
                                    Button(L("desktop.close")) { model.asksToCloseDesktop = true }
                                }.disabled(model.isRecording || model.switchingDisplay)
                            }
                        }
                        if model.isMirrored(device), model.setupCard == nil { sessionSection }
                    }
                    .padding(10)
                }
                if AppModel.canMirror(device) { MirrorPanel(device: device) }
            }
        } else {
            empty
        }
    }

    @ViewBuilder private var keyboardButton: some View {
        switch model.keyboard {
        case nil: EmptyView()
        case .ready, .removing:
            Button(L("keyboard.remove")) { model.removeKeyboard() }
                .disabled(!model.canChangeKeyboard || model.keyboard == .removing)
        case .missing, .installing, .failed:
            Button(L("keyboard.install")) { model.installKeyboard() }
                .disabled(!model.canChangeKeyboard || model.keyboard == .installing)
        }
    }

    private var empty: some View {
        VStack(spacing: 8) {
            Image(systemName: "iphone").font(.system(size: 22)).foregroundStyle(Theme.label(0.3))
            Text(L("sidebar.empty")).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.secondary)
        }
        .multilineTextAlignment(.center)
        .padding(.horizontal, 24)
        .padding(.top, 48)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private func deviceSection(_ device: Device) -> some View {
        InspectorSection(title: L("info.device")) {
            InfoRow(label: L("info.name"), value: device.name, isPrivate: true)
            InfoRow(label: L("info.model"), value: device.modelWithType, isPrivate: true)
            InfoRow(label: device.systemName, value: device.osVersion, isPrivate: true)
            InfoRow(label: L("info.connection"), value: "USB", isPrivate: true)
            IdentifierRow(name: device.platform == .ios ? "UDID" : L("info.serial"), id: device.id, isLast: true).id(device.id)
        }
    }

    @ViewBuilder private var sessionSection: some View {
        InspectorSection(title: L("info.session"), footnote: model.isAndroid ? nil : L("info.statusBar")) {
            InfoRow(label: L("info.mirror"), value: model.phoneText("info.mirror.value", android: "info.mirror.value.android"))
            InfoRow(label: L("info.resolution"), value: resolution)
            InfoRow(label: L("info.frameRate"), value: model.isLive ? "\(Int(model.fps.rounded())) fps" : "–")
            InfoRow(label: L("info.touch"), value: touch)
            InfoRow(label: L("info.status"), value: model.status.title, isLast: true)
        }
    }

    private var resolution: String {
        guard let size = model.frameSize else { return "–" }
        return "\(Int(size.width))×\(Int(size.height))"
    }

    private var touch: String {
        switch model.control {
        case .ready: return L("info.touch.ready")
        case .connecting: return L("info.touch.connecting")
        case .unavailable: return L("info.touch.unavailable")
        case .closed: return "–"
        }
    }
}

extension Device {
    /// "iPhone 14 Plus (iPhone14,8)"
    var modelWithType: String {
        productType.isEmpty || productType == model ? model : "\(model) (\(productType))"
    }
}

/// Label left, value right. A long value moves under its label.
private struct InfoRow: View {
    let label: String
    let value: String
    var isPrivate = false
    var isLast = false

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                title
                Spacer(minLength: 8)
                text.lineLimit(1)
            }
            VStack(alignment: .leading, spacing: 4) {
                title
                text.lineLimit(2).multilineTextAlignment(.trailing).frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .padding(.vertical, 10)
        .frame(minHeight: 36)
        .overlay(alignment: .bottom) { if !isLast { RowSeparator() } }
        .accessibilityElement(children: .combine)
    }

    private var title: some View { Text(label).font(.system(size: 13)).foregroundStyle(Theme.text) }

    private var text: some View {
        Group { if isPrivate { PrivateText(value) } else { Text(value) } }
            .font(.system(size: 13)).monospacedDigit().foregroundStyle(Theme.secondary).textSelection(.enabled)
    }
}

/// Hidden until asked for, so a shared screenshot of the window does not leak it.
private struct IdentifierRow: View {
    @Environment(AppModel.self) private var model
    let name: String
    let id: String
    var isLast = false
    @State private var wasAsked = false

    private var isShown: Bool { wasAsked && !model.masksDetails }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 2) {
                Text(name).font(.system(size: 13)).foregroundStyle(Theme.text)
                Spacer()
                if !isShown { Text(AppModel.mask).font(.system(size: 13)).foregroundStyle(Theme.secondary).accessibilityLabel(L("a11y.masked")) }
                icon(isShown ? "eye.slash" : "eye", L(isShown ? "info.hide" : "info.show", name)) { wasAsked.toggle() }
                    .disabled(model.masksDetails)
                    .opacity(model.masksDetails ? 0.4 : 1)
                icon("doc.on.doc", L("info.copy", name), action: copy)
            }
            if isShown {
                Text(id)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(Theme.secondary)
                    .textSelection(.enabled)
                    .padding(.bottom, 8)
            }
        }
        .frame(minHeight: 36)
        .overlay(alignment: .bottom) { if !isLast { RowSeparator() } }
    }

    private func icon(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 11))
                .foregroundStyle(Theme.secondary)
                .frame(width: Metrics.hit, height: Metrics.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
    }

    private func copy() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(id, forType: .string)
    }
}

/// Stays at the bottom of the inspector while the rest scrolls.
private struct MirrorPanel: View {
    @Environment(AppModel.self) private var model
    let device: Device

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            option(L("connect.auto"), isOn: startsWhenPluggedIn)
            if model.offersDesktop(for: device) || (device.platform == .android && model.autoVirtual[device.id] == true) {
                option(L("desktop.auto"), isOn: opensVirtualScreen)
            }
            HStack(spacing: 8) {
                if model.isMirrored(device) {
                    CardButton(title: L("menu.reconnect")) { model.reconnect() }.disabled(model.capture == .idle)
                    CardButton(title: L("menu.disconnect")) { model.disconnect() }
                } else {
                    PillButton(title: model.connectTitle(device), color: Theme.accent) { model.connect(device.id) }
                }
                Spacer(minLength: 0)
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
        .overlay(alignment: .top) { Theme.hairline.frame(height: 1) }
    }

    private func option(_ title: String, isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            Text(title).font(.system(size: 13)).foregroundStyle(Theme.text)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .toggleStyle(.switch)
        .controlSize(.mini)
    }

    private var opensVirtualScreen: Binding<Bool> {
        Binding(get: { model.autoVirtual[device.id] == true }, set: { model.autoVirtual[device.id] = $0 })
    }

    /// Off is an answer too: the Connect button does not ask about this phone any more.
    private var startsWhenPluggedIn: Binding<Bool> {
        Binding(get: { model.autoMirror[device.id] == true }, set: { model.autoMirror[device.id] = $0 })
    }
}

struct RowSeparator: View {
    var body: some View { Rectangle().fill(Theme.separator).frame(height: 1) }
}

struct CardButton: View {
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(Theme.text)
                .padding(.horizontal, 12)
                .frame(height: 25)
                .background(RoundedRectangle(cornerRadius: 5.5, style: .continuous).fill(Color(hex: 0x474546)))
                .frame(minHeight: Metrics.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
