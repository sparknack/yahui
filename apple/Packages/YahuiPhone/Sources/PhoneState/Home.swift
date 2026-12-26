import AppState
import Foundation

/// One row of a Home tab's list (design: Workspace window › iPhone
/// "Home: everything by machine, needs-you first"; one tab each).
public struct HomeRow: Equatable, Sendable, Identifiable {
    public enum Kind: Equatable, Sendable {
        /// Opens a workspace's panes.
        case workspace(WorkspaceRef)
        /// Opens a list of workspaces (a project, or a workspace with linked worktrees or unplaced
        /// terminals); a machine's or a workspace's Unplaced group (`SidebarItem.unplacedId`).
        case group
        /// A live terminal shown in no pane (herdr-core, `TerminalInfo.unplaced`), in an Unplaced group: it opens
        /// in the peek.
        case terminal(machineId: String, terminalId: String)
        /// A machine's header line under a project (the Mac sidebar's machine header, one per runtime as there): its
        /// workspaces (`children`) follow it at its own level while it is open (`open`); a tap folds them.
        case header(machineId: String?)
    }

    public var id: String
    public var kind: Kind
    public var title: String
    /// "3 workspaces", "2 tabs" (never a workspace's branch); nil: a one-line row. A row with agent coins says nothing
    /// of its agents here (the coins say it); a terminal in no pane (no coins) says its agent's state ("Codex idle",
    /// "Shell").
    public var subtitle: String?
    /// `folder` (project or workspace), `branch` (linked worktree).
    public var icon: String
    /// The row asks for the user (drawn by its coins, else by the attention dot: `showsAttentionDot`).
    public var attention: Bool
    /// The machine cannot take it now (offline, upgrade, stale): shown dimmed.
    public var disabled: Bool
    /// For a group: the rows it opens; for a machine's header: its rows.
    public var children: [HomeRow]
    /// A project's origin remote (its icon from GitHub, when on).
    public var remoteURL: String? = nil
    /// An agent row's agent (`icon` "agent": its own mark).
    public var agentKind: String? = nil
    /// A workspace's row (a linked worktree's too): its hue (`SidebarRow.hue`), nil on every other row.
    public var hue: Int? = nil
    /// The agents at the row's end (`AgentCoins`, the Mac's stack rule): a workspace's, a project's or a group's,
    /// rolled up as the row stands for them (a group opens a list: everything in it).
    public var coins: [AgentCoins.Item] = []
    /// An agent's row (Needs you, `icon` "coin"): its agent works (its coin's arc turns).
    public var working = false
    /// An agent's row that waits on the user: what it waits for, at the row's end ("Needs you", "Needs approval").
    public var waits: String? = nil
    /// An agent's row whose status alerts are muted: the muted glyph at its end, no state words.
    public var muted = false
    /// A machine's header: its rows are listed under it, by the Mac sidebar's fold of its id (`SidebarStore.isCollapsed`,
    /// one state for both).
    public var open = true

    /// The 8 pt attention dot: only while the row asks for the user and neither a coin (`AgentCoins.showsDot`) nor its
    /// waiting words say it.
    public var showsAttentionDot: Bool { waits == nil && AgentCoins.showsDot(attention: attention, coins: coins) }

    /// The row has one line: the density puts line 2 after the title (`twoLines` off), or it has no line 2.
    public func oneLine(twoLines: Bool) -> Bool { !twoLines || subtitle == nil }

    /// What leads the row, by the Mac sidebar's rule (`SidebarLeading`): its project's picture when `ownIcon` (the
    /// picture of `remoteURL` is at hand), else its workspace's colour block, else its symbol (`icon`).
    public func leading(ownIcon: Bool) -> SidebarLeading { SidebarLeading.of(hue: hue, ownIcon: ownIcon) }

    /// The row opens in place, its rows indented under it (a project, a
    /// repository with its worktrees): the only rows with a chevron. A row
    /// that opens its panes has none.
    public var expandsInPlace: Bool { kind == .group }

    /// The lines under the row while it is open: its children, a machine's header followed by its own rows while the
    /// header is open (closed: the header alone).
    public var lines: [HomeRow] {
        children.flatMap { c -> [HomeRow] in
            guard case .header = c.kind else { return [c] }
            return c.open ? [c] + c.children : [c]
        }
    }

