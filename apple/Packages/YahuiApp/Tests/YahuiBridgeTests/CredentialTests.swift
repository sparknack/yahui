import AppState
import Foundation
import Testing
import YahuiKit
@testable import YahuiBridge

/// The kept credential (Keychain on the phone, the vault on the Mac) carries the relay, so a start
/// with no direct route reaches the hub and its machine hubs through it.
@Suite("Kept credentials")
struct CredentialTests {
    static func invite(_ gw: String, addresses: [String], manager: String = "", relayId: String = "") -> Invite {
        Invite(gatewayId: gw, addresses: addresses, certSha256: String(repeating: "ab", count: 32), deviceId: "dev_1",
               deviceKey: "a2V5", permission: "control", hubName: "Mac", manager: manager,
               relayUrl: relayId.isEmpty ? "" : "https://relay.example.workers.dev", relayToken: relayId.isEmpty ? "" : "tok-1",
               relayId: relayId)
    }

    @Test func theRelayRoundTripsThroughTheKeptText() throws {
        let hub = Self.invite("gw_mac", addresses: ["192.168.1.2:7443"], relayId: "r-mac")
        // A machine hub reached only through the relay: no direct address.
        let machine = Self.invite("gw_box", addresses: [], manager: "gw_mac", relayId: "r-box")
        let objects = [hub, machine].map(LiveClient.credentialObject)
        let text = String(decoding: try JSONSerialization.data(withJSONObject: objects, options: [.sortedKeys]), as: UTF8.self)
        // The library reads it back whole.
        let back = try parseInvites(text: text)
        #expect(back == [hub, machine])
        // The app's own checks keep it (a relay-only record is valid) and merging keeps the relay.
        #expect(try Pairing.summaries(text).count == 2)
        let merged = try Pairing.merged(existing: text, adding: LiveClient.credentialJSON(Self.invite("gw_other", addresses: ["10.0.0.9:7443"])))
        #expect(Pairing.relayURL(merged, gatewayId: "gw_mac") == "https://relay.example.workers.dev")
        #expect(Pairing.relayURL(merged, gatewayId: "gw_box") == "https://relay.example.workers.dev")
        #expect(try parseInvites(text: merged).first { $0.gatewayId == "gw_box" }?.relayId == "r-box")
    }

    @Test func noRelayNoRelayKey() {
        let o = LiveClient.credentialObject(Self.invite("gw", addresses: ["h:1"]))
        #expect(o["relay"] == nil)
    }
}
