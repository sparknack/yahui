#if os(iOS)
import UIKit
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import PhoneState
import SharedUI
import ShellUI
import SwiftUI

/// Home (the HIG's tab bar): All (the projects on several machines and every machine, as the Mac sidebar's All
/// without its agents), Needs you (every agent in its group, Active, Done, Idle; or Recent, chosen in its column), Projects (while projects are grouped across
/// machines), Machines and Groups (while there is a Workspace Group). Settings is the gear at the top trailing corner
/// of the lists, presented as a sheet. Each tab keeps its own stack (a list, then a workspace's panes). Above a list
/// only the search field, pulled down from the top as in the system's lists: one text for every tab, which searches
/// everything. The status slot (Network debug, or the connection pill when there is a problem) rides above the tab bar.
struct HomeTabs: View {
    let env: PhoneEnvironment
    /// The Groups item in the tab bar, window coordinates (`TabItemCenter`).
    @State private var groupsItem: TabColumnPlace.Item?
    /// The Needs you item in the tab bar, window coordinates.
    @State private var needsItem: TabColumnPlace.Item?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let nav = env.nav
        let model = env.model
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let status = StatusSlot(env: env, slot: slot) { env.connectionShown = true }
        let needs = NeedsYou.count(model: model)
        let needsValue = HomeModel.needsYouValue(needs)
        let groups = env.tabGroups
        // Through `tapTab`: a tap on the shown tab sets it again, which is how a second tap on Groups or Needs you
        // reaches its column.
        TabView(selection: Binding(get: { nav.tab }, set: { nav.tapTab($0) })) {
            Tab(HomeTab.all.title, systemImage: HomeTab.all.symbol, value: HomeTab.all) {
                stack(.all, status: status)
            }
            // The item shows what the tab lists: Needs you or Recent.
            Tab(nav.needs.title, systemImage: nav.needs.symbol, value: HomeTab.needsYou) {
                stack(.needsYou, status: status)
                    .background(TabItemCenter(item: nav.needs.title) { needsItem = $0 }
                        .frame(width: 0, height: 0).accessibilityHidden(true))
            }
            .badge(needs)
            // iOS 26's tab bar draws the badge without saying it: the tab says it itself.
            .accessibilityValue(needsValue ?? "", isEnabled: needsValue != nil)
            if nav.showsProjectsTab(grouped: model.preferences.groupProjects) {
                Tab(HomeTab.projects.title, systemImage: HomeTab.projects.symbol, value: HomeTab.projects) {
                    stack(.projects, status: status)
                }
            }
            Tab(HomeTab.machines.title, systemImage: HomeTab.machines.symbol, value: HomeTab.machines) {
                stack(.machines, status: status)
            }
            if nav.showsGroupsTab(groups: groups.map(\.id)) {
                Tab(HomeTab.groups.title, systemImage: HomeTab.groups.symbol, value: HomeTab.groups) {
                    stack(.groups, status: status)
                        // Where the Groups item is in the bar: the column stands over it.
                        .background(TabItemCenter(item: HomeTab.groups.title) { groupsItem = $0 }
                            .frame(width: 0, height: 0).accessibilityHidden(true))
                }
            }
        }
        // Not over a workspace's panes: the pane screen shows its machine's state itself.
        .statusAccessory(status.shows && nav.showsHomeStatus) { status }
        // The Groups and Needs you tabs' columns, from the tab bar up (a bar on a side of the screen: from it
        // into the content).
        .overlay {
            ZStack {
                if nav.groupPickerOpen, !groups.isEmpty {
                    TabColumn.groups(env: env, groups: groups, current: HomeModel.chosenGroup(model: model, group: nav.group)?.id,
                                     lifted: status.shows && nav.showsHomeStatus, anchor: groupsItem)
                        .transition(popupTransition(columnEdge(groupsItem), reduceMotion: reduceMotion))
                }
                if nav.needsPickerOpen {
                    TabColumn.needs(env: env, lifted: status.shows && nav.showsHomeStatus, anchor: needsItem)
                        .transition(popupTransition(columnEdge(needsItem), reduceMotion: reduceMotion))
                }
            }
            .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), value: nav.groupPickerOpen)
            .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), value: nav.needsPickerOpen)
        }
        // The sheets over Home are shown by the environment's word, as the window's are: one up when the layouts
        // change places stays up.
        .sheet(isPresented: Binding(get: { env.connectionShown }, set: { env.connectionShown = $0 })) { ConnectionSheet(env: env) }
        // The lists' gear (and a tap on the usage widget): Settings over Home.
        .sheet(isPresented: Binding(get: { env.settingsShown }, set: { env.settingsShown = $0 })) { SettingsView(env: env) }
        // Pair, where no invite is kept (each list's own button).
        .sheet(isPresented: Binding(get: { env.pairingShown }, set: { env.pairingShown = $0 })) { PairingView(env: env) }
        // What Home's row actions and New Workspace… open.
        .modifier(HomeDialogs(env: env, phone: true))
        .onChange(of: model.preferences.groupProjects, initial: true) { _, on in nav.followProjects(grouped: on) }
        // A workspace made or opened from Home (or a notice's Show) opens, as the iPad's window follows it.
        .onChange(of: model.window.openRequest) { _, r in if let r { nav.followWindow(r.workspace, sidebarTab: env.sidebarTab) } }
    }

    /// The edge a tab's column comes from: the bar's (the bottom; a bar on a side: the trailing edge).
    private func columnEdge(_ item: TabColumnPlace.Item?) -> UnitPoint { TabColumn.onSide(item) ? .trailing : .bottom }

    private func stack(_ tab: HomeTab, status: StatusSlot) -> some View {
        HomeStack(env: env, tab: tab, path: Binding(get: { env.nav.path(for: tab) }, set: { env.nav.setPath($0, for: tab) }),
                  search: Binding(get: { env.nav.search }, set: { env.nav.search = $0 }), foot: foot(status))
    }

    /// iOS 26.0 has no bottom accessory that comes and goes: the slot sits at the list's foot while it shows.
    private func foot(_ status: StatusSlot) -> AnyView? {
        if #available(iOS 26.1, *) { return nil }
        return status.shows ? AnyView(status.padding(.horizontal, 8).glassEffect(.regular, in: Capsule())) : nil
    }
}