    /// What the row shows at its end, by the Mac sidebar's rule (`SidebarRow.shown`): closed, the coins and the
    /// attention of everything under it (as it is built); open (its rows listed under it), none of them, since its
    /// rows show their own and a parent's own agents are on its own line among them. A row that opens a pushed list
    /// is never open in this sense.
    public func shown(open: Bool) -> HomeRow {
        guard open else { return self }
        var r = self
        r.coins = []
        r.attention = false
        return r
    }
}

public struct HomeSection: Equatable, Sendable, Identifiable {
    public var id: String
    /// "Projects", a machine's label, (Needs you) a project's name, or (Groups) the group's name.
    public var title: String
    public var rows: [HomeRow]
    /// A group's members not reachable (the line under its rows).
    public var footer: String?
    /// A machine's section (Machines tab): its machine, for New Workspace… on its header.
    public var machineId: String? = nil
    /// A machine's section of one runtime (Machines tab, a machine with more than one): the runtime
    /// and its instance, drawn with the machine's name (`title`); nil while "Show backends" is off
    /// (`AppPreferences.shownRuntime`), the section still its runtime's.
    public var detail: String? = nil
    /// A machine's state when it cannot take work: "Offline", "Upgrade needed" (`HomeModel.headerState`).
    public var state: String? = nil
    /// Needs you: the agent group the section is (its header folds it, `HomeModel.needsYou`); nil for every other.
    public var agentGroup: SidebarAgentGroupKind? = nil
    /// An agent group's agents, also while it is folded (its header says how many).
    public var count = 0
    /// An agent group is open: its rows are listed (a folded one has none).
    public var open = true
    /// A machine's section: its header as it folds (`HomeRow.Kind.header`, as `HomeRow.shown` leaves it: closed, the
    /// coins and the attention of its rows); nil for a header that does not fold (Projects, a group's name).
    public var header: HomeRow? = nil

    /// What the header says after the title, on the same line: the runtime, then the state.
    public var words: String? { HomeModel.line([detail, state]) }

    /// The rows listed under the header: none while a machine's header is closed (`rows` keeps them, so Recent keeps
    /// the section).
    public var shownRows: [HomeRow] { header?.open == false ? [] : rows }
}

/// Builds Home's tabs from the sidebar projection and the catalogs (the same
/// rows the Mac sidebar shows: machines, their projects and workspaces; agents
/// that wait on the user).
@MainActor public enum HomeModel {
    /// What a tab's list shows: with text in Home's one search field, the hits of the search over everything
    /// (`AppModel.search`), the same on every tab, in the library's order; with none, the tab's own sections.
    public static func content(_ tab: HomeTab, model: AppModel, search: String, group: String? = nil,
                               needs: NeedsList = .needsYou) -> HomeContent {
        if HomeContent.searches(search) { return .hits(model.search(search)) }
        return .sections(sections(tab, model: model, group: group, needs: needs))
    }

    /// A tab's sections (Settings has none; Groups: the group `group`, `PhoneNavigation.group`; Needs you: what it
    /// lists, `PhoneNavigation.needs`).
    public static func sections(_ tab: HomeTab, model: AppModel, group: String? = nil,
                                needs: NeedsList = .needsYou) -> [HomeSection] {
        switch tab {
        case .all: all(model: model)
        case .needsYou where needs == .recent: recent(model: model, visited: model.recentWorkspaces)
        case .needsYou: needsYou(model: model)
        case .projects: projects(model: model)
        case .machines: machines(model: model)
        case .groups: groups(model: model, group: group)
        }
    }

    /// The group the Groups tab shows: the chosen one, else (none chosen, or gone) the first.
    public static func chosenGroup(model: AppModel, group: String?) -> SidebarGroupRow? {
        let all = model.sidebar.tree.groups
        return all.first { $0.id == group } ?? all.first
    }

    /// The Groups tab: one section, the group's name as its title, its members as the Machines
    /// tab's workspace rows with their machine as line 2 (as the Mac sidebar's group list), and how
    /// many members cannot be reached as the footer.
    public static func groups(model: AppModel, group: String?) -> [HomeSection] {
        guard let g = chosenGroup(model: model, group: group) else { return [] }
        let rows: [HomeRow] = g.members.compactMap { r in
            var leaf = r
            leaf.children = []
            guard var h = row(leaf, model: model, unplaced: false) else { return nil }
            h.subtitle = r.machineId.map { model.machineName($0) }
            return h
        }
        let footer = g.unavailable > 0 ? PL10n.t("home.groupUnavailable", L10n.count("workspaces", g.unavailable)) : nil
        return [HomeSection(id: g.id, title: g.name, rows: rows, footer: footer)]
    }

