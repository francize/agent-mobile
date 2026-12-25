import Foundation
import Testing
@testable import MirrorKit

@Suite struct SkydiveRequirementTests {
    private func met(_ major: Int, _ minor: Int = 0) -> Bool {
        SkydiveRequirement.isMet(OperatingSystemVersion(majorVersion: major, minorVersion: minor, patchVersion: 0))
    }

    @Test func needsMacOS26() {
        #expect(SkydiveRequirement.minimumMacOS == 26)
        #expect(!met(14, 8))
        #expect(!met(15))
        #expect(!met(15, 7))
        #expect(met(26))
        #expect(met(27, 3))
    }

    @Test func acceptsTheNumberOlderSDKsSee() {
        #expect(met(16))
    }

    @Test func agreesWithTheSystemOnThisMac() {
        var available = false
        if #available(macOS 26, *) { available = true }
        #expect(SkydiveRequirement.isMet() == available)
    }
}
