import Foundation
import MirrorKit
import os

/// Sends encoded frames to the helper, but only while it is open. Called from the encoder's queue.
final class AgentVideoLink: @unchecked Sendable {
    private struct State {
        var helper: HelperClient?
        var isOpen = false
        var sessionStarted = false
        /// A frame was dropped, so everything up to the next key frame is useless.
        var needsKey = false
    }

    private let pipeline: FramePipeline
    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    init(pipeline: FramePipeline) { self.pipeline = pipeline }

    var helper: HelperClient? {
        get { state.withLockUnchecked { $0.helper } }
        set { state.withLockUnchecked { $0.helper = newValue } }
    }

    /// The next encoder size starts a session instead of resizing it.
    func beginSession() { state.withLockUnchecked { $0.sessionStarted = false } }

    func open() {
        state.withLockUnchecked { $0.isOpen = true; $0.needsKey = false }
        pipeline.startEncoding(
            onConfigured: { [weak self] in self?.configured(width: $0, height: $1) },
            onPacket: { [weak self] in self?.packet(timestamp: $0, key: $1, data: $2) })
    }

    /// After this returns no frame reaches the helper.
    func close() {
        state.withLockUnchecked { $0.isOpen = false }
        pipeline.stopEncoding()
    }

    private func configured(width: Int, height: Int) {
        state.withLockUnchecked { state in
            guard state.isOpen else { return }
            state.helper?.send(state.sessionStarted ? .agentResize(width: width, height: height)
                                                    : .agentStart(width: width, height: height))
            state.sessionStarted = true
        }
    }

    private func packet(timestamp: UInt64, key: Bool, data: Data) {
        let dropped = state.withLockUnchecked { state in
            guard state.isOpen, state.sessionStarted, key || !state.needsKey else { return false }
            state.needsKey = state.helper?.sendVideo(timestamp: timestamp, key: key, data: data) != true
            return state.needsKey
        }
        if dropped { pipeline.requestKeyframe() }
    }
}