    /// Everything on Home's Projects and Machines tabs: Projects, then every machine.
    public static func sections(model: AppModel) -> [HomeSection] {
        projects(model: model) + machines(model: model)
    }

    /// All: the Mac sidebar's All (`SidebarItems`, filter All: the projects on several machines, then every machine
    /// with its workspaces, from the same sidebar tree) without its Agents section (the Needs you list has the agents).
    public static func all(model: AppModel) -> [HomeSection] { sections(model: model) }

    /// Projects on several machines (the Mac sidebar's Projects section): the
    /// sidebar lifts them out of their machines.
    public static func projects(model: AppModel) -> [HomeSection] {
        let rows = model.sidebar.tree.sharedProjects.compactMap { project($0, model: model) }
        return rows.isEmpty ? [] : [HomeSection(id: "projects", title: L10n.t("sidebar.section.projects"), rows: rows)]
    }

    /// One section per machine, in the user's machine order (the projection's):
    /// its own projects and workspaces.
    public static func machines(model: AppModel) -> [HomeSection] {
        var out: [HomeSection] = []
        let inProjects = model.sidebar.tree.projectWorkspaceOwners()
        for m in model.sidebar.tree.machines where m.kind == .machine {
            let state = headerState(m, known: m.machineId.flatMap { model.connection.machine($0) } != nil)
            // A machine with more than one runtime (Herdr and herdr-core may both
            // have `tb-alpha`): one section per runtime, as the Mac's subheaders. The machine's own unplaced
            // terminals (in no workspace) are each runtime's Unplaced group, last in its section.
            let runtimes = m.machineId.flatMap { model.catalog.runtimes($0) } ?? []
            let loose = m.machineId.map { model.catalog.unplacedTerminals($0)[String?.none] ?? [] } ?? []
            let groups = SidebarGrouping.groups(of: m, runtimes: runtimes, unplaced: loose)
            let parts: [(id: String, header: String?, runtimeId: String?, rows: [SidebarRow], unplaced: [TerminalInfo])] =
                groups.isEmpty ? [(m.id, nil, nil, m.children, [])] : groups.map { ($0.id, $0.header, $0.runtimeId, $0.rows, $0.unplaced) }
            for g in parts {
                var rows = g.rows.compactMap { row($0, model: model) }
                if let m = m.machineId, let u = unplacedGroup(g.id, machineId: m, g.unplaced, disabled: false, model: model) {
                    rows.append(u)
                }
                // A machine whose workspaces are all in Projects shows no empty section
                // (still shown when it says why it cannot be reached).
                let owner = [m.machineId, g.runtimeId].compactMap { $0 }.joined(separator: "#")
                guard !rows.isEmpty || (parts.count == 1 && (state != nil || !inProjects.contains(owner))) else { continue }
                let detail = model.preferences.shownRuntime(g.header)
                // The Mac's header of this section: a runtime's own while "Show backends" splits the machine, else the
                // machine's one header over every runtime's lines.
                let runtime = detail == nil ? nil : groups.first { $0.id == g.id }
                let h = header(id: runtime?.id ?? m.id, row: runtime.map { SidebarGrouping.row(of: m, $0) } ?? m, title: m.title,
                               words: line([detail, state]), machineId: m.machineId, rows: rows, model: model)
                out.append(HomeSection(id: g.id, title: m.title, rows: rows, footer: nil, machineId: m.machineId,
                                       detail: detail, state: state, header: h.shown(open: h.open)))
            }
        }
        return out
    }

    /// A machine header's state words: offline (`known`: the connection knows the machine; the row's reachability:
    /// a machine drawn as last seen while this run's first connection is under way is not offline yet,
    /// `SidebarRow.reachable`), else an upgrade needed; nil while it takes work.
    public static func headerState(_ m: SidebarRow, known: Bool) -> String? {
        if known, !m.reachable { return PL10n.t("home.header.offline") }
        if m.upgradeRequired { return PL10n.t("home.header.upgrade") }
        return nil
    }

