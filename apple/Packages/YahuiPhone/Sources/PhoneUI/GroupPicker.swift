#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import SwiftUI
import UIKit

/// The Groups tab's column (docs/01-overview/01.08 › Phone): one Liquid Glass
/// capsule per group in the projection's order, risen above the tab bar at the
/// Groups item; the shown group highlighted, an offline store's groups marked.
/// A capsule shows its group; a tap beside the column (the tab bar aside)
/// takes it down. Reduce Motion: it fades (HomeTabs, `popupTransition`).
struct GroupPicker: View {
    let env: PhoneEnvironment
    let groups: [SidebarGroupRow]
    let current: String?
    /// The status slot rides above the tab bar: the column rises above it too.
    let lifted: Bool
    /// The Groups item's centre in window coordinates, read from the tab bar (`TabItemCenter`).
    let anchor: CGFloat?
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// iOS 26's floating tab bar over the bottom safe area, and the status slot above it.
    static let bar: CGFloat = 62
    static let accessory: CGFloat = 56
    static let capsule: CGFloat = 48
    static let spacing: CGFloat = 8

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .bottom) {
                // Beside the column, not over the tab bar: a tap on another tab goes to the bar.
                Color.clear.contentShape(Rectangle())
                    .onTapGesture { close() }
                    .padding(.bottom, Self.bar)
                    .accessibilityHidden(true)
                    .accessibilityIdentifier("groups.outside")
                column
                    .offset(x: (anchor.map { $0 - geo.frame(in: .global).minX } ?? Self.tabCenter(width: geo.size.width)) - geo.size.width / 2)
                    .padding(.bottom, Self.bar + Self.spacing + (lifted ? Self.accessory : 0))
            }
        }
    }

    /// Until the tab bar is read: the Groups item's centre in iOS 26's bar, the fourth of four
    /// equal slots in the capsule from the leading margin to the detached Settings circle.
    static func tabCenter(width: CGFloat) -> CGFloat {
        let margin: CGFloat = 21, circle: CGFloat = 62, gap: CGFloat = 12
        return margin + (width - margin * 2 - circle - gap) * 3.5 / 4
    }

    private var column: some View {
        let n = CGFloat(groups.count)
        return ScrollView {
            GlassEffectContainer(spacing: Self.spacing) {
                VStack(spacing: Self.spacing) {
                    ForEach(groups) { g in
                        Button { pick(g) } label: { face(g) }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("groups.pick.\(g.name)")
                            .accessibilityValue(g.id == current ? "current" : "")
                            .accessibilityAddTraits(g.id == current ? .isSelected : [])
                    }
                }
                .padding(.vertical, 2)
            }
        }
        .scrollBounceBehavior(.basedOnSize)
        .scrollIndicators(.hidden)
        .frame(height: min(n * Self.capsule + (n - 1) * Self.spacing + 4, 420))
        .fixedSize(horizontal: true, vertical: false)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("groups.picker")
    }

    private func face(_ g: SidebarGroupRow) -> some View {
        let on = g.id == current
        return HStack(spacing: 8) {
            Text(g.name)
                .font(.body.weight(on ? .semibold : .regular))
                .foregroundStyle(on ? theme.color(.link) : theme.color(.text))
                .lineLimit(1)
                .frame(maxWidth: 200)
            if g.offline {
                Image(systemName: "wifi.slash")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .accessibilityLabel(PL10n.t("home.groupOffline"))
            }
        }
        .padding(.horizontal, 20)
        .frame(minWidth: 120, minHeight: Self.capsule)
        .contentShape(Capsule())
        .glassEffect(on ? .regular.tint(theme.color(.link).opacity(0.25)).interactive() : .regular.interactive(), in: Capsule())
    }

    private func pick(_ g: SidebarGroupRow) {
        withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3)) { env.nav.chooseGroup(g.id) }
    }

    private func close() {
        withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3)) { env.nav.groupPickerOpen = false }
    }
}
/// The centre of the tab bar item titled `item`, in window coordinates, from the UIKit tab bar
/// controller the TabView runs on (reached as `TabBarAlongsideBack` reaches it): the item's own
/// view, found by its accessibility label; nil when the bar has none (GroupPicker's estimate).
/// Placed in the Groups tab, so the column stands over the real Groups item.
struct TabItemCenter: UIViewControllerRepresentable {
    let item: String
    let report: (CGFloat?) -> Void

    func makeUIViewController(context: Context) -> Probe { Probe() }
    func updateUIViewController(_ probe: Probe, context: Context) {
        probe.item = item
        probe.report = report
        probe.measure()
    }

    /// The first visible view under `v` (depth first) that reads as `label`.
    static func view(labelled label: String, in v: UIView) -> UIView? {
        for s in v.subviews where !s.isHidden && s.alpha > 0 {
            if s.accessibilityLabel == label, s.bounds.width > 0 { return s }
            if let found = view(labelled: label, in: s) { return found }
        }
        return nil
    }

    private static func tabBar(in vc: UIViewController?) -> UITabBar? {
        guard let vc else { return nil }
        if let t = vc as? UITabBarController { return t.tabBar }
        for c in vc.children { if let b = tabBar(in: c) { return b } }
        return nil
    }

    final class Probe: UIViewController {
        var item = ""
        var report: (CGFloat?) -> Void = { _ in }
        private var last: CGFloat??

        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            measure()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            measure()
        }

        func measure() {
            guard let window = view.window,
                  let bar = tabBarController?.tabBar ?? TabItemCenter.tabBar(in: window.rootViewController)
            else { return }
            let x = TabItemCenter.view(labelled: item, in: bar).map { $0.convert(CGPoint(x: $0.bounds.midX, y: 0), to: window).x }
            guard last != .some(x) else { return }
            last = .some(x)
            // Not inside SwiftUI's update: the picker reads it on the next one.
            DispatchQueue.main.async { [report] in report(x) }
        }
    }
}
#endif
