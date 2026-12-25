import CFNetwork
import Foundation

/// The helper takes an HTTP proxy only from its environment, and an app opened from Finder has none there.
public enum HelperEnvironment {
    private static let proxyVariables = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]

    /// Adds the HTTPS proxy of the Mac's network settings, unless the environment already names a proxy.
    public static func make(from environment: [String: String], systemProxy: [String: Any]) -> [String: String] {
        let isSet = proxyVariables.flatMap { [$0, $0.lowercased()] }.contains { environment[$0]?.isEmpty == false }
        guard !isSet, systemProxy[kCFNetworkProxiesHTTPSEnable as String] as? Int == 1,
              let host = systemProxy[kCFNetworkProxiesHTTPSProxy as String] as? String, !host.isEmpty,
              let port = systemProxy[kCFNetworkProxiesHTTPSPort as String] as? Int else { return environment }
        return environment.merging(["HTTPS_PROXY": "http://\(host):\(port)"]) { $1 }
    }

    public static func systemProxy() -> [String: Any] {
        CFNetworkCopySystemProxySettings()?.takeRetainedValue() as? [String: Any] ?? [:]
    }
}
