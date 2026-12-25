import Foundation

// Pure rules of the management flows (selection, validation, closing, the connection slot,
// sidebar grouping and status marks), tested on their own.

// MARK: - Validation

public enum Validation {
    /// A folder on the target machine: `~`, `~/…` or an absolute path (the
    /// machine expands `~`). nil when valid, else the caption.
    public static func folder(_ text: String, machineLabel: String) -> String? {
        let t = text.trimmingCharacters(in: .whitespaces)
        if t == "~" || t.hasPrefix("~/") || t.hasPrefix("/") { return nil }
        return L10n.t("sheet.newWorkspace.folderInvalid", machineLabel)
    }

    /// A branch name: not empty, no whitespace, no "..".
    public static func branch(_ text: String) -> String? {
        if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return L10n.t("sheet.newWorktree.branchEmpty") }
        if text.contains(where: \.isWhitespace) || text.contains("..") { return L10n.t("sheet.newWorktree.branchInvalid") }
        return nil
    }

    /// The automatic workspace name for a folder (its last component).
    public static func derivedName(_ folder: String) -> String {
        let t = folder.trimmingCharacters(in: .whitespaces)
        let trimmed = t.hasSuffix("/") && t.count > 1 ? String(t.dropLast()) : t
        if trimmed.isEmpty || trimmed == "/" { return trimmed.isEmpty ? "~" : "/" }
        return trimmed.split(separator: "/").last.map(String.init) ?? trimmed
    }

    /// What a field shows: nothing until it was edited once or a submit was attempted.
    public static func caption(_ reason: String?, touched: Bool, submitted: Bool) -> String? {
        touched || submitted ? reason : nil
    }
}

/// One step of a folder's path (New Workspace's breadcrumb chips): its name and the path up to it.
public struct FolderCrumb: Equatable, Sendable, Identifiable {
    public var label: String
    public var path: String
    public var id: String { path }

    public init(label: String, path: String) { self.label = label; self.path = path }

    /// `~/src/kingfish` → `~`, `src`, `kingfish`; `/opt/x` → `/`, `opt`, `x`.
    /// Anything else (empty, relative) has no crumbs.
    public static func crumbs(_ folder: String) -> [FolderCrumb] {
        var t = folder.trimmingCharacters(in: .whitespaces)
        while t.count > 1 && t.hasSuffix("/") { t.removeLast() }
        let root: String
        if t == "~" || t.hasPrefix("~/") { root = "~" } else if t.hasPrefix("/") { root = "/" } else { return [] }
        var out = [FolderCrumb(label: root, path: root)]
        var path = root
        for part in t.dropFirst(root.count).split(separator: "/") {
            path = path.hasSuffix("/") ? path + part : path + "/" + part
            out.append(FolderCrumb(label: String(part), path: path))
        }
        return out
    }

    /// The same folder written two ways (`~/a/` and `~/a`) compares equal.
    public static func normalized(_ folder: String) -> String {
        var t = folder.trimmingCharacters(in: .whitespaces)
        while t.count > 1 && t.hasSuffix("/") { t.removeLast() }
        return t
    }
}

// MARK: - Selection after an action

public enum SelectionPolicy {
    /// The neighbour to select when `removed` leaves `ordered`: the next one,
    /// else the previous, else nil. Entries in `stillThere` count only.
    public static func neighbour(of removed: String, in ordered: [String], stillThere: Set<String>? = nil) -> String? {
        guard let i = ordered.firstIndex(of: removed) else { return nil }
        let alive: (String) -> Bool = { id in id != removed && (stillThere?.contains(id) ?? true) }
        if let next = ordered[(i + 1)...].first(where: alive) { return next }
        return ordered[..<i].last(where: alive)
    }
}

// MARK: - Close decisions

public enum ClosePlan: Equatable, Sendable {
    /// Closing it closes the workspace: the workspace alert.
    case closeWorkspace(String)
    /// An alert because agents work there; `keep` offers Keep Terminals Running.
    case confirm(agents: [String], keep: Bool)
    /// Close now, ending its terminals.
    case direct
}

