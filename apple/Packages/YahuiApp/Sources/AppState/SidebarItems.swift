import Foundation

/// One line of the sidebar: the sidebar is a single flat list of these, in display order.
/// A collapsed row's children are simply not in the list; the view draws each line with its
/// indent and its own chevron (no outline view, no nested disclosure groups:
/// on macOS 27.2 SwiftUI's outline `List` threw while updating rows and left the window half drawn).
public struct SidebarItem: Identifiable, Equatable, Sendable {
    public enum Kind: String, Equatable, Sendable {
        /// "Projects", "Machines", "Agents".
        case section
        /// A row of the tree (`row`): project, machine, Home, workspace, agent.
        case row
        /// A machine's runtime subheader (a machine running more than one runtime).
        case runtimeHeader
        /// A reachable machine without workspaces (New Workspace button).
        case noWorkspaces
        /// The Machines section without machines (the view words it by the connection's phase).
        case noMachines
        case noAgents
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
        /// A group with no member to show (and none unavailable).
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
    /// `.runtimeHeader`: the header text.
    public var text: String?
    /// The machine of a runtime header, empty row, Unplaced group or terminal line.
    public var machineId: String?
    /// `.terminal`.
    public var terminal: TerminalInfo?
    /// `.needsYou`.
    public var needs: NeedsYouEntry?
    /// `.groupUnavailable`: how many members.
    public var count: Int?

    /// `.runtimeHeader`, `.needsYouHeader`: the header text. A row in a group's list: its machine (line 2).
    public init(id: String, kind: Kind, section: Section, depth: Int, expanded: Bool? = nil, row: SidebarRow? = nil,
                text: String? = nil, machineId: String? = nil, terminal: TerminalInfo? = nil, needs: NeedsYouEntry? = nil,
                count: Int? = nil) {
        self.id = id; self.kind = kind; self.section = section; self.depth = depth; self.expanded = expanded
        self.row = row; self.text = text; self.machineId = machineId; self.terminal = terminal; self.needs = needs
        self.count = count
    }

    /// The id of the line that opens and closes an Unplaced group (session-only state).
    public static func unplacedId(_ parentRowId: String) -> String { "\(parentRowId)#unplaced" }
}

/// The sidebar tree flattened into the lines shown (pure; tested).
public enum SidebarItems {
    /// - collapsed: rows whose children are hidden (`SidebarPreferences.collapsed`).
    /// - expandedUnplaced: Unplaced groups opened in this session (they start closed).
    /// - runtimes, unplaced: a machine's runtimes and its unplaced terminals by workspace (nil key: the machine's own).
    public static func flatten(_ tree: SidebarTree, collapsed: Set<String>, expandedUnplaced: Set<String>,
                               runtimes: (String) -> [RuntimeInfo], unplaced: (String) -> [String?: [TerminalInfo]]) -> [SidebarItem] {
        flatten(tree, filter: .all, search: "", collapsed: collapsed, expandedUnplaced: expandedUnplaced,
                runtimes: runtimes, unplaced: unplaced)
    }

    /// The lines of one filter (`SidebarFilter`), narrowed by `search`.
    /// - All: Projects (shared), Machines, Agents. Projects, Machines: that section alone.
    /// - Needs You: `needsYou`'s sections, a header per project and a line per agent.
    /// - A group: its members flat (each with its machine as `text`), then how many are not reachable.
    ///   A group not in the tree is All.
    /// - search: the lines whose title or subtitle contains it (ignoring case), with the lines
    ///   that lead to them; collapsed rows and Unplaced groups are opened for it.
    public static func flatten(_ tree: SidebarTree, filter: SidebarFilter, search: String, collapsed: Set<String>,
                               expandedUnplaced: Set<String>, runtimes: (String) -> [RuntimeInfo],
                               unplaced: (String) -> [String?: [TerminalInfo]], needsYou: [NeedsYouSection] = []) -> [SidebarItem] {
        // The builder keeps the lookups only while it runs.
        withoutActuallyEscaping(runtimes) { runtimes in
            withoutActuallyEscaping(unplaced) { unplaced in
                build(tree, filter: filter, search: search, collapsed: collapsed, expandedUnplaced: expandedUnplaced,
                      runtimes: runtimes, unplaced: unplaced, needsYou: needsYou)
            }
        }
    }

