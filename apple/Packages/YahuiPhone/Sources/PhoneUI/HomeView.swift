#if os(iOS)
import UIKit
import AppState
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

/// Home (the HIG's tab bar): Needs you, Projects (while projects are grouped
/// across machines), Machines and Groups (while there is a Workspace Group) in the bar's capsule, Settings the detached
/// button at its trailing end (the place iOS 26 gives the `.search` role).
/// Each tab keeps its own stack (a list, then a workspace's panes). Above a
/// list only its search field, pulled down from the top as in the system's
/// lists; the status slot (Network debug, or the connection pill when there
/// is a problem) rides above the tab bar.
struct HomeTabs: View {
    let env: PhoneEnvironment
    /// Each list's search text.
    @State private var search: [HomeTab: String] = [:]
    @State private var showConnection = false
    /// The Groups item's centre in the tab bar, window coordinates (`TabItemCenter`).
    @State private var groupsTabX: CGFloat?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let nav = env.nav
        let model = env.model
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let status = StatusSlot(env: env, slot: slot) { showConnection = true }
        let needs = HomeModel.needsYou(model: model).reduce(0) { $0 + $1.rows.count }
        let groups = env.tabGroups
        // Through `tapTab`: a tap on the shown tab sets it again, which is how Groups' second tap reaches the column.
        TabView(selection: Binding(get: { nav.tab }, set: { nav.tapTab($0) })) {
            Tab(PL10n.t("home.needsYou"), systemImage: "hand.raised.fill", value: HomeTab.needsYou) {
                stack(.needsYou, status: status)
            }
            .badge(needs)
            if nav.showsProjectsTab(grouped: model.preferences.groupProjects) {
                Tab(L10n.t("sidebar.section.projects"), systemImage: "folder.fill", value: HomeTab.projects) {
                    stack(.projects, status: status)
                }
            }
            Tab(L10n.t("sidebar.section.machines"), systemImage: "desktopcomputer", value: HomeTab.machines) {
                stack(.machines, status: status)
            }
            if nav.showsGroupsTab(groups: groups.map(\.id)) {
                Tab(PL10n.t("home.groups"), systemImage: "square.stack.3d.up.fill", value: HomeTab.groups) {
                    stack(.groups, status: status)
                        // Where the Groups item is in the bar: the column stands over it.
                        .background(TabItemCenter(item: PL10n.t("home.groups")) { groupsTabX = $0 }
                            .frame(width: 0, height: 0).accessibilityHidden(true))
                }
            }
            // The `.search` role only for its place: the bar's detached button. Settings has no
            // search field, so the button does not turn into one.
            Tab(PL10n.t("settings.title"), systemImage: "gearshape.fill", value: HomeTab.settings, role: .search) {
                SettingsView(env: env)
            }
        }
        // Not over a workspace's panes: the pane screen shows its machine's state itself.
        .statusAccessory(status.shows && nav.showsHomeStatus) { status }
        // The Groups tab's column, from the tab bar up.
        .overlay {
            ZStack {
                if nav.groupPickerOpen, !groups.isEmpty {
                    GroupPicker(env: env, groups: groups, current: HomeModel.chosenGroup(model: model, group: nav.group)?.id,
                                lifted: status.shows && nav.showsHomeStatus, anchor: groupsTabX)
                        .transition(popupTransition(.bottom, reduceMotion: reduceMotion))
                }
            }
            .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.3), value: nav.groupPickerOpen)
        }
        .sheet(isPresented: $showConnection) { ConnectionSheet(env: env) }
        .onChange(of: model.preferences.groupProjects, initial: true) { _, on in nav.followProjects(grouped: on) }
    }

    private func stack(_ tab: HomeTab, status: StatusSlot) -> some View {
        NavigationStack(path: Binding(get: { env.nav.path(for: tab) }, set: { env.nav.setPath($0, for: tab) })) {
            HomeList(env: env, tab: tab, search: search[tab] ?? "")
                .navigationBarTitleDisplayMode(.inline)
                // The list's own search field, under the (empty) navigation bar: pulled down to show.
                .searchable(text: Binding(get: { search[tab] ?? "" }, set: { search[tab] = $0 }),
                            placement: .navigationBarDrawer(displayMode: .automatic), prompt: PL10n.t("home.search"))
                // iOS 26.0 has no bottom accessory that comes and goes: the slot sits at the list's foot.
                .safeAreaInset(edge: .bottom) {
                    if #available(iOS 26.1, *) {} else if status.shows { status.padding(8).glassEffect(.regular, in: Capsule()) }
                }
                .navigationDestination(for: PhoneRoute.self) { route in
                    switch route {
                    case let .group(rowId, title): GroupView(env: env, rowId: rowId, title: title)
                    case .workspace(let ref): PaneScreen(env: env, ref: ref)
                    }
                }
                // The system's back swipe from the left edge also on screens without the navigation bar.
                .background(InteractivePop().frame(width: 0, height: 0).accessibilityHidden(true))
                // The search field hidden at rest, until pulled down.
                .background(SearchDrawerHidden().frame(width: 0, height: 0).accessibilityHidden(true))
        }
    }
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
/// connection sheet); else nothing.
struct StatusSlot: View {
    let env: PhoneEnvironment
    let slot: ConnectionSlot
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
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.status")
            }
        }
        .frame(maxWidth: .infinity)
    }
}

/// A tab's list: the connection's state when there is nothing to list yet,
/// then the tab's sections, filtered by its search field; when connected and
/// empty, why (or, searching, that nothing matches).
struct HomeList: View {
    let env: PhoneEnvironment
    let tab: HomeTab
    let search: String
    @State private var showPairing = false

