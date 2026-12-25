// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "AgentMobile",
    defaultLocalization: "en",
    platforms: [.macOS(.v15)],
    targets: [
        .target(name: "MirrorKit"),
        .executableTarget(
            name: "AgentMobile",
            dependencies: ["MirrorKit"],
            resources: [.process("Resources")]
        ),
        .testTarget(name: "MirrorKitTests", dependencies: ["MirrorKit"]),
        .testTarget(
            name: "AgentMobileTests",
            dependencies: ["AgentMobile", "MirrorKit"],
            exclude: ["Fixtures"]
        ),
    ],
    swiftLanguageModes: [.v5]
)