    private static func build(_ tree: SidebarTree, filter: SidebarFilter, search: String, collapsed: Set<String>,
                              expandedUnplaced: Set<String>, runtimes: @escaping (String) -> [RuntimeInfo],
                              unplaced: @escaping (String) -> [String?: [TerminalInfo]], needsYou: [NeedsYouSection]) -> [SidebarItem] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let searching = !query.isEmpty
        let isOpen: (String) -> Bool = { searching || !collapsed.contains($0) }
        let isUnplacedOpen: (String) -> Bool = { searching || expandedUnplaced.contains($0) }
        var b = Builder(isOpen: isOpen, isUnplacedOpen: isUnplacedOpen, runtimes: runtimes, unplaced: unplaced)
        switch filter.resolved(in: tree) {
        case .all:
            b.projects(tree, always: false)
            b.machines(tree)
            b.agents(tree)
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

        mutating func line(_ row: SidebarRow, _ section: SidebarItem.Section, _ depth: Int, expanded: Bool?, text: String? = nil) {
            var r = row
            r.children = []
            add(SidebarItem(id: row.id, kind: .row, section: section, depth: depth, expanded: expanded, row: r, text: text))
        }

        mutating func unplacedGroup(_ parentId: String, machineId: String, _ terminals: [TerminalInfo], _ section: SidebarItem.Section, _ depth: Int) {
            guard !terminals.isEmpty else { return }
            let gid = SidebarItem.unplacedId(parentId)
            let open = isUnplacedOpen(gid)
            add(SidebarItem(id: gid, kind: .unplaced, section: section, depth: depth, expanded: open, machineId: machineId))
            guard open else { return }
            let ids = Set(terminals.map(\.id))
            for t in terminals where t.parentTerminalId.map({ !ids.contains($0) }) ?? true {
                add(SidebarItem(id: "terminal:\(machineId):\(t.id)", kind: .terminal, section: section, depth: depth + 1,
                                machineId: machineId, terminal: t))
                for c in terminals where c.parentTerminalId == t.id {
                    add(SidebarItem(id: "terminal:\(machineId):\(c.id)", kind: .terminal, section: section, depth: depth + 2,
                                    machineId: machineId, terminal: c))
                }
            }
        }

        /// A row below a machine or project, and (expanded) its children and a workspace's Unplaced group.
        mutating func node(_ row: SidebarRow, _ section: SidebarItem.Section, _ depth: Int) {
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
            for machine in tree.machines {
                // A machine always opens and closes, with or without workspaces.
                let open = isOpen(machine.id)
                line(machine, .machines, 0, expanded: open)
                guard open else { continue }
                let groups = SidebarGrouping.groups(of: machine, runtimes: machine.machineId.map(runtimes) ?? [])
                for g in groups {
                    if let header = g.header {
                        add(SidebarItem(id: "header:\(g.id)", kind: .runtimeHeader, section: .machines, depth: 1, text: header,
                                        machineId: machine.machineId))
                    }
                    for r in g.rows { node(r, .machines, 1) }
                }
                if groups.isEmpty, machine.reachable, !machine.stale {
                    add(SidebarItem(id: "empty:\(machine.id)", kind: .noWorkspaces, section: .machines, depth: 1, machineId: machine.machineId))
                }
                if let m = machine.machineId { unplacedGroup(machine.id, machineId: m, unplaced(m)[String?.none] ?? [], .machines, 1) }
            }
            if tree.machines.isEmpty { add(SidebarItem(id: "empty:machines", kind: .noMachines, section: .machines, depth: 0)) }
        }

        mutating func agents(_ tree: SidebarTree) {
            add(SidebarItem(id: "section:agents", kind: .section, section: .agents, depth: 0))
            for a in tree.agents { line(a, .agents, 0, expanded: nil) }
            if tree.agents.isEmpty { add(SidebarItem(id: "empty:agents", kind: .noAgents, section: .agents, depth: 0)) }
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
    /// project header, its runtime header, its Unplaced group, its parent rows. Empty lines go.
    static func matching(_ items: [SidebarItem], _ query: String) -> [SidebarItem] {
        /// How deep a line sits: a header is above the lines after it until the next header of its level.
        func level(_ i: SidebarItem) -> Double? {
            switch i.kind {
            case .section, .needsYouHeader: return -1
            // Above the rows at its depth (a machine's runtime group; a machine's or a workspace's Unplaced group).
            case .runtimeHeader, .unplaced: return Double(i.depth) - 0.5
            case .row, .terminal, .needsYou: return Double(i.depth)
            case .noWorkspaces, .noMachines, .noAgents, .noProjects, .nothingNeedsYou, .groupUnavailable, .noMembers, .noResults: return nil
            }
        }
        func matches(_ i: SidebarItem) -> Bool {
            let texts: [String?]
            switch i.kind {
            case .row: texts = [i.row?.title, i.row?.subtitle, i.text]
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

    /// The lines a keyboard move steps through: tree rows and Needs You's agents (headers, empty
    /// lines and terminals select nothing).
    public static func selectable(_ items: [SidebarItem]) -> [SidebarItem] { items.filter { $0.kind == .row || $0.kind == .needsYou } }

    /// The row `offset` lines from `current` among the selectable ones (the first or last when nothing is selected).
    public static func step(_ items: [SidebarItem], from current: String?, by offset: Int) -> SidebarItem? {
        let rows = selectable(items)
        guard !rows.isEmpty else { return nil }
        guard let current, let i = rows.firstIndex(where: { $0.id == current }) else { return offset >= 0 ? rows.first : rows.last }
        return rows[max(0, min(rows.count - 1, i + offset))]
    }
}

extension AppModel {
    /// The sidebar's lines now (All, no search).
    public var sidebarItems: [SidebarItem] { sidebarItems(filter: .all, search: "") }

    /// The sidebar's lines under a filter and a search. Reads the tree's shape (no statuses), the
    /// collapsed rows, the open Unplaced groups and each machine's runtimes and unplaced terminals:
    /// an agent's status change does not recompute it (each row reads its own status), except
    /// under Needs You, whose lines are the agents waiting.
    public func sidebarItems(filter: SidebarFilter, search: String) -> [SidebarItem] {
        let filter = filter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects)
        return SidebarItems.flatten(sidebar.shape, filter: filter, search: search, collapsed: Set(sidebar.preferences.collapsed),
                                    expandedUnplaced: sidebar.expandedUnplaced,
                                    runtimes: { catalog.runtimes($0) }, unplaced: { catalog.unplacedTerminals($0) },
                                    needsYou: filter == .needsYou ? NeedsYou.sections(model: self) : [])
    }

    /// This window's filter as the list applies it (a group that is gone is All; so is
    /// Projects while projects are not grouped).
    public var sidebarFilter: SidebarFilter {
        window.sidebarFilter.resolved(in: sidebar.shape, projects: sidebar.preferences.groupProjects)
    }
}
