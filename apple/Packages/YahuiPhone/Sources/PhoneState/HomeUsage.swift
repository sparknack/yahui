import AppState
import Foundation

/// One usage line of the iPad sidebar's foot: a provider's mark, its two shortest windows as bars (each with its period
/// mark, `UsageBar.elapsed`), and the lead figure: the share used of the window nearest its limit.
public struct HomeUsageLine: Equatable, Sendable, Identifiable {
    /// The provider's id (`ProviderUsageInfo.id`).
    public var id: String
    public var kind: String
    /// At most `HomeUsage.maxBars`, shortest window first; a window whose reset passed reads empty and has no mark.
    public var bars: [UsageBar]
    /// 0...100; 0 when every window has reset; nil without a window.
    public var figure: Double?
    /// The figure's level (the warning from 80 %, exhausted at 100 %).
    public var level: UsageLevel
}

/// The foot's usage (pure; tested): the providers the Mac's footer meters would show (`UsageMeters.slot`: only while
/// all is well; while a machine reconnects or nothing is connected the reading cannot be current), and the one age
/// of their readings.
public enum HomeUsage {
    /// A session window and the week.
    public static let maxBars = 2

    public static func lines(_ shown: [ProviderUsageInfo], slot: UsageSlot, now: Date) -> [HomeUsageLine] {
        guard slot == .meters else { return [] }
        return shown.prefix(UsageMeters.maxProviders).map { p in
            let bars = Array(UsageMeters.state(p, now: now).bars.prefix(maxBars)).map { b -> UsageBar in
                var b = b
                if b.reset { b.elapsed = nil }
                return b
            }
            // `max(by:)` keeps the first of equal ones: the shorter window.
            let lead = bars.indices.filter { !bars[$0].reset }.max { bars[$0].percent < bars[$1].percent }
            return HomeUsageLine(id: p.id, kind: p.agentKind, bars: bars,
                                 figure: bars.isEmpty ? nil : lead.map { bars[$0].percent } ?? 0,
                                 level: lead.map { bars[$0].level } ?? .normal)
        }
    }

    /// The foot's one reading age: the oldest reading of the lines shown (the age never claims fresher than the oldest
    /// shown, as the usage widget's label); nil without a line or a reading time.
    public static func readAt(_ shown: [ProviderUsageInfo], slot: UsageSlot) -> Date? {
        guard slot == .meters else { return nil }
        return shown.prefix(UsageMeters.maxProviders).compactMap(\.observedAt).min()
    }
}
