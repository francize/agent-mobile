extension AppModel {
    func allowsDesktopAction(_ action: String) -> Bool {
        guard offersDesktop, isVirtual, !switchingDisplay, isLive, control == .ready,
              !isShuttingDown, !isRecording, bar.state == .closed,
              gate == nil, connectQuestion == nil, !fingerIsDown, !asksToCloseDesktop,
              !asksToShowPhone, !missingTooLong, missingDevice == nil else { return false }
        return isDesktopHome ? ["view", "next", "previous", "wallpaper"].contains(action) : action == "home"
    }
}
