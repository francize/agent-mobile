/// The tools of docs/mcp.md that use the phone. The others, `list_phones` and `phone_status`, say
/// nothing about what is on the phone.
public enum AgentTool: String, CaseIterable, Sendable {
    case observe, tap, scroll, swipe, draw, press, batch, shell
    case waitFor = "wait_for"
    case tapText = "tap_text"
    case doubleTap = "double_tap"
    case longPress = "long_press"
    case typeText = "type_text"
    case setOrientation = "set_orientation"
    case askHuman = "ask_human"
    case listApps = "list_apps"
    case virtualDesktop = "virtual_desktop"
    case openApp = "open_app"
    case stopApp = "stop_app"
    case openURL = "open_url"
    case installApp = "install_app"
    case uninstallApp = "uninstall_app"
    case readLogs = "read_logs"
    case crashLogs = "crash_logs"
    case recordScreen = "record_screen"
    case pushFile = "push_file"
    case pullFile = "pull_file"

    /// All that "View only" allows.
    public var onlyLooks: Bool {
        switch self {
        case .observe, .waitFor, .listApps, .readLogs, .crashLogs, .askHuman: true
        default: false
        }
    }

    /// A person says yes to each call, whatever the agent may do otherwise.
    public var needsAgreement: Bool { self == .installApp || self == .uninstallApp }
}
