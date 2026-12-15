import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SwiftUI

/// The status slot's usage (design usagemeter and sidebar-footer):
/// while all is well one meter per shown provider (one per account), its
/// mark and one bar per window (the short one on top); while a machine
/// reconnects one ring for the worst window after the pill; offline nothing
/// (it can't be current). No text until a window reaches 80 %. Hovering a
/// meter or the ring (`UsageHover`) shows at once its card above the slot (`UsageCard`,
/// not the system tooltip), kept inside the window (`UsageCardPlacement`). It redraws only where its words change: each
/// minute before a reset (each second in the last one) and at the reset,
/// when the window reads empty and the meter flashes once.
struct UsageSlotView: View {
    /// `UsageStore.shown`.
    let shown: [ProviderUsageInfo]
    let slot: UsageSlot
    /// A machine's name (`AppModel.machineName`; a meter names its machines when the same agent shows twice).
    let machineName: (String) -> String
    /// The meter or the ring the pointer is on (`UsageHover`).
    @State private var hover = UsageHover()
    /// The slot's frame in the window, and the shown card's height (`UsageCardPlacement`).
    @State private var slotFrame: CGRect = .zero
    @State private var cardHeight: CGFloat = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if slot != .hidden, !shown.isEmpty {
            TimelineView(UsageTicks(providers: shown)) { context in
                let now = context.date
                Group {
                    if slot == .ring {
                        if let bar = UsageMeters.ring(shown, now: now) {
                            UsageRing(bar: bar, label: shown.map { title($0) }.joined(separator: ", "))
                                .usageHoverTarget(UsageHover.ring)
                        }
                    } else {
                        HStack(spacing: DesignTokens.Layout.macStatusSlotSpacing) {
                            ForEach(shown) { p in
                                UsageMeter(provider: p, now: now, title: title(p), machineName: machineName)
                                    .usageHoverTarget(p.id)
                            }
                        }
                    }
                }
                // One hover region: the meters (or the ring) and the gaps between them.
                .contentShape(Rectangle())
                .onContinuousHover(coordinateSpace: .global) { phase in
                    switch phase {
                    case .active(let at): hover.pointer(at)
                    case .ended: hover.pointer(nil)
                    }
                }
                .onPreferenceChange(UsageHoverTargets.self) { hover.drawn($0) }
                .onDisappear { hover.pointer(nil) }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { slotFrame = $0 }
                .overlay(alignment: .topTrailing) {
                    let card = hover.card(shown)
                    if !card.isEmpty {
                        let place = UsageCardPlacement(cardHeight: cardHeight, slotTop: slotFrame.minY, slotBottom: slotFrame.maxY)
                        UsageCard(providers: card, now: now, title: title, machineName: machineName, maxHeight: place.maxHeight)
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { cardHeight = $0 }
                            .offset(y: place.offset)
                            .allowsHitTesting(false)
                            .transition(.opacity)
                    }
                }
                .animation(reduceMotion ? nil : .easeOut(duration: DesignTokens.Motion.durFast), value: hover.target)
            }
            .debugFrame("usage-slot")
        }
    }

    private func title(_ p: ProviderUsageInfo) -> String {
        UsageMeters.title(p, among: shown, machineName: machineName)
    }
}

/// The slot's hover: the meters (or the ring) are one hover region, and the card is the one of the
/// view the pointer is on. A view that goes away while the pointer rests on it reports no leave (the
/// slot switches between the ring and the meters, a provider leaves the shown list, the ring's last
/// window resets, the slot hides): its card goes with it and does not come back with it.
struct UsageHover {
    /// The ring's id (a meter's is its provider's).
    static let ring = "\u{1F}ring"
    /// The view the pointer is on: a meter's provider id or `ring`; nil: none.
    private(set) var target: String?
    /// The meters and the ring drawn now, by id, with their frames in the pointer's space.
    private var frames: [String: CGRect] = [:]

    /// The pointer moved in the slot (nil: it left the slot, or the slot went away).
    mutating func pointer(_ at: CGPoint?) {
        target = at.flatMap { p in frames.first { $0.value.contains(p) }?.key }
    }

    /// The views drawn now: the pointer's view, gone, takes its card along.
    mutating func drawn(_ frames: [String: CGRect]) {
        self.frames = frames
        if let t = target, frames[t] == nil { target = nil }
    }