public enum ClosePlanner {
    /// The agents (kinds) working or blocked in these panes.
    public static func busyAgents(panes: [String], in c: CatalogSnapshot) -> [String] {
        panes.compactMap { c.pane($0)?.terminalId }.compactMap { c.terminal($0) }.filter(\.stopsWork).map { $0.agentBusy ? ($0.agentKind ?? "") : "process" }
    }

    /// A tab: the workspace's only tab → the workspace alert; working agents → alert; else direct.
    public static func closeTab(_ tabId: String, in c: CatalogSnapshot, keepCapable: Bool) -> ClosePlan {
        guard let tab = c.tab(tabId) else { return .direct }
        if c.tabs(of: tab.workspaceId).count <= 1 { return .closeWorkspace(tab.workspaceId) }
        let agents = busyAgents(panes: tab.paneIds, in: c)
        return agents.isEmpty ? .direct : .confirm(agents: agents, keep: keepCapable)
    }

    /// A pane: the tab's last pane → the tab rule. Otherwise as a tab of that one pane: closing ends
    /// its terminal; a working agent → alert (`keep` with `pane.close:keep`); else direct.
    public static func closePane(_ paneId: String, in c: CatalogSnapshot, keepCapable: Bool, tabKeepCapable: Bool) -> ClosePlan {
        guard let pane = c.pane(paneId), let tab = c.tab(pane.tabId) else { return .direct }
        if tab.paneIds.count <= 1 { return closeTab(tab.id, in: c, keepCapable: tabKeepCapable) }
        let agents = busyAgents(panes: [paneId], in: c)
        return agents.isEmpty ? .direct : .confirm(agents: agents, keep: keepCapable)
    }

    /// "Close Other Tabs": confirm only when one of them has a working agent.
    public static func closeOthers(keeping tabId: String, in c: CatalogSnapshot) -> (tabs: [String], agents: [String]) {
        guard let tab = c.tab(tabId) else { return ([], []) }
        let others = c.tabs(of: tab.workspaceId).filter { $0.id != tabId }
        let agents = others.flatMap { busyAgents(panes: $0.paneIds, in: c) }
        return (others.map(\.id), agents)
    }

    /// The working-agent sentence of an alert ("Claude is working in it…").
    public static func agentSentence(_ agents: [String]) -> String? {
        if agents.isEmpty { return nil }
        if agents.count == 1 { return L10n.t("alert.common.agentWorking", L10n.agentName(agents[0])) }
        return L10n.t("alert.common.agentsWorking", agents.count)
    }
}

// MARK: - Status marks (sidebar, tabs, plate headers)

/// The aggregated terminal status of a row, tab or pane.
public struct StatusMark: Equatable, Sendable {
    public enum State: String, Equatable, Sendable { case blocked, error, done, working, idle }
    public var state: State
    /// How many terminals ask for the user.
    public var attention: Int
    public var reason: String?
    /// What a pending request asks for ("Needs approval", "Needs an answer").
    public var need: RequestNeed?
    /// The status alerts of what it marks are muted (a pane's terminal, a tab): the muted glyph is
    /// drawn where the attention dot or the working mark would be; `attention` is 0 and `text` keeps
    /// the state's words.
    public var muted: Bool

    public init(state: State, attention: Int, reason: String? = nil, need: RequestNeed? = nil, muted: Bool = false) {
        self.state = state; self.attention = attention; self.reason = reason; self.need = need; self.muted = muted
    }

    public var needsAttention: Bool { attention > 0 }

    /// Words for help tags and accessibility.
    public var text: String {
        if let need { return need.text }
        return switch state {
        case .blocked: L10n.t("status.blocked")
        case .error: L10n.t("status.error")
        case .done: L10n.t("status.done")
        case .working: L10n.t("status.working")
        case .idle: L10n.t("status.idle")
        }
    }

    /// The most urgent status of these terminals (blocked > error > done >
    /// working > idle), leaving out the ones whose alerts are muted (a mark summed
    /// over several panes never shows them); nil when none reports a status.
    public static func aggregate(_ terminals: [TerminalInfo]) -> StatusMark? {
        ranked(terminals.filter { !$0.alertsMuted })
    }

