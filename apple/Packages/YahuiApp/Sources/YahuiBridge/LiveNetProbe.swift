import AppState
import Foundation
import YahuiKit

// The network debug capsule's numbers from the client library (docs/02-gateway/02.04 "Wire bytes and
// probes"): `net_links`, `net_events` and the three probes.
extension LiveClient: NetProbing {
    public func netLinksJSON() -> String { client.netLinks() }
    public func netEventsJSON(after: UInt64) -> String { client.netEvents(after: after) }
    public func pingHub(slot: UInt32) async -> Double? { try? await client.pingHub(slot: slot).ms }
    public func pingMachine(_ machineId: String) async -> Double? { try? await client.pingMachine(machineId: machineId).ms }
    public func pingRelay(slot: UInt32) async -> Double? { try? await client.pingRelay(slot: slot).ms }
}
