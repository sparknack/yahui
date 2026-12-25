import Foundation

/// One line of the sidebar: the sidebar is a single flat list of these, in display order.
/// A collapsed row's children are simply not in the list; the view draws each line with its
/// indent and its own chevron (no outline view, no nested disclosure groups:
/// on macOS 27.2 SwiftUI's outline `List` threw while updating rows and left the window half drawn).
public struct SidebarItem: Identifiable, Equatable, Sendable {
    public enum Kind: String, Equatable, Sendable {
        /// "Projects", "Machines"; in a search, "Needs You" over the agents.
        case section
        /// A row of the tree (`row`): project, Home, workspace, agent.
        case row
        /// A machine's header (`row`: the machine's row, or one runtime's with `runtime`): a quiet line at the
        /// level of the machine's lines below it, which opens and closes them. It adds no level and is never
        /// selected.
        case machine
        /// A reachable machine, or one runtime of it, without workspaces (New Workspace button).
        case noWorkspaces
        /// The Machines section without machines (the view words it by the connection's phase).
        case noMachines
        /// Needs You without any agent.
        case noAgents
        /// An agent group's header (`agentGroup`; `count`: its agents), which opens and closes it.
        case agentGroup
        /// The "Unplaced" group of a machine or workspace (herdr-core).
        case unplaced
        /// A terminal of an Unplaced group (`terminal`).
        case terminal
        /// The Projects filter without a project on several machines.
        case noProjects
        /// A group's list: the line under it, `count` members not reachable.
        case groupUnavailable
        /// A group with no member to show (and none unavailable); Recent with no workspace.
        case noMembers
        /// A search that matches nothing.
        case noResults
    }

    /// `agents`: the agent groups (Needs You's lines); `group`: a group's list.
    public enum Section: String, Equatable, Sendable { case projects, machines, agents, group }

    /// Unique across the whole list. A tree row keeps its own id (`row.id`).
    public var id: String
    public var kind: Kind
    public var section: Section
    public var depth: Int
    /// nil: no chevron. Otherwise whether its lines below are shown.
    public var expanded: Bool?
    /// `.row`: the row without its children (status and attention are read per row, live).
    public var row: SidebarRow?
    /// A row in a group's list: its machine.
    public var text: String?
    /// A machine's header of one of its runtimes: the runtime's name, after the machine's.
    public var runtime: String?
    /// The machine of an empty row, Unplaced group or terminal line.
    public var machineId: String?
    /// `.noWorkspaces` under a runtime's machine row: that runtime.
    public var runtimeId: String?
    /// `.terminal`.
    public var terminal: TerminalInfo?
    /// `.groupUnavailable`: how many members. `.agentGroup`: how many agents.
    public var count: Int?
    /// `.agentGroup`.
    public var agentGroup: SidebarAgentGroupKind?

    /// `text`: a row in a group's list, its machine (first on line 2, `SidebarCaption.of`).
    public init(id: String, kind: Kind, section: Section, depth: Int, expanded: Bool? = nil, row: SidebarRow? = nil,
                text: String? = nil, runtime: String? = nil, machineId: String? = nil, runtimeId: String? = nil,
                terminal: TerminalInfo? = nil, count: Int? = nil, agentGroup: SidebarAgentGroupKind? = nil) {
        self.id = id; self.kind = kind; self.section = section; self.depth = depth; self.expanded = expanded
        self.row = row; self.text = text; self.runtime = runtime; self.machineId = machineId; self.runtimeId = runtimeId
        self.terminal = terminal; self.count = count; self.agentGroup = agentGroup
    }

    /// The id of the line that opens and closes an Unplaced group (session-only state).
    public static func unplacedId(_ parentRowId: String) -> String { "\(parentRowId)#unplaced" }

    /// The id of an unplaced terminal's line.
    public static func terminalId(_ machineId: String, _ terminalId: String) -> String { "terminal:\(machineId):\(terminalId)" }
}

