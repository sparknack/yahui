import Foundation
import Observation

// Account usage (protocol/account-usage.md): the agents' subscription quota,
// read by tokscale on one machine the user chooses per agent. The client
// library watches every machine that speaks it and projects, per agent, its
// assignment from the newest settings and the assigned machine's reading only
// (offline with its last reading when no route reaches it, waiting after a
// machine switch). Settings › Agents edits the assignments; the sidebar
// footer's meters of an assigned agent come from here (`AccountUsageRules.meters`).

/// Which machine reads an agent, and how often.
public struct UsageAssignmentInfo: Equatable, Hashable, Sendable {
    public var agent: String
    public var machineId: String
    public var intervalS: Int

    public init(agent: String, machineId: String, intervalS: Int) {
        self.agent = agent; self.machineId = machineId; self.intervalS = intervalS
    }
}

/// One account of an agent as tokscale read it.
public struct UsageAccountInfo: Equatable, Hashable, Sendable {
    /// The account as the login names it (an e-mail address).
    public var label: String?
    /// The subscription ("Max 5x").
    public var plan: String?
    public var windows: [RateLimitWindowInfo]

    public init(label: String? = nil, plan: String? = nil, windows: [RateLimitWindowInfo]) {
        self.label = label; self.plan = plan; self.windows = windows
    }
}

/// The assigned machine's reading of an agent.
public struct AgentUsageReadingInfo: Equatable, Hashable, Sendable {
    /// `waiting`, `installing`, `ok`, `signed_out`, `provider_error`,
    /// `tool_failed`, `offline` (open: an unknown word reads as an error).
    public var status: String
    public var attemptedAt: Date?
    public var readAt: Date?
    /// `provider_error`: tokscale's words.
    public var message: String?
    public var accounts: [UsageAccountInfo]

    public init(status: String, attemptedAt: Date? = nil, readAt: Date? = nil, message: String? = nil,
                accounts: [UsageAccountInfo] = []) {
        self.status = status; self.attemptedAt = attemptedAt; self.readAt = readAt; self.message = message
        self.accounts = accounts
    }
}

/// One agent kind a source can read.
public struct AgentAccountUsageInfo: Equatable, Sendable, Identifiable {
    public var kind: String
    /// As the sources name it.
    public var name: String
    /// nil: Off.
    public var assignment: UsageAssignmentInfo?
    public var reading: AgentUsageReadingInfo?

    public init(kind: String, name: String, assignment: UsageAssignmentInfo? = nil, reading: AgentUsageReadingInfo? = nil) {
        self.kind = kind; self.name = name; self.assignment = assignment; self.reading = reading
    }

    public var id: String { kind }
}

/// A machine's tokscale.
public struct UsageToolInfo: Equatable, Sendable {
    /// `absent`, `installing`, `ready`, `failed`.
    public var state: String
    public var version: String?
    public var latest: String?
    public var checkedAt: Date?
    public var errorCode: String?
    public var errorMessage: String?

    public init(state: String, version: String? = nil, latest: String? = nil, checkedAt: Date? = nil,
                errorCode: String? = nil, errorMessage: String? = nil) {
        self.state = state; self.version = version; self.latest = latest; self.checkedAt = checkedAt
        self.errorCode = errorCode; self.errorMessage = errorMessage
    }
}

/// One machine that speaks account usage, as last heard.
public struct MachineUsageInfo: Equatable, Sendable, Identifiable {
    public var machineId: String
    /// A route reaches it now.
    public var reachable: Bool
    public var tool: UsageToolInfo

    public init(machineId: String, reachable: Bool, tool: UsageToolInfo) {
        self.machineId = machineId; self.reachable = reachable; self.tool = tool
    }

    public var id: String { machineId }
}

/// Account usage as the library shows it (`ClientAPI.accountUsage()`).
public struct AccountUsageInfo: Equatable, Sendable {
    /// The tokscale version every source runs.
    public var toolVersion: String
    public var agents: [AgentAccountUsageInfo]
    public var machines: [MachineUsageInfo]
    /// The newest version any machine's registry check gave.
    public var latestToolVersion: String?
    /// This device may change the settings (a control device).
    public var writable: Bool

