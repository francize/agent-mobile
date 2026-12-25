import CFNetwork
import Testing
@testable import MirrorKit

@Suite struct HelperEnvironmentTests {
    private let path = ["PATH": "/usr/bin", "HOME": "/Users/demo"]
    private let proxy: [String: Any] = [
        kCFNetworkProxiesHTTPSEnable as String: 1, kCFNetworkProxiesHTTPSProxy as String: "127.0.0.1",
        kCFNetworkProxiesHTTPSPort as String: 7890,
    ]

    @Test func theSystemProxyReachesTheHelper() {
        let made = HelperEnvironment.make(from: path, systemProxy: proxy)
        #expect(made == path.merging(["HTTPS_PROXY": "http://127.0.0.1:7890"]) { $1 })
    }

    @Test(arguments: ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"])
    func aProxyOfTheEnvironmentWins(_ name: String) {
        let own = path.merging([name: "http://10.0.0.1:3128"]) { $1 }
        #expect(HelperEnvironment.make(from: own, systemProxy: proxy) == own)
    }

    /// The helper skips empty variables, so an empty one names no proxy.
    @Test func anEmptyVariableIsNoProxy() {
        let made = HelperEnvironment.make(from: ["HTTPS_PROXY": "", "ALL_PROXY": ""], systemProxy: proxy)
        #expect(made["HTTPS_PROXY"] == "http://127.0.0.1:7890")
    }

    @Test func withoutAUsableProxyNothingChanges() {
        #expect(HelperEnvironment.make(from: path, systemProxy: [:]) == path)
        for (key, value) in [(kCFNetworkProxiesHTTPSEnable, 0), (kCFNetworkProxiesHTTPSProxy, "")] as [(CFString, Any)] {
            let off = proxy.merging([key as String: value]) { $1 }
            #expect(HelperEnvironment.make(from: path, systemProxy: off) == path, "\(key)")
        }
        let noPort = proxy.filter { $0.key != kCFNetworkProxiesHTTPSPort as String }
        #expect(HelperEnvironment.make(from: path, systemProxy: noPort) == path)
        let web: [String: Any] = [kCFNetworkProxiesHTTPEnable as String: 1, kCFNetworkProxiesHTTPProxy as String: "p"]
        #expect(HelperEnvironment.make(from: path, systemProxy: web) == path, "the helper only speaks HTTPS")
    }
}
