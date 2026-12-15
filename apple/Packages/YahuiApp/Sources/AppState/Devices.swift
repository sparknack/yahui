import Foundation
import Observation

// The Mac app's hub as its own process, and the devices paired with it
// (docs/02-gateway/02.07). The work is the bundled gateway's
// (`yahui-gateway hub-ctl | pair | devices | login-item`, YahuiMac's
// GatewayHub); these are the states Settings › Hub and Settings › Devices
// show, testable without it.

/// What a device may do.
public enum DevicePermission: String, Equatable, Sendable, CaseIterable {
    case control
    case read

    public var title: String { L10n.t(self == .control ? "devices.permission.control" : "devices.permission.read") }
    public var detail: String { L10n.t(self == .control ? "devices.permission.controlDetail" : "devices.permission.readDetail") }
}

/// The hub process as `hub-ctl status` reports it.
public struct HubState: Equatable, Sendable {
    public var running: Bool
    public var version: String
    public var gatewayId: String
    public var name: String
    /// "Allow devices to connect".
    public var listening: Bool
    /// Why devices cannot connect although allowed (a port in use).
    public var listenError: String?
    public var port: Int
    /// The addresses devices can dial now.
    public var addresses: [String]
    public var connectedDevices: Int
    public var pairedDevices: Int
    /// The hub's own relay (`relay` `configured`): set up in this hub's folder.
    public var relayConfigured: Bool
    /// The hub's listener on its own relay (`relay` `state`; `off`: none).
    public var relay: RelayLink

    public init(running: Bool, version: String = "", gatewayId: String = "", name: String = "", listening: Bool = false,
                listenError: String? = nil, port: Int = 7443, addresses: [String] = [], connectedDevices: Int = 0,
                pairedDevices: Int = 0, relayConfigured: Bool = false, relay: RelayLink = .off) {
        self.running = running; self.version = version; self.gatewayId = gatewayId; self.name = name
        self.listening = listening; self.listenError = listenError; self.port = port; self.addresses = addresses
        self.connectedDevices = connectedDevices; self.pairedDevices = pairedDevices
        self.relayConfigured = relayConfigured; self.relay = relay
    }

    public static let stopped = HubState(running: false)

    /// Devices paired with this hub are given its relay: the hub gives it to them (at pairing and on every
    /// connection) while it listens on it. Without, a device reaches this Mac on its network or over
    /// Tailscale only.
    public var hasRelay: Bool { running && relayConfigured && relay != .off }

    /// From `yahui-gateway hub-ctl status|listen` (the hub's `hub.status`; `running` false: no hub answers).
    public static func parse(_ v: [String: Any]?) -> HubState {
        guard let v, v["running"] as? Bool == true || v["event"] as? String == "ready" else { return .stopped }
        let l = v["listening"] as? [String: Any] ?? [:]
        let r = v["relay"] as? [String: Any] ?? [:]
        return HubState(running: true, version: v["version"] as? String ?? "", gatewayId: v["gateway_id"] as? String ?? "",
                        name: v["hub_name"] as? String ?? "", listening: l["enabled"] as? Bool ?? false,
                        listenError: l["error"] as? String, port: l["port"] as? Int ?? 7443,
                        addresses: v["addresses"] as? [String] ?? [],
                        connectedDevices: v["connected_devices"] as? Int ?? 0, pairedDevices: v["paired_devices"] as? Int ?? 0,
                        relayConfigured: r["configured"] as? Bool ?? false, relay: RelayLink(word: r["state"] as? String))
    }

    /// One line for Settings › Hub.
    public var summary: String {
        guard running else { return L10n.t("hub.state.stopped") }
        return connectedDevices == 1 ? L10n.t("hub.state.runningOne") : L10n.t("hub.state.running", connectedDevices)
    }
}

/// A device paired with the hub.
public struct PairedDevice: Equatable, Sendable, Identifiable {
    public var id: String
    public var name: String
    /// `iPhone`, `iPad`, `cli`.
    public var kind: String
    public var permission: DevicePermission
    public var revoked: Bool
    public var lastSeen: Date?
    /// The hub addresses its live connections came in on (their routes).
    public var connectedVia: [String]
    /// The address of its last connection.
    public var lastVia: String?
    /// How it reaches each machine now, as it reported (step 2: also the
    /// routes that do not pass through this Mac).
    public var routes: [DeviceRouteReport]

