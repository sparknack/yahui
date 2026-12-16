import AppState
import Foundation

/// One row of a Home tab's list (design: Workspace window › iPhone
/// "Home: everything by machine, needs-you first"; one tab each).
public struct HomeRow: Equatable, Sendable, Identifiable {
    public enum Kind: Equatable, Sendable {
        /// Opens a workspace's panes.
        case workspace(WorkspaceRef)
        /// Opens a list of workspaces (a project, or a workspace with linked worktrees).
        case group
    }

    public var id: String
    public var kind: Kind
    public var title: String
    /// "3 workspaces · Claude working", "2 tabs", "Codex idle", "Shell"; a linked worktree's
    /// branch first when it differs from the title ("Feature-X · Codex idle").
    public var subtitle: String?
    /// `folder` (project or workspace), `branch` (linked worktree).
    public var icon: String
    /// The row waits on the user (an attention dot).
    public var attention: Bool
    /// The machine cannot take it now (offline, upgrade, stale): shown dimmed.
    public var disabled: Bool
    /// For a group: the rows it opens.
    public var children: [HomeRow]
    /// A project's origin remote (its icon from GitHub, when on).
    public var remoteURL: String? = nil
    /// An agent row's agent (`icon` "agent": its own mark).
    public var agentKind: String? = nil

    /// The row opens in place, its rows indented under it (a project, a
    /// machine under a project, a repository with its worktrees): the only
    /// rows with a chevron. A row that opens its panes has none.
    public var expandsInPlace: Bool { kind == .group }
}

public struct HomeSection: Equatable, Sendable, Identifiable {
    public var id: String
    /// "Projects", a machine's label, (Needs you) a project's name, or (Groups) the group's name.
    public var title: String
    public var rows: [HomeRow]
    /// A machine's line under its rows when it cannot be reached; a group's members not reachable.
    public var footer: String?
    /// A machine's section (Machines tab): its machine, for New Workspace… on its header.
    public var machineId: String? = nil
    /// A machine's section of one runtime (Machines tab, a machine with more than one): the runtime
    /// and its instance, drawn with the machine's name (`title`).
    public var detail: String? = nil
}

/// Builds Home's tabs from the sidebar projection and the catalogs (the same
/// rows the Mac sidebar shows: machines, their projects and workspaces; agents
/// that wait on the user).
@MainActor public enum HomeModel {
    /// A tab's sections, filtered by its search field's `search` (Settings has none; Groups: the
    /// group `group`, `PhoneNavigation.group`).
    public static func sections(_ tab: HomeTab, model: AppModel, search: String = "", group: String? = nil) -> [HomeSection] {
        switch tab {
        case .needsYou: matching(needsYou(model: model), query(search))
        case .projects: projects(model: model, search: search)
        case .machines: machines(model: model, search: search)
        case .groups: matching(groups(model: model, group: group), query(search))
        case .settings: []
        }
    }

    /// The sections with the rows that match `q`; a section whose title matches (Needs you's
    /// project, the group's name) keeps all its rows.
    static func matching(_ sections: [HomeSection], _ q: String) -> [HomeSection] {
        guard !q.isEmpty else { return sections }
        return sections.compactMap { s in
            if s.title.lowercased().contains(q) { return s }
            var s = s
            s.rows = s.rows.compactMap { filter($0, q) }
            return s.rows.isEmpty ? nil : s
        }
    }

    /// The group the Groups tab shows: the chosen one, else (none chosen, or gone) the first.
    public static func chosenGroup(model: AppModel, group: String?) -> SidebarGroupRow? {
        let all = model.sidebar.tree.groups
        return all.first { $0.id == group } ?? all.first
    }

    /// The Groups tab: one section, the group's name as its title, its members as the Machines
    /// tab's workspace rows with their machine as line 2 (then a linked worktree's branch, as the
    /// Mac sidebar's group list), and how many members cannot be reached as the footer.
    public static func groups(model: AppModel, group: String?) -> [HomeSection] {
        guard let g = chosenGroup(model: model, group: group) else { return [] }
        let rows: [HomeRow] = g.members.compactMap { r in
            var leaf = r
            leaf.children = []
            guard var h = row(leaf, model: model) else { return nil }
            let machine = r.machineId.map { model.machineName($0) }
            h.subtitle = line([machine, SidebarCaption.branch(of: r)])
            return h
        }
        let footer = g.unavailable > 0 ? PL10n.t("home.groupUnavailable", L10n.count("workspaces", g.unavailable)) : nil
        return [HomeSection(id: g.id, title: g.name, rows: rows, footer: footer)]
    }

    /// Everything on Home's Projects and Machines tabs: Projects, then every machine.
    public static func sections(model: AppModel, search: String = "") -> [HomeSection] {
        projects(model: model, search: search) + machines(model: model, search: search)
    }

