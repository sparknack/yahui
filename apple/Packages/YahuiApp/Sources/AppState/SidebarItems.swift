import Foundation

/// One line of the sidebar: the sidebar is a single flat list of these, in display order.
/// A collapsed row's children are simply not in the list; the view draws each line with its
/// indent and its own chevron (no outline view, no nested disclosure groups:
/// on macOS 27.2 SwiftUI's outline `List` threw while updating rows and left the window half drawn).
public struct SidebarItem: Identifiable, Equatable, Sendable {
    public enum Kind: String, Equatable, Sendable {
        /// "Projects", "Machines", "Agents".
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
        case noAgents
        /// The Mac's Agents section: a group's header (`agentGroup`; `count`: its agents), which opens and closes it.
        case agentGroup
        /// The "Unplaced" group of a machine or workspace (herdr-core).
        case unplaced
        /// A terminal of an Unplaced group (`terminal`).
        case terminal
        /// The Projects filter without a project on several machines.
        case noProjects
        /// Needs You: a project's header (`text`).
        case needsYouHeader
        /// Needs You: one agent waiting on the user (`needs`; `row`: its agent row).
        case needsYou
        /// Needs You with nobody waiting.
        case nothingNeedsYou
        /// A group's list: the line under it, `count` members not reachable.
        case groupUnavailable
        /// A group with no member to show (and none unavailable); Recent with no workspace.
        case noMembers
        /// A search that matches nothing.
        case noResults
    }

    /// `needsYou`, `group`: the lines of those filters.
    public enum Section: String, Equatable, Sendable { case projects, machines, agents, needsYou, group }

    /// Unique across the whole list. A tree row keeps its own id (`row.id`).
    public var id: String
    public var kind: Kind
    public var section: Section
    public var depth: Int
    /// nil: no chevron. Otherwise whether its lines below are shown.
    public var expanded: Bool?
    /// `.row`: the row without its children (status and attention are read per row, live).
    public var row: SidebarRow?
    /// `.needsYouHeader`: the header text. A row in a group's list: its machine.
    public var text: String?
    /// A machine's header of one of its runtimes: the runtime's name, after the machine's.
    public var runtime: String?
    /// The machine of an empty row, Unplaced group or terminal line.
    public var machineId: String?
    /// `.noWorkspaces` under a runtime's machine row: that runtime.
    public var runtimeId: String?
    /// `.terminal`.
    public var terminal: TerminalInfo?
    /// `.needsYou`.
    public var needs: NeedsYouEntry?
    /// `.groupUnavailable`: how many members. `.agentGroup`: how many agents.
    public var count: Int?
    /// `.agentGroup`.
    public var agentGroup: SidebarAgentGroupKind?

    /// `.needsYouHeader`: the header text. A row in a group's list: its machine (first on line 2,
    /// `SidebarCaption.of`).
    public init(id: String, kind: Kind, section: Section, depth: Int, expanded: Bool? = nil, row: SidebarRow? = nil,
                text: String? = nil, runtime: String? = nil, machineId: String? = nil, runtimeId: String? = nil,
                terminal: TerminalInfo? = nil, needs: NeedsYouEntry? = nil, count: Int? = nil,
                agentGroup: SidebarAgentGroupKind? = nil) {
        self.id = id; self.kind = kind; self.section = section; self.depth = depth; self.expanded = expanded
        self.row = row; self.text = text; self.runtime = runtime; self.machineId = machineId; self.runtimeId = runtimeId
        self.terminal = terminal; self.needs = needs; self.count = count; self.agentGroup = agentGroup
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
        flatten(tree, filter: .all, search: "", collapsed: collapsed, expandedUnplaced: expandedUnplaced,
                runtimes: runtimes, unplaced: unplaced, backends: backends)
    }