/// The sidebar tree flattened into the lines shown (pure; tested).
public enum SidebarItems {
    /// - collapsed: rows whose children are hidden (`SidebarPreferences.collapsed`).
    /// - expandedUnplaced: Unplaced groups opened in this session (they start closed).
    /// - runtimes, unplaced: a machine's runtimes and its unplaced terminals by workspace (nil key: the machine's own).
    /// - backends: "Show backends" (`AppPreferences.showBackends`): a machine with more than one
    ///   runtime has one header per runtime, the runtime after its name, each with its own lines below it;
    ///   off, one header over every runtime's lines in the runtimes' order.
    public static func flatten(_ tree: SidebarTree, collapsed: Set<String>, expandedUnplaced: Set<String>,
                               runtimes: (String) -> [RuntimeInfo], unplaced: (String) -> [String?: [TerminalInfo]],
                               backends: Bool = true) -> [SidebarItem] {
        flatten(tree, filter: .all, search: nil, collapsed: collapsed, expandedUnplaced: expandedUnplaced,
                runtimes: runtimes, unplaced: unplaced, backends: backends)
    }

    /// The lines of one filter (`SidebarFilter`), or of a search (`search`: the client's hits).
    /// - All: Projects (shared), Machines. Projects, Machines: that section alone.
    /// - Recent: All's Projects and Machines with only the workspaces in `recent` and the rows that
    ///   lead to them (`SidebarTree.keeping`); no machine's own Unplaced group.
    ///   Nothing left: one "No workspaces" line.
    /// - Needs You: every agent in its group (`SidebarAgentGroups.lists`: Active, Done, Idle, each open or folded,
    ///   in each the agents in `waiting` first, `agentPin`'s row kept in its group and place), no section line above
    ///   them. No agent: one "No agents" line.
    /// - A group: its members flat (each with its machine as `text`), then how many are not reachable.
    ///   A group not in the tree is All.
    /// - search: All's lines, then Needs You's under a section line, whatever the filter, only those that are hits
    ///   (`SidebarSearch`: a line stays when it or something inside it, a tab, a pane, an agent, is a hit) and the
    ///   lines that lead to them; collapsed rows, agent groups and Unplaced groups are opened for it. No hit: one
    ///   "No results" line.
    public static func flatten(_ tree: SidebarTree, filter: SidebarFilter, search: SidebarSearch?, collapsed: Set<String>,
                               expandedUnplaced: Set<String>, runtimes: (String) -> [RuntimeInfo],
                               unplaced: (String) -> [String?: [TerminalInfo]], recent: Set<WorkspaceRef> = [],
                               backends: Bool = true, waiting: Set<String> = [], agentPin: SidebarAgentPin? = nil) -> [SidebarItem] {
        // The builder keeps the lookups only while it runs.
        withoutActuallyEscaping(runtimes) { runtimes in
            withoutActuallyEscaping(unplaced) { unplaced in
                build(tree, filter: filter, search: search, collapsed: collapsed, expandedUnplaced: expandedUnplaced,
                      runtimes: runtimes, unplaced: unplaced, recent: recent, backends: backends, waiting: waiting,
                      agentPin: agentPin)
            }
        }
    }

