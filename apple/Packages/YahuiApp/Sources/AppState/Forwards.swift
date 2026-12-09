import Foundation
import Observation

// Localhost links of remote machines through a forward
// (docs/01-overview/01.06-forwarding.md): the values, the
// seam to the client library (`ForwardAPI`; YahuiBridge maps `open_link`,
// `link_plan`, `forward_*`), and the app's list of forwards. Forwards live
// as long as the app; nothing is saved.

public enum ForwardState: Hashable, Sendable {
    case starting, active, reconnecting, stopped
    case failed(String)

    public var text: String {
        switch self {
        case .starting: return L10n.t("forward.state.starting")
        case .active: return L10n.t("forward.state.active")
        case .reconnecting: return L10n.t("forward.state.reconnecting")
        case .stopped: return L10n.t("forward.state.stopped")
        case .failed(let r): return L10n.t("forward.state.failed", ForwardStore.reasonText(r, machine: nil, port: nil))
        }
    }
}

public struct ForwardInfo: Hashable, Sendable, Identifiable {
    public var id: String
    public var machineId: String
    public var remotePort: UInt16
    public var localPort: UInt16
    public var localUrl: String
    public var state: ForwardState
    public var openConnections: UInt32
    public var totalConnections: UInt64
    public var bytesIn: UInt64
    public var bytesOut: UInt64
    public var lastErrorCode: String?
    public var lastError: String?
    public init(id: String, machineId: String, remotePort: UInt16, localPort: UInt16, localUrl: String, state: ForwardState,
                openConnections: UInt32 = 0, totalConnections: UInt64 = 0, bytesIn: UInt64 = 0, bytesOut: UInt64 = 0,
                lastErrorCode: String? = nil, lastError: String? = nil) {
        self.id = id; self.machineId = machineId; self.remotePort = remotePort; self.localPort = localPort; self.localUrl = localUrl
        self.state = state; self.openConnections = openConnections; self.totalConnections = totalConnections
        self.bytesIn = bytesIn; self.bytesOut = bytesOut; self.lastErrorCode = lastErrorCode; self.lastError = lastError
    }
}

/// `link_plan`: whether a URL goes through a forward, and which remote port.
public struct LinkPlan: Hashable, Sendable {
    public var forward: Bool
    public var remotePort: UInt16?
    public var url: String
    public init(forward: Bool, remotePort: UInt16?, url: String) { self.forward = forward; self.remotePort = remotePort; self.url = url }
}

public enum LinkOpen: Hashable, Sendable {
    case asIs(String)
    case forwarded(String, ForwardInfo)
}

public protocol ForwardFeedHandle: AnyObject, Sendable {
    /// A forward changed (nil: closed); `.none` inside: events were missed (read the list).
    func next() async -> ForwardInfo??
    func close()
}

/// The forwarding seam (the live client conforms).
public protocol ForwardAPI: AnyObject, Sendable {
    func linkPlan(url: String, machineIsLocal: Bool) -> LinkPlan
    func linkRewrite(url: String, localPort: UInt16) -> String?
    func openLink(machineId: String, url: String, machineIsLocal: Bool) async throws -> LinkOpen
    func forwardOpen(machineId: String, remotePort: UInt16) async throws -> ForwardInfo
    func forwardList() -> [ForwardInfo]
    func forwardStop(id: String) -> Bool
    func forwardEvents() -> (any ForwardFeedHandle)?
}

/// The app's forwards (the sidebar's ⇄ indicator and its popover; the
/// phone's web sheet), and opening links of messages.
@MainActor @Observable public final class ForwardStore {
    public private(set) var forwards: [ForwardInfo] = []
    /// The phone: a forwarded page in the in-app web sheet (its forward id).
    public var webSheet: WebSheet?
    public struct WebSheet: Identifiable, Hashable, Sendable {
        public var url: String
        public var forwardId: String?
        public var id: String { url }
        public init(url: String, forwardId: String?) { self.url = url; self.forwardId = forwardId }
    }

    @ObservationIgnored weak var model: AppModel?
    @ObservationIgnored public var apiOverride: (any ForwardAPI)?
    @ObservationIgnored nonisolated(unsafe) private var feedTask: Task<Void, Never>?
    @ObservationIgnored nonisolated(unsafe) private var feed: (any ForwardFeedHandle)?

    public init() {}

    deinit { feedTask?.cancel(); feed?.close() }

    var api: (any ForwardAPI)? { apiOverride ?? model?.client as? any ForwardAPI }

    /// Follows the client's forwards (once; again after a new client).
    func follow() {
        guard feedTask == nil, let api, let f = api.forwardEvents() else { return }
        feed = f
        forwards = api.forwardList()
        feedTask = Task { [weak self] in
            while let e = await f.next() {
                guard let self else { return }
                if let info = e { self.apply(info) } else { self.forwards = api.forwardList() }
            }
        }
    }

