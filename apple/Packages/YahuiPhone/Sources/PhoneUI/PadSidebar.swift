#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ShellUI
import SwiftUI

/// Home in the window's sidebar card (iPad at regular width, the iPhone Duo laid flat): the
/// iPhone's lists, rows and search (`HomeStack`, one search text for every list), the status slot, then
/// Home's tab bar capsule at the foot with Settings as the round button at its trailing end. A workspace
/// opens in the window beside it, and its row stays marked. With a hardware keyboard, ↓ ↑ in the search
/// field move a highlight through the hits, Return opens it, Esc clears the text, then leaves the field.
struct PadSidebar: View {
    let env: PhoneEnvironment
    let openSettings: () -> Void
    @State private var showConnection = false
    /// The Groups item's centre in the bar, window coordinates.
    @State private var groupsX: CGFloat?
    /// The Needs you item's centre in the bar, window coordinates.
    @State private var needsX: CGFloat?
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
                      search: Binding(get: { nav.search }, set: { nav.search = $0 })) { EmptyView() }
                // Each tab its own stack, as in the iPhone's tab bar.
                .id(tab)
                // A column as narrow as an iPhone: the list, its search field and bar as there.
                .environment(\.horizontalSizeClass, .compact)
                // The Groups and Needs you tabs' columns, from the bar up.
                .overlay {
                    ZStack {
                        if nav.groupPickerOpen, !groups.isEmpty {
                            TabColumn.groups(env: env, groups: groups, current: HomeModel.chosenGroup(model: model, group: nav.group)?.id,
                                             lifted: false, anchor: groupsX, barHeight: 0, margin: HomeTabBar.margin)
                                .transition(popupTransition(.bottom, reduceMotion: reduceMotion))
                        }
                        if nav.needsPickerOpen {
                            TabColumn.needs(env: env, lifted: false, anchor: needsX, barHeight: 0, margin: HomeTabBar.margin)
                                .transition(popupTransition(.bottom, reduceMotion: reduceMotion))
                        }
                    }
                    .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), value: nav.groupPickerOpen)
                    .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), value: nav.needsPickerOpen)
                }
            if status.shows {
                status.padding(.horizontal, 8).glassEffect(.regular, in: Capsule()).padding(.horizontal, 12)
            }
            HomeTabBar(tabs: nav.barTabs(grouped: grouped, groups: groups.map(\.id)), shown: tab, needs: needs, needsList: nav.needs,
                       tap: { nav.tapTab($0) }, settings: openSettings, groupsX: { groupsX = $0 }, needsX: { needsX = $0 })
                .padding([.horizontal, .bottom], HomeTabBar.margin)
        }
        .environment(\.homeSidebarPick, pick)
        .sheet(isPresented: $showConnection) { ConnectionSheet(env: env) }
        // A workspace's new name from a row's menu (the window presents the other dialogs).
        .modifier(HomeDialogs(env: env, phone: false))
        .onChange(of: grouped, initial: true) { _, on in nav.followProjects(grouped: on) }
        // The search field's list keys while it has the keyboard (a hardware keyboard).
        .onChange(of: nav.searchFocused, initial: true) { _, focused in listKeys(focused) }
        .onDisappear { PadKeyMonitor.fieldKeys = nil }
    }

    private var pick: HomeSidebarPick {
        let model = env.model
        return HomeSidebarPick(open: { [env, overlays] row, ref in
            Self.open(row, ref, env: env, overlays: overlays)
        }, isPicked: { row in
            guard case .workspace(let ref) = row.kind else { return false }
            if let agent = HomeModel.needsAgent(row.id) { return model.window[selected: agent] }
            return model.window[picked: ref]
        }, openHit: { [env, overlays] hit in
            Self.open(hit, env: env, overlays: overlays)
        }, submit: { [env, overlays] in
            _ = Self.key(.enter, env: env, overlays: overlays)
        })
    }

    private func listKeys(_ focused: Bool) {
        guard focused else { PadKeyMonitor.fieldKeys = nil; return }
        let env = env, overlays = overlays
        PadKeyMonitor.fieldKeys = { key in Self.key(key, env: env, overlays: overlays) }
    }

    /// A hit picked: a workspace, tab or pane shows in the window (`AppModel.open`, into Back / Forward as any jump)
    /// as a row picked here does; a terminal in no pane opens in the peek; a machine, project or group shows its
    /// list here (`PhoneNavigation.open`).
    private static func open(_ hit: SearchHit, env: PhoneEnvironment, overlays: Bool) {
        let model = env.model
        guard env.nav.open(hit, model: model, opensPanes: false)?.workspace != nil else { return }
        model.open(hit)
        env.followWindow()
        if overlays { model.window.sidebarVisible = false }
    }

    /// A list key in the search field (`PhoneNavigation.searchKey`): a hit opened takes the keyboard out of the field.
    private static func key(_ k: PadKeyMonitor.FieldKey, env: PhoneEnvironment, overlays: Bool) -> Bool {
        let nav = env.nav
        let hits = HomeContent.searches(nav.search) ? env.model.search(nav.search) : []
        let key: HomeSearchKey = switch k {
        case .up: .up
        case .down: .down
        case .enter: .open
        case .escape: .cancel
        }
        let r = nav.searchKey(key, ids: hits.map(\.id))
        if let id = r.open, let hit = hits.first(where: { $0.id == id }) {
            nav.searchFocused = false
            open(hit, env: env, overlays: overlays)
        }
        return r.taken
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
/// badge; the Needs you item named and drawn as what it lists), Settings the round glass button at
/// its trailing end.
struct HomeTabBar: View {
    let tabs: [HomeTab]
    let shown: HomeTab
    let needs: Int
    let needsList: NeedsList
    let tap: (HomeTab) -> Void
    let settings: () -> Void
    let groupsX: (CGFloat) -> Void
    let needsX: (CGFloat) -> Void
    @Environment(\.theme) private var theme

    private static let height = DesignTokens.Layout.touchTarget + 8
    /// Its margin from the sidebar card's edges (the tab columns keep it too).
    static let margin: CGFloat = 12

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
                Image(systemName: t == .needsYou ? needsList.symbol : t.symbol)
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
                Text(t == .needsYou ? needsList.title : t.title)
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
            if t == .needsYou { needsX(x) }
        }
    }
}
#endif