    /// A sidebar row as a Home row: workspaces open their panes; a row with
    /// children (a project, a workspace with linked worktrees) opens a list, and so does a workspace
    /// with unplaced terminals (`unplaced`: not in a group's flat list), its Unplaced group last.
    static func row(_ r: SidebarRow, model: AppModel, unplaced: Bool = true) -> HomeRow? {
        switch r.kind {
        case .workspace, .project, .home:
            let kids = r.children.compactMap { row($0, model: model, unplaced: unplaced) }
            let ref = r.kind == .workspace ? r.machineId.flatMap { m in r.workspaceId.map { WorkspaceRef(machineId: m, workspaceId: $0) } } : nil
            let terminals = terminals(of: r, model: model)
            let hue = r.kind == .workspace ? r.hue : nil
            // The workspace's unplaced terminals (their `herdr.space` label names it): its Unplaced group, last under it.
            let loose = unplaced ? ref.flatMap { unplacedGroup(r.id, machineId: $0.machineId,
                                                               model.catalog.unplacedTerminals($0.machineId)[$0.workspaceId] ?? [],
                                                               disabled: r.disabled, model: model) } : nil
            // A group opens a list, so its row stands for everything in it (collapsed).
            let attention = Self.attention(r, expanded: false, model: model, placed: terminals) || loose?.attention == true
            if kids.isEmpty, loose == nil, let ref {
                return HomeRow(id: r.id, kind: .workspace(ref), title: r.title, subtitle: tabs(workspace: ref, model: model),
                               icon: r.linkedWorktree ? "branch" : "folder", attention: attention, disabled: r.disabled, children: [],
                               remoteURL: model.projectIconRemote(r), hue: hue, coins: AgentCoins.items(r.marks))
            }
            guard !kids.isEmpty || ref != nil else { return nil }
            var children = kids
            // A workspace with linked worktrees: itself first, then its worktrees, each on its
            // own line, so its own line shows its own agents only (expanded).
            if let ref {
                children.insert(HomeRow(id: r.id + "#self", kind: .workspace(ref), title: r.title,
                                        subtitle: tabs(workspace: ref, model: model), icon: "folder",
                                        attention: Self.attention(r, expanded: true, model: model), disabled: r.disabled, children: [],
                                        remoteURL: model.projectIconRemote(r), hue: hue,
                                        coins: AgentCoins.items(r.shown(expanded: true).marks)), at: 0)
            }
            // A workspace that opens a list for its unplaced terminals alone keeps its own line.
            let line2 = kids.isEmpty ? ref.flatMap { Self.tabs(workspace: $0, model: model) } : L10n.count("workspaces", children.count)
            if let loose { children.append(loose) }
            return HomeRow(id: r.id, kind: .group, title: r.title, subtitle: line2, icon: "folder",
                           attention: attention, disabled: r.disabled, children: children,
                           remoteURL: model.projectIconRemote(r), hue: hue, coins: AgentCoins.items(r.marks))
        case .machine, .agent:
            return nil
        }
    }

    /// An Unplaced group (`parentId`: the section's or the workspace's row) of `terminals` in the catalog's order
    /// (`CatalogStore`: live ones only, each by name), a sub-agent right after the terminal that
    /// started it, as the Mac sidebar lists them; nil without any.
    static func unplacedGroup(_ parentId: String, machineId: String, _ terminals: [TerminalInfo], disabled: Bool,
                              model: AppModel) -> HomeRow? {
        guard !terminals.isEmpty else { return nil }
        let ids = Set(terminals.map(\.id))
        var rows: [HomeRow] = []
        for t in terminals where t.parentTerminalId.map({ !ids.contains($0) }) ?? true {
            rows.append(terminal(t, machineId: machineId, model: model))
            for c in terminals where c.parentTerminalId == t.id { rows.append(terminal(c, machineId: machineId, model: model)) }
        }
        return HomeRow(id: SidebarItem.unplacedId(parentId), kind: .group, title: L10n.t("sidebar.unplaced"), subtitle: nil,
                       icon: "unplaced", attention: rows.contains(where: \.attention), disabled: disabled, children: rows)
    }