    public init(id: String, name: String, kind: String = "", permission: DevicePermission, revoked: Bool = false,
                lastSeen: Date? = nil, connectedVia: [String] = [], lastVia: String? = nil,
                routes: [DeviceRouteReport] = []) {
        self.id = id; self.name = name; self.kind = kind; self.permission = permission; self.revoked = revoked
        self.lastSeen = lastSeen; self.connectedVia = connectedVia; self.lastVia = lastVia; self.routes = routes
    }

    /// "box: Direct · 192.0.2.7" per machine, with the machines' names.
    public func routeLines(names: [String: String]) -> [String] {
        routes.map { r in L10n.t("devices.routeTo", names[r.machineId] ?? r.machineId, r.kind.text(address: r.address)) }
    }

    public var connected: Bool { !connectedVia.isEmpty }

    /// "Connected via 192.0.2.4", "Last seen 5 minutes ago (via …)", "Never connected".
    public func status(now: Date = Date()) -> String {
        if let via = connectedVia.first { return L10n.t("devices.connectedVia", DeviceRoute.host(via)) }
        guard let seen = lastSeen else { return L10n.t("devices.neverConnected") }
        let ago = DeviceRoute.ago(seen, now: now)
        if let v = lastVia, !v.isEmpty { return L10n.t("devices.lastSeenVia", ago, DeviceRoute.host(v)) }
        return L10n.t("devices.lastSeen", ago)
    }
}

/// Formatting of routes and times for the device list.
public enum DeviceRoute {
    /// `192.0.2.4:7443` → `192.0.2.4`; `[fd7a::1]:7443` → `fd7a::1`; a name keeps its name.
    public static func host(_ address: String) -> String {
        // Step 3: a relayed connection (the hub says `relay`), or a relay
        // address (`relay:https://name.example.workers.dev#id`).
        if address == "relay" { return L10n.t("relay.word") }
        if address.hasPrefix("relay:") {
            var u = String(address.dropFirst("relay:".count))
            if let hash = u.firstIndex(of: "#") { u = String(u[..<hash]) }
            if let scheme = u.range(of: "://") { u = String(u[scheme.upperBound...]) }
            return String(u.split(separator: "/").first ?? Substring(u))
        }
        if address.hasPrefix("["), let end = address.firstIndex(of: "]") {
            return String(address[address.index(after: address.startIndex)..<end])
        }
        if let colon = address.lastIndex(of: ":"), address.filter({ $0 == ":" }).count == 1 {
            return String(address[..<colon])
        }
        return address
    }

    /// The address a hub connection uses, as a list shows it: a direct
    /// address as it is; a relay address as "Relay · host" (never the
    /// hub's relay id); a link through the device's own Tailscale node
    /// (`link` `tailnet`) as "Tailscale (Yahui) · address".
    public static func shown(_ address: String, link: String? = nil) -> String {
        if link == "tailnet" { return NetPathKind.tailnet.title + " · " + address }
        if address == "relay" { return MachineRouteKind.relayDirect.title }
        return address.hasPrefix("relay:") ? MachineRouteKind.relayDirect.text(address: address) : address
    }

    public static func ago(_ date: Date, now: Date) -> String {
        let s = max(0, Int(now.timeIntervalSince(date)))
        if s < 60 { return L10n.t("devices.justNow") }
        if s < 3600 { let m = s / 60; return m == 1 ? L10n.t("devices.minuteAgo") : L10n.t("devices.minutesAgo", m) }
        if s < 86_400 { let h = s / 3600; return h == 1 ? L10n.t("devices.hourAgo") : L10n.t("devices.hoursAgo", h) }
        let d = s / 86_400
        return d == 1 ? L10n.t("devices.dayAgo") : L10n.t("devices.daysAgo", d)
    }
}

/// What `devices()` reads: the registry, its revision, and each machine's
/// copy of it (step 2).
public struct DeviceList: Equatable, Sendable {
    public var devices: [PairedDevice]
    public var revision: Int
    public var machines: [MachineSync]
    public init(devices: [PairedDevice], revision: Int = 0, machines: [MachineSync] = []) {
        self.devices = devices; self.revision = revision; self.machines = machines
    }
}