    /// The card's providers: the ring's are every shown provider, a meter's its own.
    func card(_ shown: [ProviderUsageInfo]) -> [ProviderUsageInfo] {
        guard let target else { return [] }
        return target == Self.ring ? shown : shown.filter { $0.id == target }
    }
}

/// The meters and the ring drawn now, by id, with their frames in the window (`UsageHover.drawn`).
private struct UsageHoverTargets: SwiftUI.PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]
    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) { value.merge(nextValue()) { $1 } }
}

extension View {
    /// A meter or the ring: where it is, for the slot's hover.
    fileprivate func usageHoverTarget(_ id: String) -> some View {
        background {
            GeometryReader { g in Color.clear.preference(key: UsageHoverTargets.self, value: [id: g.frame(in: .global)]) }
        }
    }
}

/// Where the usage card goes, in the window's coordinates (y down): above the slot, its bottom
/// `gap` above the slot's top. A card taller than the room above moves down just enough to keep
/// its top `margin` below the window's top, over the slot if need be, never below the slot's
/// bottom plus `gap` (the window's bottom edge is just under it); a card taller than that whole
/// room is cut to it (`maxHeight`). A short window still shows the card's top: the account and
/// its windows.
struct UsageCardPlacement: Equatable {
    static let gap: CGFloat = 6
    static let margin: CGFloat = 8
    /// The card's top, from the slot's top (negative: above it).
    let offset: CGFloat
    /// The tallest the card may be: the room from the window's top margin to below the slot.
    let maxHeight: CGFloat

    init(cardHeight: CGFloat, slotTop: CGFloat, slotBottom: CGFloat) {
        let visibleTop = Self.margin, visibleBottom = slotBottom + Self.gap
        maxHeight = max(0, visibleBottom - visibleTop)
        let height = min(cardHeight, maxHeight)
        let top = min(max(slotTop - Self.gap - height, visibleTop), visibleBottom - height)
        offset = top - slotTop
    }
}

/// The moments the meters change (`UsageMeters.nextTick`); none once every
/// reset has passed.
private struct UsageTicks: TimelineSchedule {
    let providers: [ProviderUsageInfo]

    func entries(from startDate: Date, mode: TimelineScheduleMode) -> UnfoldFirstSequence<Date> {
        let providers = providers
        return sequence(first: startDate) { UsageMeters.nextTick(after: $0, providers) }
    }
}

private func fill(_ level: UsageLevel) -> ColorToken {
    switch level {
    case .normal: .neutralMuted
    case .attention: .attention
    case .danger: .danger
    }
}

/// One provider: its mark, its bars, the worst percent from 80 %.
private struct UsageMeter: View {
    let provider: ProviderUsageInfo
    let now: Date
    let title: String
    let machineName: (String) -> String
    @State private var flashing = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        let state = UsageMeters.state(provider, now: now)
        let lines = UsageMeters.lines(provider, now: now, machineName: machineName) { UsageMeters.clockText($0, now: now) }
        HStack(spacing: 5) {   // `.um`: gap 5, padding 3 × 5
            AgentMark(kind: provider.agentKind, size: Layout.macUsageMark, tint: .nativeText)
            VStack(spacing: 3) {
                ForEach(state.bars, id: \.window) { UsageBarView(bar: $0) }
            }
            if let label = state.label {
                Text(label)
                    .font(.yahui(.macCaption)).fontWeight(.semibold).monospacedDigit()
                    .foregroundStyle(theme.color(fill(state.level)))
                    .transition(.opacity)
            }
        }
        .padding(.horizontal, 5)
        .padding(.vertical, 3)
        .background {
            RoundedRectangle(cornerRadius: 7).fill(theme.color(.flashFill)).opacity(flashing ? 1 : 0)
        }
        .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast),
                   value: state.label)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue(lines.joined(separator: ", "))
        // A window's reset passed: the bar has dropped; the meter flashes once.
        .onChange(of: state.resetWindows) { old, new in
            guard !new.subtracting(old).isEmpty else { return }
            flashing = true
            Task { @MainActor in
                try? await Task.sleep(for: .seconds(DesignTokens.Motion.flash))
                withAnimation(reduceMotion ? nil : .easeOut(duration: DesignTokens.Motion.durFast)) { flashing = false }
            }
        }
        .debugFrame("usage-meter")
    }
}

