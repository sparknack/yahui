import AppState
import DesignSystem
import SwiftUI

/// The windows of one account, or of a session's own reading, on touch (the context popover, the iPad inspector's
/// Info tab), per quota group: the group's name when the source names it, then per window its name and percent, its
/// bar (`UsageBarTrack`, with the period mark) and when it resets; then when the reading was observed, when that is
/// shown (`PaneAccountUsage.Windows.updated`).
public struct AccountUsageWindowsView: View {
    let windows: PaneAccountUsage.Windows
    @Environment(\.theme) private var theme

    public init(windows: PaneAccountUsage.Windows) { self.windows = windows }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(windows.sections.enumerated()), id: \.element.id) { i, s in
                VStack(alignment: .leading, spacing: 10) {
                    if let name = s.name {
                        Text(name).font(.footnote).lineLimit(1).truncationMode(.middle)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("usage.group.\(s.id)")
                    }
                    ForEach(s.rows, id: \.window) { row($0, group: s.group) }
                }
                .padding(.top, i > 0 ? 6 : 0)
            }
            if let u = windows.updated {
                Text(u).font(.caption).foregroundStyle(.tertiary)
            }
        }
    }

    private func row(_ r: UsageRow, group: String?) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(r.name).lineLimit(1)
                Spacer(minLength: 8)
                Text(verbatim: r.percentText ?? "–").monospacedDigit()
                    .foregroundStyle(r.level == .normal ? Color.primary : theme.color(UsageBarTrack.fill(r.level)))
            }
            .font(.subheadline)
            UsageBarTrack(percent: r.percent, level: r.level, elapsed: r.elapsed)
                .frame(height: DesignTokens.Layout.meterHeight)
            if let d = r.detail {
                Text(d).font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(group.map { "usage.window.\($0).\(r.window)" } ?? "usage.window.\(r.window)")
    }
}