    private static func build(_ tree: SidebarTree, filter: SidebarFilter, search: SidebarSearch?, collapsed: Set<String>,
                              expandedUnplaced: Set<String>, runtimes: @escaping (String) -> [RuntimeInfo],
                              unplaced: @escaping (String) -> [String?: [TerminalInfo]], recent: Set<WorkspaceRef>,
                              backends: Bool, waiting: Set<String>, agentPin: SidebarAgentPin?) -> [SidebarItem] {
        let searching = search != nil
        let isOpen: (String) -> Bool = { searching || !collapsed.contains($0) }
        let isUnplacedOpen: (String) -> Bool = { searching || expandedUnplaced.contains($0) }
        let inProjects = tree.projectWorkspaceOwners()
        var b = Builder(isOpen: isOpen, isUnplacedOpen: isUnplacedOpen, runtimes: runtimes, unplaced: unplaced,
                        backends: backends, everyRuntime: true, inProjects: inProjects)
        switch searching ? .all : filter.resolved(in: tree) {
        case .all:
            b.projects(tree, always: false)
            b.machines(tree)
            if searching { b.agents(tree, waiting: waiting, pin: agentPin, flipped: collapsed, search: true) }
        case .recent:
            let kept = tree.keeping(recent)
            if kept.machines.isEmpty && kept.sharedProjects.isEmpty {
                b.add(SidebarItem(id: "empty:recent", kind: .noMembers, section: .machines, depth: 0))
            } else {
                // A machine's own terminals are no workspace: its Unplaced group is left out; so is
                // a runtime's row with no workspace kept.
                var r = Builder(isOpen: isOpen, isUnplacedOpen: isUnplacedOpen, runtimes: runtimes,
                                unplaced: { unplaced($0).filter { $0.key != nil } }, backends: backends, everyRuntime: false,
                                inProjects: inProjects)
                r.projects(kept, always: false)
                r.machines(kept)
                b = r
            }
        case .projects:
            b.projects(tree, always: true)
        case .machines:
            b.machines(tree)
        case .needsYou:
            b.agents(tree, waiting: waiting, pin: agentPin, flipped: collapsed, search: false)
        case .group(let id):
            if let g = tree.group(id) { b.group(g, tree: tree) }
        }
        guard let search else { return b.out }
        let found = matching(b.out, search)
        return found.isEmpty ? [SidebarItem(id: "empty:search", kind: .noResults, section: b.out.first?.section ?? .machines, depth: 0)] : found
    }

    /// The lines that build a list, each id once.
    private struct Builder {
        let isOpen: (String) -> Bool
        let isUnplacedOpen: (String) -> Bool
        let runtimes: (String) -> [RuntimeInfo]
        let unplaced: (String) -> [String?: [TerminalInfo]]
        /// "Show backends".
        let backends: Bool
        /// Machines: every runtime of a machine has its row, also one without workspaces (not under Recent).
        let everyRuntime: Bool
        /// The machines and runtimes with a workspace in the Projects section (`projectWorkspaceOwners`).
        let inProjects: Set<String>
        var out: [SidebarItem] = []
        var seen: [String: Int] = [:]

        mutating func add(_ item: SidebarItem) {
            var item = item
            // A projection that ever repeats an id still gets distinct lines (one id, one line).
            if let n = seen[item.id] {
                seen[item.id] = n + 1
                item.id = "\(item.id)#\(n + 1)"
            } else {
                seen[item.id] = 1
            }
            out.append(item)
        }

        mutating func line(_ row: SidebarRow, _ section: SidebarItem.Section, _ depth: Int, expanded: Bool?, text: String? = nil,
                           runtime: String? = nil) {
            var r = row
            r.children = []
            add(SidebarItem(id: row.id, kind: .row, section: section, depth: depth, expanded: expanded, row: r, text: text,
                            runtime: runtime))
        }

        mutating func unplacedGroup(_ parentId: String, machineId: String, _ terminals: [TerminalInfo], _ section: SidebarItem.Section, _ depth: Int) {
            guard !terminals.isEmpty else { return }
            let gid = SidebarItem.unplacedId(parentId)
            let open = isUnplacedOpen(gid)
            add(SidebarItem(id: gid, kind: .unplaced, section: section, depth: depth, expanded: open, machineId: machineId))
            guard open else { return }
            let ids = Set(terminals.map(\.id))
            for t in terminals where t.parentTerminalId.map({ !ids.contains($0) }) ?? true {
                add(SidebarItem(id: SidebarItem.terminalId(machineId, t.id), kind: .terminal, section: section, depth: depth + 1,
                                machineId: machineId, terminal: t))
                for c in terminals where c.parentTerminalId == t.id {
                    add(SidebarItem(id: SidebarItem.terminalId(machineId, c.id), kind: .terminal, section: section, depth: depth + 2,
                                    machineId: machineId, terminal: c))
                }
            }
        }

