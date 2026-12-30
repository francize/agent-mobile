import MirrorKit
import SwiftUI

struct StageHeader: View {
    @Environment(AppModel.self) private var model
    @State private var showsUnverified = false

    var body: some View {
        HStack(spacing: 8) {
            if !model.showsSidebar { SidebarToggle().padding(.trailing, 6) }
            title
            Spacer(minLength: 4)
            if model.offersDesktop { DisplayPicker() }
            if let seconds = model.recordingSeconds { RecordingPill(seconds: seconds) }
            LimitChip()
            inspectorToggle
        }
        .padding(.leading, model.showsSidebar ? 20 : Metrics.trafficLights)
        .padding(.trailing, 12)
        .frame(maxHeight: .infinity)
        .background(WindowDragArea())
    }

    @ViewBuilder private var title: some View {
        if let device = model.selectedDevice {
            VStack(alignment: .leading, spacing: 1) {
                PrivateText(device.name).font(.system(size: 13, weight: .bold)).foregroundStyle(Theme.text)
                    .allowsHitTesting(false)
                HStack(spacing: 6) {
                    Text(model.isVirtual ? L(model.outside.isAdmitted ? "desktop.agent" : model.bar.isStreaming ? "desktop.sharing" : "desktop.local") : device.subtitle).font(.system(size: 11)).foregroundStyle(Theme.secondary)
                        .allowsHitTesting(false)
                    if model.isVirtual {
                        Image(systemName: model.virtualFocusProtected && model.androidMajor >= 16 ? "keyboard" : "exclamationmark.triangle")
                            .font(.system(size: 11)).foregroundStyle(Theme.secondary)
                            .help(model.desktopInputNote).accessibilityLabel(model.desktopInputNote)
                    }
                    if device.support == .unverified { unverifiedBadge }
                }
            }
            .lineLimit(1)
        }
    }

    private var unverifiedBadge: some View {
        Button { showsUnverified = true } label: {
            Text(L("badge.unverified"))
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(Theme.label(0.7))
                .padding(.horizontal, 6)
                .frame(height: 16)
                .overlay(Capsule(style: .circular).strokeBorder(Theme.label(0.3)))
                .frame(minHeight: Metrics.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(height: 16)
        .popover(isPresented: $showsUnverified, arrowEdge: .bottom) {
            Text(model.phoneText("badge.unverified.detail", android: "badge.unverified.detail.android")).font(.system(size: 12)).frame(width: 260).padding(14)
        }
    }

    private var inspectorToggle: some View {
        @Bindable var model = model
        return HeaderButton(symbol: "sidebar.right", label: L("menu.inspector"), help: "⌥⌘I", isOn: model.inspectorIsVisible) {
            model.toggleInspector()
        }
        .popover(isPresented: $model.showsInspectorPopover, arrowEdge: .bottom) {
            InspectorView().frame(width: Metrics.inspector, height: 460)
        }
    }
}

struct SidebarToggle: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        HeaderButton(symbol: "sidebar.left", label: L("menu.sidebar"), help: "⌃⌘S", isOn: false) {
            withAnimation(Motion.swap) { model.showsSidebar.toggle() }
        }
    }
}

/// 36 pt circle of the title bar row.
struct HeaderButton: View {
    let symbol: String
    let label: String
    var help = ""
    var isOn: Bool
    let action: () -> Void
    @State private var hovers = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(isOn ? Theme.text : Theme.label(0.75))
                .frame(width: 36, height: 36)
                .background(Circle().fill(isOn || hovers ? Theme.headerSelected : Theme.headerButton))
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .onHover { hovers = $0 }
        .help(help.isEmpty ? label : "\(label) (\(help))")
        .accessibilityLabel(label)
    }
}

struct RecordingPill: View {
    @Environment(AppModel.self) private var model
    let seconds: Int

    var body: some View {
        Button { model.toggleRecording() } label: {
            HStack(spacing: 6) {
                PulsingDot(color: Theme.alert, low: 0.4)
                Text(StageStatus.clock(seconds)).monospacedDigit()
                Image(systemName: "stop.fill").font(.system(size: 9))
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 12)
            .frame(height: 28)
            .background(Capsule(style: .circular).fill(Theme.alert.opacity(0.22)))
            .contentShape(Capsule(style: .circular))
        }
        .buttonStyle(.plain)
        .help(L("menu.record.stop"))
        .accessibilityLabel(L("menu.record.stop"))
    }
}

/// Moves the window and zooms it on double click, like a title bar.
struct WindowDragArea: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { DragView() }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class DragView: NSView {
        override func mouseDown(with event: NSEvent) {
            if event.clickCount == 2 { window?.performZoom(nil) } else { window?.performDrag(with: event) }
        }
    }
}

