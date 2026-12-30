import MirrorKit

/// Which phone is mirrored, and who decided that. A phone that is plugged in at most lights up in the sidebar:
/// the picture starts with the Connect button, or by itself if the user chose that for this phone.
extension AppModel {
    static let autoMirrorKey = "AutoMirror"
    static let masksDetailsKey = "MasksDetails"
    /// The list of Android phones is there first, because an iPhone is asked more questions.
    static let androidGraceSeconds = 1.5
    /// Always as long, so that it tells nothing about what it hides.
    static let mask = "******"

    static func canMirror(_ device: Device) -> Bool { device.platform == .ios || device.support != .planned }

    /// What the sidebar marks and the inspector describes. The stage stays with the phone that is mirrored,
    /// or Skydive could run out of sight and out of reach.
    var inspectedDevice: Device? { devices.first { $0.id == inspectedID } ?? selectedDevice }

    func isMirrored(_ device: Device) -> Bool { wantsMirror && device.id == selectedID }

    func isFresh(_ device: Device) -> Bool {
        freshIDs.contains(device.id) && Self.canMirror(device)
    }

    // MARK: Plugged in

    /// Capture takes an iPhone off USB for a moment. Only one that stayed away longer has arrived when it is back.
    func noteArrivals() {
        let present = Set(devices.map(\.id))
        departures = departures.filter { !present.contains($0.key) }
        for id in knownIDs.subtracting(present) where departures[id] == nil {
            departures[id] = Deadline(after: Self.missingGraceSeconds) { [weak self] in self?.forget(id) }
        }
        let arrived = present.subtracting(knownIDs)
        knownIDs.formUnion(present)
        // Whoever watches one phone is not called away by another.
        guard !wantsMirror else { return }
        freshIDs.formUnion(arrived)
        starters.formUnion(arrived.filter { options.demoAI || autoMirror[$0] == true })
    }

    func forget(_ id: String) {
        departures[id] = nil
        knownIDs.remove(id)
        freshIDs.remove(id)
        starters.remove(id)
        if inspectedID == id { inspectedID = nil }
        if connectQuestion?.id == id { connectQuestion = nil }
    }

    /// An iPhone comes first. Without one, an Android phone gets its turn after a moment.
    func giveTurns() {
        giveTurn { $0.platform == .ios }
        guard selectedID == nil || !starters.isEmpty, devices.contains(where: Self.canMirror) else {
            return androidGrace = nil
        }
        guard androidGrace == nil else { return }
        androidGrace = Deadline(after: Self.androidGraceSeconds) { [weak self] in
            self?.androidGrace = nil
            self?.giveTurn(Self.canMirror)
            self?.starters = []
        }
    }

    /// Starts one that may start by itself. Otherwise the first one is only shown.
    private func giveTurn(_ isCandidate: (Device) -> Bool) {
        let candidates = devices.filter(isCandidate)
        let isIdle = !wantsMirror && connectQuestion == nil && !isPairing
        if isIdle, let starter = candidates.first(where: { starters.contains($0.id) }) {
            startMirroring(starter.id)
        } else if selectedID == nil {
            selectedID = candidates.first?.id
        }
    }

    // MARK: Clicks

    /// A row of the sidebar. Looking at a phone starts nothing and ends nothing.
    func select(_ id: String) {
        freshIDs.remove(id)
        if wantsMirror {
            inspectedID = id == selectedID ? nil : id
        } else if id != selectedID {
            moveStage(to: id)
        }
    }

    /// The Connect button. Asks once for each phone what to do when it is plugged in again.
    func connect(_ id: String) { connect(id, virtual: nil) }

    func connect(_ id: String, virtual: Bool?) {
        guard let device = listedDevices.first(where: { $0.id == id }), Self.canMirror(device),
              !isMirrored(device) else { return }
        guard autoMirror[id] == nil, !options.demoAI else { return mirrorAfterClick(id, virtual: virtual) }
        connectVirtual = virtual
        dontAskAgain = false
        connectQuestion = device
    }

    /// "Only this time" is asked again, unless the user does not want that. Cancelling remembers nothing.
    func answerConnectQuestion(for id: String, automatically: Bool) {
        connectQuestion = nil
        if automatically || dontAskAgain { autoMirror[id] = automatically }
        mirrorAfterClick(id, virtual: connectVirtual)
    }

    /// Only a click may bring up the Trust dialog on the phone. One that was forgotten may stay in the list a moment longer.
    private func mirrorAfterClick(_ id: String, virtual: Bool?) {
        guard knownIDs.contains(id), listedDevices.contains(where: { $0.id == id }) else { return }
        startMirroring(id, virtual: virtual)
        if let device = selectedDevice, device.needsPairing { pair() }
    }

    private func startMirroring(_ id: String, virtual: Bool? = nil) {
        starters = []
        freshIDs = []
        if id != selectedID { moveStage(to: id) }
        inspectedID = nil
        // Moving the stage clears the old target. An explicit screen wins for this connection only.
        virtualRequested = isAndroid && (virtual ?? (autoVirtual[id] == true))
        wantsMirror = true
        advance()
    }

    private func moveStage(to id: String) {
        stopMirroring()
        missingDevice = nil
        isPairing = false
        selectedID = id
    }

    /// The phone stays plugged in and selected.
    func disconnect() {
        guard wantsMirror else { return }
        stopMirroring()
        wantsMirror = false
        isPairing = false
        // Capture may have been the last to look for a phone that is gone.
        dropMissingDevice()
        guard let next = inspectedDevice?.id, next != selectedID else { return }
        inspectedID = nil
        moveStage(to: next)
    }

    /// Full restart: capture and touch.
    func reconnect() {
        guard let device = selectedDevice else { return }
        guard wantsMirror else { return connect(device.id) }
        let keepVirtual = isVirtual || virtualRequested
        stopMirroring()
        virtualRequested = keepVirtual
        advance()
    }

    // MARK: Words

    func connectTitle(_ device: Device) -> String {
        if wantsMirror, !isMirrored(device) { return L("connect.switch") }
        return L(device.needsPairing ? "card.pair" : "menu.connect")
    }

    func connectQuestionDetail(_ device: Device) -> String {
        guard bar.state != .closed, !isMirrored(device) else { return L("connect.ask.detail") }
        return L("connect.ask.detail") + "\n\n" + L("connect.ask.endsSkydive")
    }
}

extension Device {
    /// An Android phone asks by itself.
    var needsPairing: Bool { platform == .ios && [.untrusted, .denied, .locked].contains(trust) }
}