    /// The mark of one pane's own surfaces (its plate header, its tile, the Inspector, an unplaced
    /// terminal's line): `aggregate` of its terminal; for a terminal whose alerts are muted, the
    /// muted mark with its state's words (idle when it reports none). nil without a terminal.
    public static func pane(_ t: TerminalInfo?) -> StatusMark? {
        guard let t else { return nil }
        return t.alertsMuted ? mutedMark(of: [t]) : aggregate([t])
    }

    /// A tab's mark (its capsule, its overview card) from the terminals its panes show: a muted
    /// tab's is the muted mark with their most urgent state's words; otherwise `aggregate`.
    public static func tab(_ tab: TabInfo, terminals: [TerminalInfo]) -> StatusMark? {
        tab.muted ? mutedMark(of: terminals) : aggregate(terminals)
    }

    /// No attention, `muted`, the words of these terminals' most urgent state, whatever mutes them.
    private static func mutedMark(of terminals: [TerminalInfo]) -> StatusMark {
        var m = ranked(terminals) ?? StatusMark(state: .idle, attention: 0)
        m.attention = 0
        m.muted = true
        return m
    }

    private static func ranked(_ terminals: [TerminalInfo]) -> StatusMark? {
        // A pending request outranks every status word (Herdr may say done or working while a dialog is open).
        if let asking = terminals.first(where: { $0.request != nil }), let need = asking.request {
            return StatusMark(state: .blocked, attention: terminals.filter(\.needsAttention).count, reason: asking.statusReason, need: need)
        }
        let order: [(StatusMark.State, Int)] = [(.blocked, 0), (.error, 1), (.done, 2), (.working, 3), (.idle, 4)]
        var best: (State, Int, String?)?
        for t in terminals {
            guard let word = t.status, let s = State(rawValue: word), let rank = order.first(where: { $0.0 == s })?.1 else { continue }
            if best == nil || rank < best!.1 { best = (s, rank, t.statusReason) }
        }
        guard let best else { return nil }
        return StatusMark(state: best.0, attention: terminals.filter(\.needsAttention).count, reason: best.2)
    }

    /// The terminals shown in these panes.
    public static func terminals(panes: [String], in c: CatalogSnapshot?) -> [TerminalInfo] {
        guard let c else { return [] }
        return panes.compactMap { c.pane($0)?.terminalId }.compactMap { c.terminal($0) }
    }
}

// MARK: - Sidebar grouping

/// The rows under a machine and its unplaced terminals that are in no workspace, grouped by
/// runtime when the machine runs more than one (Herdr and herdr-core may both have `tb-alpha`):
/// `header` names the backend and session (iPhone and iPad: the runtime's section); `name` the backend
/// alone (the Mac sidebar: after the machine's name on that runtime's header). With one runtime, neither.
public struct SidebarGroup: Equatable, Identifiable, Sendable {
    /// `<machine row id>#<runtime id>`: on the Mac also the id of the runtime's machine row.
    public var id: String
    /// nil: the machine runs one runtime.
    public var header: String?
    /// The runtime's name without its session (the Mac sidebar's header); nil with `header`.
    public var name: String?
    public var runtimeId: String?
    public var rows: [SidebarRow]
    /// The group's "Unplaced" terminals (the machine's own, in no workspace).
    public var unplaced: [TerminalInfo] = []
}

public enum SidebarGrouping {
    /// A machine's groups: with more than one runtime (in the catalog, among the rows or among
    /// the terminals), one group per runtime that has rows or terminals (`everyRuntime`: every
    /// runtime), in the catalog's order, each with its header; with one, a single group without
    /// one. A row goes to the group of the runtime it carries: the client library gives every row
    /// under a machine its runtime, Home included (one Home row per runtime).
    public static func groups(of machine: SidebarRow, runtimes: [RuntimeInfo], unplaced: [TerminalInfo] = [],
                              everyRuntime: Bool = false) -> [SidebarGroup] {
        let rows = machine.children
        var order = runtimes.map(\.id)
        for rid in rows.compactMap(\.runtimeId) + unplaced.map(\.runtimeId) where !order.contains(rid) { order.append(rid) }
        // A runtime that is not online and has nothing to show has no group; a machine none of whose
        // runtimes is online is one group (its machine row, offline).
        let offline = Set(runtimes.filter { !$0.live }.map(\.id))
        order.removeAll { rid in
            offline.contains(rid) && !rows.contains { $0.runtimeId == rid } && !unplaced.contains { $0.runtimeId == rid }
        }
        guard order.count > 1, runtimes.isEmpty || offline.count < runtimes.count else {
            return rows.isEmpty && unplaced.isEmpty ? []
                : [SidebarGroup(id: "\(machine.id)#all", header: nil, name: nil, runtimeId: nil, rows: rows, unplaced: unplaced)]
        }
        return order.compactMap { rid in
            let mine = rows.filter { $0.runtimeId == rid }
            let loose = unplaced.filter { $0.runtimeId == rid }
            guard everyRuntime || !mine.isEmpty || !loose.isEmpty else { return nil }
            let runtime = runtimes.first { $0.id == rid }
            let name = runtime?.backend ?? mine.compactMap(\.backend).first ?? rid
            return SidebarGroup(id: "\(machine.id)#\(rid)", header: runtime?.displayName ?? name, name: name, runtimeId: rid,
                                rows: mine, unplaced: loose)
        }
    }

