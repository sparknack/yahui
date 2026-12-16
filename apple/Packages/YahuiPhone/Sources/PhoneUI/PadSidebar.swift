#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ShellUI
import SwiftUI

/// Home in the window's sidebar card (iPad at regular width, the iPhone Duo laid flat): the
/// iPhone's lists, rows and search (`HomeStack`), the status slot, then Home's tab bar capsule at
/// the foot with Settings as the round button at its trailing end. A workspace opens in the window
/// beside it, and its row stays marked.
struct PadSidebar: View {
    let env: PhoneEnvironment
    let openSettings: () -> Void
    /// Each list's search text.
    @State private var search: [HomeTab: String] = [:]
    @State private var showConnection = false
    /// The Groups item's centre in the bar, window coordinates.
    @State private var groupsX: CGFloat?
    @Environment(\.sidebarOverlays) private var overlays
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let nav = env.nav
        let model = env.model
        let groups = env.tabGroups
        let grouped = model.preferences.groupProjects
        let tab = nav.sidebarTab(grouped: grouped, groups: groups.map(\.id))
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let status = StatusSlot(env: env, slot: slot) { showConnection = true }
        let needs = NeedsYou.count(model: model)
        VStack(spacing: 8) {
            HomeStack(env: env, tab: tab, path: Binding(get: { nav.sidebarPath(for: tab) }, set: { nav.setPath($0, for: tab) }),
                      search: Binding(get: { search[tab] ?? "" }, set: { search[tab] = $0 })) { EmptyView() }
                // Each tab its own stack, as in the iPhone's tab bar.
                .id(tab)
                // A column as narrow as an iPhone: the list, its search field and bar as there.
                .environment(\.horizontalSizeClass, .compact)
                // The Groups tab's column, from the bar up.
                .overlay {
                    ZStack {
                        if nav.groupPickerOpen, !groups.isEmpty {
                            GroupPicker(env: env, groups: groups, current: HomeModel.chosenGroup(model: model, group: nav.group)?.id,
                                        lifted: false, anchor: groupsX, barHeight: 0)
                                .transition(popupTransition(.bottom, reduceMotion: reduceMotion))
                        }
                    }
                    .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), value: nav.groupPickerOpen)
                }
            if status.shows {
                status.padding(.horizontal, 8).glassEffect(.regular, in: Capsule()).padding(.horizontal, 12)
            }
            HomeTabBar(tabs: nav.barTabs(grouped: grouped, groups: groups.map(\.id)), shown: tab, needs: needs,
                       tap: { nav.tapTab($0) }, settings: openSettings, groupsX: { groupsX = $0 })
                .padding([.horizontal, .bottom], 12)
        }
        .environment(\.homeSidebarPick, HomeSidebarPick(open: { [env, overlays] row, ref in
            Self.open(row, ref, env: env, overlays: overlays)
        }, isPicked: { row in
            HomeModel.isPicked(row, selectedWorkspace: model.window.selectedWorkspace, selectedRowId: model.window.selectedRowId)
        }))
        .sheet(isPresented: $showConnection) { ConnectionSheet(env: env) }
        // A workspace's new name from a row's menu (the window presents the other dialogs).
        .modifier(HomeDialogs(env: env, phone: false))
        .onChange(of: grouped, initial: true) { _, on in nav.followProjects(grouped: on) }
    }

    /// A workspace row picked: the window shows it. A Needs-you row goes to the request: its
    /// agent's tab, the pane unfolded and focused (`AppModel.select(rowId:)`), as on iPhone.
    private static func open(_ row: HomeRow, _ ref: WorkspaceRef, env: PhoneEnvironment, overlays: Bool) {
        let model = env.model
        if let agent = HomeModel.needsAgent(row.id), model.sidebar.tree.row(agent) != nil {
            model.select(rowId: agent)
        }
        if model.window.selectedWorkspace != ref { model.select(workspace: ref) }
        // The iPhone's screens open on it after a fold, the one shown already picked again too.
        env.followWindow()
        model.focusArea = .panes
        if overlays { model.window.sidebarVisible = false }
    }
}

/// Home's tab bar in the sidebar: the lists in one glass capsule (symbol, name, the Needs you
/// badge), Settings the round glass button at its trailing end.
struct HomeTabBar: View {
    let tabs: [HomeTab]
    let shown: HomeTab
    let needs: Int
    let tap: (HomeTab) -> Void
    let settings: () -> Void
    let groupsX: (CGFloat) -> Void
    @Environment(\.theme) private var theme

    private static let height = DesignTokens.Layout.touchTarget + 8

    var body: some View {
        GlassEffectContainer(spacing: 8) {
            HStack(spacing: 8) {
                HStack(spacing: 0) {
                    ForEach(tabs, id: \.self) { item($0) }
                }
                .padding(.horizontal, 4)
                .frame(height: Self.height)
                .glassEffect(.regular.interactive(), in: Capsule())
                Button(action: settings) {
                    Image(systemName: HomeTab.settings.symbol)
                        .font(.system(size: 19, weight: .medium))
                        .foregroundStyle(theme.color(.text))
                        .frame(width: Self.height, height: Self.height)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .glassEffect(.regular.interactive(), in: Circle())
                .accessibilityLabel(HomeTab.settings.title)
                .accessibilityIdentifier("sidebar.settings")
            }
        }
    }

    private func item(_ t: HomeTab) -> some View {
        let on = t == shown
        return Button { tap(t) } label: {
            VStack(spacing: 2) {
                Image(systemName: t.symbol)
                    .font(.system(size: 17, weight: .medium))
                    .frame(height: 22)
                    .overlay(alignment: .topTrailing) {
                        if t == .needsYou, needs > 0 {
                            Text(verbatim: "\(needs)")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(.white)
                                .padding(.horizontal, 5)
                                .frame(minWidth: 17, minHeight: 17)
                                .background(Capsule().fill(theme.color(.danger)))
                                .offset(x: 10, y: -6)
                        }
                    }
                Text(t.title)
                    .font(.system(size: 10, weight: .medium))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .foregroundStyle(on ? theme.color(.link) : theme.color(.text))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("sidebar.tab.\(t.rawValue)")
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityValue(t == .needsYou ? HomeModel.needsYouValue(needs) ?? "" : "")
        .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).midX } action: { x in
            if t == .groups { groupsX(x) }
        }
    }
}
#endif