    /// An unplaced terminal's row: its agent's mark, its label, its agent's state.
    static func terminal(_ t: TerminalInfo, machineId: String, model: AppModel) -> HomeRow {
        HomeRow(id: "terminal:\(machineId):\(t.id)", kind: .terminal(machineId: machineId, terminalId: t.id),
                title: t.label.isEmpty ? L10n.t("common.untitled") : t.label,
                subtitle: agentLine([t], model: model, machineId: machineId), icon: "agent",
                attention: model.withRequests(t, machineId: machineId).needsAttention, disabled: false, children: [],
                agentKind: t.agentKind)
    }

    /// A project on several machines: under it each machine's header, that machine's workspaces right after it (a
    /// repository with its linked worktrees opens one level further), as the Mac sidebar lists them.
    static func project(_ p: SidebarRow, model: AppModel) -> HomeRow? {
        var children: [HomeRow] = [], attention = false, disabled = true, machines = 0
        for c in p.children {
            let parts = c.kind == .machine ? headers(c, model: model) : row(c, model: model).map { [$0] } ?? []
            if !parts.isEmpty { machines += 1 }
            for r in parts {
                attention = attention || r.attention
                disabled = disabled && r.disabled
                children.append(c.kind == .machine ? r.shown(open: r.open) : r)
            }
        }
        guard !children.isEmpty else { return nil }
        return HomeRow(id: p.id, kind: .group, title: p.title,
                       subtitle: machines == 1 ? PL10n.t("home.oneMachine") : PL10n.t("home.machines", machines), icon: "folder",
                       attention: attention, disabled: disabled, children: children,
                       remoteURL: model.remoteURL(forProject: p), coins: AgentCoins.items(p.marks))
    }

    /// A project's machine as the Mac sidebar heads it (`SidebarItems`, a machine under a project): one header per
    /// runtime with rows while "Show backends" is on and the machine has more than one, else one; each header holds
    /// its workspaces. A header without workspaces is left out.
    static func headers(_ c: SidebarRow, model: AppModel) -> [HomeRow] {
        let groups = SidebarGrouping.groups(of: c, runtimes: c.machineId.flatMap { model.catalog.runtimes($0) } ?? [])
        let split = model.preferences.showBackends && groups.contains { $0.header != nil }
        let parts: [(id: String, row: SidebarRow, runtime: String?, rows: [SidebarRow])] = split
            ? groups.map { ($0.id, SidebarGrouping.row(of: c, $0), $0.header, $0.rows) }
            : [(c.id, c, nil, groups.flatMap(\.rows))]
        let state = headerState(c, known: c.machineId.flatMap { model.connection.machine($0) } != nil)
        return parts.compactMap { g in
            let rows = g.rows.compactMap { row($0, model: model) }
            guard !rows.isEmpty else { return nil }
            return header(id: g.id, row: g.row, title: c.title, words: line([g.runtime, state]), machineId: c.machineId,
                          rows: rows, model: model)
        }
    }

    /// A machine's header over `rows` (`row`: the Mac's row of the header, the machine's or a runtime's), open or closed
    /// by the Mac sidebar's fold of `id`; it stands for everything under it: its row's agents as coins, and whether any
    /// of it asks for the user (drawn while it is closed, `HomeRow.shown`).
    static func header(id: String, row r: SidebarRow, title: String, words: String?, machineId: String?, rows: [HomeRow],
                       model: AppModel) -> HomeRow {
        HomeRow(id: id, kind: .header(machineId: machineId), title: title, subtitle: words, icon: "",
                attention: r.attentionCount > 0 || rows.contains(where: \.attention), disabled: r.disabled, children: rows,
                coins: AgentCoins.items(r.marks), open: !model.sidebar.isCollapsed(id))
    }

    /// The home row a search hit's line is led as (`AppModel.leadingRow`: a workspace's or a project's own row), its
    /// icon drawn as in the lists; nil for the other kinds (their kind's symbol, an agent its mark).
    public static func leadingRow(of hit: SearchHit, model: AppModel) -> HomeRow? {
        guard let r = model.leadingRow(of: hit) else { return nil }
        return r.kind == .project ? project(r, model: model) : row(r, model: model)
    }

    /// A row anywhere in Home (a group opened from a group).
    public static func find(_ id: String, in sections: [HomeSection]) -> HomeRow? {
        func walk(_ rows: [HomeRow]) -> HomeRow? {
            for r in rows {
                if r.id == id { return r }
                if let x = walk(r.children) { return x }
            }
            return nil
        }
        return walk(sections.flatMap(\.rows))
    }

