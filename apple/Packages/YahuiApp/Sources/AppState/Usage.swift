import Foundation
import Observation

// Account usage: the rate
// limits of each provider, drawn once in the sidebar footer, never per pane.
// The readings come from the client library's usage book:
// the newest of any watched conversation, per agent kind on
// one machine, re-read on `ClientSignal.usage`. Readings that name the same
// account (`info.account`) are one meter (`UsageMeters.accounts`).
// An agent kind with an account usage assignment (AccountUsage.swift) has
// no session readings here: its meters come from the assigned machine's
// tokscale reading, one per account (`AccountUsageRules.meters`), with the
// plan, the account, the machine and the reading's state in the card.
// Every reading is one meter per quota group of its windows (agy's groups;
// `UsageMeters.groups`), without the groups this device hides
// (`AppPreferences.hiddenUsageGroups`). Each bar carries where its period
// mark sits (`UsageMeters.elapsed`).

/// What a meter of an assigned agent's tokscale reading carries besides its windows.
public struct AccountMeterDetail: Equatable, Hashable, Sendable {
    /// The account's place in the reading (a reading may have several).
    public var index: Int
    /// The agent as the sources name it.
    public var agentName: String
    public var plan: String?
    /// The account (an e-mail address).
    public var label: String?
    /// The reading's state (`ok`, `offline`, `waiting`, …).
    public var status: String
    public var message: String?
    public var readAt: Date?
    public var attemptedAt: Date?

    public init(index: Int, agentName: String, plan: String? = nil, label: String? = nil, status: String,
                message: String? = nil, readAt: Date? = nil, attemptedAt: Date? = nil) {
        self.index = index; self.agentName = agentName; self.plan = plan; self.label = label; self.status = status
        self.message = message; self.readAt = readAt; self.attemptedAt = attemptedAt
    }
}

/// One rate-limit window of a provider (`RateLimitWindow`, 03.03 §7.2).
public struct RateLimitWindowInfo: Equatable, Hashable, Sendable {
    /// The source's name: "300m", "10080m", "five_hour", "seven_day", …
    public var window: String
    public var usedPercent: Double?
    public var resetsAt: Date?
    public var observedAt: Date?
    /// The quota group the window meters (`group`): a key, never shown. nil: the account's one group.
    public var group: String?
    /// The group's name as the source gives it (`group_name`).
    public var groupName: String?
    /// The window's period (`period_s`): it ends at `resetsAt` and began `period` before it. nil: not known.
    public var period: TimeInterval?

    public init(window: String, usedPercent: Double?, resetsAt: Date? = nil, observedAt: Date? = nil,
                group: String? = nil, groupName: String? = nil, period: TimeInterval? = nil) {
        self.window = window; self.usedPercent = usedPercent; self.resetsAt = resetsAt; self.observedAt = observedAt
        self.group = group; self.groupName = groupName; self.period = period
    }
}

/// A provider's newest reading: a provider is an agent kind on one machine,
/// or, once readings are grouped (`UsageMeters.accounts`), one account of an
/// agent kind.
public struct ProviderUsageInfo: Equatable, Hashable, Sendable, Identifiable {
    /// The machine the reading came from.
    public var machineId: String
    public var agentKind: String
    /// The reading's account key (`info.account`); nil: the agent named
    /// none, and the reading is its machine's own.
    public var account: String?
    /// In the source's order.
    public var windows: [RateLimitWindowInfo]
    /// When the reading was taken: the latest `observedAt` of its windows.
    public var observedAt: Date?
    /// The machines the reading stands for: every machine that read the
    /// account once grouped, else its own.
    public var machineIds: [String]
    /// An assigned agent's tokscale reading (nil: a session reading).
    public var detail: AccountMeterDetail?
    /// The quota group its windows meter (`RateLimitWindowInfo.group`), once split per group
    /// (`UsageMeters.groups`); nil: the account's one group.
    public var group: String?
    /// The group's name, in the meter's title (`UsageMeters.title`).
    public var groupName: String?

