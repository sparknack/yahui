#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import SwiftUI
import UIKit

/// A tab's column (docs/01-overview/01.08 › Phone): one Liquid Glass capsule per choice, risen
/// above the tab bar at the tab's item, inside the bar's margins (`TabColumnPlace`); the shown
/// choice highlighted. Where the system stands the tab bar on a side of the screen, the column
/// stands beside the item instead, in the content, at the item's height. The Groups tab's lists the
/// groups in the projection's order (an offline store's marked); the Needs you tab's, Needs you and
/// Recent. A capsule shows its choice; a tap beside the column (the tab bar aside) takes it down.
/// Reduce Motion: it fades (HomeTabs, `popupTransition`).
struct TabColumn: View {
    struct Item: Identifiable {
        var id: String
        var name: String
        /// The accessibility identifier's last part (the group's name; the list's raw value).
        var key: String
        var offline = false
    }

    let items: [Item]
    let current: String?
    /// The accessibility identifiers' first part: `groups` (`groups.picker`, `groups.pick.<name>`,
    /// `groups.outside`), `needs`.
    let prefix: String
    /// The status slot rides above the tab bar: the column rises above it too.
    let lifted: Bool
    /// The tab's item in window coordinates, read from the tab bar (`TabItemCenter`).
    let anchor: TabColumnPlace.Item?
    /// Until the tab bar is read: the item's centre as a part of the bar's capsule (`tabCenter`).
    let slot: CGFloat
    /// The bar under the column: iOS 26's floating tab bar; 0 in the iPad's sidebar, where the
    /// column stands on the list's foot, above the sidebar's own bar.
    var barHeight: CGFloat = TabColumn.bar
    /// The bar's capsule's margin from the edges: the column keeps it too (`TabColumnPlace.center`).
    var margin: CGFloat = TabColumnPlace.barMargin
    let pick: (String) -> Void
    let close: () -> Void
    /// The capsules' size, read from the column.
    @State private var size: CGSize = .zero
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// iOS 26's floating tab bar over the bottom safe area, and the status slot above it.
    static let bar: CGFloat = 62
    static let accessory: CGFloat = 56
    static let capsule: CGFloat = 48
    static let spacing: CGFloat = 8
    /// Taller than this, the column scrolls.
    static let tallest: CGFloat = 420
    /// How far a capsule's glass shadow reaches past it.
    static let shadow: CGFloat = 24
    /// The Groups item: the fourth of four equal slots; Needs you: the first.
    static let groupsSlot: CGFloat = 3.5 / 4
    static let needsSlot: CGFloat = 0.5 / 4

    /// The bar is on a side of the screen: the column stands beside its item.
    static func onSide(_ anchor: TabColumnPlace.Item?) -> Bool { anchor?.onSide == true }

    var body: some View {
        GeometryReader { geo in
            let frame = geo.frame(in: .global)
            if let anchor, anchor.onSide {
                // The bar's side of the content, and the room the bar takes of this container there (none where the
                // bar is in the safe area's inset, beside the container).
                let right = anchor.bar.midX > frame.midX
                let room = max(0, right ? frame.maxX - anchor.bar.minX : anchor.bar.maxX - frame.minX)
                ZStack(alignment: right ? .topTrailing : .topLeading) {
                    // Beside the column, not over the tab bar: a tap on another tab goes to the bar.
                    Color.clear.contentShape(Rectangle())
                        .onTapGesture { animate(close) }
                        .padding(right ? .trailing : .leading, room)
                        .accessibilityHidden(true)
                        .accessibilityIdentifier("\(prefix).outside")
                    column
                        .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
                        .offset(y: middle(beside: anchor, in: frame) - size.height / 2)
                        .padding(right ? .trailing : .leading, room + Self.spacing)
                }
            } else {
                ZStack(alignment: .bottom) {
                    // Beside the column, not over the tab bar: a tap on another tab goes to the bar.
                    Color.clear.contentShape(Rectangle())
                        .onTapGesture { animate(close) }
                        .padding(.bottom, barHeight)
                        .accessibilityHidden(true)
                        .accessibilityIdentifier("\(prefix).outside")
                    column
                        .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
                        .offset(x: center(in: geo) - geo.size.width / 2)
                        .padding(.bottom, barHeight + Self.spacing + (lifted ? Self.accessory : 0))
                }
            }
        }
    }

    /// The column's centre from the container's leading edge: over the item, inside the edges by `margin`.
    private func center(in geo: GeometryProxy) -> CGFloat {
        let item = anchor.map { $0.frame.midX - geo.frame(in: .global).minX }
            ?? TabColumnPlace.tabCenter(width: geo.size.width, slot: slot)
        return TabColumnPlace.center(item: item, width: size.width, container: geo.size.width, margin: margin)
    }

    /// Beside a bar on a side: the column's middle from the container's top, at the item's height, inside the
    /// container's top and bottom.
    private func middle(beside item: TabColumnPlace.Item, in frame: CGRect) -> CGFloat {
        TabColumnPlace.center(item: item.frame.midY - frame.minY, width: size.height, container: frame.height,
                              margin: TabColumnPlace.sideMargin)
    }