    func apply(_ f: ForwardInfo) {
        if f.state == .stopped { forwards.removeAll { $0.id == f.id }; return }
        if let i = forwards.firstIndex(where: { $0.id == f.id }) { forwards[i] = f } else { forwards.append(f) }
    }

    /// Whether a link of a message from `machineId` would go through a forward.
    public func plan(_ url: String, machineId: String) -> LinkPlan? {
        guard let api, let model else { return nil }
        let p = api.linkPlan(url: url, machineIsLocal: model.isThisMac(machineId))
        return p.forward ? p : nil
    }

    /// The forward of this machine and port, when one exists.
    public func forward(machineId: String, remotePort: UInt16) -> ForwardInfo? {
        forwards.first { $0.machineId == machineId && $0.remotePort == remotePort && $0.state != .stopped }
    }

    /// Opens a link of a message from `machineId`: as is, or through a forward
    /// (made or reused). Returns the URL to open, or nil (said in a toast).
    public func open(_ url: String, machineId: String) async -> String? {
        guard let api, let model else { return url }
        follow()
        let local = model.isThisMac(machineId)
        do {
            switch try await api.openLink(machineId: machineId, url: url, machineIsLocal: local) {
            case .asIs(let u): return u
            case .forwarded(let u, let f):
                apply(f)
                announce(f)
                return u
            }
        } catch {
            let e = error as? FilesError ?? FilesError(code: "failed", message: "\(error)")
            let port = api.linkPlan(url: url, machineIsLocal: local).remotePort
            model.commands.toasts.show(.error, Self.reasonText(e.code, machine: model.machineLabel(machineId), port: port), key: "forward:\(url)")
            return nil
        }
    }

    /// The forwarded address of a link (made if needed), for Copy Forwarded Address.
    public func forwardedAddress(_ url: String, machineId: String) async -> String? {
        await open(url, machineId: machineId)
    }

    /// "Forwarding box:3000 → localhost:3000" (with the port that changed made plain).
    func announce(_ f: ForwardInfo) {
        guard let model else { return }
        let m = model.machineLabel(f.machineId)
        let text = f.localPort == f.remotePort
            ? L10n.t("forward.toast", m, Int(f.remotePort), Int(f.localPort))
            : L10n.t("forward.toastMoved", m, Int(f.remotePort), Int(f.localPort), Int(f.remotePort))
        model.commands.toasts.show(.info, text, key: "forward:\(f.id)")
    }

    public func stop(_ id: String) {
        _ = api?.forwardStop(id: id)
        forwards.removeAll { $0.id == id }
    }

    public func stopAll() { for f in forwards { stop(f.id) } }

    /// Retry of a failed forward: open it again.
    public func retry(_ f: ForwardInfo) async {
        guard let api else { return }
        do { apply(try await api.forwardOpen(machineId: f.machineId, remotePort: f.remotePort)) } catch {
            let e = error as? FilesError ?? FilesError(code: "failed")
            model?.commands.toasts.show(.error, Self.reasonText(e.code, machine: model?.machineLabel(f.machineId), port: f.remotePort))
        }
    }

    /// Whether the forward's machine is reached through the relay now (every byte counts there).
    public func viaRelay(_ f: ForwardInfo) -> Bool {
        guard let r = model?.connection.machine(f.machineId)?.route else { return false }
        return r == .relayDirect || r == .relayViaHub
    }

    /// A refusal in words.
    public nonisolated static func reasonText(_ code: String, machine: String?, port: UInt16?) -> String {
        let where_ = [machine, port.map { String($0) }].compactMap { $0 }.joined(separator: ":")
        switch code {
        case "connection_refused": return L10n.t("forward.refused", where_.isEmpty ? "that port" : where_)
        case "forbidden": return L10n.t("forward.forbidden")
        case "no_route", "runtime_offline", "offline": return L10n.t("forward.offline", machine ?? "The machine")
        case "resource_limit": return L10n.t("forward.limit")
        case "protocol_unavailable": return L10n.t("forward.unavailable", machine ?? "This machine")
        case "local_port_unavailable": return L10n.t("forward.localPort")
        case "connect_failed": return L10n.t("forward.connectFailed", where_.isEmpty ? "the port" : where_)
        case "machine_removed": return L10n.t("forward.removed")
        default: return L10n.t("forward.failed", code)
        }
    }
}

public extension ForwardInfo {
    /// "12.3 MB" of both directions.
    var bytesText: String { ByteCountFormatter.string(fromByteCount: Int64(bytesIn + bytesOut), countStyle: .file) }
}
