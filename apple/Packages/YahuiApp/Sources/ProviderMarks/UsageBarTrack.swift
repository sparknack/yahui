import AppState
import DesignSystem
import SwiftUI

/// One usage window's bar, the same wherever a window is drawn with a bar (the Mac's footer meter and its card,
/// the touch popover): a capsule track, filled to the window's percent in its level's colour, and the period mark
/// when the window's period is known (`UsageMeters.elapsed`): a line the bar's height at the elapsed share of the
/// period, over the fill, not cut by the capsule's round ends, kept inside the bar. The caller gives the size.
/// The mark never animates.
public struct UsageBarTrack: View {
    /// 0...100.
    let percent: Double
    let level: UsageLevel
    /// Where the period mark sits, 0...1; nil: no mark.
    let elapsed: Double?
    @Environment(\.theme) private var theme

    public init(percent: Double, level: UsageLevel, elapsed: Double?) {
        self.percent = percent; self.level = level; self.elapsed = elapsed
    }

    public var body: some View {
        Capsule()
            .fill(theme.color(.neutralHover))
            .overlay(alignment: .leading) {
                GeometryReader { g in
                    Capsule().fill(theme.color(Self.fill(level))).frame(width: g.size.width * min(max(percent, 0), 100) / 100)
                }
            }
            .clipShape(Capsule())
            .overlay(alignment: .leading) {
                if let elapsed {
                    GeometryReader { g in
                        let w = DesignTokens.Layout.meterMark
                        Rectangle()
                            .fill(theme.color(.nativeText))
                            .frame(width: w, height: g.size.height)
                            .offset(x: Self.markCenter(width: g.size.width, elapsed: elapsed, mark: w) - w / 2)
                    }
                    .transaction { $0.animation = nil }
                }
            }
            .accessibilityHidden(true)
    }

    /// The mark's centre from the bar's leading edge: `width × elapsed`, kept half the mark's width inside either end.
    public static func markCenter(width: CGFloat, elapsed: Double, mark: CGFloat) -> CGFloat {
        let half = min(mark / 2, width / 2)
        return min(max(width * CGFloat(min(max(elapsed, 0), 1)), half), width - half)
    }

    /// A bar's fill, and a percent's ink from 80 %, by its level.
    public static func fill(_ level: UsageLevel) -> ColorToken {
        switch level {
        case .normal: .neutralMuted
        case .attention: .attention
        case .danger: .danger
        }
    }
}