    /// The Mac sidebar's row of one runtime of a machine (a group with a header): the library's row of
    /// that runtime (`SidebarRow.runtimes`, the same id), with its runtime's status, attention,
    /// staleness and actions. A runtime the library has no row for (its catalog changed between the
    /// two reads): the machine's row with the group's id and runtime, without status.
    public static func row(of machine: SidebarRow, _ group: SidebarGroup) -> SidebarRow {
        runtimeRow(machine, id: group.id, runtimeId: group.runtimeId)
    }

    /// The runtime's machine row with this id (`row(of:_:)`) of a machine in `tree` (Machines or a
    /// project's), so selection and the inspector find it as they find a row of the library.
    static func runtimeRow(_ id: String, in tree: SidebarTree) -> SidebarRow? {
        for m in tree.machines + tree.sharedProjects.flatMap(\.children) where m.kind == .machine && id.hasPrefix(m.id + "#") {
            let rid = String(id.dropFirst(m.id.count + 1))
            if !rid.isEmpty, !rid.contains("#") { return runtimeRow(m, id: id, runtimeId: rid) }
        }
        return nil
    }

    private static func runtimeRow(_ machine: SidebarRow, id: String, runtimeId: String?) -> SidebarRow {
        if let own = machine.runtimes.first(where: { $0.id == id }) { return own }
        var r = machine
        r.id = id
        r.runtimeId = runtimeId
        r.children = []
        r.runtimes = []
        r.status = nil
        r.attentionCount = 0
        r.ownStatus = nil
        r.ownAttentionCount = 0
        return r
    }
}

// MARK: - Pane drops

/// Where a dragged pane header would land.
public enum PaneDrop: Equatable, Sendable {
    /// The centre of another plate: swap.
    case swap(String)
    /// An edge of another plate: move beside it.
    case beside(String, PaneDirection)
    /// A tab capsule: move to that tab.
    case tab(String)

    /// The zone of plate `plate` a point (relative, 0…1) falls in, of those `offer` has (the
    /// pointer's and touch's): a swap and sides: the centre third (1/3…2/3 both ways) swaps,
    /// elsewhere the nearest offered side (left x, right 1 − x, up y, down 1 − y); a swap alone
    /// or sides alone: the whole plate. Nil where nothing is offered: not a target.
    public static func zone(x: Double, y: Double, plate: String, offer: PaneDropOffer) -> PaneDrop? {
        let centre = 1.0 / 3...2.0 / 3
        if offer.swap, offer.sides.isEmpty || (centre.contains(x) && centre.contains(y)) { return .swap(plate) }
        let distances: [(PaneDirection, Double)] = [(.left, x), (.right, 1 - x), (.up, y), (.down, 1 - y)]
        guard let nearest = distances.filter({ offer.sides.contains($0.0) }).min(by: { $0.1 < $1.1 }) else { return nil }
        return .beside(plate, nearest.0)
    }
}

// MARK: - Connection slot

public enum ConnectionSlot: Equatable, Sendable {
    case healthy
    /// What is reconnecting: a machine's or a hub's name; nil while the hub's name is not known yet.
    case reconnecting(String?)
    case offline
    case notConnected