        /// A row below a machine or project, and (expanded) its children and a workspace's Unplaced group.
        mutating func node(_ row: SidebarRow, _ section: SidebarItem.Section, _ depth: Int) {
            if row.kind == .machine { return machine(row, section, depth, own: false) }
            var loose: [TerminalInfo] = []
            if row.kind == .workspace, let m = row.machineId, let w = row.workspaceId { loose = unplaced(m)[w] ?? [] }
            guard !row.children.isEmpty || !loose.isEmpty else {
                line(row, section, depth, expanded: nil)
                return
            }
            let open = isOpen(row.id)
            line(row, section, depth, expanded: open)
            guard open else { return }
            for c in row.children { node(c, section, depth + 1) }
            if let m = row.machineId { unplacedGroup(row.id, machineId: m, loose, section, depth + 1) }
        }

        /// The Projects section; `always`: also without projects (the Projects filter).
        mutating func projects(_ tree: SidebarTree, always: Bool) {
            guard always || !tree.sharedProjects.isEmpty else { return }
            add(SidebarItem(id: "section:projects", kind: .section, section: .projects, depth: 0))
            for p in tree.sharedProjects { node(p, .projects, 0) }
            if tree.sharedProjects.isEmpty { add(SidebarItem(id: "empty:projects", kind: .noProjects, section: .projects, depth: 0)) }
        }

        mutating func machines(_ tree: SidebarTree) {
            add(SidebarItem(id: "section:machines", kind: .section, section: .machines, depth: 0))
            for m in tree.machines { machine(m, .machines, 0, own: true) }
            if tree.machines.isEmpty { add(SidebarItem(id: "empty:machines", kind: .noMachines, section: .machines, depth: 0)) }
        }

        /// A machine's header; with more than one runtime and "Show backends" on, one header per runtime
        /// (`SidebarGrouping`), the runtime's name after the machine's. Its lines follow it at its own
        /// depth (a machine adds no level); each header opens and closes its own. `own` (the Machines
        /// section): every runtime has its header (not under Recent), reachable and without any
        /// workspace (none here and none in Projects) it has the "No workspaces" line, and the
        /// machine's own terminals are its Unplaced group; else (a project's machine) only the
        /// runtimes with rows. One header for several runtimes holds their lines in the runtimes' order.
        mutating func machine(_ machine: SidebarRow, _ section: SidebarItem.Section, _ depth: Int, own: Bool) {
            let m = machine.machineId
            let loose = own ? m.map { unplaced($0)[String?.none] ?? [] } ?? [] : []
            var groups = SidebarGrouping.groups(of: machine, runtimes: m.map(runtimes) ?? [], unplaced: loose,
                                                everyRuntime: own && everyRuntime)
            if !backends || !groups.contains(where: { $0.header != nil }) {
                groups = [SidebarGroup(id: machine.id, header: nil, runtimeId: nil, rows: groups.flatMap(\.rows), unplaced: loose)]
            }
            for g in groups {
                // A header always opens and closes, with or without workspaces.
                let open = isOpen(g.id)
                var row = g.header == nil ? machine : SidebarGrouping.row(of: machine, g)
                row.children = []
                add(SidebarItem(id: row.id, kind: .machine, section: section, depth: depth, expanded: open, row: row,
                                runtime: g.header == nil ? nil : g.name))
                guard open else { continue }
                // A runtime's row: its runtime offline, no "No workspaces" line under it. Its
                // workspaces all in Projects: none either (it is not empty).
                let owner = [m, g.runtimeId].compactMap { $0 }.joined(separator: "#")
                if own, g.rows.isEmpty, row.reachable, !row.stale, !inProjects.contains(owner) {
                    add(SidebarItem(id: "empty:\(g.id)", kind: .noWorkspaces, section: section, depth: depth, machineId: m,
                                    runtimeId: g.runtimeId))
                }
                for r in g.rows { node(r, section, depth) }
                if let m { unplacedGroup(g.id, machineId: m, g.unplaced, section, depth) }
            }
        }

