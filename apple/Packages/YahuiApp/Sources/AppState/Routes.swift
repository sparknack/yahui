import Foundation

// How a machine is reached (docs/02-gateway/02.07, step 2): the client
// library chooses the route; these are the words and values the screens
// show. The order: direct to the machine, then via the Mac,
// then (step 3) the same two over the relay.

/// The kind of route a machine is reached by (yahui-client `RouteKind`).
public enum MachineRouteKind: String, Equatable, Hashable, Sendable, CaseIterable, Comparable {
    case direct
    case viaHub = "via_hub"
    case relayDirect = "relay_direct"
    case relayViaHub = "relay_via_hub"

    /// Preference order (best first), as the library chooses.
    public var rank: Int { Self.allCases.firstIndex(of: self) ?? 0 }
    public static func < (a: Self, b: Self) -> Bool { a.rank < b.rank }

    public var title: String {
        switch self {
        case .direct: L10n.t("route.direct")
        case .viaHub: L10n.t("route.viaMac")
        case .relayDirect: L10n.t("route.relayDirect")
        case .relayViaHub: L10n.t("route.relayViaMac")
        }
    }

    /// "Direct · 192.0.2.4", "Via Mac · mac.local".
    public func text(address: String?) -> String {
        guard let a = address, !a.isEmpty, !a.hasPrefix("unix:") else { return title }
        return "\(title) · \(DeviceRoute.host(a))"
    }
}

/// One machine's direct-access state on the Mac (Settings › Devices):
/// whether it has the newest device registry, and whether it listens.
public struct MachineSync: Equatable, Sendable, Identifiable {
    public var id: String
    public var label: String
    /// The registry revision the machine holds; nil before the first sync.
    public var revision: Int?
    /// The link is online (the Mac can reach it now).
    public var online: Bool
    /// Why the last sync failed.
    public var error: String?
    /// The owner's "Allow devices to connect directly" for this machine.
    public var directEnabled: Bool
    /// It listened for devices at the last sync, on these addresses.
    public var listening: Bool
    public var addresses: [String]
    /// Step 3: the owner's "Reachable through relay" for this machine, and
    /// its relay listener at the last sync.
    public var relayEnabled: Bool
    public var relayLink: RelayLink

    public init(id: String, label: String, revision: Int? = nil, online: Bool = false, error: String? = nil,
                directEnabled: Bool = true, listening: Bool = false, addresses: [String] = [],
                relayEnabled: Bool = true, relayLink: RelayLink = .off) {
        self.id = id; self.label = label; self.revision = revision; self.online = online; self.error = error
        self.directEnabled = directEnabled; self.listening = listening; self.addresses = addresses
        self.relayEnabled = relayEnabled; self.relayLink = relayLink
    }

    /// Up to date with the Mac's registry of `revision`.
    public func synced(to revision: Int) -> Bool { self.revision == revision && error == nil }

    public func status(registry: Int) -> String {
        if synced(to: registry) { return L10n.t("devices.sync.synced") }
        if let e = error { return L10n.t("devices.sync.failed", e) }
        return online ? L10n.t("devices.sync.pending") : L10n.t("devices.sync.offline")
    }
}

/// How a device reports it reaches one machine (the Mac's device list).
public struct DeviceRouteReport: Equatable, Sendable {
    public var machineId: String
    public var kind: MachineRouteKind
    public var address: String?
    public init(machineId: String, kind: MachineRouteKind, address: String? = nil) {
        self.machineId = machineId; self.kind = kind; self.address = address
    }
}