    var body: some View {
        let model = env.model
        let sections = HomeModel.sections(tab, model: model, search: search, group: env.nav.group)
        List {
            switch model.connection.phase {
            case .noInvite:
                notPaired
            case .failed(let why):
                Section { Text(why).foregroundStyle(.secondary).accessibilityIdentifier("home.failed") } header: { Text(PL10n.t("home.failed")) }
            case .connecting where sections.isEmpty:
                Section { HStack { ProgressView(); Text(PL10n.t("home.connecting")).foregroundStyle(.secondary) } }
            default:
                EmptyView()
            }
            ForEach(sections) { s in
                Section {
                    ForEach(s.rows) { row in HomeRowLink(env: env, row: row) }
                } header: {
                    // The Projects tab's one section: the tab already says "Projects".
                    if tab != .projects { Text(s.title) }
                } footer: {
                    if let f = s.footer { Text(f) }
                }
            }
        }
        .listStyle(.insetGrouped)
        .overlay {
            if case .ready = model.connection.phase, sections.isEmpty { empty }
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
        .sheet(isPresented: $showPairing) { PairingView(env: env) }
    }

    @ViewBuilder private var empty: some View {
        switch tab {
        case _ where !HomeModel.query(search).isEmpty: ContentUnavailableView.search(text: search)
        case .needsYou: ContentUnavailableView(PL10n.t("home.nothingNeedsYou"), systemImage: "checkmark.circle")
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
            Button(PL10n.t("home.empty.pair")) { showPairing = true }
                .accessibilityIdentifier("home.pair")
        }
    }
}

/// A Home row: a workspace opens its panes; a group (a project, a machine
/// under a project, a repository with its worktrees) opens in place, its rows
/// indented under it (remembered per row); a Needs-you row opens
/// its agent's tab and pane. Only a group has a chevron (the disclosure's,
/// which turns as it opens); a row that opens its panes has none.
struct HomeRowLink: View {
    let env: PhoneEnvironment
    let row: HomeRow
    @Environment(\.theme) private var theme

    var body: some View {
        if row.expandsInPlace {
            DisclosureGroup(isExpanded: Binding(get: { env.nav.isExpanded(row.id) },
                                                set: { open in withAnimation(.snappy) { env.nav.setExpanded(row.id, open) } })) {
                ForEach(row.children) { AnyView(HomeRowLink(env: env, row: $0)) }
            } label: {
                Button { withAnimation(.snappy) { env.nav.setExpanded(row.id, !env.nav.isExpanded(row.id)) } } label: {
                    face
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.row.\(row.title)")
                .accessibilityValue(env.nav.isExpanded(row.id) ? "expanded" : "collapsed")
            }
            .opacity(row.disabled ? 0.5 : 1)
        } else {
            link
        }
    }

    private var link: some View {
        Button {
            switch row.kind {
            case .workspace(let ref):
                if row.id.hasPrefix("needs/") { HomeModel.focusAgent(model: env.model, rowId: row.id) }
                env.nav.openWorkspace(ref)
            case .group:
                env.nav.setExpanded(row.id, !env.nav.isExpanded(row.id))
            }
        } label: { face }
        .buttonStyle(.plain)
        .opacity(row.disabled ? 0.5 : 1)
        .accessibilityIdentifier("home.row.\(row.title)")
    }

    private var face: some View {
            HStack(spacing: 12) {
                icon.frame(width: 24)
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.title).foregroundStyle(theme.color(.text)).lineLimit(1)
                    if let s = row.subtitle { Text(s).font(.footnote).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: 4)
                if row.attention, row.icon != "dot" {
                    Circle().fill(theme.color(.attention)).frame(width: 8, height: 8).accessibilityLabel(L10n.t("status.blocked"))
                }
            }
            .contentShape(Rectangle())
    }

    @ViewBuilder private var icon: some View {
        switch row.icon {
        case "dot": Circle().fill(theme.color(.attention)).frame(width: 8, height: 8)
        case "branch": WorktreeIcon(size: 20, color: theme.color(.link)).accessibilityIdentifier("home.icon.worktree")
        case "agent":
            if let k = row.agentKind, AgentBrandIcon.hasMark(k) {
                AgentBrandIcon(kind: k, size: 20).accessibilityIdentifier("home.icon.agent.\(AgentBrandIcon.canonicalKind(k))")
            } else {
                Image(systemName: "terminal").foregroundStyle(theme.color(.link))
            }
        case "machine": Image(systemName: "desktopcomputer").foregroundStyle(theme.color(.link))
        default:
            if let data = env.model.projectIcons?.image(forRemote: row.remoteURL), let img = UIImage(data: data) {
                Image(uiImage: img).resizable().aspectRatio(contentMode: .fill)
                    .frame(width: 22, height: 22)
                    .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
                    .transition(.opacity)
                    .accessibilityLabel("Project icon")
                    .accessibilityIdentifier("home.icon.project.\(row.title)")
            } else {
                Image(systemName: "folder").foregroundStyle(theme.color(.link))
            }
        }
    }
}

/// A project's (or a workspace's with linked worktrees) workspaces.
struct GroupView: View {
    let env: PhoneEnvironment
    let rowId: String
    let title: String

    var body: some View {
        let rows = HomeModel.find(rowId, in: HomeModel.sections(model: env.model))?.children ?? []
        List {
            Section { ForEach(rows) { HomeRowLink(env: env, row: $0) } }
        }
        .listStyle(.insetGrouped)
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
    }
}
#endif
