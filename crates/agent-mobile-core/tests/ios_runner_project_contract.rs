use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(repo_root().join(relative))
        .unwrap_or_else(|error| panic!("read {relative}: {error}"))
}

#[test]
fn owned_runner_is_neutral_dependency_free_and_protocol_complete() {
    let project = read("ios/AgentMobileRunner/AgentMobileRunner.xcodeproj/project.pbxproj");
    let server = read("ios/AgentMobileRunner/AgentMobileRunnerUITests/RunnerServer.swift");
    let gestures = read("ios/AgentMobileRunner/AgentMobileRunnerUITests/GestureRouter.swift");
    let foreground_resolver =
        read("ios/AgentMobileRunner/AgentMobileRunnerUITests/ForegroundApplicationResolver.m");
    let video = read("ios/AgentMobileRunner/AgentMobileRunnerUITests/H264Encoder.swift");
    let tests =
        read("ios/AgentMobileRunner/AgentMobileRunnerUITests/AgentMobileRunnerUITests.swift");
    let combined = format!("{project}\n{server}\n{gestures}\n{video}\n{tests}");

    assert!(!combined.to_ascii_lowercase().contains("webdriveragent"));
    assert!(!project.contains("XCRemoteSwiftPackageReference"));
    assert!(!project.contains("Pods_"));
    assert!(project.contains("AGENT_MOBILE_RUNNER_HOST_BUNDLE_ID"));
    assert!(project.contains("AGENT_MOBILE_RUNNER_TEST_BUNDLE_ID"));
    assert!(server.contains("NWListener"));
    assert!(server.contains("jsonrpc"));
    assert!(
        server.contains("DispatchQueue.main.async"),
        "XCTest actions must return to the main queue without blocking networking"
    );
    assert!(
        !server.contains("DispatchQueue.main.sync"),
        "a long XCTest gesture must not block close, stop, or keyframe messages"
    );
    assert!(server.contains("private var streamingConnections"));
    assert!(server.contains("removeConnection(identifier)"));
    assert!(
        server.contains(
            "private func receive(on connection: NWConnection) {\n        let identifier = ObjectIdentifier(connection)"
        ),
        "receive cleanup must retain an in-scope connection identifier"
    );
    assert!(
        server.contains("for identifier in self.streamingConnections"),
        "video frames must only be sent to connections that requested streaming"
    );
    assert!(server.contains("case .close:"));
    assert!(
        !server.contains("if let data, let metadata"),
        "a close frame can carry no data and must still be cleaned up"
    );
    assert!(server.contains("private var frameSendsInFlight"));
    assert!(server.contains("guard frameSendsInFlight.insert(identifier).inserted"));
    assert!(server.contains("authToken"));
    assert!(server.contains("authenticatedConnections"));
    assert!(server.contains("private let maximumConnections = 32"));
    assert!(server.contains("private let authenticationTimeout: TimeInterval = 5"));
    assert!(server.contains("guard connections.count < maximumConnections"));
    assert!(server.contains("queue.asyncAfter(deadline: .now() + authenticationTimeout)"));
    assert!(
        !server.contains("connections.values.forEach"),
        "video frames must not be broadcast to JSON-RPC-only connections"
    );
    for route in [
        "/runner/tap",
        "/runner/longPress",
        "/runner/drag",
        "/runner/typeText",
        "/runner/pressButton",
        "/runner/pressKey",
        "/runner/launchApp",
        "/runner/terminateApp",
        "/runner/screenshot",
        "/runner/getUITree",
        "/runner/deviceInfo",
    ] {
        assert!(gestures.contains(route), "missing Runner route {route}");
    }
    assert!(gestures.contains("private func springboard() -> XCUIApplication"));
    assert!(gestures.contains("ForegroundApplicationResolver.foregroundApplication()"));
    assert!(!gestures.contains("private var activeApplication = XCUIApplication()"));
    for selector in [
        "accessibilityInterface",
        "activeApplications",
        "applicationProcessTracker",
        "monitoredApplicationWithProcessIdentifier:",
        "_XCT_requestElementAtPoint:reply:",
    ] {
        assert!(
            foreground_resolver.contains(selector),
            "foreground application resolver is missing {selector}"
        );
    }
    assert!(foreground_resolver.contains("@catch"));
    assert!(
        foreground_resolver.contains("onScreenProcessIdentifier")
            && foreground_resolver.contains("isEqualToNumber:onScreenProcessIdentifier"),
        "multiple active applications must be disambiguated by an on-screen accessibility hit"
    );
    assert!(project.contains("ForegroundApplicationResolver.m in Sources"));
    assert!(project.contains("SWIFT_OBJC_BRIDGING_HEADER"));
    assert!(
        gestures.contains("case \"/runner/terminateApp\"")
            && gestures
                .matches("activeApplication = springboard()")
                .count()
                >= 2,
        "Home and terminate must return coarse gestures to SpringBoard"
    );
    assert!(
        gestures.contains("case \"home\":\n            XCUIDevice.shared.press(.home)\n            activeApplication = springboard()"),
        "Home must return later text, tree, and coordinate actions to SpringBoard"
    );
    assert!(
        gestures.contains("XCUIGestureVelocity(rawValue: velocity)"),
        "drag duration must control movement velocity instead of destination hold time"
    );
    assert!(gestures.contains("info[\"checked\"]"));
    assert!(video.contains("VTCompressionSession"));
    assert!(video.contains("requestKeyframe"));
    assert!(
        video.contains("let status = VTCompressionSessionEncodeFrame"),
        "the encoder must inspect submission failures"
    );
    assert!(
        video.contains("if requestedKeyframe && status == noErr"),
        "a failed forced-keyframe submission must remain pending"
    );
    assert!(
        video.contains("sessionWidth != image.width || sessionHeight != image.height"),
        "screen rotation must recreate the fixed-size VideoToolbox session"
    );
    assert!(video.contains("withUnsafeBytes(of: &littleEndianPts)"));
    assert!(video.contains("annexB"));
    assert!(!video.contains("withMemoryRebound(to: UInt32.self"));
    assert!(tests.contains("waitForConnections"));
    assert!(tests.contains("continueAfterFailure = true"));
    assert!(!tests.contains("continueAfterFailure = false"));
    assert!(
        tests.contains("ProcessInfo.processInfo.environment[\"AGENT_MOBILE_RUNNER_PORT\"]"),
        "the Runner must honor the host-selected forwarded port"
    );
    assert!(tests.contains("ProcessInfo.processInfo.environment[\"AGENT_MOBILE_RUNNER_TOKEN\"]"));
}