    /// Whether a row asks for the user (`SidebarRow.shown`): collapsed, anything below and
    /// including it; expanded (its children on their own lines), its own agents only.
    static func attention(_ r: SidebarRow, expanded: Bool, model: AppModel, placed: [(String, TerminalInfo)]? = nil) -> Bool {
        let terminals = placed ?? terminals(of: r, model: model, own: expanded)
        return r.shown(expanded: expanded).attentionCount > 0
            || terminals.contains { model.withRequests($0.1, machineId: $0.0).needsAttention }
    }

    /// The terminals of a row's workspaces (and its children's, unless `own`).
    static func terminals(of r: SidebarRow, model: AppModel, own: Bool = false) -> [(String, TerminalInfo)] {
        guard let m = r.machineId else { return [] }
        let ws = Set((own ? [r] : r.flattened).compactMap(\.workspaceId))
        return model.catalog.placedTerminals(m, workspaces: ws).map { (m, $0) }
    }

    /// "Claude working", "Codex idle", "Pi needs approval", "Shell"; nil when nothing runs. The lead is an
    /// agent whose status alerts are not muted; with muted agents alone, the first is named without its state.
    static func agentLine(_ terminals: [TerminalInfo], model: AppModel, machineId: String?) -> String? {
        let ts = machineId.map { m in terminals.map { model.withRequests($0, machineId: m) } } ?? terminals
        let agents = ts.filter { $0.agentKind != nil }
        let heard = agents.filter { !$0.alertsMuted }
        guard let lead = heard.first(where: \.needsAttention) ?? heard.first(where: { $0.status == "working" }) ?? heard.first
                ?? agents.first else {
            return ts.isEmpty ? nil : PL10n.t("home.shell")
        }
        let name = lead.agentName ?? lead.agentKind.map(ChatSession.displayName) ?? ""
        if lead.alertsMuted { return name }
        if let need = lead.request { return "\(name) \(need.caption)" }
        guard let s = lead.status else { return name }
        return "\(name) \(statusWord(s))"
    }

    /// The parts of a row's line 2 there are, joined as the Mac sidebar joins its captions.
    nonisolated public static func line(_ parts: [String?]) -> String? {
        let shown = parts.compactMap { $0 }.filter { !$0.isEmpty }
        return shown.isEmpty ? nil : shown.joined(separator: " · ")
    }

    /// A workspace's line: its tab count from two tabs ("3 tabs"); nil with one. Not its branch, as on the Mac; its
    /// agents are its coins.
    static func tabs(workspace ref: WorkspaceRef, model: AppModel) -> String? {
        let count = model.catalog.tabCount(ref)
        return count > 1 ? L10n.count("tabs", count) : nil
    }

    /// Needs you: every agent in its group, Active, Done, Idle (`SidebarAgentGroups.lists`, the Mac's Needs You list),
    /// the agents waiting on the user first in each; a folded group (the Mac's fold store, `SidebarPreferences.collapsed`:
    /// Idle starts folded) lists none of its rows and still says how many it holds. No agent: no section.
    public static func needsYou(model: AppModel) -> [HomeSection] {
        let groups = SidebarAgentGroups.lists(model.sidebar.tree, waiting: NeedsYou.waitingRows(model: model), pin: model.sidebar.agentPin,
                                              flipped: Set(model.sidebar.preferences.collapsed))
        return groups.map { g in
            HomeSection(id: SidebarAgentGroups.id(g.kind), title: L10n.t("sidebar.agents.\(g.kind.rawValue)"),
                        rows: g.open ? g.rows.compactMap { agent($0, model: model) } : [], agentGroup: g.kind, count: g.rows.count, open: g.open)
        }
    }

