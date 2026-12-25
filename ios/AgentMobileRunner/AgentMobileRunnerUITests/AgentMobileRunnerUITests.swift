import Foundation
import XCTest

final class AgentMobileRunnerUITests: XCTestCase {
    override func setUpWithError() throws {
        // This test is the long-lived Runner process. A route or listener
        // failure must be reported without allowing XCTest to tear it down.
        continueAfterFailure = true
    }

    /// The host-side XCTest session keeps this test alive. Commands and video
    /// share the RunnerServer WebSocket port for the life of the test plan.
    func testServe() throws {
        let port = ProcessInfo.processInfo.environment["AGENT_MOBILE_RUNNER_PORT"]
            .flatMap { UInt16($0) } ?? 8100
        guard let authToken = ProcessInfo.processInfo.environment["AGENT_MOBILE_RUNNER_TOKEN"],
              !authToken.isEmpty else {
            throw RunnerRouteError.invalidArguments("AGENT_MOBILE_RUNNER_TOKEN is required")
        }
        let server = try RunnerServer(port: port, authToken: authToken)
        server.start()
        try server.waitForConnections()
    }
}
