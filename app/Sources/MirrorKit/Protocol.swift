import Foundation

/// Swift mirror of crates/mirror-helper/src/protocol.rs. See docs/protocol.md.
public let helperProtocolVersion = 1

public enum DevicePlatform: String, Codable, Sendable { case ios, android }
public enum DeviceSupport: String, Codable, Sendable { case supported, unverified, planned }
public enum DeviceTrust: String, Codable, Sendable { case trusted, untrusted, pending, denied, locked, unknown }

public struct Device: Codable, Hashable, Identifiable, Sendable {
    public var id: String
    public var platform: DevicePlatform
    public var name: String
    public var model: String
    public var productType: String
    public var osVersion: String
    public var support: DeviceSupport
    public var trust: DeviceTrust

    enum CodingKeys: String, CodingKey {
        case id, platform, name, model, support, trust
        case productType = "product_type"
        case osVersion = "os_version"
    }

    public init(id: String, platform: DevicePlatform, name: String, model: String, productType: String,
                osVersion: String, support: DeviceSupport, trust: DeviceTrust) {
        self.id = id; self.platform = platform; self.name = name; self.model = model
        self.productType = productType; self.osVersion = osVersion; self.support = support; self.trust = trust
    }
}

public enum TouchPhase: String, Codable, Sendable { case down, move, up, cancel }

public enum PhoneButton: String, Codable, Sendable {
    case home, lock, siri
    case appSwitcher = "app_switcher"
    case volumeUp = "volume_up"
    case volumeDown = "volume_down"
    /// Android only.
    case back
}

public enum ControlUnavailable: String, Codable, Sendable {
    case developerModeOff = "developer_mode_off"
    case ddiMissing = "ddi_missing"
    case ddiOutdated = "ddi_outdated"
    case untrusted, locked, busy
    case deviceGone = "device_gone"
    case error
}

public enum ControlState: Equatable, Sendable {
    case connecting, ready, closed
    case unavailable(ControlUnavailable, detail: String?)
}

/// The keyboard that writes into WeChat on the virtual screen of an Android phone.
public enum KeyboardAction: String, Codable, Sendable { case check, install, remove }

public enum KeyboardState: String, Codable, Sendable {
    case ready
    /// It can be installed.
    case missing
    /// It is not there, and would not work on this phone or with its WeChat.
    case unsupported
}

/// Why something the user asked for was not done on the phone.
public enum SetupError: String, Codable, Sendable {
    /// Apple's signing server was not reached, or refused.
    case signing
    case locked
    case deviceGone = "device_gone"
    case other
}

/// How the helper gets on with the picture of an Android phone.
public enum AndroidScreenState: Equatable, Sendable {
    case connecting, closed
    /// A Unix socket that waits for the app.
    case ready(socket: String)
    case unavailable(ControlUnavailable, detail: String?)
}

public enum AgentActionName: String, Codable, Sendable, CaseIterable {
    case tap, drag, swipe, type, home, key, `return`, delete, back, wait, stop, unsupported
    case longPress = "long_press"
    case scrollUp = "scroll_up"
    case scrollDown = "scroll_down"
    case scrollLeft = "scroll_left"
    case scrollRight = "scroll_right"
    case appSwitcher = "app_switcher"
}

public enum AgentActionStatus: String, Codable, Sendable { case started, done, skipped, failed }

public enum AgentErrorCode: String, Codable, Sendable {
    case signedOut = "signed_out"
    case notAllowed = "not_allowed"
    case rateLimited = "rate_limited"
    case network, microphone, device, service
}

public struct AgentError: Equatable, Sendable {
    public var code: AgentErrorCode
    public var message: String
    public init(code: AgentErrorCode, message: String) { self.code = code; self.message = message }
}

/// What a person allowed an outside agent, one that came through `agent-mobile mcp`.
public enum AgentLevel: String, Codable, Sendable { case view, act }

/// Why a tool did not do it. `code` is one of the list in docs/mcp.md.
public struct ToolError: Codable, Equatable, Sendable, Error {
    public var code: String
    /// For the agent: what happened and what to do next.
    public var message: String
    public var data: JSON?
    public init(code: String, message: String, data: JSON? = nil) {
        self.code = code; self.message = message; self.data = data
    }
}

