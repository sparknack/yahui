#if os(iOS)
import AppState
import DesignSystem
import ChatHost
import PhoneState
import SwiftUI

// The pane screen's popups: the tab list, the pane switcher and
// the pane menu are presented the same way: a glass panel that covers only
// what it covers (no dimmed screen), while the content behind steps back a
// little (`Recede`, PaneScreen); a tap beside the panel closes it. Reduce
// Motion: they fade.

/// A popup's way in and out: from the corner it belongs to, or a fade.
@MainActor func popupTransition(_ anchor: UnitPoint, reduceMotion: Bool) -> AnyTransition {
    reduceMotion ? .opacity : .scale(scale: 0.85, anchor: anchor).combined(with: .opacity)
}

/// Pull down on (or tap) the tab capsule (design: Tabs › iPhone 3/3): one
/// row per tab in Herdr's order, then a "+" capsule for a new tab; tap to
/// switch. During a drag down from the capsule the row under the finger is
/// marked, and letting go there picks it (TabCapsule).
struct TabList: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tabs: [TabInfo]
    let current: String
    let stage: PopupStage
    let reduceMotion: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let model = env.model
        let newTab = model.canNewTab(ref)
        let rows = tabs.count + (newTab.isHidden ? 0 : 1)
        ScrollView {
            VStack(spacing: 6) {
                ForEach(tabs) { t in
                    Button {
                        model.window.selectTab(t.id, in: t.workspaceId)
                        close()
                    } label: { bar(t) }
                    .buttonStyle(.plain)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.rows[t.id] = $0 }
                    .accessibilityIdentifier("tablist.\(t.label)")
                    .accessibilityValue(stage.hover == t.id ? "target" : "")
                }
                if !newTab.isHidden { add(newTab) }
            }
            .padding(8)
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(maxHeight: min(CGFloat(rows) * 58 + 16, 460))
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.list = $0 }
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.top, 52)
        .gesture(DragGesture(minimumDistance: 20).onEnded { v in if v.translation.height < -40 { close() } })
        .transition(popupTransition(.top, reduceMotion: reduceMotion))
        .accessibilityAddTraits(.isModal)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tablist")
        .onDisappear { stage.rows = [:]; stage.list = .null }
    }

    /// The "+" at the foot: a capsule like a tab's, for a new tab in this workspace.
    private func add(_ availability: Availability) -> some View {
        let m = env.model, ws = ref
        let hover = stage.hover == PopupStage.newTabRow
        return Button {
            close()
            Task { await m.newTab(in: ws) }
        } label: {
            Image(systemName: "plus").font(.system(size: 17, weight: .semibold)).foregroundStyle(theme.color(.link))
                .frame(maxWidth: .infinity)
                .frame(height: 52)
                .background(Capsule().fill(theme.color(.text).opacity(hover ? 0.12 : 0.05)))
                .contentShape(Capsule())
                .overlay(Capsule().strokeBorder(theme.color(.link), lineWidth: hover ? 2 : 0).allowsHitTesting(false))
        }
        .buttonStyle(.plain)
        .disabled(!availability.isEnabled)
        .opacity(availability.isEnabled ? 1 : 0.45)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { f in
            if availability.isEnabled { stage.rows[PopupStage.newTabRow] = f } else { stage.rows[PopupStage.newTabRow] = nil }
        }
        .accessibilityLabel(PL10n.t("tab.newTab"))
        .accessibilityHint(availability.reason ?? "")
        .accessibilityIdentifier("tablist.add")
    }

    private func bar(_ t: TabInfo) -> some View {
        let model = env.model
        let facts = t.paneIds.map { PaneFacts(model: model, machineId: ref.machineId, paneId: $0) }
        let attention = facts.contains(where: \.attention)
        let lead = facts.first(where: \.attention) ?? facts.first(where: { $0.agentKind != nil }) ?? facts.first
        var line = lead?.status ?? ""
        if t.paneIds.count > 1 { line = PL10n.count("tab.panes", t.paneIds.count) + (line.isEmpty ? "" : " · \(line)") }
        let on = t.id == current
        let hover = stage.hover == t.id
        return HStack(spacing: 10) {
            if attention { Circle().fill(theme.color(.attention)).frame(width: 8, height: 8) }
            VStack(alignment: .leading, spacing: 2) {
                Text(t.label).font(.system(size: 15, weight: .semibold)).foregroundStyle(theme.color(.text))
                Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            if t.paneIds.count > 1 {
                MiniMap(rects: PaneMap.rects(t.layout, paneIds: t.paneIds, gap: 0.08),
                        current: model.window.focusedPane(in: t) ?? "")
                    .frame(width: 22, height: 22)
                    .padding(4)
                    .background(RoundedRectangle(cornerRadius: 7).fill(theme.color(.nativeCanvas)))
            }
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
        .background(Capsule().fill(on ? theme.color(.link).opacity(0.14) : theme.color(.text).opacity(hover ? 0.12 : 0.05)))
        .contentShape(Capsule())
        .overlay(Capsule().strokeBorder(theme.color(.link), lineWidth: on || hover ? 2 : 0).allowsHitTesting(false))
        .scaleEffect(hover && !reduceMotion ? 1.02 : 1)
        .animation(.spring(duration: 0.2), value: hover)
    }

    private func close() { withAnimation(.spring(duration: 0.3)) { env.nav.tabListOpen = false } }
}

/// The pane switcher (design: Pane plates › iPhone 1/3): the map grown into
/// a panel, one tile per pane in the tab's layout; tap a tile to switch, long
/// press for Show Chat / Show Terminal and the pane's Split Right, Split Down,
/// Rename Pane… and Close Pane. Under the layout, the workspaces shown last
/// (RecentWorkspaces): one column, or, when this workspace is in a Workspace
/// Group, the group's beside it; a capsule opens its workspace on the pane it
/// showed last. During a drag from the pane button the tile or capsule under the
/// finger is marked, and letting go there switches.
struct PaneSwitcher: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo
    let current: String
    let stage: PopupStage
    let reduceMotion: Bool
    @Environment(\.theme) private var theme

    private var machineId: String { ref.machineId }

    var body: some View {
        let model = env.model
        let rects = PaneMap.rects(tab.layout, paneIds: tab.paneIds, gap: 0.035)
        let columns = env.recents.columns(current: ref, model: model, chosenGroup: env.nav.group)
        let hasRecents = !columns.all.isEmpty || !columns.inGroup.isEmpty
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(tab.label).font(.subheadline.weight(.semibold))
                Text("· " + PL10n.count("tab.panes", tab.paneIds.count)).font(.subheadline).foregroundStyle(.secondary)
                Spacer()
                Button(PL10n.t("pane.done")) { close() }.font(.subheadline).accessibilityIdentifier("switcher.done")
            }
            GeometryReader { g in
                ForEach(rects, id: \.0) { id, r in
                    tile(id).frame(width: r.w * g.size.width, height: r.h * g.size.height)
                        .position(x: r.midX * g.size.width, y: r.midY * g.size.height)
                }
            }
            // A little shorter with the recent capsules under it, so the panel fits a small phone.
            .frame(height: hasRecents ? 250 : 300)
            if hasRecents {
                HStack(alignment: .top, spacing: 8) {
                    column("all", title: PL10n.t("pane.recent"), columns.all)
                    if let g = columns.group { column("group", title: g.name, columns.inGroup) }
                }
                .padding(.top, 2)
            }
            Text(PL10n.t("pane.switch.hint")).font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity)
        }
        .padding(14)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.top, 52)
        .gesture(DragGesture(minimumDistance: 20).onEnded { v in if v.translation.height < -40 { close() } })
        .transition(popupTransition(.topTrailing, reduceMotion: reduceMotion))
        .accessibilityAddTraits(.isModal)
        .onChange(of: model.refreshCount) { _, _ in if tab.paneIds.isEmpty { close() } }
        .onDisappear { stage.tiles = [:]; stage.capsules = [:] }
    }

    private func tile(_ id: String) -> some View {
        let model = env.model
        let f = PaneFacts(model: model, machineId: machineId, paneId: id)
        let on = id == current
        let hover = stage.hover == id
        let toggle = model.canToggleChat(machineId, id)
        return Button {
            model.window.focusPane(id, in: tab.id)
            close()
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack { Spacer(); if f.attention { Circle().fill(theme.color(.attention)).frame(width: 8, height: 8) } }
                Spacer(minLength: 0)
                Text(f.title).font(.subheadline.weight(.semibold)).lineLimit(2)
                    .foregroundStyle(on ? theme.color(.nativeCanvas) : theme.color(.text))
                HStack(spacing: 4) {
                    if f.agentKind != nil { AgentMark(kind: f.agentKind, size: 11) }
                    Text(f.status).font(.caption2).lineLimit(1)
                }
                .foregroundStyle(on ? theme.color(.nativeCanvas).opacity(0.85) : theme.color(.secondary))
            }
            .padding(10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 14).fill(on ? theme.color(.link) : theme.color(.text).opacity(hover ? 0.16 : 0.06)))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(hover ? theme.color(.link) : theme.color(.neutralBorder), lineWidth: hover ? 2.5 : (on ? 0 : 1)))
            .scaleEffect(hover && !reduceMotion ? 1.03 : 1)
            .animation(.spring(duration: 0.2), value: hover)
        }
        .buttonStyle(.plain)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.tiles[id] = $0 }
        .contextMenu {
            if toggle.isEnabled {
                let mode = model.paneMode(machineId, id)
                Button(mode == .chat ? PL10n.t("pane.showTerminal") : PL10n.t("pane.showChat"),
                       systemImage: mode == .chat ? "terminal" : "bubble.left.and.text.bubble.right") {
                    env.setMode(mode == .chat ? .terminal : .chat, machineId, id)
                    model.window.focusPane(id, in: tab.id)
                    close()
                }
            } else if let why = toggle.reason {
                Text(why)
            }
            // The pane menu's own commands, on this pane (the long-pressed one, shown or not).
            let commands = PaneCommands.switcherMenu(model, machineId, id)
            if !commands.isEmpty { Divider() }
            ForEach(commands) { c in
                Button(role: c.destructive ? .destructive : nil) {
                    close()
                    c.run()
                } label: {
                    Label {
                        Text(c.title)
                        if let why = c.availability.reason { Text(why) }
                    } icon: {
                        Image(systemName: c.icon)
                    }
                }
                .disabled(!c.availability.isEnabled)
                .accessibilityIdentifier("switcher.menu.\(c.id)")
            }
        }
        .accessibilityIdentifier("switcher.tile.\(f.title)")
        .accessibilityValue(hover ? "target" : "")
    }

    /// A column of recent capsules under its title ("Recent", or the group's name).
    private func column(_ key: String, title: String, _ visits: [RecentWorkspaces.Visit]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).lineLimit(1)
                .padding(.leading, 6)
                .accessibilityAddTraits(.isHeader)
            ForEach(visits, id: \.workspace) { v in capsule(key, v.workspace) }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("switcher.recent.\(key)")
    }

    /// A recent workspace: its name and, when the pane it opens on runs an agent, that agent's mark
    /// and state (the tiles' own facts).
    private func capsule(_ column: String, _ ws: WorkspaceRef) -> some View {
        let model = env.model
        let key = PopupStage.capsuleKey(column, ws)
        let name = model.catalog.workspace(ws)?.label ?? ""
        let facts = env.recents.paneToOpen(ws, model: model).map { PaneFacts(model: model, machineId: ws.machineId, paneId: $0) }
        let agent = facts?.agentKind != nil ? facts : nil
        let hover = stage.hover == key
        return Button {
            withAnimation(.spring(duration: 0.3)) { env.recents.open(ws, model: model, nav: env.nav) }
        } label: {
            HStack(spacing: 8) {
                if let agent { AgentMark(kind: agent.agentKind, size: 14) }
                VStack(alignment: .leading, spacing: 1) {
                    Text(name).font(.subheadline.weight(.semibold)).foregroundStyle(theme.color(.text)).lineLimit(1)
                    if let agent { Text(agent.status).font(.caption2).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: 0)
                if facts?.attention == true { Circle().fill(theme.color(.attention)).frame(width: 7, height: 7) }
            }
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(Capsule().fill(theme.color(.text).opacity(hover ? 0.12 : 0.05)))
            .contentShape(Capsule())
            .overlay(Capsule().strokeBorder(theme.color(.link), lineWidth: hover ? 2 : 0).allowsHitTesting(false))
            .scaleEffect(hover && !reduceMotion ? 1.02 : 1)
            .animation(.spring(duration: 0.2), value: hover)
        }
        .buttonStyle(.plain)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.capsules[key] = ($0, ws) }
        .accessibilityIdentifier("switcher.recent.\(column).\(name)")
        .accessibilityValue(hover ? "target" : "")
    }

    private func close() { withAnimation(.spring(duration: 0.3)) { env.nav.paneSwitcherOpen = false } }
}