    public var text: String? {
        switch self {
        case .healthy: nil
        case .reconnecting(let name?): L10n.t("connection.reconnecting", name)
        case .reconnecting(nil): L10n.t("connection.reconnectingUnnamed")
        case .offline: L10n.t("connection.offline")
        case .notConnected: L10n.t("common.notConnected")
        }
    }

    /// The footer pill: nothing when healthy; reconnecting while a hub or a
    /// machine's route is reconnecting; offline when no hub is connected.
    public static func of(phase: ConnectionStore.Phase, hubs: [HubInfo], machines: [MachineInfo], settled: Bool) -> ConnectionSlot {
        switch phase {
        case .noInvite, .failed: return .notConnected
        // The hub by its name; its gateway id is never shown.
        case .connecting: return .reconnecting(hubs.first?.name.flatMap { $0.isEmpty ? nil : $0 })
        case .ready: break
        }
        if settled, !hubs.isEmpty, !hubs.contains(where: \.connected) { return .offline }
        if let m = machines.first(where: { $0.link == "reconnecting" || $0.link == "connecting" }) {
            return .reconnecting(m.name.isEmpty ? nil : m.name)
        }
        return .healthy
    }
}

// MARK: - Titles the user gave by hand

/// The title the user gave an agent's place by hand, if any: a tab named by
/// hand (Herdr's default label is a plain number) and a pane with a title (a
/// pane has none by default). Both: "pane · tab"; one: that one; none: nil.
/// The same rule as the core's sidebar (`yahui_client::sidebar::manual_title`).
public enum ManualTitle {
    public static func of(paneTitle: String?, tabLabel: String?) -> String? {
        let pane = paneTitle?.trimmingCharacters(in: .whitespaces).nilIfEmpty
        let t = tabLabel?.trimmingCharacters(in: .whitespaces) ?? ""
        let tab = t.isEmpty || t.allSatisfy({ $0.isASCII && $0.isNumber }) ? nil : t
        switch (pane, tab) {
        case let (p?, t?): return "\(p) · \(t)"
        case let (p?, nil): return p
        case let (nil, t?): return t
        default: return nil
        }
    }
}

private extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}

// MARK: - Row captions ("Show agent status")

