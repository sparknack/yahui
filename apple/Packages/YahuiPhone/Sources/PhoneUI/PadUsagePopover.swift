#if os(iOS)
import AppState
import ProviderMarks
import ShellUI
import SwiftUI

/// The readings of the sidebar foot's meters, in the popover a tap on them opens: per shown provider its disc and name
/// (`UsageMeters.title`), what the bars are (an assigned agent's plan and account, the machine that reads it, the
/// reading's state: `UsageMeters.detailLines`) or the general sentence, the machines when the account was read on
/// several, then per window its name, its percent, a bar with the period mark (`UsageBarTrack`) and its reset
/// (`UsageMeters.rows`), and when it was read. It scrolls when it is taller than the room the popover has; its words
/// follow the readings' moments as the meters do (`HomeUsageTicks`).
struct PadUsagePopover: View {
    let model: AppModel
    /// The content's height: the popover's ideal height, so it is as tall as its content where the room allows (nil
    /// until measured: the scroll view's own).
    @State private var height: CGFloat?
    @Environment(\.theme) private var theme

    private static let width: CGFloat = 300

    var body: some View {
        let shown = Array(model.usage.shown.prefix(UsageMeters.maxProviders))
        TimelineView(HomeUsageTicks(providers: shown)) { t in
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    ForEach(Array(shown.enumerated()), id: \.element.id) { i, p in
                        if i > 0 { Divider() }
                        section(p, among: shown, now: t.date)
                    }
                }
                .padding(16)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .frame(width: Self.width)
        .frame(idealHeight: height)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sidebar.usagePopover")
    }

    private func machineName(_ id: String) -> String { model.machineName(id) }

    private func section(_ p: ProviderUsageInfo, among shown: [ProviderUsageInfo], now: Date) -> some View {
        let clock: (Date) -> String = { UsageMeters.clockText($0, now: now) }
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                SidebarAgentDisc(kind: p.agentKind, diameter: 24)
                Text(UsageMeters.title(p, among: shown, machineName: machineName))
                    .font(.headline).foregroundStyle(theme.color(.text))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if p.detail != nil {
                ForEach(UsageMeters.detailLines(p, machineName: machineName, clock: clock), id: \.self) { secondary($0) }
            } else {
                secondary(L10n.t("usage.card.about", L10n.agentName(p.agentKind)))
            }
            if p.detail == nil, p.machineIds.count > 1 {
                secondary(L10n.t("usage.card.machines", UsageMeters.machinesText(p, machineName: machineName)))
            }
            ForEach(UsageMeters.rows(p, now: now, clock: clock), id: \.window) { r in
                VStack(alignment: .leading, spacing: 5) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(r.name).foregroundStyle(theme.color(.text))
                        Spacer(minLength: 4)
                        Text(r.percentText ?? "–").monospacedDigit()
                            .foregroundStyle(theme.color(r.level == .normal ? .text : UsageBarTrack.fill(r.level)))
                    }
                    .font(.subheadline)
                    UsageBarTrack(percent: r.percent, level: r.level, elapsed: r.elapsed).frame(height: 6)
                    if let d = r.detail { secondary(d) }
                }
                .accessibilityElement(children: .combine)
            }
            if let at = p.observedAt {
                Text(L10n.t("usage.updated", clock(at))).font(.footnote).foregroundStyle(.tertiary)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sidebar.usageReading")
    }

    private func secondary(_ text: String) -> some View {
        Text(text).font(.footnote).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }
}

/// The moments the foot's meters and their readings change (`UsageMeters.nextTick`: each minute before a reset, each
/// second in its last one, the reset itself), the last reset included (`UsageMeters.timeline`).
struct HomeUsageTicks: TimelineSchedule {
    let providers: [ProviderUsageInfo]

    func entries(from startDate: Date, mode: TimelineScheduleMode) -> UnfoldSequence<Date, Date?> {
        let providers = providers
        return UsageMeters.timeline(from: startDate) { UsageMeters.nextTick(after: $0, providers) }
    }
}
#endif