extension PaneMenu.Item {
    /// A command the pane switcher's long-press menu shares (PaneCommands).
    init(_ c: PaneCommand, group: Int = 0) {
        self.init(id: c.id, title: c.title, icon: c.icon, availability: c.availability, destructive: c.destructive, group: group, run: c.run)
    }
}

/// The pane button's menu: the tab's and the pane's commands,
/// the same the Mac offers (its availability: a command the source does not
/// have is left out; one it cannot run now is shown dimmed with the reason).
struct PaneMenu: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo
    let pane: String
    let reduceMotion: Bool
    @Environment(\.theme) private var theme

    struct Item: Identifiable {
        let id: String
        let title: String
        let icon: String
        let availability: Availability
        var destructive = false
        /// Items of one group sit together; a divider between groups.
        var group = 0
        let run: @MainActor () -> Void
    }

    var items: [Item] {
        let m = env.model, mid = ref.machineId
        var out: [Item] = [
            Item(id: "newTab", title: PL10n.t("pane.menu.newTab"), icon: "plus.square.on.square", availability: m.canNewTab(ref)) {
                Task { await m.newTab(in: ref) }
            },
            Item(PaneCommands.splitRight(m, mid, pane)),
            Item(PaneCommands.splitDown(m, mid, pane)),
            // An idle shell pane: start an agent in it (the agent choice without Shell).
            Item(id: "startAgent", title: L10n.t("menu.startAgent"), icon: "sparkles", availability: m.canStartAgent(mid, pane)) {
                m.openStartAgent(mid, pane)
            },
        ]
        let toggle = m.canToggleChat(mid, pane)
        let chat = m.paneMode(mid, pane) == .chat
        out.append(Item(id: chat ? "toTUI" : "toGUI", title: PL10n.t(chat ? "pane.menu.toTUI" : "pane.menu.toGUI"),
                        icon: chat ? "terminal" : "bubble.left.and.text.bubble.right", availability: toggle, group: 1) { [env] in
            env.setMode(chat ? .terminal : .chat, mid, pane)
        })
        // Changes…: when the workspace is a repository with changes (uncommitted or on the branch).
        if let c = m.changesModel(machineId: mid, workspaceId: ref.workspaceId), let s = c.status,
           s.counts.uncommitted > 0 || (s.counts.branch ?? 0) > 0 {
            let n = Int(s.counts.uncommitted)
            out.append(Item(id: "changes", title: n > 0 ? L10n.t("changes.menuCount", n) : L10n.t("changes.menu"), icon: "plusminus",
                            availability: .enabled, group: 1) { [env, ref] in
                env.changesSheet = ref
            })
        }
        out.append(Item(id: "switchPane", title: PL10n.t("pane.menu.switchPane"), icon: "square.grid.2x2", availability: .enabled,
                        group: 2) { [env] in
            env.nav.paneSwitcherOpen = true
        })
        // The names (Herdr's pane.rename and tab.rename): the new one in an alert (PaneScreen).
        out.append(Item(PaneCommands.renamePane(m, mid, pane), group: 3))
        out.append(Item(id: "renameTab", title: PL10n.t("pane.menu.renameTab"), icon: "character.cursor.ibeam",
                        availability: m.canRenameTab(mid, tab.id), group: 3) { [tab] in
            m.beginRename(.tab, machineId: mid, id: tab.id)
        })
        out.append(Item(PaneCommands.closePane(m, mid, pane), group: 4))
        out.append(Item(id: "closeTab", title: PL10n.t("pane.menu.closeTab"), icon: "xmark.rectangle", availability: m.canCloseTab(mid, tab.id),
                        destructive: true, group: 4) {
            Task { await m.requestCloseTab(mid, tab.id) }
        })
        return out.filter { !$0.availability.isHidden }
    }

    var body: some View {
        let list = self.items
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.element.id) { i, item in
                if i > 0, list[i - 1].group != item.group {
                    Divider().padding(.horizontal, 10)
                }
                row(item)
            }
        }
        .padding(.vertical, 6)
        .frame(width: 250)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.trailing, 12)
        .padding(.top, 52)
        .transition(popupTransition(.topTrailing, reduceMotion: reduceMotion))
        .accessibilityAddTraits(.isModal)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pane.menu")
    }

    private func row(_ item: Item) -> some View {
        let enabled = item.availability.isEnabled
        return Button {
            withAnimation(.spring(duration: 0.3)) {
                env.nav.paneMenuOpen = false
                item.run()
            }
        } label: {
            HStack(spacing: 12) {
                Image(systemName: item.icon).frame(width: 22)
                    .foregroundStyle(item.destructive ? theme.color(.danger) : theme.color(.link))
                VStack(alignment: .leading, spacing: 1) {
                    Text(item.title).foregroundStyle(item.destructive ? theme.color(.danger) : theme.color(.text))
                    if let why = item.availability.reason {
                        Text(why).font(.caption2).foregroundStyle(.secondary).lineLimit(2)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.45)
        .accessibilityIdentifier("pane.menu.\(item.id)")
    }
}
#endif