/// `text` is one line for people.
public enum ToolResult: Equatable, Sendable {
    case done(JSON, text: String)
    case failed(ToolError)
}

public enum LoginEvent: Equatable, Sendable {
    case waiting(URL)
    case done, cancelled
    case failed(String)
}

public enum AgentSessionEvent: Equatable, Sendable {
    case connecting
    /// Frames leave this Mac, instructions are not accepted yet.
    case streaming
    case ready, paused
    case closed(AgentError?)
}

/// App to helper. `encoded()` gives one line with its newline.
public enum HelperCommand: Equatable, Sendable {
    case connect(udid: String)
    case disconnect
    case pair(udid: String)
    /// Put the developer disk image in `folder` on an iPhone. Only from an explicit click. Answered by one
    /// `imageInstalled`. `replace` first takes away the one that is there.
    case installImage(udid: String, folder: String, replace: Bool)
    /// Let iOS show its Developer Mode switch, which stays off. Answered by one `developerModeRevealed`.
    case revealDeveloperMode(udid: String)
    case geometry(width: Int, height: Int)
    case touch(TouchPhase, x: Double, y: Double)
    case key(usage: UInt16, down: Bool)
    case button(PhoneButton)
    case text(String)
    case login, loginCancel, logout
    /// Read how much of the plan is used. Answered by one `limits` event.
    case limits
    case agentStart(width: Int, height: Int)
    case agentStop
    case agentText(String)
    case agentMic(Bool)
    case agentHalt, agentPause, agentResume
    case agentResize(width: Int, height: Int)
    /// Written with its raw payload by `HelperClient.sendVideo`.
    case video(timestamp: UInt64, key: Bool, length: Int)
    /// An outside agent may use the phone from now on, or again after a person took over.
    case outsideVirtual(grant: UInt64, level: AgentLevel, turn: Int)
    case outsideStart(grant: UInt64, level: AgentLevel)
    case outsideStop
    /// One tool. Answered by exactly one `outsideResult` with the same id.
    case outsideCall(id: UInt64, grant: UInt64, tool: String, args: JSON)
    /// Android: bring the picture. Answered by `screen` events.
    case screenStart(id: String)
    case screenVirtual(id: String)
    /// Bound to the visible frame, including local edits in a protected virtual app.
    /// A write targets an empty field on this exact turn. It never submits or pastes.
    case screenTarget(id: String, turn: Int, action: String)
    case screenStop
    /// Android, instead of `geometry`: also which turn of the phone the shown frame has.
    case screenGeometry(width: Int, height: Int, turn: Int)
    /// Android. Answered by one `keyboard`. Installing and removing only from an explicit click.
    case keyboard(id: String, KeyboardAction)
}

/// Helper to app.
public enum HelperEvent: Equatable, Sendable {
    case hello(protocolVersion: Int, version: String, virtualScreen: Bool = false)
    case devices([Device])
    case control(ControlState)
    /// Without an error, touch is available from now on.
    case imageInstalled(udid: String, error: SetupError?)
    case developerModeRevealed(udid: String, error: SetupError?)
    case account(signedIn: Bool, email: String?, plan: String?)
    /// Shortest first. Nil: they could not be read.
    case limits([LimitWindow]?)
    case login(LoginEvent)
    case session(AgentSessionEvent)
    case accepted
    case action(AgentActionName, AgentActionStatus)
    case safety(active: Bool)
    case agentTouch(TouchPhase, x: Double, y: Double)
    case keyframeNeeded
    case mic(on: Bool, error: String?)
    case micLevel(Double)
    case outsideResult(id: UInt64, grant: UInt64, ToolResult)
    /// A person took over, or the phone is gone. The grant is worth nothing any more.
    case outsideRevoked(grant: UInt64)
    /// With the grant of the call that this finger belongs to.
    case outsideTouch(grant: UInt64, TouchPhase, x: Double, y: Double)
    case screen(AndroidScreenState)
    /// The phone did not take the text that the user pasted.
    case pasteRefused
    case virtualWait(turn: Int)
    /// Either a state or an error.
    case keyboard(id: String, state: KeyboardState?, error: SetupError?)
    /// A type this build does not know. Ignored.
    case unknown(String)
}
