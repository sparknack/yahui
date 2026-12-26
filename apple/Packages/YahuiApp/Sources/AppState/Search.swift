import Foundation

/// The client library's search (yahui-client `search`, the only matcher): one search over every project,
/// machine, group, workspace, tab, pane, terminal and agent this client knows. A hit is drawn as its path
/// (`segments`); the app draws it and parses nothing (docs/01-overview/01.03 › Search).
public enum SearchKind: String, Equatable, Hashable, Sendable {
    case project, machine, group, workspace, tab, pane, terminal, agent
}

/// A part of a text in UTF-16 code units.
public struct SearchRange: Equatable, Hashable, Sendable {
    public var start: Int
    public var length: Int

    public init(start: Int, length: Int) { self.start = start; self.length = length }
}

/// A hidden field a query word was found in (a branch, a folder, an agent's kind), drawn dim after its
/// segment's text, `matched` emphasised.
public struct SearchExtra: Equatable, Hashable, Sendable {
    public var text: String
    public var matched: [SearchRange]

    public init(text: String, matched: [SearchRange] = []) { self.text = text; self.matched = matched }
}

/// One level of a hit's path: machine, workspace, tab, pane (or a project's or a group's name alone).
public struct SearchSegment: Equatable, Hashable, Sendable {
    public var role: SearchKind
    public var text: String
    public var matched: [SearchRange]
    public var extra: SearchExtra?

    public init(role: SearchKind, text: String, matched: [SearchRange] = [], extra: SearchExtra? = nil) {
        self.role = role; self.text = text; self.matched = matched; self.extra = extra
    }
}

/// Where a hit leads (`rowId`: the sidebar row of the item itself; a group's filter id).
public struct SearchTarget: Equatable, Hashable, Sendable {
    public var machineId: String?
    public var workspaceId: String?
    public var tabId: String?
    public var paneId: String?
    public var terminalId: String?
    public var rowId: String?

    public init(machineId: String? = nil, workspaceId: String? = nil, tabId: String? = nil, paneId: String? = nil,
                terminalId: String? = nil, rowId: String? = nil) {
        self.machineId = machineId; self.workspaceId = workspaceId; self.tabId = tabId; self.paneId = paneId
        self.terminalId = terminalId; self.rowId = rowId
    }
}

public struct SearchHit: Equatable, Hashable, Identifiable, Sendable {
    /// The palette's count.
    public static let limit = 50

    public var kind: SearchKind
    /// Outermost first; the last is the item's own.
    public var segments: [SearchSegment]
    /// An agent's brand (its kind) and state word.
    public var markKind: String?
    public var markState: String?
    public var target: SearchTarget
    /// The sidebar rows a narrowed sidebar keeps for it: its own row, the workspace row it is in.
    public var rows: [String]

    public init(kind: SearchKind, segments: [SearchSegment], markKind: String? = nil, markState: String? = nil,
                target: SearchTarget, rows: [String] = []) {
        self.kind = kind; self.segments = segments; self.markKind = markKind; self.markState = markState
        self.target = target; self.rows = rows
    }

    /// Stable while the item lives (the palette's highlight follows it across updates).
    public var id: String {
        let t = target
        return [kind.rawValue, t.rowId ?? "", t.machineId ?? "", t.workspaceId ?? "", t.tabId ?? "", t.paneId ?? "",
                t.terminalId ?? ""].joined(separator: "|")
    }
}

/// A hit on two lines, as the narrow touch lists draw it: the item's own segment first, the segments above it
/// (machine › workspace › tab) under it; a hit with nothing above it (a machine, a project, a group) has one line.
public struct SearchHitLines: Equatable, Sendable {
    public var own: SearchSegment?
    public var above: [SearchSegment]

    public init(_ hit: SearchHit) {
        own = hit.segments.last
        above = Array(hit.segments.dropLast())
    }
}

/// What opening a hit does (pure; tested).
public enum SearchOpening: Equatable, Sendable {
    /// That workspace shown.
    case workspace(WorkspaceRef)
    /// That tab of its workspace shown.
    case tab(WorkspaceRef, tabId: String)
    /// That pane shown, focused, with the keyboard in it (a pane, a terminal, an agent).
    case pane(PaneLocation)
    /// A terminal (or an agent) in no pane: the peek, as its sidebar line opens it.
    case peek(TerminalPeek)
    /// A machine's or project's row shown in the sidebar: listed, unfolded, scrolled to, selected.
    case row(String)
    /// A group: its filter selected.
    case group(String)