/// "Start at login".
public struct LoginItemState: Equatable, Sendable {
    public var enabled: Bool
    /// The LaunchAgent names this copy of the app (else it is rewritten).
    public var upToDate: Bool
    public init(enabled: Bool, upToDate: Bool = true) { self.enabled = enabled; self.upToDate = upToDate }
}

/// The code the Mac shows: the payload (QR code and text) and its expiry.
public struct PairingCode: Equatable, Sendable {
    public var payload: String
    public var expiresAt: Date
    public var addresses: [String]
    public var hubName: String
    /// The one-time rendezvous on the Mac's relay (docs 02.08 "Pairing through the relay"): its state
    /// (`connecting`, `ready`, `used`, `unsupported`, `unauthorized`, `over_quota`, `failed`, …); nil
    /// when the Mac has no relay.
    public var relayState: String?

    public init(payload: String, expiresAt: Date, addresses: [String], hubName: String, relayState: String? = nil) {
        self.payload = payload; self.expiresAt = expiresAt; self.addresses = addresses; self.hubName = hubName
        self.relayState = relayState
    }

    /// The rendezvous's line under the code (nil: no rendezvous, or nothing to say yet).
    public var relayLine: String? {
        switch relayState {
        case nil: nil
        case "unsupported": L10n.t("addDevice.relayUnsupported")
        case "unauthorized", "over_quota", "failed": L10n.t("addDevice.relayDown")
        case "closed": nil
        default: L10n.t("addDevice.relayReady")
        }
    }
}

/// A device that asks to pair through the relay: the owner allows or declines it on the Mac.
public struct PairingApproval: Equatable, Sendable {
    /// As the device sent it: untrusted, shown as plain text.
    public var name: String
    public var kind: String
    public var expiresAt: Date

    public init(name: String, kind: String, expiresAt: Date) { self.name = name; self.kind = kind; self.expiresAt = expiresAt }

    /// "iPhone “Ana's phone” wants to pair through the relay."
    public var question: String {
        let k: String
        switch kind.lowercased() {
        case "phone", "iphone": k = "iPhone"
        case "tablet", "ipad": k = "iPad"
        case "mac": k = "Mac"
        case "": k = L10n.t("addDevice.aDevice")
        default: k = kind
        }
        return L10n.t("addDevice.approvalQuestion", k, name)
    }
}

/// What a pairing window reports.
public enum PairingEvent: Equatable, Sendable {
    case showing(PairingCode)
    /// The relay rendezvous changed state (`relay` events of `yahui-gateway pair`).
    case relay(String)
    /// A device waits for the owner's answer (a claim through the relay).
    case approval(PairingApproval)
    /// The window ended without a pairing: `declined` or `timeout`.
    case declined(String)
    case paired(PairedDevice)
    case expired
    case failed(SetupProblem)
}

/// An open pairing window; `cancel` withdraws its code at once.
public protocol PairingSession: AnyObject, Sendable {
    func cancel()
    /// The owner's answer to a device waiting for approval.
    func answer(allow: Bool)
}

extension PairingSession {
    public func answer(allow: Bool) {}
}

/// The hub's management (the bundled gateway in the app, a fake in tests).
public protocol HubManaging: AnyObject, Sendable {
    func status() async -> HubState
    /// Starts the hub unless it runs (replacing one of another version).
    func start() async -> Result<HubState, SetupProblem>
    func stop() async -> Result<Void, SetupProblem>
    func setListening(_ on: Bool) async -> Result<HubState, SetupProblem>
    func devices() async -> Result<DeviceList, SetupProblem>
    func revoke(deviceId: String) async -> Result<Void, SetupProblem>
    /// Renames a device (its record is copied to the machines too).
    func rename(deviceId: String, name: String) async -> Result<Void, SetupProblem>
    /// "Allow devices to connect directly" for one added machine (step 2).
    func setDirectAccess(machineId: String, on: Bool) async -> Result<Void, SetupProblem>
    func loginItem() async -> LoginItemState
    func setLoginItem(_ on: Bool) async -> Result<LoginItemState, SetupProblem>
    /// Opens a pairing window; `events` gets `.showing` first, then how it
    /// ended. The window lives until it ends or the session is cancelled.
    func pair(permission: DevicePermission, events: @escaping @Sendable (PairingEvent) -> Void) -> any PairingSession
}