/// One window: a meter-width × meter-height track, filled to its percent.
private struct UsageBarView: View {
    let bar: UsageBar
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        Capsule()
            .fill(theme.color(.neutralHover))
            .overlay(alignment: .leading) {
                Capsule()
                    .fill(theme.color(fill(bar.level)))
                    .frame(width: Layout.meterWidth * bar.percent / 100)
            }
            .clipShape(Capsule())
            .frame(width: Layout.meterWidth, height: Layout.meterHeight)
            .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durBase),
                       value: bar.percent)
    }
}

/// The worst window while a machine reconnects (`.sf-ring`: 16 across, 3 thick).
private struct UsageRing: View {
    let bar: UsageBar
    let label: String
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            Circle().strokeBorder(theme.color(.neutralHover), lineWidth: 3)
            Circle().inset(by: 1.5)
                .trim(from: 0, to: bar.percent / 100)
                .stroke(theme.color(fill(bar.level)), lineWidth: 3)
                .rotationEffect(.degrees(-90))
        }
        .frame(width: 16, height: 16)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(UsageMeters.percentText(bar.percent))
        .debugFrame("usage-ring")
    }
}

/// A meter's hover card (the ring's: every shown provider): the agent,
/// what the bars are (an assigned agent's: its plan and account, the
/// machine that reads it, the reading's state), the machines when the
/// account was read on several,
/// then per window its name, a bar, the percent and its reset, and when it
/// was read. It takes no clicks and no hover of its own.
private struct UsageCard: View {
    let providers: [ProviderUsageInfo]
    let now: Date
    let title: (ProviderUsageInfo) -> String
    let machineName: (String) -> String
    /// The room the window leaves it (`UsageCardPlacement.maxHeight`): what does not fit is cut at the bottom.
    let maxHeight: CGFloat
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout
    /// Fits the narrowest sidebar.
    private static let width: CGFloat = 200

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.toast)
        VStack(alignment: .leading, spacing: 12) {
            ForEach(providers) { section($0) }
        }
        .padding(10)
        .frame(width: Self.width, alignment: .leading)
        .frame(maxHeight: maxHeight, alignment: .top)
        .clipped()
        .yahuiSurface(.toast, in: shape)
        .overlay(shape.strokeBorder(theme.color(.nativeToastBorder), lineWidth: Layout.macToastBorder))
        .clipShape(shape)
        .yahuiShadow(.toast)
        .debugFrame("usage-card")
    }

    private func section(_ p: ProviderUsageInfo) -> some View {
        let clock: (Date) -> String = { UsageMeters.clockText($0, now: now) }
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                AgentMark(kind: p.agentKind, size: Layout.macUsageMark, tint: .nativeText)
                Text(title(p)).font(.yahui(.macCaption)).fontWeight(.semibold).foregroundStyle(theme.color(.nativeText))
            }
            if p.detail != nil {
                // An assigned agent's tokscale reading: the plan and account, the machine, its state.
                ForEach(UsageMeters.detailLines(p, machineName: machineName, clock: clock), id: \.self) {
                    Text($0).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else {
                Text(L10n.t("usage.card.about", L10n.agentName(p.agentKind)))
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if p.detail == nil, p.machineIds.count > 1 {
                Text(L10n.t("usage.card.machines", UsageMeters.machinesText(p, machineName: machineName)))
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    .fixedSize(horizontal: false, vertical: true)
            }
            ForEach(UsageMeters.rows(p, now: now, clock: clock), id: \.window) { r in
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        Text(r.name).foregroundStyle(theme.color(.nativeText))
                        Spacer(minLength: 4)
                        Text(r.percentText ?? "–").monospacedDigit()
                            .foregroundStyle(theme.color(r.level == .normal ? .nativeText : fill(r.level)))
                    }
                    .font(.yahui(.macCaption))
                    Capsule()
                        .fill(theme.color(.neutralHover))
                        .overlay(alignment: .leading) {
                            GeometryReader { g in
                                Capsule().fill(theme.color(fill(r.level))).frame(width: g.size.width * r.percent / 100)
                            }
                        }
                        .clipShape(Capsule())
                        .frame(height: Layout.meterHeight)
                    if let d = r.detail {
                        Text(d).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    }
                }
            }
            if let at = p.observedAt {
                Text(L10n.t("usage.updated", clock(at))).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
            }
        }
    }
}