extension HomeTab {
    /// The tab's name in the tab bar.
    var title: String {
        switch self {
        case .all: L10n.t("sidebar.filter.all")
        case .needsYou: PL10n.t("home.needsYou")
        case .projects: L10n.t("sidebar.section.projects")
        case .machines: L10n.t("sidebar.section.machines")
        case .groups: PL10n.t("home.groups")
        }
    }

    /// The tab's symbol in the tab bar.
    var symbol: String {
        switch self {
        case .all: "list.bullet"
        case .needsYou: "hand.raised.fill"
        case .projects: "folder.fill"
        case .machines: "desktopcomputer"
        case .groups: "square.stack.3d.up.fill"
        }
    }
}

extension NeedsList {
    /// Its name in the Needs you tab's column and on the tab's item.
    var title: String {
        switch self {
        case .needsYou: HomeTab.needsYou.title
        case .recent: PL10n.t("home.recent")
        }
    }

    /// Its symbol on the tab's item.
    var symbol: String {
        switch self {
        case .needsYou: HomeTab.needsYou.symbol
        case .recent: "clock"
        }
    }
}

/// One Home tab's navigation stack: its list with Home's search field pulled down from the top, then
/// a group's list. On iPhone a workspace's panes are pushed on it too; in the iPad's sidebar a
/// workspace opens beside it (`HomeSidebarPick`), so only lists are pushed there, and the filter chips
/// (`HomeChipsRow`) ride under the search field.
struct HomeStack: View {
    let env: PhoneEnvironment
    let tab: HomeTab
    @Binding var path: [PhoneRoute]
    @Binding var search: String
    /// Under the list (iOS 26.0's status slot on iPhone, while it shows); nil: nothing.
    var foot: AnyView? = nil
    @Environment(\.homeSidebarPick) private var sidebarPick
    @FocusState private var fieldFocused: Bool

    var body: some View {
        NavigationStack(path: $path) {
            HomeList(env: env, tab: tab, search: search)
                // The sidebar: a column as narrow as an iPhone, its lists as there.
                .modifier(CompactColumn(on: sidebarPick != nil))
                // iPhone: the list's name large, on the line of the gear; the iPad's sidebar has no title.
                .navigationTitle(sidebarPick == nil ? title : "")
                .toolbarTitleDisplayMode(sidebarPick == nil ? .inlineLarge : .inline)
                // The stack's first screen has no way back, and says so: where the system stands its bar on a side,
                // the back button of a pane screen (whose own bar is hidden) stayed in that bar after the pop.
                .navigationBarBackButtonHidden(true)
                // The search field, always shown: under the title on iPhone; in the sidebar a field of its own at the
                // card's top (`SidebarSearchField`). It searches everything.
                // The keyboard's search key, and a hardware keyboard's Return when it reaches the field as that.
                .modifier(HomeSearchField(text: $search, focused: $fieldFocused, inSidebar: sidebarPick != nil) {
                    sidebarPick?.submit()
                })
                // Above the list, not over it and not in a bar: the list's room begins under the chips, so no row is
                // drawn under the field or the chips (a bar's container took every tap from the rows under it).
                .modifier(SidebarTop(on: sidebarPick != nil) {
                    SidebarSearchField(text: $search, focused: $fieldFocused) { sidebarPick?.submit() }
                    HomeChipsRow(env: env)
                })
                // Only with a foot: an empty inset makes the list's bottom safe area as high as the list itself, and
                // the list would scroll on past its last row.
                .modifier(ListFoot(foot: foot))
                .navigationDestination(for: PhoneRoute.self) { route in
                    Group {
                        switch route {
                        case let .group(rowId, title): GroupView(env: env, rowId: rowId, title: title)
                        case .workspace(let ref): PaneScreen(env: env, ref: ref)
                        }
                    }
                    .modifier(CompactColumn(on: sidebarPick != nil))
                    // Also from the pushed screens: a stack restored at a start shows its last screen, and the
                    // list under it is not laid out (nor its hook made) until it is shown.
                    .background(InteractivePop().frame(width: 0, height: 0).accessibilityHidden(true))
                }
                // The system's back swipe from the left edge also on screens without the navigation bar.
                .background(InteractivePop().frame(width: 0, height: 0).accessibilityHidden(true))
                // On the way back from a pane screen the tab bar comes in with the list, not after it, and the
                // list keeps the bar's room meanwhile (iPhone: the iPad's sidebar has no tab bar).
                .background { if sidebarPick == nil { TabBarAlongsideBack().ignoresSafeArea().accessibilityHidden(true) } }
        }
        // In the iPad's sidebar (one stack on screen) the field's focus and the navigation's follow each other: the
        // Search command puts the keyboard in the field, Esc in an empty field takes it out.
        .onChange(of: fieldFocused) { _, f in if sidebarPick != nil, env.nav.searchFocused != f { env.nav.searchFocused = f } }
        .onChange(of: env.nav.searchFocused, initial: true) { _, f in if sidebarPick != nil, fieldFocused != f { fieldFocused = f } }
    }

