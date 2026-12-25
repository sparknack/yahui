#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ProviderMarks
import ShellUI
import SwiftUI

/// Home in the window's sidebar card (iPad at regular width, the iPhone Duo laid flat), in the Mac sidebar's style: the
/// search field (`HomeStack`, one search text for every list), the filter chips under it (`HomeChipsRow`), the list,
/// then the foot (`PadSidebarFoot`): the usage meters, the connection's state, the readings' age, New Workspace and
/// Settings. A workspace opens in the window beside it, and its row stays marked. With a hardware keyboard, ↓ ↑ in the
/// search field move a highlight through the hits, Return opens it, Esc clears the text, then leaves the field.
struct PadSidebar: View {
    let env: PhoneEnvironment
    let openSettings: () -> Void
    /// A tap on the usage meters: what the app has for account usage (Settings at Account Usage).
    let openUsage: () -> Void
    @State private var showConnection = false
    @Environment(\.sidebarOverlays) private var overlays

    var body: some View {
        let nav = env.nav
        let model = env.model
        let groups = env.tabGroups
        let grouped = model.preferences.groupProjects
        let tab = nav.sidebarTab(grouped: grouped, groups: groups.map(\.id))
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let status = StatusSlot(env: env, slot: slot, fills: false) { showConnection = true }
        VStack(spacing: 0) {
            HomeStack(env: env, tab: tab, path: Binding(get: { nav.sidebarPath(for: tab) }, set: { nav.setPath($0, for: tab) }),
                      search: Binding(get: { nav.search }, set: { nav.search = $0 })) { EmptyView() }
                // Each list its own stack, as in the iPhone's tab bar.
                .id(tab)
                // A column as narrow as an iPhone: the list and its search field as there.
                .environment(\.horizontalSizeClass, .compact)
            PadSidebarFoot(env: env, status: status, usage: UsageMeters.slot(slot), openSettings: openSettings, openUsage: openUsage)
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

/// The sidebar's filter chips under the search field (`PhoneNavigation.chips`, the Mac filter bar's filters in its
/// order): one capsule each, the shown list's raised (the Mac's selected chip), Needs you with its count in the
/// attention colour. One line that scrolls sideways under the finger when it does not fit, the shown chip scrolled into
/// view; with a large text size the chips grow and the line with them.
struct HomeChipsRow: View {
    let env: PhoneEnvironment

    var body: some View {
        let nav = env.nav
        let model = env.model
        let groups = env.tabGroups
        let grouped = model.preferences.groupProjects
        let chips = PhoneNavigation.chips(grouped: grouped, groups: groups.map(\.id))
        let shown = nav.chip(grouped: grouped, groups: groups.map(\.id), group: HomeModel.chosenGroup(model: model, group: nav.group)?.id)
        let needs = NeedsYou.count(model: model)
        ScrollViewReader { proxy in
            ScrollView(.horizontal) {
                HStack(spacing: 6) {
                    ForEach(chips) { c in
                        HomeChipButton(title: title(c, groups: groups), count: c == .needsYou && needs > 0 ? needs : nil,
                                       offline: groups.first { HomeChip.group($0.id) == c }?.offline == true,
                                       selected: c == shown) { nav.choose(c) }
                            .id(c)
                            .accessibilityIdentifier(Self.identifier(c, groups: groups))
                    }
                }
                .padding(.horizontal, 12)
            }
            .scrollIndicators(.hidden)
            .onChange(of: shown, initial: true) { _, c in
                DispatchQueue.main.async { withAnimation(.snappy) { proxy.scrollTo(c, anchor: .center) } }
            }
        }
        .padding(.bottom, 4)
    }

    /// A list's chip keeps the identifier its tab bar item had ("sidebar.tab.machines"); a group's is named by the group.
    static func identifier(_ c: HomeChip, groups: [SidebarGroupRow]) -> String {
        switch c {
        case .all: "sidebar.tab.all"
        case .recent: "sidebar.tab.recent"
        case .needsYou: "sidebar.tab.needsYou"
        case .projects: "sidebar.tab.projects"
        case .machines: "sidebar.tab.machines"
        case .group(let id): "sidebar.tab.group.\(groups.first { $0.id == id }?.name ?? id)"
        }
    }

    private func title(_ c: HomeChip, groups: [SidebarGroupRow]) -> String {
        switch c {
        case .all: HomeTab.all.title
        case .recent: NeedsList.recent.title
        case .needsYou: HomeTab.needsYou.title
        case .projects: HomeTab.projects.title
        case .machines: HomeTab.machines.title
        case .group(let id): groups.first { $0.id == id }?.name ?? ""
        }
    }
}

/// One chip: its name (Needs you its count after it in the attention colour; a group whose store cannot be reached a
/// grey dot), the shown one raised. The capsule as drawn; the touch target 44 points high around it.
private struct HomeChipButton: View {
    let title: String
    let count: Int?
    let offline: Bool
    let selected: Bool
    let action: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Text(title).lineLimit(1)
                if let count { Text(verbatim: "\(count)").monospacedDigit().foregroundStyle(theme.color(.attention)) }
                if offline { Circle().fill(.tertiary).frame(width: 6, height: 6) }
            }
            .font(.subheadline.weight(selected ? .semibold : .medium))
            .foregroundStyle(selected ? theme.color(.text) : .secondary)
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background { if selected { Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected) } }
            .frame(minHeight: DesignTokens.Layout.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(count.map { "\(title), \(HomeModel.needsYouValue($0) ?? "")" } ?? title)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

/// The sidebar's foot, under a hairline: one line per usage meter the Mac's footer would show (`HomeUsage.lines`: the
/// provider's disc, its two windows as bars with their period marks, the lead figure; a tap opens account usage), then
/// one line: the connection's state (the status slot's), the readings' one age (`HomeUsage.readAt`, ticking), New
/// Workspace and Settings. The keyboard and the home indicator keep clear of it (the sidebar's safe area).
struct PadSidebarFoot: View {
    let env: PhoneEnvironment
    let status: StatusSlot
    let usage: UsageSlot
    let openSettings: () -> Void
    let openUsage: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let model = env.model
        let shown = model.usage.shown
        VStack(alignment: .leading, spacing: 6) {
            if usage == .meters, !shown.isEmpty {
                Button(action: openUsage) {
                    // The bars' period marks and a reset move with the minutes.
                    TimelineView(.periodic(from: .now, by: 60)) { t in
                        VStack(spacing: 6) {
                            ForEach(HomeUsage.lines(shown, slot: usage, now: t.date)) { HomeUsageLineView(line: $0) }
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sidebar.usage")
            }
            HStack(spacing: 8) {
                if status.shows { status }
                Spacer(minLength: 4)
                if let at = HomeUsage.readAt(shown, slot: usage) {
                    UsageAgeText(date: at).accessibilityIdentifier("sidebar.usageAge")
                }
                if !model.canNewWorkspace.isHidden {
                    roundButton("plus", label: ShortcutCommand.newWorkspace.title, id: "home.newWorkspace") { model.openNewWorkspace() }
                }
                roundButton("gearshape", label: PL10n.t("settings.title"), id: "sidebar.settings", action: openSettings)
            }
        }
        .padding(.horizontal, 14)
        .padding(.top, 8)
        .padding(.bottom, 8)
        .overlay(alignment: .top) {
            Rectangle().fill(Color(uiColor: .separator)).frame(height: 1 / max(displayScale, 1)).accessibilityHidden(true)
        }
    }

    /// A round button of the foot: the glyph on a quiet disc, the touch target 44 points around it.
    private func roundButton(_ symbol: String, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(theme.color(.text))
                .frame(width: 32, height: 32)
                .background(Circle().fill(.quaternary))
                .frame(width: DesignTokens.Layout.touchTarget, height: DesignTokens.Layout.touchTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }
}

/// One provider's usage line: its disc, its windows' bars (`UsageBarTrack`, each in its level's colour with its period
/// mark), the lead figure in a right-aligned column as wide as "100%", in its level's colour from 80 %.
private struct HomeUsageLineView: View {
    let line: HomeUsageLine
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 9) {
            SidebarAgentDisc(kind: line.kind, diameter: 20)
            VStack(spacing: 4) {
                ForEach(line.bars, id: \.window) { b in
                    UsageBarTrack(percent: b.percent, level: b.level, elapsed: b.elapsed).frame(height: 5)
                }
            }
            ZStack(alignment: .trailing) {
                figure(UsageMeters.percentText(100)).hidden()
                if let f = line.figure {
                    figure(UsageMeters.percentText(f))
                        .foregroundStyle(line.level == .normal ? theme.color(.text) : theme.color(UsageBarTrack.fill(line.level)))
                }
            }
        }
        .frame(minHeight: 24)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(L10n.agentName(line.kind))
        .accessibilityValue(line.figure.map(UsageMeters.percentText) ?? "")
    }

    private func figure(_ text: String) -> some View {
        Text(text).font(.footnote.weight(.semibold)).monospacedDigit().lineLimit(1).fixedSize()
    }
}

/// The readings' one age, worded as the usage widget's label ("Updated 12 minutes ago"), ticked by the system.
struct UsageAgeText: View {
    let date: Date

    var body: some View {
        // The app's "Updated %@" around the ticking part.
        let parts = L10n.t("usage.updated", "\u{0}").components(separatedBy: "\u{0}")
        let ago = Text(.currentDate, format: SystemFormatStyle.DateReference(to: date, allowedFields: [.minute, .hour, .day], maxFieldCount: 1))
        Text("\(parts[0])\(ago)\(parts.count > 1 ? parts[1] : "")")
            .font(.footnote).foregroundStyle(.tertiary).lineLimit(1).minimumScaleFactor(0.8)
    }
}
#endif