        /// The agents in their groups (`SidebarAgentGroups.lists`), each group's header then, open, its rows. `search`:
        /// under a section line, every group open; otherwise without it, and with no agent the "No agents" line.
        mutating func agents(_ tree: SidebarTree, waiting: Set<String>, pin: SidebarAgentPin?, flipped: Set<String>, search: Bool) {
            if search {
                add(SidebarItem(id: "section:agents", kind: .section, section: .agents, depth: 0))
            } else if tree.agents.isEmpty {
                add(SidebarItem(id: "empty:agents", kind: .noAgents, section: .agents, depth: 0))
            }
            for g in SidebarAgentGroups.lists(tree, waiting: waiting, pin: pin, flipped: flipped) {
                let open = search || g.open
                add(SidebarItem(id: SidebarAgentGroups.id(g.kind), kind: .agentGroup, section: .agents, depth: 0, expanded: open,
                                count: g.rows.count, agentGroup: g.kind))
                guard open else { continue }
                for r in g.rows { line(r, .agents, 0, expanded: nil) }
            }
        }

        /// A group's members, flat, each with its machine as line 2 (the rows keep their own ids,
        /// so the selection shows in this list as under All).
        mutating func group(_ g: SidebarGroupRow, tree: SidebarTree) {
            var labels: [String: String] = [:]
            for m in tree.machines { if let id = m.machineId, labels[id] == nil { labels[id] = m.title } }
            for r in g.members { line(r, .group, 0, expanded: nil, text: r.machineId.flatMap { labels[$0] }) }
            if g.unavailable > 0 {
                add(SidebarItem(id: "unavailable:\(g.id)", kind: .groupUnavailable, section: .group, depth: 0, count: g.unavailable))
            } else if g.members.isEmpty {
                add(SidebarItem(id: "empty:\(g.id)", kind: .noMembers, section: .group, depth: 0))
            }
        }
    }

    /// The lines `search` keeps and every line that leads to one: its section or project header, its Unplaced
    /// group, its parent rows. Empty lines go.
    static func matching(_ items: [SidebarItem], _ search: SidebarSearch) -> [SidebarItem] {
        /// How deep a line sits: a header is above the lines after it until the next header of its level.
        func level(_ i: SidebarItem) -> Double? {
            switch i.kind {
            case .section: return -1
            // Above the lines at its depth, its machine's Unplaced group included.
            case .machine, .agentGroup: return Double(i.depth) - 0.75
            // Above the rows at its depth: a machine's or a workspace's Unplaced group.
            case .unplaced: return Double(i.depth) - 0.5
            case .row, .terminal: return Double(i.depth)
            case .noWorkspaces, .noMachines, .noAgents, .noProjects, .groupUnavailable, .noMembers, .noResults: return nil
            }
        }
        var keep = Set<Int>()
        var path: [(index: Int, level: Double)] = []
        for (n, item) in items.enumerated() {
            guard let l = level(item) else { continue }
            while let last = path.last, last.level >= l { path.removeLast() }
            if search.keeps(item) {
                keep.insert(n)
                for p in path { keep.insert(p.index) }
            }
            path.append((n, l))
        }
        return items.indices.filter(keep.contains).map { items[$0] }
    }

    /// The lines a keyboard move steps through: tree rows (agents included) and unplaced terminals
    /// (headers, a machine's and an agent group's included, and empty lines select nothing). A terminal's line is the keyboard's place only
    /// (`SidebarStore.terminalCursor`), never the selection.
    public static func selectable(_ items: [SidebarItem]) -> [SidebarItem] {
        items.filter { $0.kind == .row || $0.kind == .terminal }
    }

