import AppState
import Foundation

/// Which providers the usage widget shows, chosen in Settings › Account Usage: at most three, in the order they were
/// picked or dragged into; kept in the App Group's defaults, where the widget reads it. Nothing chosen: the first
/// providers with a reading.
public struct UsageWidgetChoice: Equatable, Sendable {
    public static let limit = 3
    /// Agent kinds, in the widget's order.
    public private(set) var kinds: [String]

    public init(_ kinds: [String] = []) {
        var out: [String] = []
        for k in kinds where !out.contains(k) && out.count < Self.limit { out.append(k) }
        self.kinds = out
    }

    public func contains(_ kind: String) -> Bool { kinds.contains(kind) }

    /// Three are chosen: another pick is refused (the list dims the others).
    public var full: Bool { kinds.count >= Self.limit }

    /// A tap on a provider: a chosen one is removed, another one is added last. Refused (false, nothing changes)
    /// while three are chosen.
    @discardableResult public mutating func toggle(_ kind: String) -> Bool {
        if let i = kinds.firstIndex(of: kind) {
            kinds.remove(at: i)
            return true
        }
        guard !full else { return false }
        kinds.append(kind)
        return true
    }

    /// The Settings list's rows: the chosen providers in their order, then the others in the reading's order.
    public func rows(_ providers: [UsageSnapshot.Provider]) -> [UsageSnapshot.Provider] {
        kinds.compactMap { k in providers.first { $0.kind == k } } + providers.filter { !contains($0.kind) }
    }

    /// A drag in the Settings list (`rows`, by kind): the chosen take the order they have after it.
    public mutating func move(_ rows: [String], from: IndexSet, to: Int) {
        var r = rows
        let moving = from.sorted().map { r[$0] }
        for i in from.sorted(by: >) { r.remove(at: i) }
        r.insert(contentsOf: moving, at: to - from.filter { $0 < to }.count)
        kinds = r.filter(contains)
    }

    /// The providers the widget draws: the chosen ones the snapshot has, in their order; when it has none of them
    /// (or nothing is chosen), its first ones, up to three.
    public func shown(_ providers: [UsageSnapshot.Provider]) -> [UsageSnapshot.Provider] {
        let chosen = kinds.compactMap { k in providers.first { $0.kind == k } }
        return chosen.isEmpty ? Array(providers.prefix(Self.limit)) : chosen
    }

    static let key = "usageWidget.providers"

    /// The App Group's defaults (`UsageSnapshotFile.group`); nil in a build without the group.
    public static var defaults: UserDefaults? { UsageSnapshotFile.group.flatMap { UserDefaults(suiteName: $0) } }

    public static func load(_ defaults: UserDefaults?) -> UsageWidgetChoice {
        UsageWidgetChoice(defaults?.stringArray(forKey: key) ?? [])
    }

    public func save(_ defaults: UserDefaults?) { defaults?.set(kinds, forKey: Self.key) }
}

/// What the widget draws of one provider at a moment, ready to draw.
public struct UsageWidgetFace: Equatable, Sendable, Identifiable {
    public var kind: String
    public var name: String
    /// The reading's state in a short word when it is not `ok` (the provider is drawn dimmed, without bars); nil: `ok`.
    public var state: String?
    /// The share used (0...100) of the drawn window nearest its limit; 0 when every drawn window has reset; nil: no
    /// window.
    public var figure: Double?
    /// The figure's level (`UsageMeters.level`: the warning from 80 %, exhausted at 100 %).
    public var level: UsageLevel = .normal
    /// At most `maxBars`, shortest window first (`UsageMeters.state`), each with its period mark (`elapsed`) as the
    /// app's bars have it; a window whose reset passed reads empty and has no mark.
    public var bars: [UsageBar] = []
    /// When the window that gives the figure resets.
    public var resetsAt: Date?
    /// The bar of the window that gives the figure (an index into `bars`); nil when every window has reset.
    public var lead: Int?

    public var id: String { kind }

    /// The bars of one provider: the meters' two shortest windows (a session window and the week).
    public static let maxBars = 2

    /// A bar's colour: its level on the lead bar only, which the figure speaks for; the other bar stays quiet.
    public func level(ofBar i: Int) -> UsageLevel { i == lead ? bars[i].level : .normal }