public enum SidebarCaption {
    /// The line under a row's title (the Mac's and the iPad's sidebar). An agent row:
    /// "workspace · status", status in lower case, the status only while Show agent status is on.
    /// A workspace row: with `branch` (the iPad), a linked worktree's branch when it differs from the
    /// title (`branch(of:)`); other workspace rows, and every one without `branch` (the Mac, whose
    /// rows show their titles only), have none. Other rows keep the library's subtitle.
    /// `machine`: in a group's list, the member's machine, first on the line. `everyState` off (the Mac's Agents
    /// groups, which say the state): only what an agent waiting for the user waits for (blocked, error).
    public static func of(_ row: SidebarRow, showAgentStatus: Bool, need: RequestNeed? = nil, machine: String? = nil,
                          branch showBranch: Bool = true, everyState: Bool = true) -> String? {
        var parts: [String] = []
        if let machine, !machine.isEmpty { parts.append(machine) }
        switch row.kind {
        case .workspace:
            if showBranch, let b = branch(of: row) { parts.append(b) }
        case .agent:
            if let s = row.subtitle, !s.isEmpty { parts.append(s) }
            if showAgentStatus, let need {
                parts.append(need.caption)
            } else if showAgentStatus, let st = row.status, everyState || st.state == "blocked" || st.state == "error" {
                parts.append(st.attention ? L10n.t("status.caption.blocked") : statusWord(st.state))
            }
        case .machine, .project, .home:
            if let s = row.subtitle, !s.isEmpty { parts.append(s) }
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// A linked worktree's branch (a workspace row's `subtitle`), as it is, when it differs from
    /// the row's title, compared exactly (Herdr labels a worktree it creates with its folder name in
    /// lower case, so `feature-x` on `Feature-X` shows it); nil for a main workspace, a worktree
    /// titled as its branch and a workspace without one. The phone's Home rows use it too.
    public static func branch(of row: SidebarRow) -> String? {
        guard row.kind == .workspace, row.linkedWorktree, let b = row.subtitle, !b.isEmpty, b != row.title else { return nil }
        return b
    }

    public static func statusWord(_ state: String) -> String {
        StatusMark.State(rawValue: state).map { L10n.t("status.caption.\($0.rawValue)") } ?? state.lowercased()
    }
}

// MARK: - Row help tags

public enum SidebarRowHelp {
    /// A sidebar row's help tag: the reason the row offers no actions (`state`) first; then, when
    /// the title or line 2 is cut off where it is drawn, the full title and the full line 2, one
    /// per line. Nil when there is nothing to say (no tag), and while the pointer is over the row's agent marks
    /// (`overMarks`): they name their panes in their own tip at once, which the tag would cover a moment later.
    public static func text(state: String?, title: String, caption: String?, titleCut: Bool, captionCut: Bool,
                            overMarks: Bool = false) -> String? {
        guard !overMarks else { return nil }
        var lines: [String] = []
        if let state = state?.nilIfEmpty { lines.append(state) }
        let caption = caption?.nilIfEmpty
        if titleCut || (caption != nil && captionCut) {
            lines.append(title)
            if let caption { lines.append(caption) }
        }
        return lines.isEmpty ? nil : lines.joined(separator: "\n")
    }

    /// A one-line text is cut off when its ideal width (the text unconstrained) is wider than the
    /// width it is laid out at; half a point is rounding, not a cut.
    public static func isCut(laidOut: Double, ideal: Double) -> Bool { ideal - laidOut > 0.5 }
}

// MARK: - Maximize in two layers

/// What a tab shows alone in one window.
public struct TabMaximize: Equatable, Sendable {
    /// The pane shown alone in this window (nil: the whole layout).
    public var shown: String?
    /// This window's own maximize, in effect (a chat pane).
    public var local: String?
    /// Herdr's zoomed pane (shared: every client of the runtime sees it).
    public var shared: String?

    public init(shown: String? = nil, local: String? = nil, shared: String? = nil) {
        self.shown = shown; self.local = local; self.shared = shared
    }

    /// Herdr's zoom on a pane this window does not show alone (the tab's
    /// quiet note: what the window shows once its own maximize is dropped).
    public var sharedElsewhere: String? { shared.flatMap { $0 == shown ? nil : $0 } }
}

/// Maximize has two layers. A pane showing its terminal zooms in Herdr
/// (`pane.zoom`, shared by every client, Herdr's own TUI included); a pane
/// showing its chat, or any pane of a runtime without zoom (herdr-core),
/// maximizes in this window only. This window's maximize wins on its screen.
public enum MaximizePolicy {
    /// - `localHandedOver`: the local pane shows its terminal and the runtime
    ///   zooms; when Herdr zooms that same pane, the zoom has taken it over.
    public static func resolve(paneIds: [String], local: String?, shared: String?, localHandedOver: Bool) -> TabMaximize {
        func valid(_ id: String?) -> String? {
            guard paneIds.count > 1, let id, paneIds.contains(id) else { return nil }
            return id
        }
        let s = valid(shared)
        var l = valid(local)
        if l != nil, l == s, localHandedOver { l = nil }
        return TabMaximize(shown: l ?? s, local: l, shared: s)
    }

    public enum Action: Equatable, Sendable {
        case none
        /// Drop this window's maximize (Restore).
        case dropLocal
        /// Maximize in this window only.
        case setLocal(String)
        /// Zoom in Herdr (shared).
        case zoom(String)
        /// Unzoom in Herdr (shared).
        case unzoom(String)
    }

    /// What Maximize / Restore on `pane` does. Restore drops this window's
    /// maximize first, so the window then shows Herdr's state; a pane shown
    /// only through Herdr's zoom is unzoomed there, whatever its view.
    public static func toggle(_ pane: String, state: TabMaximize, terminalView: Bool, canZoom: Bool) -> Action {
        if state.shown == pane {
            if state.local == pane { return .dropLocal }
            return state.shared == pane && canZoom ? .unzoom(pane) : .none
        }
        return terminalView && canZoom ? .zoom(pane) : .setLocal(pane)
    }
}

// MARK: - Tab subtitle

public enum TabSubtitle {
    /// The secondary text after a tab's title: the focused pane's title when
    /// it differs from the tab's, else its working directory (already
    /// abbreviated by the caller); with a maximized pane, the hidden panes
    /// are counted ("+2 panes"); while this window maximizes a pane and Herdr
    /// zooms another, that pane is named ("Herdr: build"). nil when there is
    /// nothing to add.
    public static func of(tabLabel: String, paneTitle: String?, directory: String?, hiddenPanes: Int,
                          herdrZoom: String? = nil) -> String? {
        var parts: [String] = []
        let title = paneTitle?.trimmingCharacters(in: .whitespaces) ?? ""
        if !title.isEmpty, title != tabLabel {
            parts.append(title)
        } else if let d = directory, !d.isEmpty {
            parts.append(d)
        }
        if hiddenPanes > 0 { parts.append(L10n.count("hiddenPanes", hiddenPanes)) }
        if let z = herdrZoom { parts.append(L10n.t("tab.herdrZoom", z)) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

// MARK: - Status popover

/// One machine line of the footer's status popover: its name and how it is reached.
public struct MachineRouteLine: Equatable, Sendable, Identifiable {
    public var id: String
    public var label: String
    public var route: String
    public var reachable: Bool
    public var reconnecting: Bool

    public static func lines(_ machines: [MachineInfo]) -> [MachineRouteLine] {
        machines.map { m in
            let link = m.link ?? (m.reachable ? "online" : "offline")
            let route: String
            if link == "reconnecting" {
                route = L10n.t("sidebar.route.reconnecting")
            } else if link == "connecting" {
                route = L10n.t("sidebar.route.connecting")
            } else if !m.reachable {
                route = L10n.t("sidebar.route.offline")
            } else if let kind = m.route, let a = m.routeAddress, !a.hasPrefix("unix:") {
                // A device on the network: how (direct, via the Mac) and where.
                route = kind.text(address: a)
            } else {
                route = L10n.t("sidebar.route.online")
            }
            return MachineRouteLine(id: m.id, label: m.name, route: route, reachable: m.reachable,
                                    reconnecting: link == "reconnecting" || link == "connecting")
        }
    }
}

// MARK: - Machine versions (Settings › Machines)

/// What Settings › Machines says of a machine's versions, the same on every device: the version line of
/// the gateway that runs its source (`Yahui 0.0.8 (1a2b3c4d5e6f)`, as sent) and each backend's own version
/// (`Herdr 0.9.5`), a value that is not current (the machine not reachable, the runtime stale) drawn as
/// such; under a protocol mismatch, which Yahui to update. A value not known is left out; with none, there
/// is no line. Version strings are never compared: the mismatch is the hub's `upgrade_required`.
public struct MachineVersions: Equatable, Sendable {
    public enum Tone: String, Equatable, Sendable {
        case current
        /// The last value known: the machine is not reachable, or the runtime is stale.
        case notCurrent = "not_current"
        /// The Yahui part while a party is too old.
        case attention
    }

    public struct Part: Equatable, Sendable {
        public var text: String
        public var tone: Tone
        public init(_ text: String, _ tone: Tone) { self.text = text; self.tone = tone }
    }

    /// Which device says "this Mac" / "this iPhone" / "this iPad" when the client is too old.
    public enum Device: Sendable { case mac, iPhone, iPad }

    /// The line's parts in order (empty: no line).
    public var parts: [Part]
    /// One sentence per party too old, in the order source, hub, client.
    public var remedies: [String]

    public init(parts: [Part], remedies: [String]) { self.parts = parts; self.remedies = remedies }

    /// The line in plain text, parts joined by " · ".
    public var text: String { parts.map(\.text).joined(separator: " · ") }

    /// Nothing to draw: no part known and nothing to update.
    public var isEmpty: Bool { parts.isEmpty && remedies.isEmpty }

    /// The parts with the separators between them; a separator is drawn as the part after it (as current
    /// before the attention part).
    public var segments: [Part] {
        var out: [Part] = []
        for p in parts {
            if !out.isEmpty { out.append(Part(" · ", p.tone == .attention ? .current : p.tone)) }
            out.append(p)
        }
        return out
    }

    /// `name`: the machine's name as every screen shows it (`AppModel.machineName`); `runtimes`: its catalog's,
    /// in catalog order; `hubs`: this device's hubs (the machine's is `hubIndex`'s, else the first).
    public static func of(machine m: MachineInfo, name: String, runtimes: [RuntimeInfo], hubs: [HubInfo],
                          device: Device) -> MachineVersions {
        let mismatch = !m.tooOld.isEmpty
        var parts: [Part] = []
        if let v = m.gatewayVersion, !v.isEmpty {
            parts.append(Part(L10n.t("versions.yahui", v), mismatch ? .attention : m.reachable ? .current : .notCurrent))
        }
        // Reachable: the live runtimes first, then the stale ones' last values; else all, in catalog order.
        let known = runtimes.filter { !($0.backendVersion ?? "").isEmpty }
        let ordered = m.reachable ? known.filter(\.live) + known.filter { !$0.live } : known
        for rt in ordered {
            let text = "\(backendName(rt.backend)) \(rt.backendVersion ?? "")"
            guard !parts.contains(where: { $0.text == text }) else { continue }
            parts.append(Part(text, m.reachable && rt.live ? .current : .notCurrent))
        }
        let hub = hubs.first { $0.index == m.hubIndex } ?? hubs.first
        let remedies = ["source", "hub", "client"].filter { m.tooOld.contains($0) }.compactMap { party -> String? in
            switch party {
            case "source": return L10n.t("versions.update", name)
            case "hub": return hub.map { L10n.t("versions.update", hubName($0)) }
            default: return L10n.t("versions.update", deviceName(device))
            }
        }
        return MachineVersions(parts: parts, remedies: remedies)
    }

    /// A backend's name: Herdr's two known words, any other as it comes.
    public static func backendName(_ backend: String) -> String { L10n.table["backend.\(backend)"] ?? backend }

    /// A hub as Settings names it: its name (its Mac's; a machine's own hub: its machine's), else the start of its id.
    public static func hubName(_ h: HubInfo) -> String {
        if let n = h.name, !n.isEmpty { return n }
        return String(h.gatewayId.prefix(12))
    }

    static func deviceName(_ d: Device) -> String {
        switch d {
        case .mac: L10n.t("machines.thisMac")
        case .iPhone: L10n.t("versions.thisIPhone")
        case .iPad: L10n.t("versions.thisIPad")
        }
    }
}

// MARK: - Pending requests (Permission request, Questions, "Needs you")

/// What a pending request asks of the user, for status words: approval
/// (a permission, an auto-review) or an answer (a question, a plan, anything else).
public enum RequestNeed: String, Equatable, Hashable, Sendable {
    case approval, answer

    /// From the kinds of a conversation's pending requests (`live.requests[].kind`); nil for none.
    public static func of(kinds: [String]) -> RequestNeed? {
        guard !kinds.isEmpty else { return nil }
        return kinds.contains { ["permission", "auto_review"].contains($0) } ? .approval : .answer
    }

    public var text: String { L10n.t(self == .approval ? "status.needsApproval" : "status.needsAnswer") }
    public var caption: String { L10n.t(self == .approval ? "status.caption.needsApproval" : "status.caption.needsAnswer") }
}

/// What leads a sidebar row's title, on the Mac and in the touch home's lists (pure; tested).
public enum SidebarLeading: Equatable, Sendable {
    /// The workspace's own icon (its project's picture).
    case ownIcon
    /// The workspace's colour block from its hue (`SidebarRow.hue`).
    case block(hue: Int)
    /// The row's symbol (folder, worktree glyph, agent mark, …).
    case symbol

    /// A workspace with its own icon keeps it; else one with a hue (a linked worktree too) has its block; else the
    /// symbol (a workspace from an older source keeps the folder).
    public static func of(_ row: SidebarRow, ownIcon: Bool) -> SidebarLeading {
        of(hue: row.kind == .workspace ? row.hue : nil, ownIcon: ownIcon)
    }

    /// The rule for a row that stands for a workspace with `hue` (nil: not a workspace's row, or no hue), on the Mac
    /// and on touch.
    public static func of(hue: Int?, ownIcon: Bool) -> SidebarLeading {
        if ownIcon { return .ownIcon }
        if let hue { return .block(hue: hue) }
        return .symbol
    }
}
