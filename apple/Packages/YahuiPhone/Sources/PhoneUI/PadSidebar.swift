#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ProviderMarks
import ShellUI
import SwiftUI

/// Home in the window's sidebar card (iPad at regular width, the iPhone Duo laid flat), in the Mac sidebar's style: the
/// search field (`HomeStack`, one search text for every list), the filter chips under it (`HomeChipsRow`), the list,
/// then the foot (`PadSidebarFoot`): one row of the connection's state, the usage meters, New Workspace and Settings.
/// A workspace opens in the window beside it, and its row stays marked. With a hardware keyboard, ↓ ↑ in the
/// search field move a highlight through the hits, Return opens it, Esc clears the text, then leaves the field.
struct PadSidebar: View {
    let env: PhoneEnvironment
    let openSettings: () -> Void
    @Environment(\.sidebarOverlays) private var overlays

    var body: some View {
        let nav = env.nav
        let model = env.model
        let groups = env.tabGroups
        let grouped = model.preferences.groupProjects
        let tab = nav.sidebarTab(grouped: grouped, groups: groups.map(\.id))
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let status = StatusSlot(env: env, slot: slot, fills: false) { env.connectionShown = true }
        VStack(spacing: 0) {
            HomeStack(env: env, tab: tab, path: Binding(get: { nav.sidebarPath(for: tab) }, set: { nav.setPath($0, for: tab) }),
                      search: Binding(get: { nav.search }, set: { nav.search = $0 }))
                // Each list its own stack, as in the iPhone's tab bar.
                .id(tab)
            PadSidebarFoot(env: env, status: status, usage: UsageMeters.slot(slot), openSettings: openSettings)
        }
        .environment(\.homeSidebarPick, pick)
        .sheet(isPresented: Binding(get: { env.connectionShown }, set: { env.connectionShown = $0 })) { ConnectionSheet(env: env) }
        // A workspace's new name from a row's menu (the window presents the other dialogs).
        .modifier(HomeDialogs(env: env, phone: false))
        .onChange(of: grouped, initial: true) { _, on in nav.followProjects(grouped: on) }
        // The search field's list keys while it has the keyboard (a hardware keyboard).
        .onChange(of: nav.searchFocused, initial: true) { _, focused in listKeys(focused) }
        .onDisappear { PadKeyMonitor.fieldKeys = nil }
    }