    /// The provider at `date`. A reading with several meters (accounts, quota groups) is drawn by the meter whose drawn
    /// window is nearest its limit; on a tie the first meter, and within one meter the shorter window.
    public static func of(_ p: UsageSnapshot.Provider, at date: Date) -> UsageWidgetFace {
        var face = UsageWidgetFace(kind: p.kind, name: p.name, state: stateWord(p.status))
        guard face.state == nil else { return face }
        for windows in p.meters {
            let bars = Array(UsageMeters.state(ProviderUsageInfo(machineId: "", agentKind: p.kind, windows: windows.map(\.info)),
                                               now: date).bars.prefix(maxBars))
            guard !bars.isEmpty else { continue }
            // `max(by:)` keeps the first of equal ones: the shorter window.
            let lead = bars.indices.filter { !bars[$0].reset }.max { bars[$0].percent < bars[$1].percent }
            let figure = lead.map { bars[$0].percent } ?? 0
            if let f = face.figure, figure <= f { continue }
            face.figure = figure
            face.level = lead.map { bars[$0].level } ?? .normal
            face.bars = bars.map { var b = $0; if b.reset { b.elapsed = nil }; return b }
            face.resetsAt = lead.flatMap { bars[$0].resetsAt }
            face.lead = lead
        }
        return face
    }

    /// The reading's state in the widget's short words; nil while it is `ok`.
    public static func stateWord(_ status: String) -> String? {
        switch status {
        case "ok": nil
        case "signed_out": L10n.t("usageWidget.state.signedOut")
        case "offline": L10n.t("usageWidget.state.offline")
        case "waiting", "installing": L10n.t("usageWidget.state.waiting")
        default: L10n.t("usageWidget.state.error")
        }
    }
}

/// When the widget's picture changes without the app: at each reset of a shown window (its bar empties), as the
/// windows' period marks move, and once the reading turns old.
public enum UsageWidgetTimeline {
    /// A reading older than this has its age label drawn stronger.
    public static let staleAfter: TimeInterval = 30 * 60
    /// The unit of the period mark's step, in points of a bar: a little more than the narrowest bar the widget draws
    /// (the three providers' rows, 58 pt; the other layouts' bars are wider), so the step is under a point there.
    public static let narrowestBar: Double = 62
    /// At most this many entries in one timeline. WidgetKit renders a timeline's entries ahead, in the extension's
    /// small memory, so their number stays modest; the shortest common window (five hours) steps every 290 s, so a full
    /// timeline lasts at least 8 hours, and a cut one asks for one new timeline at its end: a few reloads a day at most,
    /// well inside the system's reload budget.
    public static let maxEntries = 100

    /// The time a window's period mark takes to move one point on the narrowest bar: an entry at least this often
    /// keeps the drawn mark within a point of where it belongs.
    public static func step(period: TimeInterval) -> TimeInterval { period / narrowestBar }

    /// The entries' dates from `now`, in order, each once: `now`, each coming reset of the shown providers' windows,
    /// the moment the reading turns old, and the period marks' steps: from each date the next is one step of the
    /// moving window with the shortest step (a window with a period moves until its reset), or that reset when it is
    /// sooner. At most `maxEntries`; `cut`: more were due, the dates end at the last step that fits (no later reset
    /// after a gap in the steps), and the widget asks for a new timeline at the last one.
    public static func dates(_ shown: [UsageSnapshot.Provider], now: Date) -> (dates: [Date], cut: Bool) {
        let windows = shown.flatMap { $0.meters.flatMap { $0 } }
        var out = Set(windows.compactMap(\.resetsAt).filter { $0 > now })
        if let old = readAt(shown)?.addingTimeInterval(staleAfter), old > now { out.insert(old) }
        let moving = windows.compactMap { w in w.resetsAt.flatMap { r in w.period.flatMap { $0 > 0 ? (r, step(period: $0)) : nil } } }
        var t = now
        var cut = false
        while true {
            let live = moving.filter { $0.0 > t }
            guard let s = live.map(\.1).min(), let r = live.map(\.0).min() else { break }
            if out.filter({ $0 <= t }).count >= maxEntries - 1 {
                cut = true
                break
            }
            t = min(t.addingTimeInterval(s), r)
            out.insert(t)
        }
        let kept = out.sorted().filter { !cut || $0 <= t }
        return ([now] + kept.prefix(maxEntries - 1), cut || kept.count > maxEntries - 1)
    }

    /// The reading is at least `staleAfter` old at `date` (its time is `readAt`).
    public static func stale(_ shown: [UsageSnapshot.Provider], at date: Date) -> Bool {
        readAt(shown).map { date.timeIntervalSince($0) >= staleAfter } ?? false
    }

    /// The reading's time the widget's one age label gives: the oldest of the shown providers' (the readings arrive
    /// together, and the label never claims fresher than the oldest shown); nil: no reading time.
    public static func readAt(_ shown: [UsageSnapshot.Provider]) -> Date? { shown.compactMap(\.readAt).min() }
}