/// Settings › Hub and Settings › Devices.
@MainActor @Observable public final class DeviceStore {
    @ObservationIgnored public let manager: any HubManaging
    public private(set) var hub: HubState = .stopped
    public private(set) var devices: [PairedDevice] = []
    /// The registry's revision, and each machine's copy of it (step 2).
    public private(set) var revision = 0
    public private(set) var machines: [MachineSync] = []
    /// Renames a device (asks for the name first).
    public var renaming: PairedDevice?
    public private(set) var loginItem = LoginItemState(enabled: false)
    public private(set) var loaded = false
    /// The last action's problem (shown under the section).
    public var problem: SetupProblem?
    /// An action is running (its button shows progress).
    public private(set) var busy = false
    /// Asks before a device is revoked.
    public var revoking: PairedDevice?
    /// The Add Device sheet, while it is open.
    public var addFlow: AddDeviceFlow?

    public init(manager: any HubManaging) { self.manager = manager }

    /// Devices not revoked, connected first, then by name.
    public var activeDevices: [PairedDevice] {
        devices.filter { !$0.revoked }.sorted { a, b in
            a.connected != b.connected ? a.connected : a.name.localizedCaseInsensitiveCompare(b.name) == .orderedAscending
        }
    }

    public func refresh() async {
        hub = await manager.status()
        if case .success(let l) = await manager.devices() {
            devices = l.devices
            revision = l.revision
            machines = l.machines
        }
        loginItem = await manager.loginItem()
        loaded = true
    }

    /// How often a shown page reads the hub again.
    @ObservationIgnored var pollInterval: Duration = .seconds(2)

    /// Reads the hub again and again while Settings › Hub or Settings › Devices is shown, so
    /// connections and revocations appear at once. Not while Add Device is open: each read is a
    /// gateway command with connections of its own to the hub, and the sheet's pairing process
    /// already holds the one connection the sheet needs and reports the pairing on it; the list is
    /// read once when a device pairs and once when the sheet closes.
    public func poll() async {
        while !Task.isCancelled {
            if addFlow == nil { await refresh() }
            try? await Task.sleep(for: pollInterval)
        }
    }

    private func act(_ f: () async -> SetupProblem?) async {
        busy = true
        problem = await f()
        busy = false
        await refresh()
    }

    public func startHub() async {
        await act { if case .failure(let p) = await manager.start() { return p }; return nil }
    }

    public func stopHub() async {
        await act { if case .failure(let p) = await manager.stop() { return p }; return nil }
    }

    public func setListening(_ on: Bool) async {
        await act { if case .failure(let p) = await manager.setListening(on) { return p }; return nil }
    }

    public func setLoginItem(_ on: Bool) async {
        await act { if case .failure(let p) = await manager.setLoginItem(on) { return p }; return nil }
    }

    /// Machines that do not yet have the newest registry (a revocation may
    /// not have reached them).
    public var machinesBehind: [MachineSync] { machines.filter { !$0.synced(to: revision) } }

    public func rename(_ d: PairedDevice, to name: String) async {
        let n = name.trimmingCharacters(in: .whitespacesAndNewlines)
        renaming = nil
        guard !n.isEmpty, n != d.name else { return }
        await act { if case .failure(let p) = await manager.rename(deviceId: d.id, name: String(n.prefix(64))) { return p }; return nil }
    }

    public func setDirectAccess(machineId: String, on: Bool) async {
        await act { if case .failure(let p) = await manager.setDirectAccess(machineId: machineId, on: on) { return p }; return nil }
    }

    /// Revoke…: asks first.
    public func askRevoke(_ d: PairedDevice) { revoking = d }

    /// Revokes the device being asked about; its connections drop at once.
    public func confirmRevoke() async {
        guard let d = revoking else { return }
        revoking = nil
        await act { if case .failure(let p) = await manager.revoke(deviceId: d.id) { return p }; return nil }
    }

    /// Add Device…
    public func beginAddDevice() {
        addFlow?.close()
        addFlow = AddDeviceFlow(store: self)
    }