    /// The iPhone's title: the tab's name (the Needs you tab's list, Recent or Needs you; the Groups tab's group).
    private var title: String {
        switch tab {
        case .needsYou: env.nav.needs.title
        case .groups: HomeModel.chosenGroup(model: env.model, group: env.nav.group)?.name ?? tab.title
        default: tab.title
        }
    }
}

/// The system's search field on iPhone Home's list, under the title. The sidebar's list has no bar and no system field:
/// it shows `SidebarSearchField` itself: the system's field in a bar's row leaves a passthrough interaction in the window
/// when it gives up the keyboard, and that interaction takes the next touch anywhere in the window.
private struct HomeSearchField: ViewModifier {
    @Binding var text: String
    var focused: FocusState<Bool>.Binding
    let inSidebar: Bool
    let submit: () -> Void

    func body(content: Content) -> some View {
        if inSidebar {
            content.toolbar(.hidden, for: .navigationBar)
        } else {
            content
                .searchable(text: $text, placement: .navigationBarDrawer(displayMode: .always), prompt: L10n.t("search.field"))
                .searchFocused(focused)
                .onSubmit(of: .search, submit)
        }
    }
}

/// The sidebar's search field: the system field's look, at the card's top, over the filter chips, after the window
/// controls when they are in that corner.
private struct SidebarSearchField: View {
    @Binding var text: String
    var focused: FocusState<Bool>.Binding
    let submit: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField(L10n.t("search.field"), text: $text)
                .focused(focused)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.search)
                .onSubmit(submit)
                .accessibilityIdentifier("sidebar.search")
            if !text.isEmpty {
                Button { text = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                    .buttonStyle(.plain)
                    .accessibilityLabel(L10n.t("sidebar.clearSearch"))
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 44)
        .background(Color(.tertiarySystemFill), in: Capsule())
        .contentShape(Capsule())
        .onTapGesture { focused.wrappedValue = true }
        // iPadOS's window controls (top leading): the field starts after them while they are in that corner.
        .containerCornerOffset(.leading, sizeToFit: true)
        .padding(.horizontal, 16)
        .padding(.top, 12)
        .padding(.bottom, 4)
    }
}

/// The list's foot under it, when there is one.
private struct ListFoot: ViewModifier {
    let foot: AnyView?

    func body(content: Content) -> some View {
        if let foot { content.safeAreaInset(edge: .bottom) { foot } } else { content }
    }
}

/// In the iPad's sidebar (`on`): `top` (the search field and the chips) stacked above the list, which takes the room
/// under it.
private struct SidebarTop<Top: View>: ViewModifier {
    let on: Bool
    @ViewBuilder let top: () -> Top

    func body(content: Content) -> some View {
        if on {
            VStack(spacing: 0) {
                top()
                content
            }
        } else {
            content
        }
    }
}

/// A header as a row of the list: drawn at its own height, on the rows' leading edge (a section header has the list's
/// own padding around it), flat on the list's ground, never moved.
private struct HeaderRowLook: ViewModifier {
    func body(content: Content) -> some View {
        content
            .listRowInsets(.vertical, 0)
            .listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
            .moveDisabled(true)
    }
}

/// The compact width class on a view in the iPad's sidebar (`on`).
private struct CompactColumn: ViewModifier {
    let on: Bool

    func body(content: Content) -> some View {
        if on { content.environment(\.horizontalSizeClass, .compact) } else { content }
    }
}

/// Home in the iPad's sidebar: a workspace row opens the workspace in the window beside the
/// sidebar instead of pushing its panes on Home's stack, and stays marked while it is shown.
struct HomeSidebarPick: Sendable {
    let open: @MainActor @Sendable (WorkspaceRef) -> Void
    /// An agent's pane (its Agents row, its workspace): the window shows it (`PhoneEnvironment.openAgent`).
    let openAgent: @MainActor @Sendable (String, WorkspaceRef) -> Void
    let isPicked: @MainActor @Sendable (HomeRow) -> Bool
    /// A search hit picked.
    let openHit: @MainActor @Sendable (SearchHit) -> Void
    /// The search field submitted (the keyboard's search key): the highlighted hit opens, as Return does.
    let submit: @MainActor @Sendable () -> Void
}

extension PhoneEnvironment {
    /// Goes to an agent's pane (`agent`: its row in the sidebar's Agents), as a Needs-you row and a pick of a row's coin
    /// do: in the iPad's sidebar (`pick`) the window shows the agent's workspace on its tab, the pane unfolded and
    /// focused; on iPhone the workspace's screen is pushed at that pane. False, nothing moving, when the agent has no
    /// pane here.
    @discardableResult func openAgent(_ agent: String, pick: HomeSidebarPick?) -> Bool {
        guard let row = model.sidebar.tree.row(agent), let t = row.terminalId,
              let at = model.agentPane(terminalId: t, machineId: row.machineId) else { return false }
        let ref = WorkspaceRef(machineId: at.machineId, workspaceId: at.workspaceId)
        if let pick {
            pick.openAgent(agent, ref)
        } else {
            HomeModel.focusAgent(model: model, rowId: agent)
            nav.openWorkspace(ref)
        }
        return true
    }
}

extension EnvironmentValues {
    /// Set by the iPad's sidebar (`PadSidebar`); nil on iPhone.
    @Entry var homeSidebarPick: HomeSidebarPick? = nil
    /// The iPhone's Home list has Reorder in its workspace rows' menus (`HomeReorder.offers`).
    @Entry var homeOffersReorder = false
    /// The iPad sidebar list's selection capsule moves within this space (`PickedRow`).
    @Entry var homeSelectionSpace: Namespace.ID? = nil
}

extension View {
    /// The status slot above the tab bar while it has something to show (iOS 26.1's bottom accessory).
    @ViewBuilder func statusAccessory<C: View>(_ shows: Bool, @ViewBuilder content: () -> C) -> some View {
        if #available(iOS 26.1, *) {
            tabViewBottomAccessory(isEnabled: shows, content: content)
        } else {
            self
        }
    }
}