    /// The row `offset` lines from `current` among the selectable ones (the first or last when nothing is selected).
    public static func step(_ items: [SidebarItem], from current: String?, by offset: Int) -> SidebarItem? {
        let rows = selectable(items)
        guard !rows.isEmpty else { return nil }
        guard let current, let i = rows.firstIndex(where: { $0.id == current }) else { return offset >= 0 ? rows.first : rows.last }
        return rows[max(0, min(rows.count - 1, i + offset))]
    }
}

extension SidebarTree {
    /// Who has a workspace in the Projects section (left out of its machine's rows): each such
    /// workspace's machine id, and its machine and runtime ids as `<machine>#<runtime>`.
    public func projectWorkspaceOwners() -> Set<String> {
        var out: Set<String> = []
        func visit(_ r: SidebarRow) {
            if r.kind == .workspace, let m = r.machineId {
                out.insert(m)
                if let rt = r.runtimeId { out.insert("\(m)#\(rt)") }
            }
            r.children.forEach(visit)
        }
        sharedProjects.forEach(visit)
        return out
    }

    /// The tree with only the workspaces in `workspaces` and the rows that lead to them, in their
    /// places and order (the Recent filter). A kept workspace keeps its rows that are not
    /// workspaces; a workspace not kept stays only to lead to a kept one below it (a linked
    /// worktree), and a project, machine or Home only while something below it is kept. Agents
    /// and groups are left out.
    public func keeping(_ workspaces: Set<WorkspaceRef>) -> SidebarTree {
        func kept(_ r: SidebarRow) -> Bool {
            guard r.kind == .workspace, let m = r.machineId, let w = r.workspaceId else { return false }
            return workspaces.contains(WorkspaceRef(machineId: m, workspaceId: w))
        }
        func prune(_ r: SidebarRow) -> SidebarRow? {
            var r = r
            if kept(r) {
                r.children = r.children.compactMap { $0.kind == .workspace ? prune($0) : $0 }
                return r
            }
            r.children = r.children.compactMap(prune)
            return r.children.isEmpty ? nil : r
        }
        return SidebarTree(sharedProjects: sharedProjects.compactMap(prune), machines: machines.compactMap(prune),
                           groupHome: groupHome)
    }
}

extension AppModel {
    /// The sidebar's lines now (All, no search).
    public var sidebarItems: [SidebarItem] { sidebarItems(filter: .all, search: "") }

    /// The sidebar's search: every hit of `text` (none when it is blank).
    public func sidebarSearch(_ text: String) -> SidebarSearch? {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : SidebarSearch(hits: search(text, limit: nil))
    }

    /// The agent groups' motion key (`SidebarAgentGroups.motionKey`): the Mac's sidebar animates the changes that come
    /// with a change of it. Who waits is read only while the list shows the groups (`listsAgents`): under the other
    /// filters an agent's status change does not touch the list.
    public func agentsMotionKey(filter: SidebarFilter, search: String) -> [String] {
        SidebarAgentGroups.motionKey(sidebar.shape.agentGroups, pin: sidebar.agentPin, flipped: Set(sidebar.preferences.collapsed),
                                     waiting: listsAgents(filter: filter, search: search) ? NeedsYou.waitingRows(model: self) : [])
    }