    public init(toolVersion: String = "", agents: [AgentAccountUsageInfo] = [], machines: [MachineUsageInfo] = [],
                latestToolVersion: String? = nil, writable: Bool = false) {
        self.toolVersion = toolVersion; self.agents = agents; self.machines = machines
        self.latestToolVersion = latestToolVersion; self.writable = writable
    }

    public static let empty = AccountUsageInfo()
}

/// A refused account usage write (`invalid_settings`, `forbidden`, `no_route`, …).
public struct AccountUsageError: Error, Equatable, Sendable {
    public var code: String
    public var message: String

    public init(code: String, message: String = "") { self.code = code; self.message = message }
}

/// Settings › Agents › Account Usage: the library's projection, and the writes.
@MainActor @Observable public final class AccountUsageStore {
    public internal(set) var info = AccountUsageInfo.empty
    /// The last write's or check's failure, until the next one.
    public internal(set) var failure: String?
    /// A Check Now is running.
    public internal(set) var checking = false
    @ObservationIgnored weak var client: (any ClientAPI)?

    public init() {}

    func refresh(from client: any ClientAPI) {
        self.client = client
        let i = client.accountUsage()
        if i != info { info = i }
    }

    func clear() {
        client = nil
        if info != .empty { info = .empty }
        failure = nil
    }

    /// The agent's machine (nil: Off), keeping its interval.
    public func assign(_ agent: String, machineId: String?) {
        write { try $0.accountUsageAssign(agent: agent, machineId: machineId, intervalS: nil) }
    }

    public func setInterval(_ agent: String, seconds: Int) {
        guard let m = info.agents.first(where: { $0.kind == agent })?.assignment?.machineId else { return }
        write { try $0.accountUsageAssign(agent: agent, machineId: m, intervalS: seconds) }
    }

    /// Update: every source installs the latest version.
    public func update() {
        guard let v = AccountUsageRules.updateOffered(info) else { return }
        write { try $0.accountUsageSetToolVersion(v) }
    }

    /// Check Now: every assigned machine reads now.
    public func checkNow() async {
        guard let client, !checking else { return }
        checking = true
        defer { checking = false }
        do {
            _ = try await client.accountUsageCheck()
            failure = nil
        } catch {
            failure = AccountUsageRules.failureText(error)
        }
    }

    private func write(_ body: (any ClientAPI) throws -> Void) {
        guard let client else { return }
        do {
            try body(client)
            failure = nil
        } catch {
            failure = AccountUsageRules.failureText(error)
        }
    }
}

/// The rules of the settings and the meters, pure.
public enum AccountUsageRules {
    /// The intervals offered (seconds); the protocol takes 60 to 86 400.
    public static let intervals = [60, 300, 600, 900, 1800, 3600, 3 * 3600, 6 * 3600, 12 * 3600, 86_400]

    /// The offered intervals, with `current` among them when it is not one.
    public static func intervalOptions(current: Int?) -> [Int] {
        guard let c = current, !intervals.contains(c) else { return intervals }
        return (intervals + [c]).sorted()
    }

    /// "1 min", "10 min", "1 hr", "3 hr", "1 day".
    public static func intervalText(_ s: Int) -> String {
        if s >= 86_400, s % 86_400 == 0 { return L10n.t("accountUsage.interval.days", s / 86_400) }
        if s >= 3600, s % 3600 == 0 { return L10n.t("accountUsage.interval.hours", s / 3600) }
        return L10n.t("accountUsage.interval.minutes", max(s / 60, 1))
    }

    /// The machines an agent can be assigned to: those reachable now that
    /// speak account usage, then the assigned one when it is not among them
    /// (offline). Labels from `labels` (else the id).
    public static func machineOptions(_ info: AccountUsageInfo, agent: String,
                                      labels: [String: String]) -> [(id: String, label: String)] {
        var ids = info.machines.filter(\.reachable).map(\.machineId)
        if let a = info.agents.first(where: { $0.kind == agent })?.assignment, !ids.contains(a.machineId) {
            ids.append(a.machineId)
        }
        return ids.map { ($0, labels[$0] ?? $0) }
    }