/// The one status slot (design: Sidebar footer › iPhone): Network debug when
/// it is on; else the connection pill when there is a problem (tap: the
/// connection sheet); else nothing. `fills`: it takes the width it is given (above the tab bar); else its own (the
/// iPad sidebar's foot line).
struct StatusSlot: View {
    let env: PhoneEnvironment
    let slot: ConnectionSlot
    var fills = true
    let openConnection: () -> Void
    @Environment(\.theme) private var theme

    var shows: Bool { env.netCapsule.enabled || problem != nil }
    private var problem: String? { slot == .notConnected ? nil : slot.text }

    var body: some View {
        Group {
            if env.netCapsule.enabled {
                // The accessory is the glass: the capsule draws none of its own.
                NetCapsuleView(store: env.netCapsule, machineId: nil, machines: env.model.connection.machines, glass: false)
            } else if let problem {
                let tone = theme.color(slot == .offline ? .danger : .attention)
                Button(action: openConnection) {
                    Text(problem)
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(tone)
                        .padding(.horizontal, 10).padding(.vertical, 4)
                        .background(Capsule().fill(tone.opacity(0.14)))
                        // The pill as drawn; the touch target around it.
                        .frame(maxWidth: fills ? .infinity : nil, minHeight: DesignTokens.Layout.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.status")
            }
        }
        .frame(maxWidth: fills ? .infinity : nil, minHeight: DesignTokens.Layout.touchTarget)
    }
}

/// A tab's list: the connection's state when there is nothing to list yet,
/// then the tab's sections, or with text in the search field the hits of the
/// search over everything (`HomeModel.content`); when connected and empty, why
/// (or, searching, that nothing matches). On iPhone, Reorder in a
/// workspace row's menu puts it in the system's edit state (`HomeReorder`): the
/// workspaces in the sections they move among, a drag handle on each that moves,
/// Done in place of New Workspace….
struct HomeList: View {
    let env: PhoneEnvironment
    let tab: HomeTab
    let search: String
    /// Each edit-state section's order a drop committed, drawn until the catalog brings it.
    @State private var holds: [String: TabOrderHold] = [:]
    /// The list's edit mode while it is not reordering.
    @State private var editMode = EditMode.inactive
    /// Where the iPad's selection capsule moves from row to row.
    @Namespace private var selection
    @Environment(\.homeSidebarPick) private var sidebarPick
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let model = env.model
        let editing = sidebarPick == nil && env.nav.reordering == tab
        let sets = editing ? HomeReorder.sets(tab, model: model) : []
        let content = editing ? HomeContent.sections([]) : HomeModel.content(tab, model: model, search: search, group: env.nav.group, needs: env.nav.needs)
        let sections = if case .sections(let s) = content { s } else { [HomeSection]() }
        let hits: [SearchHit]? = if case .hits(let h) = content { h } else { nil }
        // The keyboard's highlight in the iPad's sidebar while the field has the keyboard (a hardware keyboard's ↓ ↑).
        let highlight = sidebarPick != nil && env.nav.searchFocused ? SearchHighlight.resolved(hits?.map(\.id) ?? [], env.nav.searchHighlight) : nil
        // The Groups tab's group: its rows' menus offer Remove from it.
        let listGroup = tab == .groups ? HomeModel.chosenGroup(model: model, group: env.nav.group) : nil
        ScrollViewReader { proxy in
            List {
                if editing {
                    ForEach(sets) { reorderSection($0) }
                } else {
                    switch model.connection.phase {
                    case .noInvite:
                        notPaired
                    case .failed(let why):
                        Section { Text(why).foregroundStyle(.secondary).accessibilityIdentifier("home.failed") } header: { Text(PL10n.t("home.failed")) }
                    case .connecting where sections.isEmpty && hits == nil:
                        Section { HStack { ProgressView(); Text(PL10n.t("home.connecting")).foregroundStyle(.secondary) } }
                    default:
                        EmptyView()
                    }
                    if let hits {
                        Section {
                            ForEach(hits) { HomeHitRow(env: env, hit: $0, highlighted: $0.id == highlight) }
                        }
                        .listSectionSeparator(.hidden)
                    }
                    ForEach(sections) { s in
                        Section {
                            // The header as the section's first row: drawn at its own height, on the rows' leading
                            // edge (a section header has the list's own padding around it).
                            Group {
                                if let kind = s.agentGroup {
                                    // Needs you's groups fold with the list's own motion; the fold is the Mac's preference.
                                    AgentGroupHeader(kind: kind, title: s.title, count: s.count, open: s.open) {
                                        withAnimation(reduceMotion ? nil : .snappy) {
                                            model.sidebar.setAgentGroupOpen(kind, !model.sidebar.isAgentGroupOpen(kind))
                                        }
                                    }
                                } else if tab != .projects {
                                    // The Projects tab's one section: the tab already says "Projects". A machine's
                                    // section folds by its header.
                                    MachineHeader(env: env, title: s.title, words: s.words, machineId: s.machineId, fold: s.header)
                                }
                            }
                            .modifier(HeaderRowLook())
                            ForEach(s.shownRows) { row in HomeRowLink(env: env, row: row, listGroup: listGroup) }
                        } footer: {
                            if let f = s.footer { Text(f) }
                        }
                        .listSectionSeparator(.hidden)
                    }
                }
            }
            .environment(\.homeSelectionSpace, selection)
            // A machine or a project hit opened: this tab's list at it, once.
            .onChange(of: env.nav.reveal, initial: true) { _, r in reveal(r, in: sections, proxy: proxy) }
        }
        .modifier(HomeListLook(metrics: model.preferences.rowDensity.metrics))
        // In the iPad's sidebar the system sidebar's material shows through.
        .scrollContentBackground(sidebarPick == nil ? .automatic : .hidden)
        // Under a carried pane the sidebar's list moves only near its edges.
        .background { if sidebarPick != nil { CarriedListHold(model: model) } }
        // The keyboard's highlight stays in view.
        .background {
            if sidebarPick != nil, let hits {
                HighlightInView(id: highlight, row: highlight.flatMap { h in hits.firstIndex { $0.id == h } }, count: hits.count)
            }
        }
        .toolbar {
            // The iPad's sidebar has New Workspace and Settings in its foot.
            NewWorkspaceButton(model: model, shown: !editing && sidebarPick == nil && HomeActions.offersNewWorkspace(on: tab))
            ToolbarItem(placement: .topBarTrailing) {
                // The system's Done of a list in its edit state.
                if editing { EditButton().accessibilityIdentifier("home.reorder.done") }
            }
            ToolbarItem(placement: .topBarTrailing) {
                if sidebarPick == nil, !editing {
                    Button { env.settingsShown = true } label: {
                        Label(PL10n.t("settings.title"), systemImage: "gearshape")
                    }
                    .accessibilityIdentifier("home.settings")
                }
            }
        }
        // The system's edit state while reordering (Done sets it inactive: the list leaves it); else the
        // list's own (a swipe's).
        .environment(\.editMode, Binding(get: { editing ? .active : editMode }, set: { m in
            if editing { if m != .active { env.nav.endReorder() } } else { editMode = m }
        }))
        .environment(\.homeOffersReorder, sidebarPick == nil && HomeReorder.offers(on: tab))
        // The catalog brought a section's order (or other rows): it is drawn as it is.
        .onChange(of: sets.map { $0.rows.map(\.id) }) {
            for s in sets { holds[s.id]?.catalog(s.rows.map(\.id)) }
        }
        .overlay {
            if case .ready = model.connection.phase, hits?.isEmpty ?? sections.isEmpty, !editing { empty(searching: hits != nil) }
        }
        #if DEBUG
        // The UI tests read the project icons' state here (PhoneFlowTests.test3bProjectIcons).
        .overlay(alignment: .topLeading) {
            let remotes = sections.flatMap(\.rows).flatMap { [$0] + $0.children }.compactMap { r in r.remoteURL.map { "\(r.title)=\($0)" } }
            let store = model.projectIcons
            Text(verbatim: "icons").font(.system(size: 1)).opacity(0.02).frame(width: 2, height: 2)
                .allowsHitTesting(false)
                .accessibilityIdentifier("home.iconsDebug")
                .accessibilityValue("store=\(store != nil) requests=\(store?.requests ?? -1) images=\(store?.images.count ?? -1) enabled=\(model.preferences.projectIconsFromGitHub) remotes=\(remotes.joined(separator: ","))")
        }
        #endif
    }

    /// Where the shown tab's list scrolls to (`PhoneNavigation.reveal`): a machine's first section, a row; then it is
    /// used up. Another tab's list (the iPhone's tabs stay alive) leaves it to the tab shown.
    private func reveal(_ r: HomeReveal?, in sections: [HomeSection], proxy: ScrollViewProxy) {
        guard let r, env.nav.tab == tab else { return }
        let id: String? = switch r {
        case .machine(let m): sections.first { $0.machineId == m }?.id
        case .row(let row): row
        }
        env.nav.revealed()
        guard let id else { return }
        // After the list has laid out its rows.
        DispatchQueue.main.async { withAnimation(.snappy) { proxy.scrollTo(id, anchor: .top) } }
    }

    @ViewBuilder private func empty(searching: Bool) -> some View {
        switch tab {
        case _ where searching: ContentUnavailableView.search(text: search)
        case .needsYou where env.nav.needs == .recent: ContentUnavailableView(L10n.t("empty.sidebar.noWorkspaces"), systemImage: "clock")
        case .needsYou: ContentUnavailableView(L10n.t("empty.sidebar.noAgents"), systemImage: "tray")
        case .projects: ContentUnavailableView(PL10n.t("home.noProjects"), systemImage: "folder")
        case .groups: EmptyView()
        default: ContentUnavailableView(PL10n.t("home.noMachines"), systemImage: "desktopcomputer")
        }
    }

    private var notPaired: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Text(PL10n.t("home.empty.title")).font(.headline)
                Text(PL10n.t("home.empty.body")).font(.subheadline).foregroundStyle(.secondary)
            }
            .padding(.vertical, 4)
            Button(PL10n.t("home.empty.pair")) { env.pairingShown = true }
                .accessibilityIdentifier("home.pair")
        }
    }

    /// A section of the list in its edit state: its rows as the list draws them (a group's row without its
    /// chevron), in a drop's order while it is held; a drag handle on each row that moves.
    private func reorderSection(_ set: HomeReorderSet) -> some View {
        let rows = HomeReorder.rows(set, in: (holds[set.id] ?? TabOrderHold()).shown(set.rows.map(\.id)))
        return Section {
            ForEach(rows) { r in
                HomeRowFace(env: env, row: r.row)
                    .listRowInsets(.vertical, env.model.preferences.rowDensity.metrics.homeInset)
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                    .opacity(r.row.disabled ? 0.5 : 1)
                    .moveDisabled(!r.movable)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("home.row.\(r.row.title)")
            }
            .onMove { from, to in drop(rows, of: set, from: from, to: to) }
        } header: {
            RuntimeLabelText(set.label).accessibilityIdentifier("home.section.\(set.title)")
        }
        .listSectionSeparator(.hidden)
    }

    /// A row let go in another place: one `workspace.move`, the new order drawn until the catalog brings it. A
    /// move not carried out lets the order go (the notice says why), and so does `TabOrderHold.settle` without
    /// the catalog bringing it.
    private func drop(_ rows: [HomeReorderRow], of set: HomeReorderSet, from: IndexSet, to: Int) {
        guard let move = HomeReorder.move(rows, from: from, to: to) else { return }
        var hold = holds[set.id] ?? TabOrderHold()
        let number = hold.hold(move.order)
        holds[set.id] = hold
        let model = env.model
        Task {
            let sent = await model.moveWorkspace(move.ref, before: move.before)
            if sent { try? await Task.sleep(for: TabOrderHold.settle) }
            withAnimation { holds[set.id]?.release(number) }
        }
    }
}