    public init(machineId: String, agentKind: String, account: String? = nil, windows: [RateLimitWindowInfo],
                observedAt: Date? = nil, machineIds: [String]? = nil, detail: AccountMeterDetail? = nil,
                group: String? = nil, groupName: String? = nil) {
        self.machineId = machineId; self.agentKind = agentKind; self.account = account; self.windows = windows
        self.observedAt = observedAt; self.machineIds = machineIds ?? [machineId]; self.detail = detail
        self.group = group; self.groupName = groupName
    }

    public var id: String {
        let g = group.map { "\u{1F}g\u{1F}\($0)" } ?? ""
        if let d = detail { return "au\u{1F}\(agentKind.lowercased())\u{1F}\(d.index)\(g)" }
        return (account.map { "\(agentKind.lowercased())\u{1F}\($0)" } ?? "\(machineId)\u{1F}\(agentKind)") + g
    }
}

/// Every provider's reading, and the ones the sidebar footer shows.
@MainActor @Observable public final class UsageStore {
    /// By machine, then agent kind (the library's order).
    public internal(set) var providers: [ProviderUsageInfo] = []
    /// The sidebar footer's meters (`UsageMeters.chosen`): set only when it
    /// changes, so an agent's status change in a catalog redraws nothing here.
    public internal(set) var shown: [ProviderUsageInfo] = []

    public init() {}

    /// The session readings, then the meters of the assigned agents' tokscale readings, one per quota group,
    /// without the groups this device hides (`hiddenGroups`: `AppPreferences.hiddenUsageGroups`).
    func refresh(from client: any ClientAPI, account: AccountUsageInfo = .empty, hiddenGroups: Set<String> = []) {
        let p = client.usage().flatMap { UsageMeters.groups($0, hidden: hiddenGroups) }
            + AccountUsageRules.meters(account, hidden: hiddenGroups)
        if p != providers { providers = p }
    }

    func choose(catalogs: [String: CatalogSnapshot]) {
        let s = UsageMeters.chosen(providers, catalogs: catalogs.keys.sorted().compactMap { catalogs[$0] })
        if s != shown { shown = s }
    }

    func clear() {
        if !providers.isEmpty { providers = [] }
        if !shown.isEmpty { shown = [] }
    }
}

/// How full a window is.
public enum UsageLevel: Int, Comparable, Sendable {
    case normal, attention, danger
    public static func < (a: Self, b: Self) -> Bool { a.rawValue < b.rawValue }
}

/// One bar of a meter.
public struct UsageBar: Equatable, Sendable {
    /// The source's window name (the bar's identity).
    public var window: String
    /// In words: "5-hour", "Weekly".
    public var name: String
    /// What the bar fills, 0...100; 0 once its reset passed.
    public var percent: Double
    public var level: UsageLevel
    public var resetsAt: Date?
    /// The window's reset time passed (no newer reading yet): it reads empty.
    public var reset: Bool
    /// Where the period mark sits, 0...1 of the bar (`UsageMeters.elapsed`); nil: no mark.
    public var elapsed: Double? = nil
}

/// One window in the meter's hover card: its name, a bar, the percent, and
/// when it resets.
public struct UsageRow: Equatable, Sendable {
    public var window: String
    /// "5-hour", "Weekly".
    public var name: String
    /// What the bar fills, 0...100; 0 once its reset passed.
    public var percent: Double
    public var level: UsageLevel
    /// "40%"; nil: the percent is unknown, or the reset passed.
    public var percentText: String?
    /// "resets in 3h 12m, 15:16", or "reset at 15:16" once it passed.
    public var detail: String?
    /// "resets in 3h 12m", without the clock time (the iPad Info tab's one-line rows); nil once the reset passed.
    public var resetsIn: String? = nil
    /// Where the period mark sits, 0...1 of the bar (`UsageMeters.elapsed`); nil: no mark.
    public var elapsed: Double? = nil
}

