import MirrorKit
import SwiftUI

struct StageHeader: View {
    @Environment(AppModel.self) private var model
    @State private var showsUnverified = false

    var body: some View {
        HStack(spacing: 8) {
            if !model.showsSidebar { SidebarToggle().padding(.trailing, 6) }
            title
            Spacer(minLength: 8)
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
                    Text(device.subtitle).font(.system(size: 11)).foregroundStyle(Theme.secondary)
                        .allowsHitTesting(false)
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