    public init?(_ hit: SearchHit) {
        let t = hit.target
        switch hit.kind {
        case .workspace:
            guard let m = t.machineId, let w = t.workspaceId else { return nil }
            self = .workspace(WorkspaceRef(machineId: m, workspaceId: w))
        case .tab:
            guard let m = t.machineId, let w = t.workspaceId, let tab = t.tabId else { return nil }
            self = .tab(WorkspaceRef(machineId: m, workspaceId: w), tabId: tab)
        case .pane, .terminal, .agent:
            if let m = t.machineId, let w = t.workspaceId, let tab = t.tabId, let p = t.paneId {
                self = .pane(PaneLocation(machineId: m, workspaceId: w, tabId: tab, paneId: p))
            } else if let m = t.machineId, let term = t.terminalId {
                self = .peek(TerminalPeek(machineId: m, terminalId: term))
            } else {
                return nil
            }
        case .machine, .project:
            guard let r = t.rowId else { return nil }
            self = .row(r)
        case .group:
            guard let r = t.rowId else { return nil }
            self = .group(r)
        }
    }
}

/// The empty search field's two lists (yahui-client `places`).
public enum SearchList: String, CaseIterable, Hashable, Sendable {
    /// The recent places, latest first, without the one the window shows.
    case recent
    /// Every workspace in the sidebar's order.
    case nearby

    public var other: SearchList { self == .recent ? .nearby : .recent }
}

/// A line of a list: a workspace hit drawn as its path, set in by `depth` levels as the sidebar sets it.
public struct SearchPlaceLine: Equatable, Hashable, Identifiable, Sendable {
    public var hit: SearchHit
    public var depth: Int

    public init(hit: SearchHit, depth: Int = 0) { self.hit = hit; self.depth = depth }

    public var id: String { hit.id }
}

public struct SearchPlaces: Equatable, Sendable {
    public var lines: [SearchPlaceLine]
    /// The line of the place the window shows (Nearby only).
    public var current: Int?

    public init(lines: [SearchPlaceLine] = [], current: Int? = nil) { self.lines = lines; self.current = current }
}

/// How a key moves the palette's highlight.
public enum SearchMove: Equatable, Sendable {
    /// ↓ 1, ↑ -1 (also ⌃N, ⌃P).
    case step(Int)
    /// Page Down 1, Page Up -1: a screenful.
    case page(Int)
    /// ⌘↑, ⌘↓.
    case first, last
}

/// The palette's highlight (pure; tested): the line it is on, kept while that line is listed.
public enum SearchHighlight {
    /// The highlighted line among `ids`: `current` while listed, else `start` while listed, else the first.
    public static func resolved(_ ids: [String], _ current: String?, start: String? = nil) -> String? {
        if let current, ids.contains(current) { return current }
        if let start, ids.contains(start) { return start }
        return ids.first
    }

    /// One step: ↓ `by` 1, ↑ -1, stopping at the ends (no wrap).
    public static func step(_ ids: [String], from current: String?, by offset: Int) -> String? {
        move(ids, from: current, .step(offset), page: 1)
    }

    /// `m` from `current` (resolved as `resolved` does, with `start`), stopping at the ends; a page is `page` lines.
    public static func move(_ ids: [String], from current: String?, _ m: SearchMove, page: Int, start: String? = nil) -> String? {
        guard !ids.isEmpty else { return nil }
        guard let c = resolved(ids, current, start: start), let i = ids.firstIndex(of: c) else { return ids.first }
        let to = switch m {
        case .step(let n): i + n
        case .page(let n): i + n * max(1, page)
        case .first: 0
        case .last: ids.count - 1
        }
        return ids[max(0, min(ids.count - 1, to))]
    }

    /// Where a list's highlight starts: Recent on its first line (the place before this one), Nearby on the
    /// place the window shows (else its first line).
    public static func start(_ list: SearchList, _ places: SearchPlaces) -> String? {
        let i = list == .nearby ? places.current ?? 0 : 0
        return places.lines.indices.contains(i) ? places.lines[i].id : nil
    }

    /// Tab and ⇧Tab: with an empty field the other list; with text nothing (nil).
    public static func tab(_ list: SearchList, text: String) -> SearchList? {
        text.isEmpty ? list.other : nil
    }
}

/// The hits as a narrowed sidebar keeps its lines (`SidebarItems.flatten`): a line stays when it or something
/// inside it is a hit.
public struct SidebarSearch: Equatable, Sendable {
    /// Row ids (`SearchHit.rows`).
    public var rows: Set<String>
    /// Terminals in no pane, as `<machine>/<terminal>`.
    public var terminals: Set<String>

    public init(rows: Set<String> = [], terminals: Set<String> = []) { self.rows = rows; self.terminals = terminals }

    public init(hits: [SearchHit]) {
        var rows: Set<String> = []
        var terminals: Set<String> = []
        for h in hits {
            rows.formUnion(h.rows)
            if h.target.paneId == nil, let m = h.target.machineId, let t = h.target.terminalId { terminals.insert(Self.key(m, t)) }
        }
        self.init(rows: rows, terminals: terminals)
    }

    public static func key(_ machineId: String, _ terminalId: String) -> String { "\(machineId)/\(terminalId)" }

