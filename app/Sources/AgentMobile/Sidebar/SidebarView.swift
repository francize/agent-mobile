import MirrorKit
import SwiftUI

struct SidebarView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Spacer()
                SidebarToggle()
            }
            .padding(.trailing, 8)
            .frame(height: Metrics.header)
            .background(WindowDragArea())
            // The AppKit scroll view behind the list reaches up to the window edge.
            .zIndex(1)
            devices
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .background(Theme.column)
    }

    @ViewBuilder private var devices: some View {
        if model.listedDevices.isEmpty, model.adb == nil {
            SidebarHeader(title: L("sidebar.devices"))
            Text(L("sidebar.empty"))
                .font(.system(size: 12))
                .foregroundStyle(Theme.tertiary)
                .padding(.horizontal, 15)
                .padding(.top, 4)
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    DeviceGroup(platform: .ios)
                    DeviceGroup(platform: .android)
                }
            }
        }
    }
}

extension AppModel {
    /// Phones first. The selected one stays listed while it is briefly off USB.
    var listedDevices: [Device] {
        let present = devices + [missingDevice].compactMap { $0 }
        return present.filter { $0.platform == .ios } + present.filter { $0.platform == .android }
    }
}

private struct SidebarHeader: View {
    let title: String

    var body: some View {
        Text(title)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(Theme.secondary)
            .padding(.leading, 15)
            .padding(.vertical, 6)
            .accessibilityAddTraits(.isHeader)
    }
}

private struct DeviceGroup: View {
    @Environment(AppModel.self) private var model
    let platform: DevicePlatform

    var body: some View {
        let devices = model.listedDevices.filter { $0.platform == platform }
        let adb = platform == .android ? model.adb : nil
        if !devices.isEmpty || adb != nil {
            VStack(alignment: .leading, spacing: 0) {
                SidebarHeader(title: devices.first?.systemName ?? "Android")
                VStack(spacing: 4) {
                    ForEach(devices) { DeviceRow(device: $0) }
                    if let adb { AdbRow(state: adb) }
                }
                .padding(.horizontal, 8)
            }
        }
    }
}

private struct DeviceRow: View {
    @Environment(AppModel.self) private var model
    let device: Device

    private var isSelected: Bool { device.id == model.inspectedDevice?.id }
    private var isPlanned: Bool { !AppModel.canMirror(device) }
    private var isLive: Bool { model.isMirrored(device) && model.hasVideo }
    private var isStarting: Bool { model.isMirrored(device) && !model.hasVideo && model.setupCard == nil }

    var body: some View {
        Button { model.select(device.id) } label: {
            HStack(spacing: 8) {
                icon
                VStack(alignment: .leading, spacing: 2) {
                    PrivateText(device.name).font(.system(size: 13)).foregroundStyle(Theme.text)
                    Text(device.model).font(.system(size: 10)).foregroundStyle(Theme.secondary)
                }
                .lineLimit(1)
                Spacer(minLength: 0)
                trailing.hidden()   // keeps its place; the real one lies on top and has its own click
            }
            .padding(.horizontal, 6)
            .frame(height: 45)
            .background(shape.fill(isSelected ? Theme.rowSelected : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help((model.masksDetails ? "" : device.name + "\n") + "\(device.model) · \(device.subtitle)")
        .accessibilityElement(children: .combine)
        .accessibilityValue(device.subtitle)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .overlay(alignment: .trailing) { trailing.padding(.trailing, 6) }
        .overlay { if model.isFresh(device) { WaitingOutline(shape: shape) } }
        .opacity(isPlanned ? 0.55 : 1)
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 8, style: .continuous) }

    private var icon: some View {
        RowIcon(isSelected: isSelected) { symbol }
            .overlay(alignment: .bottomTrailing) {
                if isLive { liveDot.offset(x: 3, y: 3) }
            }
    }

    @ViewBuilder private var symbol: some View {
        switch device.platform {
        case .android: AndroidSymbol()
        case .ios: Image(systemName: device.productType.hasPrefix("iPad") ? "ipad" : "iphone.gen3").font(.system(size: 16))
        }
    }

    /// Only while there is a picture. Green means live, everywhere in the window.
    private var liveDot: some View {
        Circle()
            .fill(Theme.live)
            .frame(width: 8, height: 8)
            .padding(2)
            .background(Circle().fill(isSelected ? Theme.rowSelected : Theme.column))
    }

    @ViewBuilder private var trailing: some View {
        if isPlanned {
            Text(L("badge.soon"))
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(Theme.text)
                .padding(.horizontal, 6)
                .frame(height: 16)
                .background(Capsule(style: .circular).fill(Color.white.opacity(0.12)))
                .allowsHitTesting(false)
        } else if isLive {
            Text(L(model.isVirtual ? "desktop.live" : "sidebar.live"))
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(Theme.live)
                .allowsHitTesting(false)
        } else if isStarting {
            ProgressView().controlSize(.mini).allowsHitTesting(false)
        } else if !model.isMirrored(device) {
            connectButton
        }
    }

    private var connectButton: some View {
        RowButton(title: L("menu.connect"), isAccent: model.isFresh(device)) { model.connect(device.id) }
            .help(model.connectTitle(device))
    }
}

/// Stands for the Android phones that nobody can list before adb runs.
private struct AdbRow: View {
    @Environment(AppModel.self) private var model
    let state: AppModel.AdbState

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 8) {
                RowIcon(isSelected: false) { AndroidSymbol() }
                VStack(alignment: .leading, spacing: 2) {
                    Text(L("adb.phone")).font(.system(size: 13)).foregroundStyle(Theme.text)
                    Text(detail).font(.system(size: 10)).foregroundStyle(Theme.secondary)
                }
                .lineLimit(1)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            if let button {
                RowButton(title: button, isAccent: !model.wantsMirror) { model.adbClicked() }
            } else {
                ProgressView().controlSize(.mini)
            }
        }
        .padding(.horizontal, 6)
        .frame(height: 45)
        .help(SetupCard.adb(state).detail)
    }