/// A Home row: a workspace opens its panes; a group (a project, a repository
/// with its worktrees) opens in place, its rows indented under it
/// (remembered per row), and while open shows none of their coins; a
/// Needs-you row opens its agent's tab and pane. Only a group has a chevron
/// (the disclosure's, which turns as it opens); a row that opens its panes has
/// none. A machine's header under a project is its header line
/// (`MachineHeader`), its workspaces the project's next lines. The coins at
/// a row's end are a target of their own (`HomeCoinsTarget`).
struct HomeRowLink: View {
    let env: PhoneEnvironment
    let row: HomeRow
    /// The group whose list the row is in (the Groups tab).
    var listGroup: SidebarGroupRow? = nil
    @Environment(\.homeSidebarPick) private var sidebarPick

    var body: some View {
        if case .header(let machineId) = row.kind {
            MachineHeader(env: env, title: row.title, words: row.subtitle, machineId: machineId, fold: row)
                .modifier(HeaderRowLook())
        } else if row.expandsInPlace {
            // Open, its rows show their coins, not it.
            let shown = row.shown(open: env.nav.isExpanded(row.id))
            DisclosureGroup(isExpanded: Binding(get: { env.nav.isExpanded(row.id) },
                                                set: { open in withAnimation(.snappy) { env.nav.setExpanded(row.id, open) } })) {
                ForEach(row.lines) { AnyView(HomeRowLink(env: env, row: $0)) }
            } label: {
                Button { withAnimation(.snappy) { env.nav.setExpanded(row.id, !env.nav.isExpanded(row.id)) } } label: {
                    HomeRowFace(env: env, row: shown)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.row.\(row.title)")
                .accessibilityValue(env.nav.isExpanded(row.id) ? "expanded" : "collapsed")
                // Over the row's own element, so it keeps its identifier and the row keeps its own.
                .modifier(HomeCoinsTarget(env: env, row: shown, reach: env.model.preferences.rowDensity.metrics.homeInset))
                .modifier(HomeRowActions(env: env, row: row, shown: shown, listGroup: listGroup))
            }
            .opacity(row.disabled ? 0.5 : 1)
            // The row's own: flat on the list's ground like every other row, its height.
            .listRowInsets(.vertical, env.model.preferences.rowDensity.metrics.homeInset)
            .listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
        } else {
            link
        }
    }

    private var link: some View {
        Button {
            switch row.kind {
            case .workspace(let ref):
                // A Needs-you row: its agent's pane.
                if let agent = HomeModel.needsAgent(row.id), env.openAgent(agent, pick: sidebarPick) { return }
                if let sidebarPick {
                    sidebarPick.open(ref)
                    return
                }
                env.nav.openWorkspace(ref)
            case .group, .header:
                break
            case let .terminal(m, t):
                // The peek, unless the terminal has just ended or been placed.
                if env.model.canPeek(terminalId: t, machineId: m) { env.model.showPeek(terminalId: t, machineId: m) }
            }
        } label: { HomeRowFace(env: env, row: row) }
        .buttonStyle(.plain)
        .modifier(OptionalRowDrop(model: env.model, ref: dropRef))
        .accessibilityIdentifier("home.row.\(row.title)")
        .modifier(PickedRow(picked: sidebarPick?.isPicked(row) == true))
        // Over the row's own element, so it keeps its identifier and the row keeps its own.
        .modifier(HomeCoinsTarget(env: env, row: row, reach: env.model.preferences.rowDensity.metrics.homeInset))
        // While a pane is carried, a workspace it cannot go to takes the unavailable look too.
        .opacity(row.disabled || dropRef.map { env.model.carriedPaneDims(workspace: $0) } == true ? 0.5 : 1)
        .listRowInsets(.vertical, env.model.preferences.rowDensity.metrics.homeInset)
        .listRowSeparator(.hidden)
        // The long-press menu and the left swipe (HomeActions.swipes).
        .modifier(HomeRowActions(env: env, row: row, shown: row, listGroup: listGroup))
    }

    /// The workspace a carried pane can be let go on through this row: a workspace's row in the window's
    /// sidebar (a Needs you row goes to its agent, and the iPhone's Home carries no pane).
    private var dropRef: WorkspaceRef? {
        guard sidebarPick != nil, case .workspace(let ref) = row.kind, HomeModel.needsAgent(row.id) == nil else { return nil }
        return ref
    }
}

/// `WorkspaceRowDrop` on a row that has a workspace a carried pane can be let go on.
private struct OptionalRowDrop: ViewModifier {
    let model: AppModel
    let ref: WorkspaceRef?
    @Environment(\.sidebarOverlays) private var overlays