    /// The lines of one filter (`SidebarFilter`), narrowed by `search`.
    /// - All: Projects (shared), Machines, Agents. Projects, Machines: that section alone.
    /// - Recent: All's Projects and Machines with only the workspaces in `recent` and the rows that
    ///   lead to them (`SidebarTree.keeping`); no Agents section, no machine's own Unplaced group.
    ///   Nothing left: one "No workspaces" line.
    /// - Needs You: `needsYou`'s sections, a header per project and a line per agent.
    /// - A group: its members flat (each with its machine as `text`), then how many are not reachable.
    ///   A group not in the tree is All.
    /// - search: the lines whose title or subtitle contains it (ignoring case), with the lines
    ///   that lead to them; collapsed rows, Agents groups and Unplaced groups are opened for it.
    /// - agentGroups (the Mac): the Agents section in its groups (`SidebarAgentGroups`), `agentPin`'s row kept in its
    ///   group and place, each row titled by its conversation; off, one flat list in the tree's order.
    public static func flatten(_ tree: SidebarTree, filter: SidebarFilter, search: String, collapsed: Set<String>,
                               expandedUnplaced: Set<String>, runtimes: (String) -> [RuntimeInfo],
                               unplaced: (String) -> [String?: [TerminalInfo]], needsYou: [NeedsYouSection] = [],
                               recent: Set<WorkspaceRef> = [], backends: Bool = true, agentGroups: Bool = false,
                               agentPin: SidebarAgentPin? = nil) -> [SidebarItem] {
        // The builder keeps the lookups only while it runs.
        let layout: AgentsLayout = !agentGroups ? .flat : agentPin.map { AgentsLayout.pinned($0) } ?? .grouped
        return withoutActuallyEscaping(runtimes) { runtimes in
            withoutActuallyEscaping(unplaced) { unplaced in
                build(tree, filter: filter, search: search, collapsed: collapsed, expandedUnplaced: expandedUnplaced,
                      runtimes: runtimes, unplaced: unplaced, needsYou: needsYou, recent: recent, backends: backends,
                      agentGroups: layout)
            }
        }
    }

    private static func build(_ tree: SidebarTree, filter: SidebarFilter, search: String, collapsed: Set<String>,
                              expandedUnplaced: Set<String>, runtimes: @escaping (String) -> [RuntimeInfo],
                              unplaced: @escaping (String) -> [String?: [TerminalInfo]], needsYou: [NeedsYouSection],
                              recent: Set<WorkspaceRef>, backends: Bool, agentGroups: AgentsLayout) -> [SidebarItem] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let searching = !query.isEmpty
        let isOpen: (String) -> Bool = { searching || !collapsed.contains($0) }
        let isUnplacedOpen: (String) -> Bool = { searching || expandedUnplaced.contains($0) }
        let inProjects = tree.projectWorkspaceOwners()
        var b = Builder(isOpen: isOpen, isUnplacedOpen: isUnplacedOpen, runtimes: runtimes, unplaced: unplaced,
                        backends: backends, everyRuntime: true, inProjects: inProjects)
        switch filter.resolved(in: tree) {
        case .all:
            b.projects(tree, always: false)
            b.machines(tree)
            b.agents(tree, agentGroups, isOpen: { searching || SidebarAgentGroups.isOpen($0, flipped: collapsed) })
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
            b.needsYou(needsYou, tree: tree)
        case .group(let id):
            if let g = tree.group(id) { b.group(g, tree: tree) }
        }
        guard searching else { return b.out }
        let found = matching(b.out, query)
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