    /// An agent's row in Needs you: led by its agent's coin (its arc turning while it works), titled by its conversation
    /// (the projection's title), line 2 its workspace then its state word as the Mac's agent rows say it ("yahui ·
    /// working", Show agent status); one that waits on the user says what it waits for at its end instead
    /// (`waitWords`), a muted one neither (its glyph). It opens its pane (`focusAgent`), a terminal in no pane the peek.
    static func agent(_ r: SidebarRow, model: AppModel) -> HomeRow? {
        guard r.kind == .agent, let m = r.machineId, let tid = r.terminalId else { return nil }
        let c = model.catalog.catalog(m)
        let t = c?.terminal(tid)
        let pane = t?.paneIds.first.flatMap { c?.pane($0) }
        let kind: HomeRow.Kind = pane.map { .workspace(WorkspaceRef(machineId: m, workspaceId: $0.workspaceId)) }
            ?? .terminal(machineId: m, terminalId: tid)
        let state = r.muted ? nil : model.withLiveStatus(r).status?.state
        let waits = r.muted ? nil : waitWords(state: state, need: model.requestNeed(m, terminalId: tid))
        let word = waits == nil && model.preferences.showAgentStatus ? state.map(statusWord) : nil
        return HomeRow(id: "needs/" + r.id, kind: kind, title: r.title.isEmpty ? L10n.t("common.untitled") : r.title,
                       subtitle: line([r.subtitle, word]), icon: "coin", attention: waits != nil, disabled: r.disabled, children: [],
                       agentKind: t?.agentKind, working: state == "working", waits: waits, muted: r.muted)
    }

    /// What an agent that waits on the user waits for, at its row's end: its watched conversation's pending request
    /// ("Needs approval"), else "Needs you" while it is blocked or has failed (the Mac's agent row's words); nil for every
    /// other state (Done and Idle say theirs as the group).
    public static func waitWords(state: String?, need: RequestNeed?) -> String? {
        if let need { return need.text }
        return state == "blocked" || state == "error" ? L10n.t("sidebar.needsYou") : nil
    }

    /// Recent: the Projects and Machines tabs' sections, one after the other, with only the
    /// workspaces in `visited` and the rows that lead to them, in their places and order (a section
    /// left without rows goes). Read at each redraw: a visit older than 24 hours goes at the next
    /// one (no timer).
    public static func recent(model: AppModel, visited: Set<WorkspaceRef>) -> [HomeSection] {
        func keep(_ r: HomeRow) -> HomeRow? {
            if case .workspace(let ref) = r.kind { return visited.contains(ref) ? r : nil }
            var r = r
            r.children = r.children.compactMap(keep)
            return r.children.isEmpty ? nil : r
        }
        return sections(model: model).compactMap { s in
            var s = s
            s.rows = s.rows.compactMap(keep)
            return s.rows.isEmpty ? nil : s
        }
    }

    /// What the Needs you tab says after its name: how many agents wait, the number its badge shows ("2 waiting");
    /// nil while none waits.
    public static func needsYouValue(_ count: Int) -> String? {
        count > 0 ? PL10n.t("home.needsYou.waiting", count) : nil
    }

    /// "working", "needs you", "idle" (the Mac sidebar's caption words).
    public static func statusWord(_ state: String) -> String { SidebarCaption.statusWord(state) }

    /// A Needs-you row's agent (the sidebar row id after `needs/`); nil for other rows.
    public static func needsAgent(_ rowId: String) -> String? {
        rowId.hasPrefix("needs/") ? String(rowId.dropFirst(6)) : nil
    }

    /// In the iPad's sidebar, the row of what the window shows stays marked: a Needs-you row while
    /// its agent is the selected row, any other workspace row while its workspace is displayed.
    public static func isPicked(_ row: HomeRow, selectedWorkspace: WorkspaceRef?, selectedRowId: String?) -> Bool {
        guard case .workspace(let ref) = row.kind else { return false }
        if let agent = needsAgent(row.id) { return selectedRowId == agent }
        return ref == selectedWorkspace
    }

    /// Where a Needs-you row leads: its workspace on the agent's tab and pane (`NeedsYou.focusAgent`).
    public static func focusAgent(model: AppModel, rowId: String) { NeedsYou.focusAgent(model: model, rowId: rowId) }

    /// The workspaces a screen may stay on (`PhoneNavigation.prune`): the catalogs', and of `open`
    /// (the screens' workspaces) one the catalog does not list yet while its new panes show (a
    /// workspace just made opens before the catalog lists it).
    public static func knownWorkspaces(model: AppModel, open: [WorkspaceRef]) -> Set<WorkspaceRef> {
        var known = Set<WorkspaceRef>()
        for (m, c) in model.catalog.catalogs { for w in c.workspaces { known.insert(WorkspaceRef(machineId: m, workspaceId: w.id)) } }
        for r in open where !known.contains(r) && !model.shownTabs(r).isEmpty { known.insert(r) }
        return known
    }
}