extension Device {
    var systemName: String { platform == .ios ? "iOS" : "Android" }

    /// "iOS 27.3 · USB"
    var subtitle: String {
        osVersion.isEmpty ? "\(systemName) · USB" : "\(systemName) \(osVersion) · USB"
    }
}

private struct DisplayPicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.controlActiveState) private var active
    @FocusState private var focused: Bool
    private var eligible: Bool { model.canIntroduceDesktop && (active == .key || model.showsDesktopGuide) }

    var body: some View {
        @Bindable var model = model
        SegmentPair {
            SegmentChoice(label: L("desktop.main"), isOn: !model.isVirtual) {
                if model.isVirtual { model.asksToShowPhone = true }
                else if !model.wantsMirror { model.changeDisplay("main") }
            }
            SegmentChoice(label: L("desktop.virtual"), isOn: model.isVirtual) {
                if !model.isVirtual { model.changeDisplay("virtual") }
            }
            .help(model.desktopInputNote)
            .focused($focused)
            .popover(isPresented: $model.showsDesktopGuide, arrowEdge: .bottom) {
                DesktopGuide()
                    .onDisappear { focused = true }
            }
        }
        .frame(width: 156)
        .alert(L("desktop.return"), isPresented: $model.asksToShowPhone) {
            Button(L("desktop.main")) { model.changeDisplay("main") }
            Button(L("gate.cancel"), role: .cancel) {}
        }
        .alert(L("desktop.discard"), isPresented: $model.asksToCloseDesktop) {
            Button(L("desktop.close"), role: .destructive) { model.disconnect() }
            Button(L("gate.cancel"), role: .cancel) {}
        }
        .disabled(model.isRecording || model.switchingDisplay)
        .task(id: eligible ? model.selectedID : nil) {
            guard eligible, let id = model.selectedID else { model.showsDesktopGuide = false; return }
            guard model.autoVirtual[id] == nil else { return }
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled, eligible, model.window?.attachedSheet == nil else { return }
            model.introduceDesktop(for: id)
        }
        .onDisappear { model.showsDesktopGuide = false }
    }
}

struct DesktopGuide: View {
    @Environment(AppModel.self) private var model
    private enum Topic { case screen, input }
    @State private var tip: Topic?
    @State private var interacted = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            explanation(.screen, title: L("desktop.title"), text: L("desktop.screenHelp"))
            Text(L("desktop.detail")).font(.system(size: 12)).foregroundStyle(Theme.secondary)
                .fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 4) {
                explanation(.input, title: L("desktop.inputTitle"), text: L("desktop.inputHelp"))
                Text(model.desktopInputNote).font(.system(size: 12)).foregroundStyle(Theme.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text(L("connect.ask.detail")).font(.system(size: 12)).foregroundStyle(Theme.secondary)
            HStack {
                Spacer()
                Button(L("desktop.later")) { model.showsDesktopGuide = false }
                    .keyboardShortcut(.cancelAction)
                if !model.isVirtual {
                    Button(L("desktop.once")) { model.changeDisplay("virtual") }
                }
                if let id = model.selectedID {
                    Button(L("desktop.always")) { model.openDesktopByDefault(for: id) }
                        .buttonStyle(.borderedProminent)
                }
            }
        }
        .padding(16).frame(width: 300)
        .task {
            // Wait for the enclosing popover to acquire its window.
            try? await Task.sleep(for: .milliseconds(300))
            guard !Task.isCancelled, !interacted else { return }
            tip = .screen
        }
    }

    private func explanation(_ topic: Topic, title: String, text: String) -> some View {
        let visible = Binding(get: { tip == topic }, set: { if !$0 && tip == topic { tip = nil } })
        return Button {
            interacted = true
            tip = topic
        } label: {
            HStack(spacing: 5) {
                Text(title)
                    .foregroundStyle(topic == .input ? Theme.accentLight : Theme.text)
                    .fixedSize(horizontal: false, vertical: true)
                Image(systemName: tip == topic ? "questionmark.circle.fill" : "questionmark.circle")
                    .foregroundStyle(Theme.accentLight)
            }
            .font(.system(size: 13, weight: .semibold))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityHint(text)
        .onHover { inside in
            if inside {
                interacted = true
                tip = topic
            } else if tip == topic {
                tip = nil
            }
        }
        // Anchor at the edge of the guide, even for short labels.
        .frame(maxWidth: .infinity, alignment: .leading)
        .popover(isPresented: visible, arrowEdge: .trailing) {
            DesktopExplanation(text: text)
        }
    }
}

struct DesktopExplanation: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundStyle(Theme.text)
            .fixedSize(horizontal: false, vertical: true)
            .padding(12).frame(width: 236, alignment: .leading)
    }
}