        mutating func agents(_ tree: SidebarTree, _ layout: AgentsLayout, isOpen: (SidebarAgentGroupKind) -> Bool) {
            add(SidebarItem(id: "section:agents", kind: .section, section: .agents, depth: 0))
            if tree.agents.isEmpty { add(SidebarItem(id: "empty:agents", kind: .noAgents, section: .agents, depth: 0)) }
            let pin: SidebarAgentPin?
            switch layout {
            case .flat:
                for a in tree.agents { line(a, .agents, 0, expanded: nil) }
                return
            case .grouped: pin = nil
            case .pinned(let p): pin = p
            }
            let rows = Dictionary(tree.agents.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            for g in SidebarAgentGroups.pinned(tree.agentGroups, pin) {
                let open = isOpen(g.kind)
                add(SidebarItem(id: SidebarAgentGroups.id(g.kind), kind: .agentGroup, section: .agents, depth: 0, expanded: open,
                                count: g.agents.count, agentGroup: g.kind))
                guard open else { continue }
                for id in g.agents {
                    guard var r = rows[id] else { continue }
                    if let t = r.conversationTitle, !t.trimmingCharacters(in: .whitespaces).isEmpty { r.title = t }
                    line(r, .agents, 0, expanded: nil)
                }
            }
        }

        mutating func needsYou(_ sections: [NeedsYouSection], tree: SidebarTree) {
            for s in sections {
                add(SidebarItem(id: s.id, kind: .needsYouHeader, section: .needsYou, depth: 0, text: s.title))
                for e in s.entries {
                    var row = tree.row(e.agentRowId)
                    row?.children = []
                    add(SidebarItem(id: e.id, kind: .needsYou, section: .needsYou, depth: 0, row: row,
                                    machineId: e.workspace.machineId, needs: e))
                }
            }
            if sections.isEmpty { add(SidebarItem(id: "empty:needsYou", kind: .nothingNeedsYou, section: .needsYou, depth: 0)) }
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

    /// The lines `query` (lowercased) matches and every line that leads to one: its section or
    /// project header, its Unplaced group, its parent rows. Empty lines go.
    static func matching(_ items: [SidebarItem], _ query: String) -> [SidebarItem] {
        /// How deep a line sits: a header is above the lines after it until the next header of its level.
        func level(_ i: SidebarItem) -> Double? {
            switch i.kind {
            case .section, .needsYouHeader: return -1
            // Above the lines at its depth, its machine's Unplaced group included.
            case .machine, .agentGroup: return Double(i.depth) - 0.75
            // Above the rows at its depth: a machine's or a workspace's Unplaced group.
            case .unplaced: return Double(i.depth) - 0.5
            case .row, .terminal, .needsYou: return Double(i.depth)
            case .noWorkspaces, .noMachines, .noAgents, .noProjects, .nothingNeedsYou, .groupUnavailable, .noMembers, .noResults: return nil
            }
        }
        func matches(_ i: SidebarItem) -> Bool {
            let texts: [String?]
            switch i.kind {
            case .row, .machine: texts = [i.row?.title, i.row?.subtitle, i.text, i.runtime]
            case .terminal: texts = [i.terminal?.label, i.terminal?.title]
            case .needsYou: texts = [i.needs?.title, i.needs?.subtitle]
            default: texts = []
            }
            return texts.contains { $0?.lowercased().contains(query) ?? false }
        }
        var keep = Set<Int>()
        var path: [(index: Int, level: Double)] = []
        for (n, item) in items.enumerated() {
            guard let l = level(item) else { continue }
            while let last = path.last, last.level >= l { path.removeLast() }
            if matches(item) {
                keep.insert(n)
                for p in path { keep.insert(p.index) }
            }
            path.append((n, l))
        }
        return items.indices.filter(keep.contains).map { items[$0] }
    }

    /// How the Agents section is laid out: one list (the iPad), or in groups (the Mac), one row pinned.
    enum AgentsLayout { case flat, grouped, pinned(SidebarAgentPin) }

    /// The lines a keyboard move steps through: tree rows, Needs You's agents and unplaced terminals
    /// (headers, a machine's included, and empty lines select nothing). A terminal's line is the keyboard's place only
    /// (`SidebarStore.terminalCursor`), never the selection.
    public static func selectable(_ items: [SidebarItem]) -> [SidebarItem] {
        items.filter { $0.kind == .row || $0.kind == .needsYou || $0.kind == .terminal }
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

    /// The Agents section's motion key (`SidebarAgentGroups.motionKey`): the Mac's sidebar animates the changes
    /// that come with a change of it.
    public var agentsMotionKey: [String] {
        SidebarAgentGroups.motionKey(sidebar.shape.agentGroups, pin: sidebar.agentPin, flipped: Set(sidebar.preferences.collapsed))
    }

    /// The sidebar's lines under a filter and a search. Reads the tree's shape (no statuses), the
    /// collapsed rows, the open Unplaced groups, "Show backends" and each machine's runtimes and unplaced terminals:
    /// an agent's status change does not recompute it (each row reads its own status), except
    /// under Needs You, whose lines are the agents waiting. Under Recent it reads
    /// `recentWorkspaces`: a visit on any device recomputes it, and a time older than 24 hours goes
    /// at the next recompute for any reason (no timer).
    public func sidebarItems(filter: SidebarFilter, search: String) -> [SidebarItem] {
        let filter = filter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects)
        return SidebarItems.flatten(sidebar.shape, filter: filter, search: search, collapsed: Set(sidebar.preferences.collapsed),
                                    expandedUnplaced: sidebar.expandedUnplaced,
                                    runtimes: { catalog.runtimes($0) }, unplaced: { catalog.unplacedTerminals($0) },
                                    needsYou: filter == .needsYou ? NeedsYou.sections(model: self) : [],
                                    recent: filter == .recent ? recentWorkspaces : [], backends: preferences.showBackends,
                                    agentGroups: SidebarAgentGroups.onThisPlatform, agentPin: sidebar.agentPin)
    }

    /// This window's filter as the list applies it (a group that is gone is All; so is
    /// Projects while projects are not grouped).
    public var sidebarFilter: SidebarFilter {
        window.sidebarFilter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects)
    }
}

/// The Agents row of the pane the user is on, kept in the group it was in when the user arrived, at its place there
/// (`SidebarAgentGroups.pin`).
public struct SidebarAgentPin: Equatable, Sendable {
    public var rowId: String
    public var kind: SidebarAgentGroupKind
    /// Its place among the group's rows.
    public var index: Int