    func body(content: Content) -> some View {
        if let ref { content.modifier(WorkspaceRowDrop(model: model, ref: ref, sidebarOver: overlays)) } else { content }
    }
}

/// What a Home row shows: its icon, title and secondary text, its agents' coins at its end (`HomeAgentCoins`), and
/// the attention dot when no coin says that it asks for the user. Two lines (title, then the secondary text), or one
/// (the secondary text after the title, smaller and grey; or a row without secondary text): Settings › Appearance ›
/// Row Density.
struct HomeRowFace: View {
    let env: PhoneEnvironment
    let row: HomeRow
    @Environment(\.theme) private var theme

    var body: some View {
        let m = env.model.preferences.rowDensity.metrics
        return HStack(spacing: 10) {
            HomeRowIcon(env: env, row: row).frame(width: 24)
            if !row.oneLine(twoLines: m.twoLines) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(row.title).font(.callout).foregroundStyle(theme.color(.text)).lineLimit(1)
                    if let s = row.subtitle { Text(s).font(.footnote).foregroundStyle(.secondary).lineLimit(1) }
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(row.title).font(.callout).foregroundStyle(theme.color(.text)).lineLimit(1).layoutPriority(1)
                    if let s = row.subtitle { Text(s).font(.footnote).foregroundStyle(.secondary).lineLimit(1) }
                }
            }
            Spacer(minLength: 4)
            if let w = row.waits {
                Text(w).font(.subheadline.weight(.semibold)).foregroundStyle(theme.color(.attention)).lineLimit(1).fixedSize()
            }
            if row.muted { StatusMarkView(Self.mutedMark) }
            if !row.coins.isEmpty { HomeCoinsSlot(coins: row.coins) }
            if row.showsAttentionDot, row.icon != "dot" {
                Circle().fill(theme.color(.attention)).frame(width: 8, height: 8).accessibilityLabel(L10n.t("status.blocked"))
                    .accessibilityIdentifier("home.dot.\(row.title)")
            }
        }
        // The row's least height inside its insets (`RowMetrics.homeRow`); a large text size grows it.
        .frame(minHeight: m.homeRow - 2 * m.homeInset)
        .contentShape(Rectangle())
    }

    /// A muted agent's glyph, as the Mac's agent rows draw it.
    private static let mutedMark = StatusMark(state: .idle, attention: 0, muted: true)
}