    /// Projects on several machines (the Mac sidebar's Projects section): the
    /// sidebar lifts them out of their machines.
    public static func projects(model: AppModel, search: String = "") -> [HomeSection] {
        let q = query(search)
        var rows = model.sidebar.tree.sharedProjects.compactMap { project($0, model: model) }
        if !q.isEmpty { rows = rows.compactMap { filter($0, q) } }
        return rows.isEmpty ? [] : [HomeSection(id: "projects", title: L10n.t("sidebar.section.projects"), rows: rows)]
    }

    /// One section per machine, in the user's machine order (the projection's):
    /// its own projects and workspaces.
    public static func machines(model: AppModel, search: String = "") -> [HomeSection] {
        let q = query(search)
        var out: [HomeSection] = []
        let lifted = q.isEmpty && model.sidebar.tree.sharedProjects.contains { project($0, model: model) != nil }
        for m in model.sidebar.tree.machines where m.kind == .machine {
            let machine = m.machineId.flatMap { model.connection.machine($0) }
            var footer: String?
            if let machine, !machine.reachable { footer = L10n.t("common.offline", model.machineName(machine.id)) }
            else if m.upgradeRequired { footer = L10n.t("common.needsUpgrade", m.title) }
            // A machine with more than one runtime (Herdr and herdr-core may both
            // have `tb-alpha`): one section per runtime, as the Mac's subheaders.
            let runtimes = m.machineId.flatMap { model.catalog.catalog($0)?.runtimes } ?? []
            let groups = SidebarGrouping.groups(of: m, runtimes: runtimes)
            let parts: [(id: String, header: String?, rows: [SidebarRow])] =
                groups.isEmpty ? [(m.id, nil, m.children)] : groups.map { ($0.id, $0.header, $0.rows) }
            for (i, g) in parts.enumerated() {
                var rows = g.rows.compactMap { row($0, model: model) }
                if !q.isEmpty { rows = rows.compactMap { filter($0, q) } }
                // A machine whose workspaces are all in Projects shows no empty section
                // (still shown when it says why it cannot be reached).
                guard !rows.isEmpty || (q.isEmpty && parts.count == 1 && !(lifted && footer == nil)) else { continue }
                out.append(HomeSection(id: g.id, title: m.title, rows: rows, footer: i == parts.count - 1 ? footer : nil,
                                       machineId: m.machineId, detail: g.header))
            }
        }
        return out
    }

    /// The search text as a list's search field matches it.
    public static func query(_ search: String) -> String { search.trimmingCharacters(in: .whitespaces).lowercased() }

    static func filter(_ r: HomeRow, _ q: String) -> HomeRow? {
        if r.title.lowercased().contains(q) || (r.subtitle ?? "").lowercased().contains(q) { return r }
        let kids = r.children.compactMap { filter($0, q) }
        guard !kids.isEmpty else { return nil }
        var r = r
        r.children = kids
        return r
    }

    /// A sidebar row as a Home row: workspaces open their panes; a row with
    /// children (a project, a workspace with linked worktrees) opens a list.
    static func row(_ r: SidebarRow, model: AppModel) -> HomeRow? {
        switch r.kind {
        case .workspace, .project, .home:
            let kids = r.children.compactMap { row($0, model: model) }
            let ref = r.kind == .workspace ? r.machineId.flatMap { m in r.workspaceId.map { WorkspaceRef(machineId: m, workspaceId: $0) } } : nil
            let terminals = terminals(of: r, model: model)
            // A group opens a list, so its row stands for everything in it (collapsed).
            let attention = Self.attention(r, expanded: false, model: model)
            if kids.isEmpty, let ref {
                return HomeRow(id: r.id, kind: .workspace(ref), title: r.title, subtitle: subtitle(r, workspace: ref, model: model),
                               icon: r.linkedWorktree ? "branch" : "folder", attention: attention, disabled: r.disabled, children: [],
                               remoteURL: model.projectIconRemote(r))
            }
            guard !kids.isEmpty || ref != nil else { return nil }
            var children = kids
            // A workspace with linked worktrees: itself first, then its worktrees, each on its
            // own line, so its own line shows its own agents only (expanded).
            if let ref {
                children.insert(HomeRow(id: r.id + "#self", kind: .workspace(ref), title: r.title,
                                        subtitle: subtitle(r, workspace: ref, model: model), icon: "folder",
                                        attention: Self.attention(r, expanded: true, model: model), disabled: r.disabled, children: [],
                                        remoteURL: model.projectIconRemote(r)), at: 0)
            }
            let n = children.count
            var parts = [L10n.count("workspaces", n)]
            if let s = agentLine(terminals.map(\.1), model: model, machineId: r.machineId) { parts.append(s) }
            return HomeRow(id: r.id, kind: .group, title: r.title, subtitle: parts.joined(separator: " · "), icon: "folder",
                           attention: attention, disabled: r.disabled, children: children,
                           remoteURL: model.projectIconRemote(r))
        case .machine, .agent:
            return nil
        }
    }

