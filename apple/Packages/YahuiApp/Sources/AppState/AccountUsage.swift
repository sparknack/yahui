import Foundation
import Observation

// Account usage (protocol/account-usage.md): the agents' subscription quota,
// read by tokscale on one machine the user chooses per agent. The client
// library watches every machine that speaks it and projects, per agent, its
// assignment from the newest settings and the assigned machine's reading only
// (offline with its last reading when no route reaches it, waiting after a
// machine switch). Settings › Agents edits the assignments; the sidebar
// footer's meters of an assigned agent come from here (`AccountUsageRules.meters`).
// On touch, the context popover and the iPad's Info tab draw `AccountUsageRules.pane`,
// without the agent kinds this device hides (`AppPreferences.hiddenUsageAgents`).
// A reading's windows are drawn per quota group (agy's groups), without the groups
// this device hides (`AppPreferences.hiddenUsageGroups`, on every device).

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
    /// (offline), each with its name (`AppModel.machineName`).
    public static func machineOptions(_ info: AccountUsageInfo, agent: String,
                                      machineName: (String) -> String) -> [(id: String, label: String)] {
        var ids = info.machines.filter(\.reachable).map(\.machineId)
        if let a = info.agents.first(where: { $0.kind == agent })?.assignment, !ids.contains(a.machineId) {
            ids.append(a.machineId)
        }
        return ids.map { ($0, machineName($0)) }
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
    /// of the reading and quota group of its windows (`UsageMeters.groups`),
    /// without the groups this device hides (`hidden`, keys `groupKey`); a
    /// reading without accounts (waiting, signed out, failed) is one meter
    /// without bars that says why in its card. An `ok` reading whose every
    /// group is hidden has no meter; another still says its state in one.
    public static func meters(_ info: AccountUsageInfo, hidden: Set<String> = []) -> [ProviderUsageInfo] {
        info.agents.flatMap { a -> [ProviderUsageInfo] in
            guard let asg = a.assignment, let r = a.reading else { return [] }
            let accounts = r.accounts.isEmpty ? [UsageAccountInfo(windows: [])] : r.accounts
            let meters = accounts.enumerated().flatMap { i, acc in
                UsageMeters.groups(
                    ProviderUsageInfo(machineId: asg.machineId, agentKind: a.kind, windows: acc.windows, observedAt: r.readAt,
                                      detail: AccountMeterDetail(index: i, agentName: a.name, plan: acc.plan, label: acc.label,
                                                                 status: r.status, message: r.message, readAt: r.readAt,
                                                                 attemptedAt: r.attemptedAt)),
                    hidden: hidden)
            }
            guard meters.isEmpty, r.status != "ok" else { return meters }
            return [ProviderUsageInfo(machineId: asg.machineId, agentKind: a.kind, windows: [], observedAt: r.readAt,
                                      detail: AccountMeterDetail(index: 0, agentName: a.name, plan: accounts[0].plan,
                                                                 label: accounts[0].label, status: r.status, message: r.message,
                                                                 readAt: r.readAt, attemptedAt: r.attemptedAt))]
        }
    }

    /// The key of a quota group in the device's switches (`AppPreferences.hiddenUsageGroups`): the agent kind as
    /// compared, then the group.
    public static func groupKey(_ kind: String, _ group: String) -> String { "\(kindKey(kind))\u{1F}\(group)" }

    /// The quota groups of an agent's reading that Settings offers a switch for: every group its windows meter, in
    /// the order they first appear, named as the source names them (else by the key), when there are two or more;
    /// else none.
    public static func groups(_ agent: AgentAccountUsageInfo) -> [(id: String, name: String)] {
        var out: [(id: String, name: String)] = []
        for w in (agent.reading?.accounts ?? []).flatMap(\.windows) {
            guard let g = w.group else { continue }
            if let i = out.firstIndex(where: { $0.id == g }) {
                if out[i].name == g, let n = w.groupName { out[i].name = n }
            } else {
                out.append((g, w.groupName ?? g))
            }
        }
        return out.count >= 2 ? out : []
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

// MARK: - On touch: the context popover and the iPad's Info tab

/// What the context popover (iPhone and iPad) and the iPad inspector's Info
/// tab draw of account usage for one pane (`AccountUsageRules.pane`): the
/// block of the pane's account, and the list of every agent. Ready to draw.
public struct PaneAccountUsage: Equatable, Sendable {
    /// What a block or an agent of the list is headed by.
    public struct Heading: Equatable, Sendable {
        /// The agent kind (its mark).
        public var kind: String
        /// The agent's name, or "This Session".
        public var title: String
        /// The account as the login names it (an e-mail address).
        public var account: String? = nil
        public var plan: String? = nil
        /// The machine that reads it; in the block only when it is not the pane's machine.
        public var machine: String? = nil
    }

    /// Windows ready to draw, by quota group.
    public struct Windows: Equatable, Sendable {
        /// One quota group's windows.
        public struct Section: Equatable, Sendable, Identifiable {
            /// The group's key (`RateLimitWindowInfo.group`); nil: the account's one group.
            public var group: String?
            /// The group's name as the source gives it, drawn above its rows; nil: none.
            public var name: String?
            /// Shortest first (`UsageMeters.rows`).
            public var rows: [UsageRow]

            public var id: String { group ?? "" }
        }

        /// The groups in the order they first appear, without the groups this device hides.
        public var sections: [Section]
        /// "Updated 12:04": a session reading older than `AccountUsageRules.sessionFreshness`.
        public var updated: String? = nil

        /// Every section's rows, in order.
        public var rows: [UsageRow] { sections.flatMap(\.rows) }
    }

    /// The pane's account (protocol/account-usage.md › What the client shows).
    public enum Block: Equatable, Sendable {
        /// The session carries its own rate limits: headed "This Session".
        case session(Heading, Windows)
        /// The agent kind's reading has exactly one account: headed by the agent and that account,
        /// never as this session's.
        case account(Heading, Windows)
        /// The reading has several accounts: which one the session uses is not confirmed. No windows.
        case unconfirmed(Heading, accounts: Int, text: String)
        /// The reading is not `ok`: its state in words.
        case status(Heading, text: String)

        public var heading: Heading {
            switch self {
            case .session(let h, _), .account(let h, _), .unconfirmed(let h, _, _), .status(let h, _): h
            }
        }
    }

    /// One account of an agent in the list.
    public struct Account: Equatable, Sendable, Identifiable {
        /// Its place in the reading.
        public var id: Int
        public var label: String?
        public var plan: String?
        public var windows: Windows
    }

    /// One agent of the list: its name and the machine that reads it, then its accounts.
    public struct Agent: Equatable, Sendable, Identifiable {
        public var heading: Heading
        /// One per account of an `ok` reading.
        public var accounts: [Account]
        /// The reading's state in words when it is not `ok` (then no accounts).
        public var status: String?

        public var id: String { heading.kind }
    }

    /// The popover's entry under the block, which opens a list of agents in place.
    public enum ListEntry: Equatable, Sendable {
        /// Every agent of the list.
        case allAgents
        /// Every agent but the pane's kind, whose reading the block already shows whole.
        case otherAgents

        /// The entry's name.
        public var title: String {
            switch self {
            case .allAgents: L10n.t("accountUsage.allAgents")
            case .otherAgents: L10n.t("accountUsage.otherAgents")
            }
        }
    }

    /// nil: nothing (the pane has no agent, its kind is hidden, or the kind is read nowhere and the
    /// session carries no reading).
    public var block: Block?
    /// Every agent kind that is read somewhere and not hidden: the pane's first, then the settings' order.
    /// No account in it is the session's. The iPad's Info tab draws them all.
    public var agents: [Agent]
    /// The popover's entry, and the agents it opens (`agents`, without the pane's kind when the entry is
    /// `otherAgents`). Empty: no entry.
    public var entry: ListEntry = .allAgents
    public var entryAgents: [Agent] = []
    /// Every window drawn (`nextTick`).
    var drawn: [RateLimitWindowInfo] = []

    /// The context ring is offered for it.
    public var hasContent: Bool { block != nil || !agents.isEmpty }

    /// The session's own reading: the Info tab draws it first, as this session's.
    public var session: Windows? {
        if case .session(_, let w) = block { return w }
        return nil
    }

    /// The next moment a row's words change after `now` (`UsageMeters.nextTick`); nil: none ahead.
    public func nextTick(after now: Date) -> Date? {
        UsageMeters.nextTick(after: now, [ProviderUsageInfo(machineId: "", agentKind: "", windows: drawn)])
    }
}

extension AccountUsageRules {
    /// A session's own reading older than this shows when it was observed: the interval an
    /// account reading is taken at by default.
    public static let sessionFreshness: TimeInterval = 600

    /// An agent kind as compared (the catalog and the sources may differ in case).
    static func kindKey(_ kind: String) -> String { kind.trimmingCharacters(in: .whitespaces).lowercased() }

    /// The pane's account usage on touch. `kind` and `machineId`: the pane's agent kind and machine
    /// (nil: no agent, not known). `session`: the session's own `rate_limits` (empty: none).
    /// `hidden`: the kinds this device does not show; `hiddenGroups`: the quota groups it does not show (keys
    /// `groupKey`). `machineName`: a machine's name (`AppModel.machineName`).
    /// Windows are drawn as one section per quota group, without the hidden groups; an account whose every window
    /// is in a hidden group is left out, and an `ok` reading with no account left is not drawn at all.
    /// The block of the pane's account:
    /// - the session's own reading, when it carries one;
    /// - else, the kind being read on a machine: the one account of the reading, or "not confirmed"
    ///   when it has several, or the reading's state when it is not `ok`;
    /// - else nothing.
    /// The list: every kind read somewhere, per agent its accounts or its state.
    /// The popover's entry: Other Agents, without the pane's kind, when the block is that kind's one account or
    /// its state (the list would repeat it); else All Agents, the whole list.
    public static func pane(kind: String?, machineId: String?, session: [RateLimitWindowInfo], info: AccountUsageInfo,
                            hidden: Set<String>, hiddenGroups: Set<String> = [], machineName: (String) -> String, now: Date,
                            clock: (Date) -> String) -> PaneAccountUsage {
        typealias P = PaneAccountUsage
        let hiddenKeys = Set(hidden.map(kindKey))
        let paneKey: String? = kind.map(kindKey).flatMap { $0.isEmpty || hiddenKeys.contains($0) ? nil : $0 }
        let read = info.agents.filter { $0.assignment != nil && !hiddenKeys.contains(kindKey($0.kind)) }
        var out = P(block: nil, agents: [])

        /// Windows as sections without the hidden groups, and the windows drawn; nil: there were windows and every
        /// one of them is in a hidden group.
        func shown(_ ws: [RateLimitWindowInfo], kind: String) -> (windows: P.Windows, drawn: [RateLimitWindowInfo])? {
            let gs = UsageMeters.grouped(ws, kind: kind, hidden: hiddenGroups)
            guard ws.isEmpty || !gs.isEmpty else { return nil }
            let sections = gs.map { P.Windows.Section(group: $0.group, name: $0.name, rows: rows($0.windows, now: now, clock: clock)) }
            return (P.Windows(sections: sections), gs.flatMap(\.windows))
        }
        /// The reading's accounts with something left to draw, by their place in the reading.
        func accounts(_ r: AgentUsageReadingInfo, kind: String) -> [(index: Int, account: UsageAccountInfo,
                                                                      windows: P.Windows, drawn: [RateLimitWindowInfo])] {
            r.accounts.enumerated().compactMap { i, acc in shown(acc.windows, kind: kind).map { (i, acc, $0.windows, $0.drawn) } }
        }

        if let k = paneKey {
            if !session.isEmpty, let s = shown(session, kind: k) {
                let at = s.drawn.compactMap(\.observedAt).max()
                let updated = at.flatMap { now.timeIntervalSince($0) > sessionFreshness ? L10n.t("usage.updated", clock($0)) : nil }
                var w = s.windows
                w.updated = updated
                out.drawn += s.drawn
                out.block = .session(P.Heading(kind: k, title: L10n.t("accountUsage.thisSession")), w)
            } else if let a = read.first(where: { kindKey($0.kind) == k }), let asg = a.assignment {
                let m = machineName(asg.machineId)
                let r = a.reading ?? AgentUsageReadingInfo(status: "waiting")
                var h = P.Heading(kind: a.kind, title: a.name, machine: asg.machineId == machineId ? nil : m)
                let left = accounts(r, kind: a.kind)
                if let s = statusText(r, machine: m) {
                    out.block = .status(h, text: s)
                } else if left.count == 1, let one = left.first {
                    h.account = one.account.label
                    h.plan = one.account.plan
                    out.drawn += one.drawn
                    out.block = .account(h, one.windows)
                } else if left.count > 1 {
                    out.block = .unconfirmed(h, accounts: left.count, text: L10n.t("accountUsage.unconfirmed", left.count))
                }
            }
        }

        for a in read.filter({ kindKey($0.kind) == paneKey }) + read.filter({ kindKey($0.kind) != paneKey }) {
            guard let asg = a.assignment else { continue }
            let m = machineName(asg.machineId)
            let r = a.reading ?? AgentUsageReadingInfo(status: "waiting")
            let status = statusText(r, machine: m)
            var list: [P.Account] = []
            if status == nil {
                let left = accounts(r, kind: a.kind)
                // Every group of an `ok` reading hidden: the agent is not drawn.
                if left.isEmpty && !r.accounts.isEmpty { continue }
                for x in left {
                    out.drawn += x.drawn
                    list.append(P.Account(id: x.index, label: x.account.label, plan: x.account.plan, windows: x.windows))
                }
            }
            out.agents.append(P.Agent(heading: P.Heading(kind: a.kind, title: a.name, machine: m), accounts: list, status: status))
        }

        // A block of the kind's one account or of its state shows its reading whole: the entry leaves the kind
        // out. The session's own reading and a reading not confirmed leave the kind's accounts to the list.
        switch out.block {
        case .account?, .status?:
            out.entry = .otherAgents
            out.entryAgents = out.agents.filter { kindKey($0.heading.kind) != paneKey }
        case .session?, .unconfirmed?, nil:
            out.entry = .allAgents
            out.entryAgents = out.agents
        }
        return out
    }

    /// Windows as rows (`UsageMeters.rows`).
    private static func rows(_ windows: [RateLimitWindowInfo], now: Date, clock: (Date) -> String) -> [UsageRow] {
        UsageMeters.rows(ProviderUsageInfo(machineId: "", agentKind: "", windows: windows), now: now, clock: clock)
    }
}

extension AppPreferences {
    /// The agent kind's account usage is shown on this device.
    public func showsUsage(_ kind: String) -> Bool { !hiddenUsageAgents.contains(AccountUsageRules.kindKey(kind)) }

    /// An agent's switch in Settings › Account Usage (iPhone and iPad).
    public func setUsageShown(_ kind: String, _ shown: Bool) {
        let k = AccountUsageRules.kindKey(kind)
        if shown { hiddenUsageAgents.remove(k) } else { hiddenUsageAgents.insert(k) }
    }

    /// The agent kind's quota group is shown on this device (`AccountUsageRules.groups`).
    public func showsUsageGroup(_ kind: String, _ group: String) -> Bool {
        !hiddenUsageGroups.contains(AccountUsageRules.groupKey(kind, group))
    }

    /// A quota group's switch in Settings › Account Usage (Mac, iPhone and iPad).
    public func setUsageGroupShown(_ kind: String, _ group: String, _ shown: Bool) {
        let k = AccountUsageRules.groupKey(kind, group)
        if shown { hiddenUsageGroups.remove(k) } else { hiddenUsageGroups.insert(k) }
    }
}