    /// The version Update installs: the latest any machine saw, when it is
    /// newer than the one in force and this device may write.
    public static func updateOffered(_ info: AccountUsageInfo) -> String? {
        guard info.writable, let latest = info.latestToolVersion, compare(latest, info.toolVersion) > 0 else { return nil }
        return latest
    }

    /// A machine's tokscale in words: its version when ready, else its state
    /// or its error.
    public static func toolText(_ t: UsageToolInfo) -> String {
        switch t.state {
        case "ready": return t.version ?? L10n.t("accountUsage.tool.ready")
        case "installing": return L10n.t("accountUsage.tool.installing")
        case "absent": return L10n.t("accountUsage.tool.absent")
        default:
            let why = t.errorCode == "proxy_failed" ? L10n.t("accountUsage.tool.proxy") : t.errorMessage
            return why.map { L10n.t("accountUsage.tool.failedWhy", $0) } ?? L10n.t("accountUsage.tool.failed")
        }
    }

    /// The tool failed (drawn as an error).
    public static func toolFailed(_ t: UsageToolInfo) -> Bool {
        !["ready", "installing", "absent"].contains(t.state)
    }

    /// A reading's state in words; nil while it is `ok`.
    public static func statusText(_ r: AgentUsageReadingInfo, machine: String) -> String? {
        switch r.status {
        case "ok": return nil
        case "waiting": return L10n.t("accountUsage.status.waiting")
        case "installing": return L10n.t("accountUsage.status.installing")
        case "signed_out": return L10n.t("accountUsage.status.signedOut", machine)
        case "provider_error": return r.message.map { L10n.t("accountUsage.status.errorWhy", $0) } ?? L10n.t("accountUsage.status.error")
        case "tool_failed": return L10n.t("accountUsage.status.toolFailed")
        case "offline": return L10n.t("accountUsage.status.offline", machine)
        default: return L10n.t("accountUsage.status.error")
        }
    }

    /// The sidebar footer's meters of the assigned agents: one per account
    /// of the reading; a reading without accounts (waiting, signed out,
    /// failed) is one meter without bars that says why in its card.
    public static func meters(_ info: AccountUsageInfo) -> [ProviderUsageInfo] {
        info.agents.flatMap { a -> [ProviderUsageInfo] in
            guard let asg = a.assignment, let r = a.reading else { return [] }
            let accounts = r.accounts.isEmpty ? [UsageAccountInfo(windows: [])] : r.accounts
            return accounts.enumerated().map { i, acc in
                ProviderUsageInfo(machineId: asg.machineId, agentKind: a.kind, windows: acc.windows, observedAt: r.readAt,
                                  detail: AccountMeterDetail(index: i, agentName: a.name, plan: acc.plan, label: acc.label,
                                                             status: r.status, message: r.message, readAt: r.readAt,
                                                             attemptedAt: r.attemptedAt))
            }
        }
    }

    /// Compares `1.2.3[-pre][+build]` versions: numbers as numbers, a release above its pre-releases.
    public static func compare(_ a: String, _ b: String) -> Int {
        func parts(_ version: String) -> ([Int], Bool)? {
            let v = version.split(separator: "+", maxSplits: 1).first.map(String.init) ?? version
            let pre = v.contains("-")
            let core = v.split(separator: "-", maxSplits: 1).first.map(String.init) ?? v
            let n = core.split(separator: ".").map { Int($0) }
            guard n.count == 3, n.allSatisfy({ $0 != nil }) else { return nil }
            return (n.map { $0! }, pre)
        }
        switch (parts(a), parts(b)) {
        case let ((x, xp)?, (y, yp)?):
            if x != y { return x.lexicographicallyPrecedes(y) ? -1 : 1 }
            return xp == yp ? 0 : (xp ? -1 : 1)
        case (.some, nil): return 1
        case (nil, .some): return -1
        default: return a == b ? 0 : (a < b ? -1 : 1)
        }
    }

    static func failureText(_ e: Error) -> String {
        guard let e = e as? AccountUsageError else { return "\(e)" }
        switch e.code {
        case "forbidden": return L10n.t("accountUsage.failure.forbidden")
        case "no_route": return L10n.t("accountUsage.failure.noRoute")
        default: return e.message.isEmpty ? e.code : e.message
        }
    }
}