    private var column: some View {
        let n = CGFloat(items.count)
        let height = n * Self.capsule + (n - 1) * Self.spacing + 4
        return Group {
            if height <= Self.tallest {
                // No scroll view while it fits: a scroll view clips to its bounds, and the capsules' shadows cut
                // there are drawn as a plate behind them.
                capsules
            } else {
                // Room for the shadows inside the clip at the sides; the column still as wide as its capsules.
                ScrollView { capsules.padding(.horizontal, Self.shadow) }
                    .scrollBounceBehavior(.basedOnSize)
                    .scrollIndicators(.hidden)
                    .frame(height: Self.tallest)
                    .padding(.horizontal, -Self.shadow)
            }
        }
        .fixedSize(horizontal: true, vertical: false)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("\(prefix).picker")
    }

    private var capsules: some View {
        GlassEffectContainer(spacing: Self.spacing) {
            VStack(spacing: Self.spacing) {
                ForEach(items) { item in
                    Button { animate { pick(item.id) } } label: { face(item) }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("\(prefix).pick.\(item.key)")
                        .accessibilityValue(item.id == current ? "current" : "")
                        .accessibilityAddTraits(item.id == current ? .isSelected : [])
                }
            }
            .padding(.vertical, 2)
        }
    }

    private func face(_ item: Item) -> some View {
        let on = item.id == current
        return HStack(spacing: 8) {
            Text(item.name)
                .font(.body.weight(on ? .semibold : .regular))
                .foregroundStyle(on ? theme.color(.link) : theme.color(.text))
                .lineLimit(1)
                .frame(maxWidth: 200)
            if item.offline {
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

    private func animate(_ change: () -> Void) {
        withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), change)
    }
}

extension TabColumn {
    /// The Groups tab's column: the groups, the shown one `current`.
    static func groups(env: PhoneEnvironment, groups: [SidebarGroupRow], current: String?, lifted: Bool, anchor: TabColumnPlace.Item?,
                       barHeight: CGFloat = TabColumn.bar, margin: CGFloat = TabColumnPlace.barMargin) -> TabColumn {
        TabColumn(items: groups.map { Item(id: $0.id, name: $0.name, key: $0.name, offline: $0.offline) }, current: current,
                  prefix: "groups", lifted: lifted, anchor: anchor, slot: groupsSlot, barHeight: barHeight, margin: margin,
                  pick: { env.nav.chooseGroup($0) }, close: { env.nav.groupPickerOpen = false })
    }

    /// The Needs you tab's column: Needs you and Recent, the listed one current.
    static func needs(env: PhoneEnvironment, lifted: Bool, anchor: TabColumnPlace.Item?, barHeight: CGFloat = TabColumn.bar,
                      margin: CGFloat = TabColumnPlace.barMargin) -> TabColumn {
        TabColumn(items: NeedsList.allCases.map { Item(id: $0.rawValue, name: $0.title, key: $0.rawValue) },
                  current: env.nav.needs.rawValue, prefix: "needs", lifted: lifted, anchor: anchor, slot: needsSlot,
                  barHeight: barHeight, margin: margin,
                  pick: { NeedsList(rawValue: $0).map(env.nav.chooseNeeds) }, close: { env.nav.needsPickerOpen = false })
    }
}

/// The tab bar item titled `item` and its bar, in window coordinates, from the UIKit tab bar
/// controller the TabView runs on (reached as `TabBarAlongsideBack` reaches it): the item's own
/// view, found by its accessibility label; nil when the bar has none (GroupPicker's estimate).
/// Placed in the Groups and Needs you tabs, so each column stands over its real item.
struct TabItemCenter: UIViewControllerRepresentable {
    let item: String
    let report: (TabColumnPlace.Item?) -> Void

    func makeUIViewController(context: Context) -> Probe { Probe() }
    func updateUIViewController(_ probe: Probe, context: Context) {
        probe.item = item
        probe.report = report
        probe.measure()
    }

    /// The first visible view under `v` (depth first) that reads as `label`; `control`: a control only (a button,
    /// not a title that says the same).
    static func view(labelled label: String, in v: UIView, control: Bool = false) -> UIView? {
        for s in v.subviews where !s.isHidden && s.alpha > 0 {
            if s.accessibilityLabel == label, s.bounds.width > 0, !control || s is UIControl { return s }
            if let found = view(labelled: label, in: s, control: control) { return found }
        }
        return nil
    }

    /// The item's view: in the bar, or, where the system stands the bar on a side of the screen and draws its
    /// items outside the bar's own view, the window's button so labelled, where it lies in the bar's frame.
    static func item(labelled label: String, bar: UITabBar, window: UIWindow) -> UIView? {
        if let inBar = view(labelled: label, in: bar) { return inBar }
        guard bar.bounds.height > bar.bounds.width, let button = view(labelled: label, in: window, control: true) else { return nil }
        let frame = button.convert(button.bounds, to: window)
        return bar.convert(bar.bounds, to: window).insetBy(dx: -frame.width, dy: 0).intersects(frame) ? button : nil
    }

    private static func tabBar(in vc: UIViewController?) -> UITabBar? {
        guard let vc else { return nil }
        if let t = vc as? UITabBarController { return t.tabBar }
        for c in vc.children { if let b = tabBar(in: c) { return b } }
        return nil
    }

    final class Probe: UIViewController {
        var item = ""
        var report: (TabColumnPlace.Item?) -> Void = { _ in }
        private var last: TabColumnPlace.Item??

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
            let place = TabItemCenter.item(labelled: item, bar: bar, window: window).map {
                TabColumnPlace.Item(frame: $0.convert($0.bounds, to: window), bar: bar.convert(bar.bounds, to: window))
            }
            guard last != .some(place) else { return }
            last = .some(place)
            // Not inside SwiftUI's update: the picker reads it on the next one.
            DispatchQueue.main.async { [report] in report(place) }
        }
    }
}
#endif