/// What leads a Home row, by the Mac sidebar's rule (`HomeRow.leading`): its project's picture, else its workspace's
/// colour block, else its symbol (the worktree glyph, the folder, an agent's mark, …).
struct HomeRowIcon: View {
    let env: PhoneEnvironment
    let row: HomeRow
    @Environment(\.theme) private var theme

    /// The picture's and the block's box: the block (3/4 of it) a filled square about as large as the 20-point
    /// symbols and marks beside it, as the Mac's block is to its picture.
    static let box: CGFloat = 22

    var body: some View {
        let image = env.model.projectIcons?.image(forRemote: row.remoteURL).flatMap { UIImage(data: $0) }
        switch row.leading(ownIcon: image != nil) {
        case .ownIcon:
            if let image {
                Image(uiImage: image).resizable().aspectRatio(contentMode: .fill)
                    .frame(width: Self.box, height: Self.box)
                    .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
                    .transition(.opacity)
                    .accessibilityLabel("Project icon")
                    .accessibilityIdentifier("home.icon.project.\(row.title)")
            }
        case .block(let hue):
            WorkspaceBlock(hue: hue, dark: theme.appearance == .dark, frame: Self.box)
                .transition(.opacity)
                .accessibilityIdentifier("home.icon.block.\(row.title)")
        case .symbol:
            symbol
        }
    }

    @ViewBuilder private var symbol: some View {
        switch row.icon {
        case "dot": Circle().fill(theme.color(.attention)).frame(width: 8, height: 8)
        case "coin": HomeAgentLeadCoin(row: row)
        case "branch": WorktreeIcon(size: 20, color: theme.color(.link)).accessibilityIdentifier("home.icon.worktree")
        case "agent":
            if let k = row.agentKind, AgentBrandIcon.hasMark(k) {
                AgentBrandIcon(kind: k, size: 20).accessibilityIdentifier("home.icon.agent.\(AgentBrandIcon.canonicalKind(k))")
            } else {
                Image(systemName: "terminal").foregroundStyle(theme.color(.link))
            }
        case "unplaced": Image(systemName: "rectangle.dashed").foregroundStyle(theme.color(.link))
        default: Image(systemName: "folder").foregroundStyle(theme.color(.link))
        }
    }
}

/// A search hit in a Home list, in the home's row style and density: led by its home row's mark, its kind's symbol or its agent's mark,
/// the item's own segment (its match emphasised, a hidden field that matched dim after it), then the segments above
/// it (machine › workspace › tab, dim, their matches emphasised) on the second line, or after the first in the
/// one-line density; a machine, a project or a group has one line. Too long, the parts share the width
/// (`Breadcrumb.share`) and each cut one keeps its match in view.
struct HomeHitRow: View {
    let env: PhoneEnvironment
    let hit: SearchHit
    /// The keyboard's highlight is on it (iPad).
    let highlighted: Bool
    @State private var width: CGFloat = 0
    @Environment(\.theme) private var theme
    @Environment(\.homeSidebarPick) private var sidebarPick

    /// The body's and the footnote's sizes (the home rows' title and secondary text).
    private static let titleSize: CGFloat = 16
    private static let pathSize: CGFloat = 13