/// What one provider's meter draws at a moment.
public struct UsageMeterState: Equatable, Sendable {
    /// Shortest window first (5-hour above Weekly), at most `UsageMeters.maxBars`.
    public var bars: [UsageBar]
    /// The worst percent ("86%") while any window is at or above
    /// `attentionPercent`; nil otherwise (no text).
    public var label: String?
    /// The worst bar's level.
    public var level: UsageLevel
    /// The windows whose reset passed; one joining flashes the meter once.
    public var resetWindows: Set<String>
}

/// Where the footer's status slot puts usage (sidebar-footer).
public enum UsageSlot: Equatable, Sendable {
    /// All is well: the meters.
    case meters
    /// A machine reconnects: its pill, then one ring for the worst window.
    case ring
    /// Offline or not connected: usage can't be current.
    case hidden
}

/// The meter's rules, pure.
public enum UsageMeters {
    public static let attentionPercent = 80.0
    public static let dangerPercent = 100.0
    /// Meters in the footer (up to 3).
    public static let maxProviders = 3
    /// Bars in one meter: the footer row's height holds three.
    public static let maxBars = 3

    // MARK: Windows

    /// A window's length in minutes, when its name says it (03.03 §7.2:
    /// Codex "<minutes>m", Claude "five_hour" / "seven_day").
    static func minutes(_ window: String) -> Int? {
        switch window {
        case "five_hour": return 300
        case "seven_day": return 10080
        case let w where w.hasSuffix("m"): return Int(w.dropLast()).flatMap { $0 > 0 ? $0 : nil }
        default: return nil
        }
    }

    /// "5-hour", "Weekly", "Daily"; a name that says no length stays as given.
    public static func name(_ window: String) -> String {
        guard let m = minutes(window) else { return window }
        switch m {
        case 10080: return L10n.t("usage.window.weekly")
        case 1440: return L10n.t("usage.window.daily")
        case let m where m % 60 == 0: return L10n.t("usage.window.hours", m / 60)
        default: return L10n.t("usage.window.minutes", m)
        }
    }

    /// The windows shortest first; those without a known length after them, in the source's order.
    static func ordered(_ windows: [RateLimitWindowInfo]) -> [RateLimitWindowInfo] {
        windows.enumerated().sorted { a, b in
            switch (minutes(a.element.window), minutes(b.element.window)) {
            case let (x?, y?) where x != y: x < y
            case (.some, nil): true
            case (nil, .some): false
            default: a.offset < b.offset
            }
        }.map(\.element)
    }

    public static func level(_ percent: Double) -> UsageLevel {
        percent >= dangerPercent ? .danger : percent >= attentionPercent ? .attention : .normal
    }

    /// The meter at `now`: a window whose reset passed reads empty.
    public static func state(_ p: ProviderUsageInfo, now: Date) -> UsageMeterState {
        var bars: [UsageBar] = []
        var resets: Set<String> = []
        var worst: Double?
        for w in ordered(p.windows).prefix(maxBars) {
            let reset = w.resetsAt.map { $0 <= now } ?? false
            let used = reset ? 0 : max(w.usedPercent ?? 0, 0)
            if reset { resets.insert(w.window) } else { worst = max(worst ?? used, used) }
            bars.append(UsageBar(window: w.window, name: name(w.window), percent: min(used, 100), level: level(used),
                                 resetsAt: w.resetsAt, reset: reset, elapsed: elapsed(w, now: now)))
        }
        let lvl = worst.map(level) ?? .normal
        return UsageMeterState(bars: bars, label: lvl >= .attention ? worst.map(percentText) : nil, level: lvl,
                               resetWindows: resets)
    }

    /// How far into its period the window is at `now`, 0...1: where the bar's period mark sits. It needs the
    /// reset time and the period; once the reset passed (no newer reading yet), 0, the new period's start (the next
    /// reading gives the new reset time). A reset more than a period ahead clamps to 0. nil: no mark.
    public static func elapsed(_ w: RateLimitWindowInfo, now: Date) -> Double? {
        guard let r = w.resetsAt, let p = w.period, p > 0 else { return nil }
        guard now < r else { return 0 }
        return min(max(now.timeIntervalSince(r.addingTimeInterval(-p)) / p, 0), 1)
    }