    /// The list shows the agent groups: under Needs You, and in a search.
    func listsAgents(filter: SidebarFilter, search: String) -> Bool {
        filter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects) == .needsYou
            || !search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// The sidebar's lines under a filter, or of a search (`search` not blank: from everything, `sidebarSearch`). Reads the tree's shape (no statuses), the
    /// collapsed rows, the open Unplaced groups, "Show backends" and each machine's runtimes and unplaced terminals:
    /// an agent's status change does not recompute it (each row reads its own status), except
    /// while it lists the agent groups, whose agents waiting on the user come first. Under Recent it reads
    /// `recentWorkspaces`: a visit on any device recomputes it, and a time older than 24 hours goes
    /// at the next recompute for any reason (no timer).
    public func sidebarItems(filter: SidebarFilter, search: String) -> [SidebarItem] {
        let filter = filter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects)
        return SidebarItems.flatten(sidebar.shape, filter: filter, search: sidebarSearch(search), collapsed: Set(sidebar.preferences.collapsed),
                                    expandedUnplaced: sidebar.expandedUnplaced,
                                    runtimes: { catalog.runtimes($0) }, unplaced: { catalog.unplacedTerminals($0) },
                                    recent: filter == .recent ? recentWorkspaces : [], backends: preferences.showBackends,
                                    waiting: listsAgents(filter: filter, search: search) ? NeedsYou.waitingRows(model: self) : [],
                                    agentPin: sidebar.agentPin)
    }

    /// This window's filter as the list applies it (a group that is gone is All; so is
    /// Projects while projects are not grouped).
    public var sidebarFilter: SidebarFilter {
        window.sidebarFilter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects)
    }
}

/// The agent row of the pane the user is on, kept in the group it was in when the user arrived, at its place there
/// (`SidebarAgentGroups.pin`).
public struct SidebarAgentPin: Equatable, Sendable {
    public var rowId: String
    public var kind: SidebarAgentGroupKind
    /// Its place among the group's rows.
    public var index: Int

    public init(rowId: String, kind: SidebarAgentGroupKind, index: Int) { self.rowId = rowId; self.kind = kind; self.index = index }
}

/// One agent group as a list draws it (`SidebarAgentGroups.lists`).
public struct SidebarAgentGroupList: Equatable, Sendable {
    public var kind: SidebarAgentGroupKind
    /// Not folded (`SidebarAgentGroups.isOpen`).
    public var open: Bool
    /// Its agents' rows in order, also while it is folded: without children, each titled by its conversation when it
    /// has one.
    public var rows: [SidebarRow]

    public init(kind: SidebarAgentGroupKind, open: Bool, rows: [SidebarRow]) { self.kind = kind; self.open = open; self.rows = rows }
}

