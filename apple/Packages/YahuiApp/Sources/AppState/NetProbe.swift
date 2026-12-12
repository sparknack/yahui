import Foundation

// The client library's own link numbers for the network debug capsule (docs/02-gateway/02.04 "Wire
// bytes and probes"): bytes on the wire (TLS included) per hub slot, the round trips of the last
// probes (hub, machine, relay leg), the machines' routes and the route changes. Reading `net_links`
// does no I/O; the probes are one small request each, made only while the capsule is on.

/// The library's network seam (LiveClient in the app, a fake in tests).
public protocol NetProbing: AnyObject, Sendable {
    func netLinksJSON() -> String
    func netEventsJSON(after: UInt64) -> String
    /// Round trips in ms; nil when it did not answer.
    func pingHub(slot: UInt32) async -> Double?
    func pingMachine(_ machineId: String) async -> Double?
    func pingRelay(slot: UInt32) async -> Double?
}

public struct NetWire: Decodable, Equatable, Sendable {
    public var rx: UInt64
    public var tx: UInt64
}

public struct NetRtt: Decodable, Equatable, Sendable {
    public var ms: Double
    public var atUnixMs: UInt64
}

public struct NetRtts: Decodable, Equatable, Sendable {
    public var hub: NetRtt?
    public var machine: NetRtt?
    public var relay: NetRtt?
    public var relayHeartbeat: NetRtt?
}

public struct NetLinkRoute: Decodable, Equatable, Sendable {
    public var kind: String
    public var address: String?
    public var hub: UInt32?
}

public struct NetSlot: Decodable, Equatable, Sendable {
    public var index: UInt32
    public var gatewayId: String
    public var machineHub: Bool?
    public var connected: Bool
    public var route: String?
    public var address: String?
    public var wire: NetWire
    public var wireTotal: NetWire
    public var rtt: NetRtts
}

public struct NetLinkMachine: Decodable, Equatable, Sendable {
    public var machineId: String
    public var label: String
    public var reachable: Bool
    public var route: NetLinkRoute?
    public var viaHub: Bool?
    public var unreachableForMs: UInt64?
    public var rtt: NetRtt?
}

public struct NetLinks: Decodable, Equatable, Sendable {
    public var takenAtUnixMs: UInt64
    public var slots: [NetSlot]
    public var machines: [NetLinkMachine]
    public var lastEvent: UInt64

    public static func decode(_ json: String) -> NetLinks? {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return try? d.decode(NetLinks.self, from: Data(json.utf8))
    }
}

public struct NetLinkEvent: Decodable, Equatable, Sendable {
    public var seq: UInt64
    public var atUnixMs: UInt64
    public var kind: String
    public var slot: UInt32?
    public var machineId: String?
    public var from: NetLinkRoute?
    public var to: NetLinkRoute?
    public var unreachableMs: UInt64?

    public static func decode(_ json: String) -> [NetLinkEvent] {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return (try? d.decode([NetLinkEvent].self, from: Data(json.utf8))) ?? []
    }
}

extension NetRouteClass {
    /// The capsule's words for a route the library reports (`direct`, `via_hub`, `relay_direct`,
    /// `relay_via_hub` and its address); `link`: its hub slot's route word.
    public static func title(_ r: NetLinkRoute?, hubAddress: String?, link: String? = nil) -> String? {
        guard let r else { return nil }
        return title(route: MachineRouteKind(rawValue: r.kind), address: r.address, hubAddress: hubAddress, link: link)
    }
}
