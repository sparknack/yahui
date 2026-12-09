import Testing
@testable import YahuiKit

// Offline checks of the binding layer (no hub): values cross the boundary
// and errors carry their codes.

@Test func defaultConfigCrossesTheBoundary() {
    let c = defaultClientConfig()
    #expect(c.platform == "apple")
    #expect(c.discoveryLimitMs == 3000)
}

@Test func invitesParseAndBadInvitesAreTypedErrors() throws {
    let one = #"{"gateway_id":"g","addresses":["127.0.0.1:1"],"cert_sha256":"00","device_id":"d","token":"t","permission":"read"}"#
    let invites = try parseInvites(text: one)
    #expect(invites.count == 1)
    #expect(invites[0].permission == "read")
    #expect(throws: FfiError.self) { try parseInvites(text: "{") }
}

@Test func aClientWithoutReachableHubsSettlesAndShutsDown() async throws {
    let one = #"{"gateway_id":"g","addresses":["127.0.0.1:1"],"cert_sha256":"00","device_id":"d","token":"t","permission":"read"}"#
    var config = defaultClientConfig()
    config.discoveryLimitMs = 500
    let client = try YahuiClient(invitesJson: one, config: config)
    try await client.waitDiscovery()
    #expect(client.discoverySettled())
    #expect(client.machines().isEmpty)
    client.shutdown()
}
