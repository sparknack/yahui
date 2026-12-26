import AppState
import CoreGraphics
import Foundation

/// One meter of the iPad sidebar foot's usage row: a provider's mark, its two shortest windows as bars, the shorter on
/// top (each with its period mark, `UsageBar.elapsed`), and its figure: the share used of the window nearest its limit.
public struct HomeUsageMeter: Equatable, Sendable, Identifiable {
    /// The provider's id (`ProviderUsageInfo.id`).
    public var id: String
    public var kind: String
    /// The meter's name (`UsageMeters.title`), read by VoiceOver with the figure.
    public var title: String
    /// At most `HomeUsage.maxBars`, shortest window first; a window whose reset passed reads empty and has no mark.
    public var bars: [UsageBar]
    /// 0...100; 0 when every window has reset; nil without a window.
    public var figure: Double?
    /// The figure's level (the warning from 80 %, exhausted at 100 %).
    public var level: UsageLevel

    /// The number the meter draws while the row holds numbers (`HomeUsageRow.numbers`): the figure from 80 %, as
    /// the Mac's footer meter; nil below it.
    public var number: String? { level >= .attention ? figure.map(UsageMeters.percentText) : nil }

    /// What VoiceOver reads for the meter: its name and its figure.
    public var spoken: String { figure.map { "\(title), \(UsageMeters.percentText($0))" } ?? title }
}

/// The foot's usage (pure; tested): the providers the Mac's footer meters would show (`UsageMeters.slot`: only while
/// all is well; while a machine reconnects or nothing is connected the reading cannot be current).
public enum HomeUsage {
    /// A session window and the week.
    public static let maxBars = 2

    public static func meters(_ shown: [ProviderUsageInfo], slot: UsageSlot, now: Date,
                              machineName: (String) -> String) -> [HomeUsageMeter] {
        guard slot == .meters else { return [] }
        let shown = Array(shown.prefix(UsageMeters.maxProviders))
        return shown.map { p in
            let bars = Array(UsageMeters.state(p, now: now).bars.prefix(maxBars)).map { b -> UsageBar in
                var b = b
                if b.reset { b.elapsed = nil }
                return b
            }
            // `max(by:)` keeps the first of equal ones: the shorter window.
            let lead = bars.indices.filter { !bars[$0].reset }.max { bars[$0].percent < bars[$1].percent }
            return HomeUsageMeter(id: p.id, kind: p.agentKind, title: UsageMeters.title(p, among: shown, machineName: machineName),
                                  bars: bars, figure: bars.isEmpty ? nil : lead.map { bars[$0].percent } ?? 0,
                                  level: lead.map { bars[$0].level } ?? .normal)
        }
    }
}

/// The widths of the foot's usage row (pure; tested). A meter is its mark, its bars and, while the row holds numbers,
/// a column as wide as the widest number ("100%"), `gap` apart; the meters stand `spacing` apart at equal widths in
/// the room the row leaves them, each at most `greatest` wide, so one meter does not stretch its bars across the row.
public enum HomeUsageRow {
    public static let spacing: CGFloat = 8
    public static let gap: CGFloat = 5
    /// The widest a bar gets, and the narrowest: half of it, as the Mac's footer meter.
    public static let barMaxWidth: CGFloat = 56
    public static let barMinWidth: CGFloat = barMaxWidth / 2

    /// A meter `bar` wide in its bars, with a number column `number` wide (nil: none).
    static func meter(mark: CGFloat, bar: CGFloat, number: CGFloat?) -> CGFloat {
        mark + gap + bar + (number.map { gap + $0 } ?? 0)
    }

    /// The width `meters` meters take at the bars' least width, each with a number column `numberWidth` wide.
    public static func needed(meters: Int, mark: CGFloat, numberWidth: CGFloat) -> CGFloat {
        guard meters > 0 else { return 0 }
        return CGFloat(meters) * meter(mark: mark, bar: barMinWidth, number: numberWidth) + CGFloat(meters - 1) * spacing
    }

    /// Whether the meters draw their numbers in `width`: decided by the room and the number of meters only, never by
    /// the values (every meter is counted with the widest number at the bars' least width), so a reading that
    /// changes never shows or hides them. Without room no meter draws one.
    public static func numbers(width: CGFloat, meters: Int, mark: CGFloat, numberWidth: CGFloat) -> Bool {
        meters > 0 && numberWidth > 0 && width >= needed(meters: meters, mark: mark, numberWidth: numberWidth)
    }

    /// The widest a meter gets: its bars at their greatest width, with its number column while the row holds numbers.
    public static func greatest(mark: CGFloat, numberWidth: CGFloat?) -> CGFloat {
        meter(mark: mark, bar: barMaxWidth, number: numberWidth)
    }

    /// The least a meter gets.
    public static func least(mark: CGFloat, numberWidth: CGFloat?) -> CGFloat {
        meter(mark: mark, bar: barMinWidth, number: numberWidth)
    }
}