    /// "86%": rounded down, so "100%" only at the limit.
    public static func percentText(_ p: Double) -> String { "\(Int(max(p, 0).rounded(.down)))%" }

    /// The ring of a reconnecting footer: the worst window of the shown providers.
    public static func ring(_ ps: [ProviderUsageInfo], now: Date) -> UsageBar? {
        ps.flatMap { p in state(p, now: now).bars.filter { !$0.reset } }.max { $0.percent < $1.percent }
    }

    public static func slot(_ connection: ConnectionSlot) -> UsageSlot {
        switch connection {
        case .healthy: .meters
        case .reconnecting: .ring
        case .offline, .notConnected: .hidden
        }
    }

    // MARK: Words

    /// "4d 6h", "3h 12m", "12m", "45s": rounded up (never "0m" while time
    /// is left), so the words change exactly at the ticks of `nextTick`.
    public static func countdown(_ interval: TimeInterval) -> String {
        guard interval >= 60 else { return L10n.t("usage.countdown.s", max(Int(interval.rounded(.up)), 0)) }
        let m = Int((interval / 60).rounded(.up))
        if m >= 1440 { return L10n.t("usage.countdown.dh", m / 1440, m % 1440 / 60) }
        if m >= 60 { return L10n.t("usage.countdown.hm", m / 60, m % 60) }
        return L10n.t("usage.countdown.m", m)
    }