    public init(rowId: String, kind: SidebarAgentGroupKind, index: Int) { self.rowId = rowId; self.kind = kind; self.index = index }
}

/// The Mac's Agents section in groups (pure; tested). The client library puts each agent in Active, Done or Idle by
/// its state. The row of the pane the user is on is pinned: it keeps the group and the place it had when the user
/// arrived, whatever its state does, until the user is on another pane, so a row never moves under the pointer
/// (and a click on a Done row never sends it into the folded Idle). What the row draws follows its state at once.
public enum SidebarAgentGroups {
    /// The Mac only; the iPad's and iPhone's lists stay flat.
    #if os(macOS)
    public static let onThisPlatform = true
    #else
    public static let onThisPlatform = false
    #endif

    /// A group's id in the fold store (`SidebarPreferences.collapsed`).
    public static func id(_ kind: SidebarAgentGroupKind) -> String { "agents:\(kind.rawValue)" }

    static func isGroupId(_ id: String) -> Bool { SidebarAgentGroupKind.allCases.contains { self.id($0) == id } }

    /// Idle starts folded, Active and Done open; the fold store holds the groups the user flipped.
    public static func isOpen(_ kind: SidebarAgentGroupKind, flipped: Set<String>) -> Bool {
        (kind != .idle) != flipped.contains(id(kind))
    }

    /// Whether an Agents row in a group draws its status mark: only to say the agent waits for the user (blocked,
    /// error) and a muted agent's glyph; the group says every other state.
    public static func drawsMark(_ mark: StatusMark?) -> Bool {
        guard let mark else { return false }
        return mark.muted || mark.state == .blocked || mark.state == .error
    }

    /// What the Agents section moves by: each group as drawn (the pinned row at its kept place), open or folded, with
    /// its rows in order. A row that changes group, a group that comes or goes and a fold change it; a row's state,
    /// title or caption does not, and neither do the list's filter and search, so only the section's own changes move.
    public static func motionKey(_ groups: [SidebarAgentGroupRow], pin: SidebarAgentPin?, flipped: Set<String>) -> [String] {
        pinned(groups, pin).flatMap { g in [id(g.kind) + (isOpen(g.kind, flipped: flipped) ? "" : ":folded")] + g.agents }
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

    /// The pin once the user is on `shownRow`'s pane (nil: on no Agents row's pane): the same pin while it is that
    /// row's; else that row with its group and place in `groups` now (the client's); nil when it is in none.
    public static func pin(_ current: SidebarAgentPin?, shownRow: String?, groups: [SidebarAgentGroupRow]) -> SidebarAgentPin? {
        guard let shownRow else { return nil }
        if let current, current.rowId == shownRow { return current }
        for g in groups {
            if let i = g.agents.firstIndex(of: shownRow) { return SidebarAgentPin(rowId: shownRow, kind: g.kind, index: i) }
        }
        return nil
    }
}