    /// The sheet closed (Done, Cancel, Escape): the code is withdrawn.
    public func endAddDevice() {
        addFlow?.close()
        addFlow = nil
        Task { await refresh() }
    }
}

/// The Add Device sheet: choose the permission; turn on "Allow devices to
/// connect" when it is off (asked once); show the code until a device
/// pairs, it expires, or the sheet closes.
@MainActor @Observable public final class AddDeviceFlow {
    public enum Phase: Equatable {
        /// Choosing Control or Read only.
        case choose
        /// Devices may not connect yet: offer to allow it.
        case allowConnections
        /// Waiting for the hub to make a code.
        case starting
        case showing(PairingCode)
        /// A device asks to pair through the relay (Allow / Decline, a countdown).
        case approval(PairingApproval)
        /// Declined (by the owner) or not answered in time: `declined` / `timeout`.
        case declined(String)
        case paired(PairedDevice)
        case expired
        case failed(SetupProblem)
    }

    @ObservationIgnored weak var store: DeviceStore?
    public var permission: DevicePermission = .control
    public private(set) var phase: Phase = .choose
    @ObservationIgnored private var session: (any PairingSession)?
    /// Bumped per window, so a late event of a closed window is ignored.
    @ObservationIgnored private var generation = 0

    init(store: DeviceStore) { self.store = store }

    /// Show Code.
    public func showCode() async {
        guard let store else { return }
        if !store.hub.running {
            await store.startHub()
        }
        if !store.hub.listening {
            phase = .allowConnections
            return
        }
        open()
    }

    /// "Allow devices to connect" from the sheet, then the code.
    public func allowAndShowCode() async {
        guard let store else { return }
        phase = .starting
        await store.setListening(true)
        if let p = store.problem {
            phase = .failed(p)
            return
        }
        open()
    }

    /// Show a New Code (after expiry or a failure).
    public func again() {
        open()
    }

    private func open() {
        guard let store else { return }
        session?.cancel()
        generation += 1
        let gen = generation
        phase = .starting
        session = store.manager.pair(permission: permission) { [weak self] event in
            Task { @MainActor [weak self] in self?.receive(event, generation: gen) }
        }
    }

    func receive(_ event: PairingEvent, generation gen: Int) {
        guard gen == generation else { return }
        switch event {
        case .showing(let c): phase = .showing(c)
        case .relay(let state):
            if case .showing(var c) = phase { c.relayState = state; phase = .showing(c) }
        case .approval(let a): phase = .approval(a)
        case .declined(let reason): phase = .declined(reason); session = nil
        case .paired(let d):
            phase = .paired(d)
            session = nil
            Task { [weak store] in await store?.refresh() }
        case .expired: phase = .expired; session = nil
        case .failed(let p): phase = .failed(p); session = nil
        }
    }

    /// The line under `code` about the relay: a hub without one says the device will work on this
    /// network or over Tailscale only; with one, the rendezvous's state (whether a device paired
    /// directly gets the relay follows the hub, not the code: HubState.hasRelay).
    public func relayLine(_ code: PairingCode) -> String? {
        guard store?.hub.hasRelay == true else { return L10n.t("addDevice.relayNone") }
        return code.relayLine
    }

    /// Seconds the shown code still works (or the approval still waits).
    public func remaining(now: Date = Date()) -> Int? {
        switch phase {
        case .showing(let c): return max(0, Int(c.expiresAt.timeIntervalSince(now).rounded(.up)))
        case .approval(let a): return max(0, Int(a.expiresAt.timeIntervalSince(now).rounded(.up)))
        default: return nil
        }
    }

    /// Allow: the device waiting through the relay is paired.
    public func allow() { session?.answer(allow: true) }
    /// Decline: it is refused, and the code is spent.
    public func decline() { session?.answer(allow: false) }

    /// The code's time is up on this side (the hub says so too, shortly). An approval's countdown
    /// ends with the hub's answer (`declined` with `timeout`), not here.
    public func tick(now: Date = Date()) {
        if case .showing = phase, remaining(now: now) == 0 {
            session?.cancel()
            session = nil
            phase = .expired
        }
    }

    /// The sheet closed: withdraw the code (a device waiting for approval is declined).
    public func close() {
        generation += 1
        if case .approval = phase { session?.answer(allow: false) }
        session?.cancel()
        session = nil
    }
}