#[test]
fn xctest_compatibility_patch_provenance_is_explicit() {
    let patches = read("ios/AgentMobileRunner/UPSTREAM_PATCHES.md");
    assert!(patches.contains("WebDriverAgent"));
    assert!(patches.contains("BSD 3-Clause"));
    assert!(patches.contains("iOS 17"));
    assert!(patches.contains("iOS 18"));
    for upstream_commit in [
        "cafe47e9bea9649a0e9b4a2b96ca44434bbac411",
        "ae6c842f3c4e7deb51fcc7a1a1045d4eeede69fd",
        "2ccc436991ca880a1dfdec688dc8167008fe382d",
        "dd59a24c469de617925ee2bc9fb2e1783ea372b4",
    ] {
        assert!(
            patches.contains(upstream_commit),
            "missing WDA provenance for {upstream_commit}"
        );
    }
    assert!(patches.contains("Migration status"));
    assert!(!patches.to_ascii_lowercase().contains("devicekit source"));
}

#[test]
fn host_launches_custom_module_with_its_installed_target_app() {
    let host = read("crates/agent-mobile-core/src/device/ios_host.rs");
    assert!(host.contains("Some(&target_bundle_id)"));
    assert!(host.contains("runner_target_app_for_install"));
    assert!(host.contains("self.install_app(serial, target_app"));
    assert!(host.contains("config.runner_env = Some(runner_env)"));
    assert!(
        host.contains("attachment.metrics =")
            && host.contains("query_runner_metrics(&attachment.endpoint"),
        "a live attachment must refresh rotated screen metrics"
    );
    assert!(host.contains("AGENT_MOBILE_RUNNER_TOKEN"));
}

#[test]
fn doctor_probes_the_ios17_userspace_tunnel_instead_of_only_inferring_it() {
    let device = read("crates/agent-mobile-core/src/device/ios.rs");
    let host = read("crates/agent-mobile-core/src/device/ios_host.rs");

    assert!(device.contains("pub tunnel_available: Option<bool>"));
    assert!(host.contains("CoreDeviceProxy::connect(provider)"));
    assert!(host.contains("RsdHandshake::new(rsd_stream)"));
    assert!(host.contains("report.tunnel_available = Some(true)"));
    assert!(host.contains("report.tunnel_available = Some(false)"));
}