/// The agents in groups, Needs You's list (pure; tested; for every platform). The client library puts each agent in
/// Active, Done or Idle by its state, and orders each group: Active blocked, error, then working, each by latest
/// activity; Done and Idle by latest activity. In each group the agents waiting on the user come first
/// (`waitingFirst`): by the client's states alone they already do; an agent whose wait is a pending request of its
/// watched conversation, which the client does not know of, is moved up. The row of the pane the user is on is
/// pinned: it keeps the group and the place it had when the user arrived, whatever its state does, until the user is
/// on another pane, so a row never moves under the pointer (and a click on a Done row never sends it into the folded
/// Idle). What the row draws follows its state at once.
public enum SidebarAgentGroups {
    /// The groups as a list draws them (`drawn`), each with its fold and its rows (`tree.agents`; an id without a row
    /// is left out). `waiting`: the rows of the agents waiting on the user (`NeedsYou.waitingRows`); `flipped`: the
    /// fold store (`SidebarPreferences.collapsed`).
    public static func lists(_ tree: SidebarTree, waiting: Set<String>, pin: SidebarAgentPin?, flipped: Set<String>) -> [SidebarAgentGroupList] {
        let rows = Dictionary(tree.agents.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        return drawn(tree.agentGroups, waiting: waiting, pin: pin).map { g in
            SidebarAgentGroupList(kind: g.kind, open: isOpen(g.kind, flipped: flipped), rows: g.agents.compactMap { id in
                guard var r = rows[id] else { return nil }
                r.children = []
                if let t = r.conversationTitle, !t.trimmingCharacters(in: .whitespaces).isEmpty { r.title = t }
                return r
            })
        }
    }

    /// In each group the agents in `waiting` first, the others after them, each in the client's order.
    public static func waitingFirst(_ groups: [SidebarAgentGroupRow], _ waiting: Set<String>) -> [SidebarAgentGroupRow] {
        guard !waiting.isEmpty else { return groups }
        return groups.map { g in
            SidebarAgentGroupRow(kind: g.kind, agents: g.agents.filter { waiting.contains($0) } + g.agents.filter { !waiting.contains($0) })
        }
    }

    /// The groups as drawn: `waitingFirst`, then `pin`'s row at its kept place (`pinned`; it never moves for a wait).
    public static func drawn(_ groups: [SidebarAgentGroupRow], waiting: Set<String>, pin: SidebarAgentPin?) -> [SidebarAgentGroupRow] {
        pinned(waitingFirst(groups, waiting), pin)
    }

    /// A group's id in the fold store (`SidebarPreferences.collapsed`).
    public static func id(_ kind: SidebarAgentGroupKind) -> String { "agents:\(kind.rawValue)" }

    static func isGroupId(_ id: String) -> Bool { SidebarAgentGroupKind.allCases.contains { self.id($0) == id } }

    /// Idle starts folded, Active and Done open; the fold store holds the groups the user flipped.
    public static func isOpen(_ kind: SidebarAgentGroupKind, flipped: Set<String>) -> Bool {
        (kind != .idle) != flipped.contains(id(kind))
    }

    /// Whether an agent row in a group draws its status mark: only to say the agent waits for the user (blocked,
    /// error) and a muted agent's glyph; the group says every other state.
    public static func drawsMark(_ mark: StatusMark?) -> Bool {
        guard let mark else { return false }
        return mark.muted || mark.state == .blocked || mark.state == .error
    }

    /// What the agent groups move by: each group as drawn (`drawn`), open or folded, with its rows in order. A row that
    /// changes group or place, a group that comes or goes and a fold change it; a row's state, title or caption does
    /// not, and neither do the list's filter and search, so only the groups' own changes move.
    public static func motionKey(_ groups: [SidebarAgentGroupRow], pin: SidebarAgentPin?, flipped: Set<String>,
                                 waiting: Set<String> = []) -> [String] {
        drawn(groups, waiting: waiting, pin: pin).flatMap { g in [id(g.kind) + (isOpen(g.kind, flipped: flipped) ? "" : ":folded")] + g.agents }
    }

    /// The number a group's header shows: its agents' while it is folded, none while open.
    public static func headerNumber(_ item: SidebarItem) -> Int? {
        item.kind == .agentGroup && item.expanded == false ? item.count : nil
    }

    /// `groups` with `pin`'s row in its kept group at its kept place (at most the group's end); the client's groups
    /// when the row is in none (gone). A group left without rows goes; the kept one comes back for it.
    public static func pinned(_ groups: [SidebarAgentGroupRow], _ pin: SidebarAgentPin?) -> [SidebarAgentGroupRow] {
        guard let pin, groups.contains(where: { $0.agents.contains(pin.rowId) }) else { return groups }
        var byKind: [SidebarAgentGroupKind: [String]] = [:]
        for g in groups { byKind[g.kind] = g.agents.filter { $0 != pin.rowId } }
        var rows = byKind[pin.kind] ?? []
        rows.insert(pin.rowId, at: min(max(pin.index, 0), rows.count))
        byKind[pin.kind] = rows
        return SidebarAgentGroupKind.allCases.compactMap { k in
            byKind[k].flatMap { $0.isEmpty ? nil : SidebarAgentGroupRow(kind: k, agents: $0) }
        }
    }

    /// The pin once the user is on `shownRow`'s pane (nil: on no agent row's pane): the same pin while it is that
    /// row's; else that row with its group and place in `groups` now (as drawn without a pin: `waitingFirst`); nil
    /// when it is in none.
    public static func pin(_ current: SidebarAgentPin?, shownRow: String?, groups: [SidebarAgentGroupRow]) -> SidebarAgentPin? {
        guard let shownRow else { return nil }
        if let current, current.rowId == shownRow { return current }
        for g in groups {
            if let i = g.agents.firstIndex(of: shownRow) { return SidebarAgentPin(rowId: shownRow, kind: g.kind, index: i) }
        }
        return nil
    }
}