    /// A time in the tooltip: the time alone today, the weekday and time
    /// within the week, else the date and time.
    public static func clockText(_ d: Date, now: Date, locale: Locale = .current, timeZone: TimeZone = .current) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = timeZone
        let f = DateFormatter()
        f.locale = locale
        f.timeZone = timeZone
        if cal.isDate(d, inSameDayAs: now) {
            f.timeStyle = .short
        } else if abs(d.timeIntervalSince(now)) < 6 * 86_400 {
            f.setLocalizedDateFormatFromTemplate("EEEjmm")
        } else {
            f.dateStyle = .medium
            f.timeStyle = .short
        }
        return f.string(from: d)
    }

    /// The meter's name: the agent, then its quota group's name whenever it has one ("Antigravity CLI · Gemini
    /// Models", also when the agent's other group is hidden), and its account or machines when another shown meter
    /// is the same agent and group (another account, or a machine whose agent names no account).
    public static func title(_ p: ProviderUsageInfo, among shown: [ProviderUsageInfo], machineName: (String) -> String) -> String {
        let agent = (p.detail?.agentName ?? L10n.agentName(p.agentKind)) + (p.groupName.map { " · \($0)" } ?? "")
        let twin = shown.contains { $0.id != p.id && same($0.agentKind, p.agentKind) && $0.groupName == p.groupName }
        guard twin else { return agent }
        // Another account of the same reading: named by its account.
        if let d = p.detail { return "\(agent) · \(d.label ?? d.plan ?? "\(d.index + 1)")" }
        return "\(agent) \(L10n.t("common.onMachine", machinesText(p, machineName: machineName)))"
    }

    /// The machines a meter stands for, by name: "mac, build-box".
    public static func machinesText(_ p: ProviderUsageInfo, machineName: (String) -> String) -> String {
        p.machineIds.map(machineName).joined(separator: ", ")
    }

    /// The hover card's windows, shortest first.
    public static func rows(_ p: ProviderUsageInfo, now: Date, clock: (Date) -> String) -> [UsageRow] {
        ordered(p.windows).map { w -> UsageRow in
            if let r = w.resetsAt, r <= now {
                return UsageRow(window: w.window, name: name(w.window), percent: 0, level: .normal, percentText: nil,
                                detail: L10n.t("usage.resetAt", clock(r)), elapsed: elapsed(w, now: now))
            }
            let used = max(w.usedPercent ?? 0, 0)
            let left = w.resetsAt.map { L10n.t("usage.resetsIn", countdown($0.timeIntervalSince(now))) }
            return UsageRow(window: w.window, name: name(w.window), percent: min(used, 100), level: level(used),
                            percentText: w.usedPercent.map(percentText),
                            detail: w.resetsAt.flatMap { r in left.map { "\($0), \(clock(r))" } }, resetsIn: left,
                            elapsed: elapsed(w, now: now))
        }
    }

    /// The card's lines of an assigned agent's tokscale reading, before its
    /// windows: the plan and the account, the machine it is read on, the
    /// reading's state when it is not `ok`, and when the last attempt ended
    /// when that is not when the windows were read. Empty for a session reading.
    public static func detailLines(_ p: ProviderUsageInfo, machineName: (String) -> String, clock: (Date) -> String) -> [String] {
        guard let d = p.detail else { return [] }
        let machine = machineName(p.machineId)
        var out: [String] = []
        let who = [d.plan, d.label].compactMap { $0 }.joined(separator: " · ")
        if !who.isEmpty { out.append(who) }
        out.append(L10n.t("usage.card.machines", machine))
        let r = AgentUsageReadingInfo(status: d.status, message: d.message)
        if let s = AccountUsageRules.statusText(r, machine: machine) { out.append(s) }
        if let t = d.attemptedAt, t != d.readAt { out.append(L10n.t("usage.tried", clock(t))) }
        return out
    }

    /// One line per window the provider has, then when it was read:
    /// "5-hour · 40% · resets in 3h 12m, 15:16" … "Updated 12:04".
    public static func lines(_ p: ProviderUsageInfo, now: Date, machineName: (String) -> String, clock: (Date) -> String) -> [String] {
        var out = detailLines(p, machineName: machineName, clock: clock)
        out += rows(p, now: now, clock: clock).map { r in ([r.name] + [r.percentText, r.detail].compactMap { $0 }).joined(separator: " · ") }
        if let at = p.observedAt { out.append(L10n.t("usage.updated", clock(at))) }
        return out
    }

    // MARK: Quota groups

    /// Windows by quota group (`RateLimitWindowInfo.group`): one entry per group, in the order the groups first
    /// appear, with the group's name and its windows in their order; windows without a group are one entry (group
    /// nil). The groups this device hides (`hidden`, keys `AccountUsageRules.groupKey`) are left out.
    static func grouped(_ windows: [RateLimitWindowInfo], kind: String,
                        hidden: Set<String>) -> [(group: String?, name: String?, windows: [RateLimitWindowInfo])] {
        var out: [(group: String?, name: String?, windows: [RateLimitWindowInfo])] = []
        for w in windows {
            if let i = out.firstIndex(where: { $0.group == w.group }) {
                out[i].windows.append(w)
                if out[i].name == nil { out[i].name = w.groupName }
            } else {
                out.append((w.group, w.groupName, [w]))
            }
        }
        return out.filter { g in g.group.map { !hidden.contains(AccountUsageRules.groupKey(kind, $0)) } ?? true }
    }

    /// A provider as meters: one per quota group of its windows (`grouped`), each with its group and the group's
    /// name, without the groups this device hides. A provider without windows stays one meter; one whose every
    /// group is hidden is none.
    public static func groups(_ p: ProviderUsageInfo, hidden: Set<String>) -> [ProviderUsageInfo] {
        guard !p.windows.isEmpty else { return [p] }
        return grouped(p.windows, kind: p.agentKind, hidden: hidden).map { g in
            var q = p
            q.windows = g.windows
            q.group = g.group
            q.groupName = g.name
            return q
        }
    }

    // MARK: Which providers, when to tick

    /// One reading per account: readings of one agent kind with the same
    /// `account` from several machines are one, standing for all their
    /// machines, and the newest of them wins (by `observedAt`; a timed one
    /// beats an untimed one; in a tie the first). A reading without
    /// `account` stays its machine's own. In the readings' order.
    public static func accounts(_ ps: [ProviderUsageInfo]) -> [ProviderUsageInfo] {
        var out: [ProviderUsageInfo] = []
        var at: [String: Int] = [:]
        for p in ps {
            guard p.account != nil, p.detail == nil else { out.append(p); continue }
            guard let i = at[p.id] else { at[p.id] = out.count; out.append(p); continue }
            let kept = out[i]
            let newer = switch (p.observedAt, kept.observedAt) {
            case let (a?, b?): a > b
            case (.some, nil): true
            default: false
            }
            var merged = newer ? p : kept
            merged.machineIds = kept.machineIds + p.machineIds.filter { !kept.machineIds.contains($0) }
            out[i] = merged
        }
        return out
    }

    /// The default choice: the providers of the live
    /// agents in the open workspaces, one per account (`accounts`), the one
    /// with the most agents first, up to `limit`. Only providers that
    /// reported (a meter comes with the first reading; one that reports no
    /// limits never shows). An assigned agent's meters (`detail`) always
    /// count: the user chose to read that agent; their agents are counted on
    /// every machine (the account is not the reading machine's).
    public static func chosen(_ providers: [ProviderUsageInfo], catalogs: [CatalogSnapshot],
                              limit: Int = maxProviders) -> [ProviderUsageInfo] {
        var count: [String: Int] = [:]
        for c in catalogs {
            let open = Set(c.workspaces.map(\.id))
            for t in c.terminals where t.live {
                guard let kind = t.agentKind?.trimmingCharacters(in: .whitespaces).lowercased(), !kind.isEmpty else { continue }
                let ws = t.paneIds.lazy.compactMap { c.pane($0)?.workspaceId }.first ?? t.workspaceId
                guard let ws, open.contains(ws) else { continue }
                count["\(c.machineId)\u{1F}\(kind)", default: 0] += 1
            }
        }
        func n(_ p: ProviderUsageInfo) -> Int {
            let kind = p.agentKind.lowercased()
            if p.detail != nil { return count.filter { $0.key.hasSuffix("\u{1F}\(kind)") }.values.reduce(0, +) }
            return p.machineIds.reduce(0) { $0 + (count["\($1)\u{1F}\(kind)"] ?? 0) }
        }
        return accounts(providers).enumerated()
            .filter { n($0.element) > 0 || $0.element.detail != nil }
            .sorted { n($0.element) != n($1.element) ? n($0.element) > n($1.element) : $0.offset < $1.offset }
            .prefix(limit).map(\.element)
    }

    /// The next moment a meter or its tooltip changes after `now`: the next
    /// whole minute before a reset (each second in its last minute), the
    /// reset itself. nil: nothing ahead.
    public static func nextTick(after now: Date, _ ps: [ProviderUsageInfo]) -> Date? {
        var best: Date?
        for p in ps {
            for w in p.windows {
                guard let r = w.resetsAt, r > now else { continue }
                let left = r.timeIntervalSince(now)
                let step: TimeInterval = left > 60 ? 60 : 1
                let t = r.addingTimeInterval(-((left / step).rounded(.up) - 1) * step)
                if best.map({ t < $0 }) ?? true { best = t }
            }
        }
        return best
    }

    /// A view's redraw moments from `start` as the dates of a TimelineView schedule: `start`, each `next` tick
    /// after it, then `Date.distantFuture`, a date that never comes. A TimelineView moves to a date of its schedule
    /// only when the schedule has a date after it, so a schedule that ended at its last tick (the last reset) would
    /// never draw that tick.
    public static func timeline(from start: Date, next: @escaping (Date) -> Date?) -> UnfoldSequence<Date, Date?> {
        sequence(state: Optional(start)) { at -> Date? in
            guard let date = at else { return nil }
            at = date == .distantFuture ? nil : next(date) ?? .distantFuture
            return date
        }
    }

    /// RFC 3339 → a date (fractional seconds or not).
    public static func date(_ rfc3339: String?) -> Date? { rfc3339.flatMap(MessageTimeText.parse) }

    private static func same(_ a: String, _ b: String) -> Bool { a.lowercased() == b.lowercased() }
}