    /// Whether a line is a hit: a row, a machine's header (also one runtime's: `<row>#<runtime>`), a terminal.
    func keeps(_ item: SidebarItem) -> Bool {
        switch item.kind {
        case .row:
            return item.row.map { rows.contains($0.id) } ?? false
        case .machine:
            guard let id = item.row?.id else { return false }
            return rows.contains(id) || rows.contains(String(id.prefix { $0 != "#" }))
        case .terminal:
            guard let m = item.machineId, let t = item.terminal?.id else { return false }
            return terminals.contains(Self.key(m, t))
        default:
            return false
        }
    }
}

extension AppModel {
    /// The search over everything (`ClientAPI.search`), at most `limit` hits (nil: all); an empty query finds
    /// nothing. Reads the tree's shape, every watched catalog and this device's visits, so a view that shows the
    /// hits follows the catalogs (an agent that ends, a tab that closes, a rename).
    public func search(_ query: String, limit: Int? = SearchHit.limit) -> [SearchHit] {
        _ = sidebar.shape
        for m in catalog.watched { _ = catalog.catalog(m) }
        let own = visits.times
        guard let client else { return [] }
        let hits = client.search(query, preferences: sidebar.preferences, own: own, limit: limit)
        // No group is a hit while Workspace Groups are not offered (the sidebar keeps none).
        return sidebar.groupsOffered ? hits : hits.filter { $0.kind != .group }
    }

    /// One of the empty field's lists (`ClientAPI.places`) around the workspace this window shows; follows the
    /// catalogs as `search` does.
    public func places(_ list: SearchList) -> SearchPlaces {
        _ = sidebar.shape
        for m in catalog.watched { _ = catalog.catalog(m) }
        let own = visits.times
        guard let client else { return SearchPlaces() }
        return client.places(list, preferences: sidebar.preferences, own: own, now: visits.now(), current: selectedWorkspaceRef)
    }

    /// The sidebar row whose leading mark a hit's line takes in the search panel (`SidebarLeading`): a workspace's or
    /// a project's own row. The other kinds keep their kind's symbol (an agent its brand).
    public func leadingRow(of hit: SearchHit) -> SidebarRow? {
        guard hit.kind == .workspace || hit.kind == .project, let id = hit.target.rowId else { return nil }
        return sidebar.tree.row(id)
    }

    /// Opens a hit (`SearchOpening`): the window shows it, and the move goes into Back / Forward as any jump.
    /// Returns where the keyboard goes: true to the panes, false to the sidebar's list.
    @discardableResult
    public func open(_ hit: SearchHit) -> Bool {
        guard let o = SearchOpening(hit) else { return false }
        switch o {
        case .workspace(let ref):
            select(workspace: ref)
            focusArea = .panes
            return true
        case .tab(let ref, let tabId):
            select(workspace: ref)
            window.selectTab(tabId, in: ref.workspaceId)
            focusArea = .panes
            return true
        case .pane(let l):
            jump(to: l, from: currentLocation)
            return true
        case .peek(let p):
            showPeek(terminalId: p.terminalId, machineId: p.machineId)
            return true
        case .row(let id):
            reveal(rowId: id)
            return false
        case .group(let id):
            window.sidebarVisible = true
            window.setSidebarFilter(.group(id))
            focusArea = .sidebar
            return false
        }
    }

    /// A row shown in the sidebar: the filter switched, unless the current one lists it, to the one that does (an
    /// agent's row: Needs You; any other: All), the rows above it and the row itself unfolded (an agent's: its group),
    /// the row selected and scrolled to (`SidebarStore.reveal`).
    func reveal(rowId: String) {
        window.sidebarVisible = true
        let agent = sidebar.shape.agents.contains { $0.id == rowId }
        let listed = sidebarItems(filter: sidebarFilter, search: "").contains { $0.row?.id == rowId }
        if !listed { window.setSidebarFilter(agent ? .needsYou : .all) }
        if agent, let g = SidebarAgentGroups.pinned(sidebar.shape.agentGroups, sidebar.agentPin).first(where: { $0.agents.contains(rowId) }) {
            sidebar.setAgentGroupOpen(g.kind, true)
        }
        for id in sidebar.shape.path(to: rowId) where sidebar.preferences.collapsed.contains(id) {
            sidebar.setCollapsed(id, false)
        }
        select(rowId: rowId)
        sidebar.reveal = rowId
        focusArea = .sidebar
    }
}

extension SidebarTree {
    /// The ids of the rows from the top down to `rowId` (itself included); empty when it is not in the tree.
    func path(to rowId: String) -> [String] {
        func walk(_ r: SidebarRow, _ above: [String]) -> [String]? {
            let here = above + [r.id]
            if r.id == rowId { return here }
            for c in r.children { if let p = walk(c, here) { return p } }
            return nil
        }
        for r in sharedProjects + machines { if let p = walk(r, []) { return p } }
        return []
    }
}