    private var detail: String {
        switch state {
        case .stopped: L("adb.stopped")
        case .starting: L("adb.starting")
        case .notInstalled: L("adb.notInstalled")
        case .failed: L("adb.failed")
        }
    }

    private var button: String? {
        switch state {
        case .stopped: L("adb.start")
        case .starting: nil
        case .notInstalled: L("adb.install")
        case .failed: L("card.tryAgain")
        }
    }
}

private struct AndroidSymbol: View {
    var body: some View { AndroidHead().aspectRatio(AndroidHead.ratio, contentMode: .fit).frame(width: 18) }
}

private struct RowIcon<Symbol: View>: View {
    let isSelected: Bool
    @ViewBuilder let symbol: Symbol

    var body: some View {
        symbol
            .foregroundStyle(Theme.label(0.75))
            .frame(width: 28, height: 28)
            .background(RoundedRectangle(cornerRadius: 7, style: .continuous)
                .fill(Color(hex: isSelected ? 0x434041 : 0x353233)))
    }
}

private struct RowButton: View {
    let title: String
    let isAccent: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.white)
                .padding(.horizontal, 7)
                .frame(height: 22)
                .background(Capsule(style: .circular).fill(isAccent ? Theme.accent : Theme.barButton))
                .frame(minHeight: Metrics.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .fixedSize()
    }
}

/// Around a phone that was just plugged in: a light runs along the edge, then the outline stays.
/// If the app was not in front, the light runs once more when it is, so that nobody misses it.
private struct WaitingOutline: View {
    static let lap = 1.6
    static let laps = 5.0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.controlActiveState) private var activity
    let shape: RoundedRectangle
    @State private var isRunning = false
    @State private var wasSeen = false

    var body: some View {
        let isInFront = activity != .inactive
        ZStack {
            shape.strokeBorder(Theme.accent.opacity(0.55), lineWidth: 1.5)
            if isRunning, !reduceMotion {
                TimelineView(.animation) { timeline in
                    let time = timeline.date.timeIntervalSinceReferenceDate
                    RunningLight(shape: shape, head: time.truncatingRemainder(dividingBy: Self.lap) / Self.lap)
                }
                .transition(.opacity)
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task(id: isInFront) {
            guard !wasSeen else { return }
            isRunning = true
            try? await Task.sleep(for: .seconds(Self.lap * Self.laps))
            guard !Task.isCancelled else { return }
            withAnimation(Motion.swap) { isRunning = false }
            wasSeen = isInFront
        }
    }
}

/// Three strokes with one head, the shortest one brightest: a light with a tail.
private struct RunningLight: View {
    private static let strokes: [(length: Double, color: Color)] = [
        (0.30, Theme.accent.opacity(0.5)), (0.18, Theme.accent), (0.08, Theme.accentLight),
    ]
    let shape: RoundedRectangle
    let head: Double

    var body: some View {
        ZStack {
            ForEach(Self.strokes.indices, id: \.self) { index in
                let (length, color) = Self.strokes[index]
                stroke(from: max(0, head - length), to: head, color)
                // The part of the tail that lies before the start of the path.
                if head < length { stroke(from: 1 + head - length, to: 1, color) }
            }
        }
        .shadow(color: Theme.accent.opacity(0.8), radius: 4)
    }

    private func stroke(from start: Double, to end: Double, _ color: Color) -> some View {
        shape.inset(by: 1).trim(from: start, to: end).stroke(color, style: StrokeStyle(lineWidth: 2, lineCap: .round))
    }
}
