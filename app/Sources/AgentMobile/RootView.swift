import SwiftUI

/// Sidebar, stage, inspector.
struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        GeometryReader { proxy in
            HStack(spacing: 0) {
                if model.showsSidebar {
                    SidebarView().frame(width: Metrics.sidebar)
                }
                StageView()
                if model.showsInspector, !model.isNarrow {
                    InspectorView()
                        .frame(width: Metrics.inspector)
                        .overlay(alignment: .leading) { Theme.hairline.frame(width: 1) }
                }
            }
            .onChange(of: proxy.size.width < Metrics.inspectorMinWindow, initial: true) { _, narrow in
                model.setNarrow(narrow)
            }
        }
        .background(Theme.canvas)
        .ignoresSafeArea()
        .preferredColorScheme(.dark)
        .tint(Theme.accent)
        .sheet(isPresented: showsSheet) {
            if model.gate == .signIn { SignInSheet() } else { ConsentSheet() }
        }
        .modifier(ConnectAlert(model: model))
        .modifier(AdbAlert(model: model))
        .modifier(ImageAlert(model: model))
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didChangeOcclusionStateNotification)) { note in
            guard let window = note.object as? NSWindow, window === model.window, model.isVirtual,
                  !window.occlusionState.contains(.visible) else { return }
            model.cancelDesktopRequest()
            model.closeAgent()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            if model.isVirtual { model.cancelDesktopRequest(); model.closeAgent() }
        }
    }

    private var showsSheet: Binding<Bool> {
        Binding(get: { hasSheetGate }, set: { if !$0, hasSheetGate { model.cancelSignIn() } })
    }

    private var hasSheetGate: Bool { model.gate == .signIn || model.gate == .consent }
}

private struct AdbAlert: ViewModifier {
    @Bindable var model: AppModel

    func body(content: Content) -> some View {
        content.alert(L("adb.help.title"), isPresented: $model.showsAdbHelp) {
            Button(L("adb.help.download")) { model.openAdbDownload() }.keyboardShortcut(.defaultAction)
            Button(L("adb.help.copy")) { model.copyAdbCommand() }
            Button(L("gate.cancel"), role: .cancel) {}
        } message: {
            Text(L("adb.help.detail", AppModel.adbHomebrew))
        }
    }
}

/// The image is not from us and not from Apple's own site, so its source is named before anything is fetched.
private struct ImageAlert: ViewModifier {
    @Bindable var model: AppModel

    func body(content: Content) -> some View {
        content.alert(L("image.ask.title"), isPresented: $model.asksForDownload) {
            Button(L("image.ask.download")) { model.downloadImage() }.keyboardShortcut(.defaultAction)
            Button(L("gate.cancel"), role: .cancel) {}
        } message: {
            Text(model.imageQuestion)
        }
    }
}

/// Before the first picture of a phone, so that it never interrupts a hand on the phone or the camera question of macOS.
private struct ConnectAlert: ViewModifier {
    @Bindable var model: AppModel

    func body(content: Content) -> some View {
        content
            .alert(model.connectQuestion?.platform == .android ? L("connect.ask.title.android") : L("connect.ask.title"),
                   isPresented: isPresented, presenting: model.connectQuestion) { device in
                Button(L("connect.ask.always")) { model.answerConnectQuestion(for: device.id, automatically: true) }
                    .keyboardShortcut(.defaultAction)
                Button(L("connect.ask.once")) { model.answerConnectQuestion(for: device.id, automatically: false) }
                Button(L("gate.cancel"), role: .cancel) { model.connectQuestion = nil; model.virtualRequested = false }
            } message: { device in
                Text(model.connectQuestionDetail(device))
            }
            .dialogSuppressionToggle(Text(L("connect.ask.never")), isSuppressed: $model.dontAskAgain)
    }

    private var isPresented: Binding<Bool> {
        Binding(get: { model.connectQuestion != nil }, set: { if !$0 { model.connectQuestion = nil } })
    }
}
