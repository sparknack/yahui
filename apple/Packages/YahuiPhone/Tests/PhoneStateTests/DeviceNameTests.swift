import AppState
import Foundation
import Testing
@testable import PhoneState

@Suite struct DeviceNameTests {
    @Test func theModelNamesBetterThanIOSDoes() {
        #expect(DeviceName.proposed(model: "iPhone17,1") == "iPhone 16 Pro")
        #expect(DeviceName.proposed(model: "iPad16,3") == "iPad Pro")
        // Unknown (newer, the Simulator's x86_64/arm64): the family.
        #expect(DeviceName.proposed(model: "iPhone99,9") == "iPhone")
        #expect(DeviceName.proposed(model: "iPad99,1") == "iPad")
        #expect(DeviceName.proposed(model: "arm64") == "iPhone")
        #expect(DeviceName.kind(model: "iPad14,1") == "iPad")
        #expect(DeviceName.cleaned("   ", model: "iPhone16,1") == "iPhone 15 Pro")
        #expect(DeviceName.cleaned(String(repeating: "x", count: 90), model: "x").count == 64)
    }
}

@MainActor @Suite struct PairingNameTests {
    @Test func theEditedNameIsSentAndAnEmptyOneFallsBack() async {
        let pairer = FakePairer()
        let f = PhonePairingFlow(pairer: pairer, deviceName: "iPhone 16 Pro", kind: "iPhone",
                                 now: { Date(timeIntervalSince1970: 1_899_999_900) }) { _ in }
        f.deviceName = "  Anna's iPhone "
        await f.submit(fixture)
        f.reset()
        f.deviceName = "  "
        await f.submit(fixture)
        #expect(pairer.names == ["Anna's iPhone", "iPhone 16 Pro"])
    }
}