    /// A project on several machines: project → machine → its workspaces
    /// (a repository with its linked worktrees opens one level further).
    static func project(_ p: SidebarRow, model: AppModel) -> HomeRow? {
        let machines: [HomeRow] = p.children.compactMap { c in
            guard c.kind == .machine else { return row(c, model: model) }
            let kids = c.children.compactMap { row($0, model: model) }
            guard !kids.isEmpty else { return nil }
            let terminals = terminals(of: c, model: model)
            var parts = [L10n.count("workspaces", c.flattened.filter { $0.kind == .workspace }.count)]
            if let s = agentLine(terminals.map(\.1), model: model, machineId: c.machineId) { parts.append(s) }
            let attention = Self.attention(c, expanded: false, model: model) || kids.contains(where: \.attention)
            return HomeRow(id: c.id, kind: .group, title: c.title, subtitle: parts.joined(separator: " · "), icon: "machine",
                           attention: attention, disabled: c.disabled, children: kids)
        }
        guard !machines.isEmpty else { return nil }
        let n = machines.count
        return HomeRow(id: p.id, kind: .group, title: p.title,
                       subtitle: n == 1 ? PL10n.t("home.oneMachine") : PL10n.t("home.machines", n), icon: "folder",
                       attention: machines.contains(where: \.attention), disabled: machines.allSatisfy(\.disabled), children: machines,
                       remoteURL: model.remoteURL(forProject: p))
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
    static func attention(_ r: SidebarRow, expanded: Bool, model: AppModel) -> Bool {
        let terminals = terminals(of: r, model: model, own: expanded)
        return r.shown(expanded: expanded).attentionCount > 0
            || terminals.contains { model.withRequests($0.1, machineId: $0.0).needsAttention }
    }

    /// The terminals of a row's workspaces (and its children's, unless `own`).
    static func terminals(of r: SidebarRow, model: AppModel, own: Bool = false) -> [(String, TerminalInfo)] {
        guard let m = r.machineId, let c = model.catalog.catalog(m) else { return [] }
        let ws = Set((own ? [r] : r.flattened).compactMap(\.workspaceId))
        let panes = c.panes.filter { ws.contains($0.workspaceId) }
        return panes.compactMap(\.terminalId).compactMap { c.terminal($0) }.map { (m, $0) }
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

    /// A workspace's line: a linked worktree's branch when it differs from its title (the Mac
    /// sidebar's rule, `SidebarCaption.branch(of:)`), then its agents' state, else its tab count.
    static func subtitle(_ r: SidebarRow, workspace ref: WorkspaceRef, model: AppModel) -> String? {
        line([SidebarCaption.branch(of: r), state(workspace: ref, model: model)])
    }

    /// The parts of a row's line 2 there are, joined as the Mac sidebar joins its captions.
    static func line(_ parts: [String?]) -> String? {
        let shown = parts.compactMap { $0 }.filter { !$0.isEmpty }
        return shown.isEmpty ? nil : shown.joined(separator: " · ")
    }

    /// A workspace's agents' state (`agentLine`: led by one not muted), else its tab count.
    static func state(workspace ref: WorkspaceRef, model: AppModel) -> String? {
        guard let c = model.catalog.catalog(ref.machineId) else { return nil }
        let tabs = c.tabs(of: ref.workspaceId)
        let ts = c.panes.filter { $0.workspaceId == ref.workspaceId }.compactMap(\.terminalId).compactMap { c.terminal($0) }
        let agents = ts.filter { $0.agentKind != nil }
        if !agents.isEmpty, let s = agentLine(agents, model: model, machineId: ref.machineId) {
            return tabs.count > 1 ? "\(L10n.count("tabs", tabs.count)) · \(s)" : s
        }
        if tabs.count > 1 { return L10n.count("tabs", tabs.count) }
        return ts.isEmpty ? nil : PL10n.t("home.shell")
    }

    /// Needs you (`NeedsYou.sections`, shared with the Mac sidebar): one
    /// section per project, each agent's row opening its workspace on its pane.
    public static func needsYou(model: AppModel) -> [HomeSection] {
        NeedsYou.sections(model: model).map { s in
            HomeSection(id: s.id, title: s.title, rows: s.entries.map { e in
                HomeRow(id: e.id, kind: .workspace(e.workspace), title: e.title, subtitle: e.subtitle, icon: "agent",
                        attention: true, disabled: e.disabled, children: [], agentKind: e.agentKind)
            })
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

    /// Where a Needs-you row leads (`NeedsYou.focusAgent`).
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