    private var pick: HomeSidebarPick {
        let model = env.model
        return HomeSidebarPick(open: { [env, overlays] ref in
            Self.show(ref, agent: nil, env: env, overlays: overlays)
        }, openAgent: { [env, overlays] agent, ref in
            Self.show(ref, agent: agent, env: env, overlays: overlays)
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

    /// A workspace row picked: the window shows it. An agent (a Needs-you row, a pick of a row's coin,
    /// `PhoneEnvironment.openAgent`: its Agents row) goes to its pane: its tab, the pane unfolded and
    /// focused (`AppModel.select(rowId:)`), as on iPhone. The sidebar hides where it lies over the window.
    private static func show(_ ref: WorkspaceRef, agent: String?, env: PhoneEnvironment, overlays: Bool) {
        let model = env.model
        if let agent, model.sidebar.tree.row(agent) != nil {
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
                // Only as far as brings it into view: a chip already seen keeps the row where it is.
                DispatchQueue.main.async { withAnimation(.snappy) { proxy.scrollTo(c) } }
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


/// The sidebar's foot, under a hairline: one row. The connection's state (the status slot's) while something is not
/// well; the usage meters while all is well (`UsageMeters.slot`, `HomeUsage.meters`), side by side at equal widths in
/// the room the row leaves them (`HomeUsageRow`), one touch target; New Workspace; Settings. A tap on the meters shows
/// every shown provider's readings in a popover anchored on them (`PadUsagePopover`). The keyboard and the home
/// indicator keep clear of it (the sidebar's safe area).
struct PadSidebarFoot: View {
    let env: PhoneEnvironment
    let status: StatusSlot
    let usage: UsageSlot
    let openSettings: () -> Void
    @State private var readingsShown = false
    /// The room the row leaves the meters, and the widest number ("100%") as the meters draw it.
    @State private var room: CGFloat = 0
    @State private var numberWidth: CGFloat = 0
    @Environment(\.theme) private var theme
    @Environment(\.displayScale) private var displayScale

    /// The provider's disc in a meter.
    static let mark: CGFloat = 20

    var body: some View {
        let model = env.model
        let shown = usage == .meters ? Array(model.usage.shown.prefix(UsageMeters.maxProviders)) : []
        HStack(spacing: HomeUsageRow.spacing) {
            if status.shows { status }
            if shown.isEmpty {
                Spacer(minLength: 4)
            } else {
                meters(shown)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { room = $0 }
            }
            if !model.canNewWorkspace.isHidden {
                roundButton("plus", label: ShortcutCommand.newWorkspace.title, id: "home.newWorkspace") { model.openNewWorkspace() }
            }
            roundButton("gearshape", label: PL10n.t("settings.title"), id: "sidebar.settings", action: openSettings)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background {
            PadUsageMeterView.numberText(UsageMeters.percentText(100)).hidden().fixedSize()
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { numberWidth = $0 }
        }
        .overlay(alignment: .top) {
            Rectangle().fill(Color(uiColor: .separator)).frame(height: 1 / max(displayScale, 1)).accessibilityHidden(true)
        }
        .onChange(of: shown.isEmpty) { _, empty in if empty { readingsShown = false } }
    }

    /// The meters: one button that shows the readings. The numbers only while the room holds one in every meter
    /// (`HomeUsageRow.numbers`).
    private func meters(_ shown: [ProviderUsageInfo]) -> some View {
        let model = env.model
        let numbers = HomeUsageRow.numbers(width: room, meters: shown.count, mark: Self.mark, numberWidth: numberWidth)
        let column = numbers ? numberWidth : nil
        return Button { readingsShown = true } label: {
            // The bars and their period marks move at the readings' moments (`HomeUsageTicks`).
            TimelineView(HomeUsageTicks(providers: shown)) { t in
                let meters = HomeUsage.meters(shown, slot: .meters, now: t.date) { [model] in model.machineName($0) }
                HStack(spacing: HomeUsageRow.spacing) {
                    ForEach(meters) { m in
                        PadUsageMeterView(meter: m, mark: Self.mark, number: column)
                            .frame(minWidth: HomeUsageRow.least(mark: Self.mark, numberWidth: column),
                                   maxWidth: HomeUsageRow.greatest(mark: Self.mark, numberWidth: column))
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(meters.map(\.spoken).joined(separator: "; "))
            }
            .frame(minHeight: DesignTokens.Layout.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("sidebar.usage")
        .popover(isPresented: $readingsShown, attachmentAnchor: .rect(.bounds), arrowEdge: .bottom) {
            PadUsagePopover(model: model)
                .presentationCompactAdaptation(.popover)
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

/// One provider's meter in the foot's row: its disc, its bars one over the other, the shorter window on top (each in
/// its level's colour with its period mark, `UsageBarTrack`), and, while the row holds numbers, a column as wide as
/// "100%" with the meter's number from 80 % in its level's colour.
private struct PadUsageMeterView: View {
    let meter: HomeUsageMeter
    let mark: CGFloat
    /// The number column's width; nil: the row holds no numbers.
    let number: CGFloat?
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: HomeUsageRow.gap) {
            SidebarAgentDisc(kind: meter.kind, diameter: mark)
            VStack(spacing: 4) {
                ForEach(meter.bars, id: \.window) { b in
                    UsageBarTrack(percent: b.percent, level: b.level, elapsed: b.elapsed).frame(height: 5)
                }
            }
            .frame(minWidth: HomeUsageRow.barMinWidth, maxWidth: .infinity)
            if let number {
                Self.numberText(meter.number ?? "")
                    .foregroundStyle(theme.color(UsageBarTrack.fill(meter.level)))
                    .frame(width: number, alignment: .trailing)
            }
        }
    }

    /// A number as the meter draws it: on one line, at its own width.
    static func numberText(_ text: String) -> some View {
        Text(text).font(.footnote.weight(.semibold)).monospacedDigit().lineLimit(1).fixedSize()
    }
}
#endif