    var body: some View {
        let m = env.model.preferences.rowDensity.metrics
        let lines = SearchHitLines(hit)
        let own = lines.own.map { [$0] } ?? []
        Button { open() } label: {
            HStack(spacing: 10) {
                icon.frame(width: 24)
                Group {
                    if m.twoLines || lines.above.isEmpty {
                        VStack(alignment: .leading, spacing: 1) {
                            BreadcrumbLine(segments: own, width: width, size: Self.titleSize)
                            if !lines.above.isEmpty {
                                BreadcrumbLine(segments: lines.above, width: width, size: Self.pathSize, ownLast: false)
                            }
                        }
                    } else {
                        // One line: the own part and the path share it, the path after a gap.
                        let gap: CGFloat = 6
                        let natural = [Breadcrumb.widths(own, size: Self.titleSize).reduce(0, +),
                                       Breadcrumb.widths(lines.above, size: Self.pathSize).reduce(0, +)
                                           + Breadcrumb.separatorWidth * CGFloat(lines.above.count - 1)]
                        let w = Breadcrumb.share(natural, available: width - gap, minimum: Breadcrumb.minimum * 2)
                        HStack(alignment: .firstTextBaseline, spacing: gap) {
                            BreadcrumbLine(segments: own, width: w[0], size: Self.titleSize)
                            BreadcrumbLine(segments: lines.above, width: w[1], size: Self.pathSize, ownLast: false)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .clipped()
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            }
            .frame(minHeight: m.homeRow - 2 * m.homeInset)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowInsets(.vertical, m.homeInset)
        .listRowBackground(ZStack { if highlighted { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(theme.color(.link).opacity(0.18)) } })
        .listRowSeparator(.hidden)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(hit.segments.map(\.text).joined(separator: ", "))
        .accessibilityAddTraits(.isButton)
        .accessibilityAddTraits(highlighted ? .isSelected : [])
        .accessibilityIdentifier("home.hit.\(hit.segments.map(\.text).joined(separator: "/"))")
    }

    private func open() {
        if let sidebarPick { sidebarPick.openHit(hit) } else { env.nav.open(hit, model: env.model) }
    }

    /// A workspace or a project is led as its home row is (`HomeRowIcon`: its picture, its colour block, the worktree
    /// glyph); the other kinds by their kind's symbol (an agent by its mark).
    @ViewBuilder private var icon: some View {
        if hit.kind == .agent, let k = hit.markKind, AgentBrandIcon.hasMark(k) {
            AgentBrandIcon(kind: k, size: 20)
        } else if let row = HomeModel.leadingRow(of: hit, model: env.model) {
            HomeRowIcon(env: env, row: row)
        } else {
            Image(systemName: Self.symbol(hit.kind)).foregroundStyle(theme.color(.link))
        }
    }

    /// The home's own symbols: a project and a workspace the folder of their rows, a machine and a group those of
    /// their tabs.
    static func symbol(_ k: SearchKind) -> String {
        switch k {
        case .project, .workspace: "folder"
        case .machine: "desktopcomputer"
        case .group: "square.stack.3d.up"
        case .tab: "square.on.square"
        case .pane: "rectangle"
        case .terminal, .agent: "terminal"
        }
    }
}

/// A Home list's look: the system's plain list (no margin above its first row, its rows on the screen's standard
/// side margins) with every row flat on its ground and no separators (the rows and sections say so themselves), each
/// row only as high as it draws itself (a Home row: the Row density's height, `RowMetrics.homeRow`; a header row
/// less), no gap between sections beyond the headers' own.
private struct HomeListLook: ViewModifier {
    let metrics: RowMetrics

    func body(content: Content) -> some View {
        content
            .listStyle(.plain)
            .listSectionSpacing(0)
            .environment(\.defaultMinListRowHeight, 0)
            .environment(\.defaultMinListHeaderHeight, 0)
    }
}

/// The sidebar's row of what the window shows: the Mac sidebar's selection capsule (its surface and shadow) under
/// it, which moves to the next row picked with the app's short motion (in the list's selection space); none with
/// Reduce Motion.
private struct PickedRow: ViewModifier {
    let picked: Bool
    @Environment(\.homeSelectionSpace) private var space
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content
            // Nothing under a row that is not picked: the rows lie flat on the list's ground.
            .listRowBackground(ZStack { capsule })
            .animation(reduceMotion ? nil : .snappy(duration: DesignTokens.Motion.durBase), value: picked)
            .accessibilityAddTraits(picked ? .isSelected : [])
    }

    @ViewBuilder private var capsule: some View {
        if picked {
            let shape = RoundedRectangle(cornerRadius: PickedRow.radius, style: .continuous)
            Group {
                if let space {
                    Color.clear.yahuiSurface(.sidebarSelection, in: shape).matchedGeometryEffect(id: "home.selection", in: space)
                } else {
                    Color.clear.yahuiSurface(.sidebarSelection, in: shape)
                }
            }
            .yahuiShadow(.sidebarSelection)
            .padding(.horizontal, PickedRow.inset)
            .accessibilityIdentifier("home.selection")
        }
    }

    /// The capsule's corners and its gap to the list's edges, a little inside the row as on the Mac.
    static let radius: CGFloat = 12
    static let inset: CGFloat = 6
}

/// A project's (or a workspace's with linked worktrees) workspaces, a project's machines as their headers.
struct GroupView: View {
    let env: PhoneEnvironment
    let rowId: String
    let title: String
    @Environment(\.homeSidebarPick) private var sidebarPick

    var body: some View {
        let rows = HomeModel.find(rowId, in: HomeModel.sections(model: env.model))?.lines ?? []
        List {
            Section { ForEach(rows) { HomeRowLink(env: env, row: $0) } }
                .listSectionSeparator(.hidden)
        }
        .modifier(HomeListLook(metrics: env.model.preferences.rowDensity.metrics))
        .scrollContentBackground(sidebarPick == nil ? .automatic : .hidden)
        .background { if sidebarPick != nil { CarriedListHold(model: env.model) } }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        // On the way back from a pane screen the tab bar comes in with the list, not after it, and the list keeps
        // the bar's room meanwhile (iPhone).
        .background { if sidebarPick == nil { TabBarAlongsideBack().ignoresSafeArea().accessibilityHidden(true) } }
    }
}
#endif
