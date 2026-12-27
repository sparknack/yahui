import Foundation
import Observation

/// Whether an entry is offered: a capability the runtime
/// lacks hides it; a transient reason disables it with that reason.
public enum Availability: Equatable, Sendable {
    case hidden
    case disabled(String)
    case enabled

    public var isHidden: Bool { self == .hidden }
    public var isEnabled: Bool { self == .enabled }
    public var reason: String? { if case .disabled(let r) = self { return r }; return nil }

    /// The first of these that is not enabled, else enabled.
    func and(_ other: @autoclosure () -> Availability) -> Availability { isEnabled ? other() : self }
}

/// Where the window's keyboard focus is: menu-bar workspace commands
/// target the focused pane's workspace in the pane area.
public enum FocusArea: String, Equatable, Sendable { case sidebar, panes }

public enum PaneDirection: String, CaseIterable, Sendable { case left, right, up, down }

/// An unplaced terminal shown live over the pane area (`AppModel.peek`).
public struct TerminalPeek: Equatable, Sendable {
    public var machineId: String
    public var terminalId: String

    public init(machineId: String, terminalId: String) { self.machineId = machineId; self.terminalId = terminalId }
}

/// A pane's neighbour in a direction, from the layout's geometry as drawn: `stacked` are the
/// left/right splits drawn top/bottom (`PaneFit`), whose sides are then above and below each other.
public enum PaneNavigation {
    public static func neighbour(of paneId: String, in tree: LayoutTree, _ direction: PaneDirection,
                                 stacked: Set<[SplitStep]> = []) -> String? {
        let plates = PaneGeometry.layout(tree, width: 1000, height: 1000, gap: 0, stacked: stacked).panes
        guard let from = plates.first(where: { $0.id == paneId })?.rect else { return nil }
        let candidates = plates.filter { $0.id != paneId }.filter { p in
            let r = p.rect
            switch direction {
            case .left: return r.maxX <= from.x + 0.5 && overlaps(r.y, r.maxY, from.y, from.maxY)
            case .right: return r.x >= from.maxX - 0.5 && overlaps(r.y, r.maxY, from.y, from.maxY)
            case .up: return r.maxY <= from.y + 0.5 && overlaps(r.x, r.maxX, from.x, from.maxX)
            case .down: return r.y >= from.maxY - 0.5 && overlaps(r.x, r.maxX, from.x, from.maxX)
            }
        }
        let cx = from.x + from.width / 2, cy = from.y + from.height / 2
        return candidates.min { a, b in
            distance(a.rect, cx, cy, direction) < distance(b.rect, cx, cy, direction)
        }?.id
    }

    static func overlaps(_ a0: Double, _ a1: Double, _ b0: Double, _ b1: Double) -> Bool { min(a1, b1) - max(a0, b0) > 0.5 }

    static func distance(_ r: PaneGeometry.Rect, _ cx: Double, _ cy: Double, _ d: PaneDirection) -> Double {
        let along: Double
        switch d {
        case .left: along = cx - r.maxX
        case .right: along = r.x - cx
        case .up: along = cy - r.maxY
        case .down: along = r.y - cy
        }
        let across = d == .left || d == .right ? abs((r.y + r.height / 2) - cy) : abs((r.x + r.width / 2) - cx)
        return along * 1000 + across
    }
}

// MARK: - Context

extension AppModel {
    /// A machine's one name on every screen: the listed machine's `name` (Herdr's name, else Yahui's
    /// label), else the name this device showed for it last, else "Unknown machine". Never its id.
    public func machineName(_ machineId: String) -> String {
        if let n = connection.machine(machineId)?.name, !n.isEmpty { return n }
        if let n = connection.lastShownName(machineId) { return n }
        return L10n.t("common.unknownMachine")
    }

    /// The name of the machine behind a hub key (the Mac's added machines): the listed machine's,
    /// else its link's while it has not reached the machine yet; nil when the hub lists neither.
    public func machineName(hubKey: String) -> String? {
        if let m = connection.machines.first(where: { $0.hubKey == hubKey }), !m.name.isEmpty { return m.name }
        if let u = connection.unresolved.first(where: { $0.hubKey == hubKey }), !u.name.isEmpty { return u.name }
        return nil
    }

    /// An added machine's name in Settings: as `machineName(hubKey:)`, else the name it was added with.
    public func machineName(_ m: ManagedMachine) -> String { machineName(hubKey: m.hubKey) ?? m.label }

    /// An added machine's name in Settings › Devices and Remote Access (the gateway's rows of its added
    /// machines, by their id there), as `machineName(_: ManagedMachine)`.
    public func machineName(_ s: MachineSync) -> String {
        machineName(hubKey: ManagedMachine.hubKeyPrefix + s.id) ?? s.label
    }

    /// Rename… is offered only where Herdr has no name for the machine (Herdr's name wins).
    public func canRename(_ m: ManagedMachine) -> Bool {
        if let live = connection.machines.first(where: { $0.hubKey == m.hubKey }) { return live.herdrName == nil }
        if let link = connection.unresolved.first(where: { $0.hubKey == m.hubKey }) { return link.herdrName == nil }
        return true
    }

    public func workspaceName(_ w: WorkspaceInfo?) -> String {
        guard let w, !w.label.isEmpty else { return L10n.t("common.untitled") }
        return w.label
    }

    public func paneName(_ paneId: String, machineId: String) -> String {
        guard let c = catalog.catalog(machineId), let p = c.pane(paneId) else {
            return pendingPane(machineId, paneId)?.name ?? L10n.t("common.untitled")
        }
        if let t = p.title, !t.isEmpty { return t }
        // An agent being started: its launcher's name until the agent names its terminal.
        if let tid = p.terminalId, c.terminal(tid)?.agentKind == nil, let l = launch(machineId, terminalId: tid) { return l.name }
        if let l = p.terminalId.flatMap({ c.terminal($0)?.label }), !l.isEmpty { return l }
        return L10n.t("common.untitled")
    }

    /// A path on a machine for display: under its home as `~/…` (plate headers, tab subtitles, the inspector).
    public func displayPath(_ path: String, machineId: String) -> String { abbreviatedFolder(path, machineId: machineId) }

    /// The tab's subtitle: its focused pane's own title when it differs
    /// from the tab's label, else that pane's folder; a maximized pane counts
    /// the hidden ones; Herdr's zoom on a pane this window does not show
    /// alone is named (the window shows it once its own maximize is dropped).
    public func tabSubtitle(_ tab: TabInfo) -> String? {
        guard let m = window.selectedWorkspace?.machineId, let c = catalog.catalog(m),
              let p = window.focusedPane(in: tab).flatMap({ c.pane($0) }) else { return nil }
        let cwd = p.terminalId.flatMap { c.terminal($0)?.cwd }.map { displayPath($0, machineId: m) }
        let mx = maximize(in: tab, machineId: m)
        let hidden = mx.shown != nil ? tab.paneIds.count - 1 : 0
        return TabSubtitle.of(tabLabel: tab.label, paneTitle: p.title, directory: cwd, hiddenPanes: hidden,
                              herdrZoom: mx.sharedElsewhere.map { paneName($0, machineId: m) })
    }

    /// The tab's note while Herdr zooms a pane this window does not show
    /// alone (the subtitle's tooltip); nil otherwise.
    public func herdrZoomNote(_ tab: TabInfo) -> String? {
        guard let m = window.selectedWorkspace?.machineId, let z = maximize(in: tab, machineId: m).sharedElsewhere else { return nil }
        return L10n.t("tab.herdrZoomNote", paneName(z, machineId: m))
    }

    public func tabName(_ tab: TabInfo?) -> String {
        guard let tab, !tab.label.isEmpty else { return L10n.t("common.untitled") }
        return tab.label
    }

    /// The workspace the menu bar's workspace commands act on: the
    /// focused pane's in the pane area, else the sidebar's selected workspace row.
    public var menuWorkspace: WorkspaceRef? {
        if focusArea == .sidebar, let row = selectedRow, row.kind == .workspace, let m = row.machineId, let w = row.workspaceId {
            return WorkspaceRef(machineId: m, workspaceId: w)
        }
        return window.selectedWorkspace
    }

    public var focusedPaneId: String? { displayedTab.flatMap { window.focusedPane(in: $0) } }

    /// Availability of one command kind on one runtime, optionally per target.
    public func availability(_ kind: String, machineId: String, runtimeId: String, target: CommandTarget? = nil) -> Availability {
        let label = machineName(machineId)
        guard let c = catalog.catalog(machineId) else { return .disabled(L10n.t("common.catalogUpdating", label)) }
        guard let rt = c.runtime(runtimeId) else { return .hidden }
        if !rt.supports(kind) { return .hidden }
        guard let m = connection.machine(machineId), m.reachable else { return .disabled(L10n.t("common.offline", label)) }
        if m.readOnly { return .disabled(L10n.t("common.readOnly", label)) }
        if m.needsUpgrade { return .disabled(L10n.t("common.needsUpgrade", label)) }
        if !rt.live { return .disabled(L10n.t("common.offline", label)) }
        if c.stale { return .disabled(L10n.t("common.catalogUpdating", label)) }
        if let target, let r = commands.blockedReason(target) { return .disabled(r) }
        return .enabled
    }

    func workspace(_ ref: WorkspaceRef) -> WorkspaceInfo? { catalog.workspace(ref) }

    func target(_ kind: TargetKind, _ id: String, _ machineId: String) -> CommandTarget { CommandTarget(kind, id, machine: machineId) }

    // MARK: Pending and unconfirmed marks

    public func isBusy(_ kind: TargetKind, _ id: String, machineId: String) -> Bool { commands.busy(target(kind, id, machineId)) }

    public func isUnconfirmed(_ kind: TargetKind, _ id: String, machineId: String) -> Bool {
        commands.isUnconfirmed(target(kind, id, machineId))
    }
}

// MARK: - Workspace actions

extension AppModel {
    public func canNewTab(_ ws: WorkspaceRef) -> Availability {
        guard let w = workspace(ws) else { return .hidden }
        return availability("tab.create", machineId: ws.machineId, runtimeId: w.runtimeId, target: target(.workspace, w.id, ws.machineId))
    }

    public func canRenameWorkspace(_ ws: WorkspaceRef) -> Availability {
        guard let w = workspace(ws) else { return .hidden }
        return availability("workspace.rename", machineId: ws.machineId, runtimeId: w.runtimeId, target: target(.workspace, w.id, ws.machineId))
    }

    public func canCloseWorkspace(_ ws: WorkspaceRef) -> Availability {
        guard let w = workspace(ws) else { return .hidden }
        return availability("workspace.close", machineId: ws.machineId, runtimeId: w.runtimeId, target: target(.workspace, w.id, ws.machineId))
    }

    /// The workspace belongs to a worktree group (a main checkout with open
    /// worktrees, or a linked worktree): it moves only as a block. Only
    /// the catalog's `worktree_group` says so (the source computes it by the
    /// backend's own rule); a shared repository alone is no group.
    public func inGroup(_ ws: WorkspaceRef) -> Bool {
        guard let w = workspace(ws), let members = w.groupMemberIds else { return false }
        return w.parentWorkspaceId != w.id || !members.isEmpty
    }

    /// The linked worktrees of the group `w` leads (the catalog's `worktree_group` members).
    func groupMembers(_ w: WorkspaceInfo, in c: CatalogSnapshot) -> [WorkspaceInfo] {
        guard let ids = w.groupMemberIds, w.parentWorkspaceId == w.id else { return [] }
        return ids.compactMap { c.workspace($0) }
    }

    /// Closing this workspace closes its worktree group (the close alert says so):
    /// it leads a group and the runtime closes groups (`workspace.close:group`,
    /// or Herdr's `close_closes_group`).
    public func closesAsGroup(_ ws: WorkspaceRef) -> Bool {
        guard let w = workspace(ws), let c = catalog.catalog(ws.machineId), !groupMembers(w, in: c).isEmpty,
              w.groupMemberIds != nil || w.closesGroup == true else { return false }
        return c.runtime(w.runtimeId)?.supports("workspace.close:group") == true || w.closesGroup == true
    }

    /// The workspaces Move Up / Move Down and a drop move `ws` among: those shown beside it in the
    /// sidebar (the rows of its parent there: its machine's groups, its Home group, its shared
    /// project), of its runtime and not linked worktrees, in the sidebar's order. A move between
    /// the catalog's neighbours alone could cross a group the sidebar keeps apart (Home first) and
    /// change nothing on screen. The Home row keeps its place: the home workspace has none, and no
    /// other workspace moves past it. Not in the sidebar yet: the runtime's workspaces in catalog order.
    public func siblings(_ ws: WorkspaceRef) -> [WorkspaceRef] {
        guard let w = workspace(ws) else { return [] }
        func isRow(_ r: SidebarRow) -> Bool { r.kind == .workspace && r.machineId == ws.machineId && r.workspaceId == ws.workspaceId }
        func find(_ rows: [SidebarRow]) -> [SidebarRow]? {
            if rows.contains(where: isRow) { return rows }
            for r in rows { if let found = find(r.children) { return found } }
            return nil
        }
        let shape = sidebar.shape
        if let rows = find(shape.sharedProjects) ?? find(shape.machines) {
            if rows.first(where: isRow)?.home == true { return [] }
            return rows.compactMap { r in
                guard r.kind == .workspace, !r.linkedWorktree, !r.home, r.machineId == ws.machineId, let id = r.workspaceId,
                      r.runtimeId == nil || r.runtimeId == w.runtimeId else { return nil }
                return WorkspaceRef(machineId: ws.machineId, workspaceId: id)
            }
        }
        guard let c = catalog.catalog(ws.machineId) else { return [] }
        return c.workspaces.filter { $0.runtimeId == w.runtimeId && !$0.isLinkedWorktree }
            .sorted { ($0.order, $0.id) < ($1.order, $1.id) }
            .map { WorkspaceRef(machineId: ws.machineId, workspaceId: $0.id) }
    }

    /// Whether `ws` can move now, wherever it is among its siblings: the runtime's `workspace.move`
    /// (a worktree group's `workspace.move:group`).
    public func canMoveWorkspace(_ ws: WorkspaceRef) -> Availability {
        // A linked worktree moves only with its group, led by the main workspace.
        guard let w = workspace(ws), !w.isLinkedWorktree else { return .hidden }
        let kind = inGroup(ws) ? "workspace.move:group" : "workspace.move"
        return availability(kind, machineId: ws.machineId, runtimeId: w.runtimeId, target: target(.workspace, w.id, ws.machineId))
    }

    public func canMoveWorkspace(_ ws: WorkspaceRef, up: Bool) -> Availability {
        let a = canMoveWorkspace(ws)
        guard a.isEnabled else { return a }
        let s = siblings(ws)
        // Not among its siblings: the Home row, which keeps its place.
        guard let i = s.firstIndex(of: ws) else { return .hidden }
        if up && i == 0 { return .disabled(L10n.t("availability.alreadyFirst")) }
        if !up && i == s.count - 1 { return .disabled(L10n.t("availability.alreadyLast")) }
        return .enabled
    }

    /// Move Up / Move Down (no default shortcut; drag is the primary way).
    public func moveWorkspace(_ ws: WorkspaceRef, up: Bool) async {
        guard canMoveWorkspace(ws, up: up).isEnabled else { return }
        let s = siblings(ws)
        guard let i = s.firstIndex(of: ws) else { return }
        let before: String? = up ? s[i - 1].workspaceId : (i + 2 < s.count ? s[i + 2].workspaceId : nil)
        await moveWorkspace(ws, before: before)
    }

    /// Drag and drop within one machine and runtime: before `other` (nil: the end). False: not sent, or
    /// definitely not carried out (a drag's preview holds the new order until the catalog brings it).
    @discardableResult
    public func moveWorkspace(_ ws: WorkspaceRef, before other: String?) async -> Bool {
        guard let w = workspace(ws), other != w.id else { return false }
        let kind = inGroup(ws) ? "workspace.move:group" : "workspace.move"
        guard availability(kind, machineId: ws.machineId, runtimeId: w.runtimeId, target: target(.workspace, w.id, ws.machineId)).isEnabled else { return false }
        if let other, workspace(WorkspaceRef(machineId: ws.machineId, workspaceId: other))?.runtimeId != w.runtimeId { return false }
        var input: [String: JSONValue] = ["workspace_id": .string(w.id)]
        if let other { input["before_workspace_id"] = .string(other) }
        // A worktree group moves as one block (`workspace.move {group: true}`).
        if inGroup(ws) { input["group"] = true }
        let r = await commands.perform(CommandIntent(machineId: ws.machineId, runtimeId: w.runtimeId, kind: "workspace.move", input: .object(input),
                                                     target: target(.workspace, w.id, ws.machineId), verb: .move, name: workspaceName(w),
                                                     machineLabel: machineName(ws.machineId)))
        if case .failed = r { return false }
        return true
    }

    /// Whether dropping `dragged` before `other` is allowed (same machine and runtime, not inside a group).
    public func canDropWorkspace(_ dragged: WorkspaceRef, before other: WorkspaceRef?) -> Bool {
        guard let w = workspace(dragged), canMoveWorkspace(dragged, up: true) != .hidden else { return false }
        guard let other else { return true }
        guard other.machineId == dragged.machineId, let o = workspace(other), o.runtimeId == w.runtimeId else { return false }
        return !o.isLinkedWorktree && o.id != w.id
    }

    /// The parent workspace New/Open Worktree start from (a linked worktree's main checkout).
    public func worktreeSource(_ ws: WorkspaceRef) -> WorkspaceInfo? {
        guard let w = workspace(ws), let c = catalog.catalog(ws.machineId) else { return nil }
        guard w.isLinkedWorktree else { return w.isGit ? w : nil }
        if let p = w.parentWorkspaceId { return c.workspace(p) }
        return c.workspaces.first { $0.repoKey == w.repoKey && $0.repoKey != nil && !$0.isLinkedWorktree }
    }

    public func canNewWorktree(_ ws: WorkspaceRef) -> Availability {
        guard let w = workspace(ws), w.isGit else { return .hidden }
        let a = availability("worktree.create", machineId: ws.machineId, runtimeId: w.runtimeId)
        guard a.isEnabled else { return a }
        guard let source = worktreeSource(ws) else { return .disabled(L10n.t("sheet.newWorktree.parentClosed")) }
        if let r = commands.blockedReason(target(.workspace, source.id, ws.machineId)) { return .disabled(r) }
        return .enabled
    }

    public func canOpenWorktree(_ ws: WorkspaceRef) -> Availability {
        guard let w = workspace(ws), w.isGit else { return .hidden }
        let a = availability("worktree.list", machineId: ws.machineId, runtimeId: w.runtimeId)
            .and(availability("worktree.open", machineId: ws.machineId, runtimeId: w.runtimeId))
        guard a.isEnabled else { return a }
        return worktreeSource(ws) == nil ? .disabled(L10n.t("sheet.newWorktree.parentClosed")) : .enabled
    }

    public func canRemoveWorktree(_ ws: WorkspaceRef) -> Availability {
        guard let w = workspace(ws), w.isLinkedWorktree else { return .hidden }
        return availability("worktree.remove", machineId: ws.machineId, runtimeId: w.runtimeId, target: target(.workspace, w.id, ws.machineId))
    }

    /// The folder Copy Path copies (hidden when the catalog has none).
    public func workspacePath(_ ws: WorkspaceRef) -> String? {
        guard let w = workspace(ws) else { return nil }
        return w.checkoutPath ?? w.folder
    }

    // MARK: Workspace by number and neighbours (Window menu)

    /// Workspace rows in sidebar order (⌃1–⌃9, next / previous).
    /// The workspaces in the sidebar's order (from its shape: not invalidated by status changes).
    public var workspaceOrder: [WorkspaceRef] {
        var out: [WorkspaceRef] = []
        sidebar.shape.forEachRow { r in
            if r.kind == .workspace, let m = r.machineId, let w = r.workspaceId { out.append(WorkspaceRef(machineId: m, workspaceId: w)) }
        }
        return out
    }

    public func selectWorkspace(number n: Int) {
        let order = workspaceOrder
        guard n >= 1, n <= order.count else { return }
        select(workspace: order[n - 1])
    }

    public func selectWorkspace(offset: Int) {
        let order = workspaceOrder
        guard !order.isEmpty else { return }
        let i = window.selectedWorkspace.flatMap { order.firstIndex(of: $0) } ?? -1
        select(workspace: order[((i + offset) % order.count + order.count) % order.count])
    }
}

// MARK: - Tab actions

extension AppModel {
    func tabContext(_ machineId: String, _ tabId: String) -> (TabInfo, WorkspaceInfo)? {
        guard let c = catalog.catalog(machineId), let t = c.tab(tabId), let w = c.workspace(t.workspaceId) else { return nil }
        return (t, w)
    }

    public func canRenameTab(_ machineId: String, _ tabId: String) -> Availability {
        guard let (t, _) = tabContext(machineId, tabId) else { return .hidden }
        return availability("tab.rename", machineId: machineId, runtimeId: t.runtimeId, target: target(.tab, tabId, machineId))
    }

    public func canCloseTab(_ machineId: String, _ tabId: String) -> Availability {
        guard let (t, _) = tabContext(machineId, tabId) else { return .hidden }
        return availability("tab.close", machineId: machineId, runtimeId: t.runtimeId, target: target(.tab, tabId, machineId))
    }

    public func canMoveTab(_ machineId: String, _ tabId: String, left: Bool) -> Availability {
        guard let (t, _) = tabContext(machineId, tabId), let c = catalog.catalog(machineId) else { return .hidden }
        let a = availability("tab.move", machineId: machineId, runtimeId: t.runtimeId, target: target(.tab, tabId, machineId))
        guard a.isEnabled else { return a }
        let tabs = c.tabs(of: t.workspaceId)
        guard let i = tabs.firstIndex(where: { $0.id == tabId }) else { return a }
        if left && i == 0 { return .disabled(L10n.t("availability.alreadyFirst")) }
        if !left && i == tabs.count - 1 { return .disabled(L10n.t("availability.alreadyLast")) }
        return .enabled
    }

    public func canCloseOtherTabs(_ machineId: String, _ tabId: String) -> Availability {
        guard let (t, _) = tabContext(machineId, tabId), let c = catalog.catalog(machineId) else { return .hidden }
        if c.tabs(of: t.workspaceId).count < 2 { return .hidden }
        return availability("tab.close", machineId: machineId, runtimeId: t.runtimeId)
    }

    /// New Tab: the agent choice when Settings › Agents asks for one and offers more than one
    /// tile, the one agent at once when it is the only tile (`agentDecision`), else a shell; the
    /// new tab and pane are selected and focused from the moment it is asked for (a pending pane
    /// until the catalog lists it).
    /// `inverted`: Settings › Agents inverted, read as the command ran (`agentChoiceInverted`); nil reads it now.
    public func newTab(in ws: WorkspaceRef, inverted: Bool? = nil) async {
        guard canNewTab(ws).isEnabled, let w = workspace(ws) else { return }
        let folder = newTabFolder(ws)
        switch agentDecision(machineId: ws.machineId, runtimeId: w.runtimeId, inverted: inverted) {
        case .choose:
            presentAgentPick(AgentPickForm(machineId: ws.machineId, runtimeId: w.runtimeId, action: .newTab(workspaceId: w.id),
                                           folder: folder.map { displayPath($0, machineId: ws.machineId) }))
        case .only(let agent):
            await createTab(in: ws, folder: folder, launch: onlyAgent(agent, machineId: ws.machineId))
        case .shell:
            await createTab(in: ws, folder: folder, launch: nil)
        }
    }

    /// The folder a new tab opens in: the focused pane's, in the selected workspace.
    func newTabFolder(_ ws: WorkspaceRef) -> String? {
        guard ws == window.selectedWorkspace, let p = focusedPaneId, let c = catalog.catalog(ws.machineId) else { return nil }
        return c.pane(p)?.terminalId.flatMap { c.terminal($0)?.cwd }
    }

    /// `tab.create`, then the agent in its terminal when one was chosen. The
    /// new tab shows at once, selected and focused (`PendingPane`).
    func createTab(in ws: WorkspaceRef, folder: String?, launch: AgentLaunchRequest?) async {
        guard canNewTab(ws).isEnabled, let w = workspace(ws) else { return }
        var input: [String: JSONValue] = ["workspace_id": .string(w.id)]
        if let folder { input["folder"] = .string(expandedFolder(folder, machineId: ws.machineId)) }
        let origin = window.selectedWorkspace == ws ? displayedTab?.id : nil
        let pending = showPending(machineId: ws.machineId, runtimeId: w.runtimeId, workspaceId: w.id, tabId: nil, place: .newTab,
                                  launch: launch, originTab: origin)
        // Traced (Latency debug): the tab until its pane is drawn; the agent chosen with it until its launch's first stop.
        let (trace, agentTrace) = beginCreateTraces("tab.create", pending, launch: launch)
        let r = await TraceScope.$id.withValue(trace) {
            await commands.perform(CommandIntent(
                machineId: ws.machineId, runtimeId: w.runtimeId, kind: "tab.create", input: .object(input),
                target: target(.workspace, w.id, ws.machineId), effect: .created(.tab, resultKey: "tab_id"), verb: .newTab,
                name: workspaceName(w), machineLabel: machineName(ws.machineId)))
        }
        createAnswered(pending, r)
        traces.createAnswered([trace, agentTrace], r)
        await launchAfterCreate(launch, machineId: ws.machineId, runtimeId: w.runtimeId, r, trace: agentTrace)
    }

    /// The tab ×, ⌘W and the tab menu.
    public func requestCloseTab(_ machineId: String, _ tabId: String) async {
        guard canCloseTab(machineId, tabId).isEnabled, let (t, w) = tabContext(machineId, tabId),
              let c = catalog.catalog(machineId) else { return }
        switch ClosePlanner.closeTab(tabId, in: c, keepCapable: (c.runtime(t.runtimeId)?.supports("tab.close:keep")) ?? false) {
        case .closeWorkspace(let ws):
            requestCloseWorkspace(WorkspaceRef(machineId: machineId, workspaceId: ws))
        case .confirm:
            present(confirm: CloseConfirmation(machineId: machineId, runtimeId: t.runtimeId, subject: .tab(tabId)))
        case .direct:
            _ = w
            await closeTab(machineId, tabId, keep: false)
        }
    }

    func closeTab(_ machineId: String, _ tabId: String, keep: Bool) async {
        guard let (t, _) = tabContext(machineId, tabId) else { return }
        let intent = CommandIntent(
            machineId: machineId, runtimeId: t.runtimeId, kind: "tab.close",
            input: ["tab_id": .string(tabId), "terminals": .string(keep ? "keep" : "end")],
            target: target(.tab, tabId, machineId), effect: .gone(.tab, tabId), verb: .close, name: tabName(t),
            machineLabel: machineName(machineId))
        let trace = traces.begin("tab.close") { $0.machineId = machineId; $0.subject = tabId }
        let r = await TraceScope.$id.withValue(trace) { await commands.perform(intent, reportFailure: false) }
        traces.closeAnswered(trace, r)
        routeGroupClose(intent, r, workspaceId: t.workspaceId)
    }

    /// Herdr refuses closing the last tab or pane of a worktree group's main
    /// workspace (`group_close_required`): that is the group close alert.
    func routeGroupClose(_ intent: CommandIntent, _ r: CommandResolution, workspaceId: String) {
        guard case let .failed(code, reason) = r else { return }
        if code == "group_close_required" {
            requestCloseWorkspace(WorkspaceRef(machineId: intent.machineId, workspaceId: workspaceId))
        } else {
            commands.reportFailed(intent, code: code, reason: reason, commandId: nil)
        }
    }

    /// Close Other Tabs: an alert only when one of them has a working agent.
    public func requestCloseOtherTabs(_ machineId: String, _ tabId: String) async {
        guard canCloseOtherTabs(machineId, tabId).isEnabled, let (t, _) = tabContext(machineId, tabId),
              let c = catalog.catalog(machineId) else { return }
        let plan = ClosePlanner.closeOthers(keeping: tabId, in: c)
        if plan.agents.isEmpty {
            await closeOtherTabs(machineId, tabId)
        } else {
            present(confirm: CloseConfirmation(machineId: machineId, runtimeId: t.runtimeId, subject: .otherTabs(tabId)))
        }
    }

    /// N `tab.close` commands, each tracked; partial failures make one toast.
    func closeOtherTabs(_ machineId: String, _ tabId: String) async {
        guard let c = catalog.catalog(machineId) else { return }
        let others = ClosePlanner.closeOthers(keeping: tabId, in: c).tabs
        if let t = c.tab(tabId) { window.selectTab(tabId, in: t.workspaceId) }
        var failures: [String] = []
        let intents = others.compactMap { id in
            c.tab(id).map { t in
                CommandIntent(machineId: machineId, runtimeId: t.runtimeId, kind: "tab.close",
                              input: ["tab_id": .string(id), "terminals": "end"], target: target(.tab, id, machineId),
                              effect: .gone(.tab, id), verb: .close, name: tabName(t), machineLabel: machineName(machineId))
            }
        }
        // Concurrent: each tracked on its own tab.
        let runner = commands
        let tasks = intents.map { intent in Task { await runner.perform(intent, reportFailure: false) } }
        for t in tasks { if let reason = await t.value.failureReason { failures.append(reason) } }
        if let reason = failures.first {
            let key = failures.count == 1 ? "toast.closeOthersFailed.one" : "toast.closeOthersFailed.other"
            _ = commands.toasts.show(.error, failures.count == 1 ? L10n.t(key, reason) : L10n.t(key, failures.count, reason))
        }
    }

    public func moveTab(_ machineId: String, _ tabId: String, left: Bool) async {
        guard canMoveTab(machineId, tabId, left: left).isEnabled, let (t, _) = tabContext(machineId, tabId),
              let c = catalog.catalog(machineId) else { return }
        let tabs = c.tabs(of: t.workspaceId)
        guard let i = tabs.firstIndex(where: { $0.id == tabId }) else { return }
        let before: String? = left ? tabs[i - 1].id : (i + 2 < tabs.count ? tabs[i + 2].id : nil)
        await moveTab(machineId, tabId, before: before)
    }

    /// Drag in the strip: before another tab (nil: the end). The order is the catalog's; the strip
    /// only holds its preview until the catalog brings it. False: not sent, or definitely not carried out.
    @discardableResult
    public func moveTab(_ machineId: String, _ tabId: String, before other: String?) async -> Bool {
        guard let (t, _) = tabContext(machineId, tabId), tabId != other else { return false }
        guard availability("tab.move", machineId: machineId, runtimeId: t.runtimeId, target: target(.tab, tabId, machineId)).isEnabled else { return false }
        var input: [String: JSONValue] = ["tab_id": .string(tabId)]
        if let other { input["before_tab_id"] = .string(other) }
        let r = await commands.perform(CommandIntent(machineId: machineId, runtimeId: t.runtimeId, kind: "tab.move", input: .object(input),
                                                     target: target(.tab, tabId, machineId), verb: .move, name: tabName(t),
                                                     machineLabel: machineName(machineId)))
        if case .failed = r { return false }
        return true
    }

    /// ⌘1–⌘9, next / previous (local selection, not commands).
    public func selectTab(number n: Int) {
        let t = tabs
        guard n >= 1, n <= t.count else { return }
        selectTab(t[n - 1])
    }

    public func selectTab(offset: Int) {
        let t = tabs
        guard !t.isEmpty, let cur = displayedTab, let i = t.firstIndex(where: { $0.id == cur.id }) else { return }
        selectTab(t[((i + offset) % t.count + t.count) % t.count])
    }
}

// MARK: - Pane actions

extension AppModel {
    func paneContext(_ machineId: String, _ paneId: String) -> (PaneInfo, TabInfo, CatalogSnapshot)? {
        guard let c = catalog.catalog(machineId), let p = c.pane(paneId), let t = c.tab(p.tabId) else { return nil }
        return (p, t, c)
    }

    public func canSplit(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, _, _) = paneContext(machineId, paneId) else { return .hidden }
        return availability("pane.split", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
    }

    public func canClosePane(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, _, _) = paneContext(machineId, paneId) else { return .hidden }
        return availability("pane.close", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
    }

    public func canRenamePane(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, _, _) = paneContext(machineId, paneId) else { return .hidden }
        return availability("pane.rename", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
    }

    public func canSwapPane(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, t, _) = paneContext(machineId, paneId) else { return .hidden }
        let a = availability("pane.swap", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
        guard a.isEnabled else { return a }
        return t.paneIds.count < 2 ? .disabled(L10n.t("availability.noOtherPanes")) : .enabled
    }

    public func canMovePane(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, t, _) = paneContext(machineId, paneId) else { return .hidden }
        let a = availability("pane.move", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
        guard a.isEnabled else { return a }
        // Herdr does not move panes into or out of a zoomed tab.
        return t.sharedZoom != nil ? .disabled(L10n.t("availability.zoomedTab")) : .enabled
    }

    /// The workspaces `paneId` can move into (Move to Workspace ▸; the sidebar's rows while the pane is dragged):
    /// the other workspaces of its machine served by its runtime, where the runtime lists `pane.move` and
    /// `pane.move:other_workspace`; in the sidebar's order. The catalog and the capabilities decide, never the
    /// runtime's kind.
    public func paneMoveWorkspaces(_ machineId: String, _ paneId: String) -> [WorkspaceInfo] {
        guard let (p, _, c) = paneContext(machineId, paneId), let rt = c.runtime(p.runtimeId),
              rt.supports("pane.move"), rt.supports("pane.move:other_workspace") else { return [] }
        // The sidebar's order: the pane's own workspace's siblings first, as listed, then the others by the catalog's order.
        let listed = siblings(WorkspaceRef(machineId: machineId, workspaceId: p.workspaceId)).map(\.workspaceId)
        func rank(_ w: WorkspaceInfo) -> (Int, Int) { (listed.firstIndex(of: w.id) ?? Int.max, w.order) }
        return c.workspaces.filter { $0.runtimeId == p.runtimeId && $0.id != p.workspaceId }.sorted { rank($0) < rank($1) }
    }

    /// While `paneId` is carried, the sidebar dims a row it cannot go to (no drop, no opening on a rest): a
    /// machine other than its own, a workspace that is neither its own nor one of `paneMoveWorkspaces`.
    public func dimsWhileCarrying(_ machineId: String, _ paneId: String, row: SidebarRow) -> Bool {
        switch row.kind {
        case .machine: return row.machineId != machineId
        case .workspace:
            guard let m = row.machineId, let w = row.workspaceId else { return true }
            return dimsWhileCarrying(machineId, paneId, workspace: WorkspaceRef(machineId: m, workspaceId: w))
        case .agent, .project, .home: return false
        }
    }

    /// The row of workspace `ref` while `paneId` is carried: dimmed unless it is the pane's own or one of
    /// `paneMoveWorkspaces`.
    public func dimsWhileCarrying(_ machineId: String, _ paneId: String, workspace ref: WorkspaceRef) -> Bool {
        if ref.machineId == machineId, catalog.catalog(ref.machineId)?.pane(paneId)?.workspaceId == ref.workspaceId { return false }
        return canMovePane(machineId, paneId, toWorkspace: ref).isHidden
    }

    /// `paneId` into a new tab of workspace `ref`: hidden where `ref` is not one of `paneMoveWorkspaces` (another
    /// machine or runtime, its own workspace, no capability: not a target, dimmed while the pane is dragged);
    /// otherwise whether `pane.move` can run now, disabled with its reason.
    public func canMovePane(_ machineId: String, _ paneId: String, toWorkspace ref: WorkspaceRef) -> Availability {
        guard ref.machineId == machineId, paneMoveWorkspaces(machineId, paneId).contains(where: { $0.id == ref.workspaceId })
        else { return .hidden }
        return canMovePane(machineId, paneId)
    }

    /// A destination tab of Move to Tab ▸: not one zoomed in Herdr.
    /// A tab of another workspace takes the pane only where that workspace does (`toWorkspace`).
    public func canMovePane(_ machineId: String, _ paneId: String, toTab tabId: String) -> Availability {
        if let (p, _, c) = paneContext(machineId, paneId), let w = c.tab(tabId)?.workspaceId, w != p.workspaceId {
            let a = canMovePane(machineId, paneId, toWorkspace: WorkspaceRef(machineId: machineId, workspaceId: w))
            guard a.isEnabled else { return a }
        }
        let a = canMovePane(machineId, paneId)
        guard a.isEnabled else { return a }
        return catalog.catalog(machineId)?.tab(tabId)?.sharedZoom != nil ? .disabled(L10n.t("availability.zoomedTab")) : .enabled
    }

    /// Maximize / Restore: Herdr's zoom for a pane showing its
    /// terminal, this window's own maximize for a pane showing its chat
    /// (`MaximizePolicy`); hidden in a one-pane tab. The zoom is a command,
    /// so it is disabled with the command's reason (offline, read-only…).
    public func canMaximize(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, t, _) = paneContext(machineId, paneId), t.paneIds.count > 1 else { return .hidden }
        switch maximizeAction(machineId, paneId, in: t) {
        case .zoom, .unzoom:
            return availability("pane.zoom", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
        case .setLocal, .dropLocal, .none:
            return .enabled
        }
    }

    /// The runtime has Herdr's shared zoom (`pane.zoom`).
    public func sharesZoom(_ machineId: String, runtimeId: String) -> Bool {
        catalog.catalog(machineId)?.runtime(runtimeId)?.supports("pane.zoom") == true
    }

    /// What a tab shows alone in this window: this window's maximize wins
    /// over Herdr's zoom, except a maximize Herdr's zoom has taken over (the
    /// same pane, showing its terminal). A zoom change on its way counts as
    /// Herdr's zoom (`ZoomChanges`).
    public func maximize(in tab: TabInfo, machineId: String? = nil) -> TabMaximize {
        let m = machineId ?? window.selectedWorkspace?.machineId ?? ""
        let local = window.maximizedPane(in: tab)
        let handedOver = local.map { sharesZoom(m, runtimeId: tab.runtimeId) && paneMode(m, $0) == .terminal } ?? false
        let shared = zoomChanges.byTab[tab.id].map(\.shared) ?? tab.zoomedPaneId
        return MaximizePolicy.resolve(paneIds: tab.paneIds, local: local, shared: shared, localHandedOver: handedOver)
    }

    /// The pane shown alone in a tab of the displayed workspace, if any.
    public func shownAlone(in tab: TabInfo) -> String? { maximize(in: tab).shown }

    func maximizeAction(_ machineId: String, _ paneId: String, in tab: TabInfo) -> MaximizePolicy.Action {
        MaximizePolicy.toggle(paneId, state: maximize(in: tab, machineId: machineId),
                              terminalView: paneMode(machineId, paneId) == .terminal,
                              canZoom: sharesZoom(machineId, runtimeId: tab.runtimeId))
    }

    /// The pane whose terminal this window reports as focused to the
    /// runtime: Herdr moves its zoom with its focus, so a tab zoomed in
    /// Herdr keeps the zoomed pane focused there whatever this window shows.
    public func terminalFocusPane(in tab: TabInfo) -> String? {
        tab.sharedZoom ?? window.focusedPane(in: tab)
    }

    public func canHidePane(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, _, _) = paneContext(machineId, paneId), p.terminalId != nil else { return .hidden }
        return availability("terminal.unplace", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
    }

    /// The pane's Herdr address, `machine:workspace:tab:pane`:
    /// the machine as Herdr names it (`MachineInfo.herdrName`: a hub's own
    /// machine's host name as herdr-core names it, the saved profile's label
    /// for a machine Herdr knows), else Yahui's label of the machine, never
    /// the " (2)" of `name`; then Herdr's own IDs with the workspace prefix
    /// dropped (`machine-a:w1:t2:p3`; `herdr pane read w1:p3`). On
    /// herdr-core, which has only flat terminals, the same machine name, `/`
    /// and the terminal's ID (`machine-a/t2w`; `hc read t2w`). nil for a pane
    /// without a terminal there, or without the machine. Workspace, tab and
    /// pane addresses share this machine name.
    public func herdrAddress(_ machineId: String, _ paneId: String) -> String? {
        guard let local = catalog.catalog(machineId)?.pane(paneId)?.herdrAddress, !local.isEmpty,
              let name = connection.machine(machineId)?.herdrAddressName, !name.isEmpty else { return nil }
        return HerdrAddressRules.paneAddress(machine: name, local: local)
    }

    /// A copy a command made for `paneId` that its copy pill says (`PaneCopy`): the chat's or the terminal's,
    /// whichever the pane draws; a pane that draws neither shows none.
    public func announcePaneCopy(_ machineId: String, _ paneId: String, _ text: String) {
        paneCopy = PaneCopy(machineId: machineId, paneId: paneId, text: text, serial: (paneCopy?.serial ?? 0) &+ 1)
    }

    /// The workspace's Herdr address, `machine:workspace` (`machine-a:w1`;
    /// `herdr workspace get w1`), the machine as for a pane. nil off Herdr.
    public func herdrAddress(_ machineId: String, workspace workspaceId: String) -> String? {
        herdrAddress(machineId, local: catalog.catalog(machineId)?.workspace(workspaceId)?.herdrAddress)
    }

    /// The tab's Herdr address, `machine:workspace:tab` (`machine-a:w1:t2`;
    /// `herdr tab get w1:t2`), the machine as for a pane. nil off Herdr.
    public func herdrAddress(_ machineId: String, tab tabId: String) -> String? {
        herdrAddress(machineId, local: catalog.catalog(machineId)?.tab(tabId)?.herdrAddress)
    }

    /// `machine:` before the catalog's address of a workspace, tab or pane.
    private func herdrAddress(_ machineId: String, local: String?) -> String? {
        guard let local, !local.isEmpty, let info = connection.machine(machineId) else { return nil }
        let name = info.herdrAddressName
        guard !name.isEmpty else { return nil }
        return "\(name):\(local)"
    }

    /// The session id of the pane's agent, as the agent names it (Claude's
    /// session, Codex's thread), once the source has bound its session.
    public func agentSessionId(_ machineId: String, _ paneId: String) -> String? {
        guard let (p, _, c) = paneContext(machineId, paneId), let tid = p.terminalId else { return nil }
        return c.terminal(tid)?.agentSessionId.flatMap { $0.isEmpty ? nil : $0 }
    }

    /// Whether a machine is this Mac (the app's own hub added it as this
    /// Mac): its files are this Mac's files, so a chat's link to a local file
    /// opens here. False where the app runs no hub of its own (the iPhone,
    /// the iPad, an invite).
    public func isThisMac(_ machineId: String) -> Bool {
        machineStore?.machine(hubKey: connection.machine(machineId)?.hubKey)?.isThisMac == true
    }

    /// Copy Herdr Address: hidden where the pane has none (a herdr-core pane without a terminal).
    public func canCopyHerdrAddress(_ machineId: String, _ paneId: String) -> Availability {
        herdrAddress(machineId, paneId) == nil ? .hidden : .enabled
    }

    /// A workspace's Copy Herdr Address: hidden where it has none (herdr-core).
    public func canCopyHerdrAddress(_ machineId: String, workspace workspaceId: String) -> Availability {
        herdrAddress(machineId, workspace: workspaceId) == nil ? .hidden : .enabled
    }

    /// A tab's Copy Herdr Address: hidden where it has none (herdr-core).
    public func canCopyHerdrAddress(_ machineId: String, tab tabId: String) -> Availability {
        herdrAddress(machineId, tab: tabId) == nil ? .hidden : .enabled
    }

    public func paneWorkingDirectory(_ machineId: String, _ paneId: String) -> String? {
        guard let (p, _, c) = paneContext(machineId, paneId) else { return nil }
        return p.terminalId.flatMap { c.terminal($0)?.cwd }
    }

    /// Split Right / Down: clicking a control on any plate focuses it
    /// first; then as New Tab: the agent choice, the one agent at once, or a shell
    /// (`agentDecision`); the new pane shows, focused, from the moment it is asked for.
    /// `inverted`: as `newTab`'s.
    public func split(_ machineId: String, _ paneId: String, _ direction: SplitDirection, inverted: Bool? = nil) async {
        guard canSplit(machineId, paneId).isEnabled, let (p, t, _) = paneContext(machineId, paneId) else { return }
        window.focusPane(paneId, in: t.id)
        focusArea = .panes
        switch agentDecision(machineId: machineId, runtimeId: p.runtimeId, inverted: inverted) {
        case .choose:
            // The split pane's folder, sent with the split: the folder the sheet shows is the new shell's.
            presentAgentPick(AgentPickForm(machineId: machineId, runtimeId: p.runtimeId, action: .split(paneId: paneId, direction: direction),
                                           folder: paneWorkingDirectory(machineId, paneId).map { displayPath($0, machineId: machineId) }))
        case .only(let agent):
            // In the split pane's folder, as the choice would have sent it.
            await createSplit(machineId, paneId, direction, folder: paneWorkingDirectory(machineId, paneId),
                              launch: onlyAgent(agent, machineId: machineId))
        case .shell:
            await createSplit(machineId, paneId, direction, folder: nil, launch: nil)
        }
    }

    /// `pane.split` (a new terminal in `folder`, else where the backend puts it), then the agent in it when one was chosen.
    /// The new pane shows at once beside the split one, focused (`PendingPane`).
    func createSplit(_ machineId: String, _ paneId: String, _ direction: SplitDirection, folder: String?, launch: AgentLaunchRequest?) async {
        guard canSplit(machineId, paneId).isEnabled, let (p, t, _) = paneContext(machineId, paneId) else { return }
        var terminal: [String: JSONValue] = [:]
        if let folder { terminal["folder"] = .string(expandedFolder(folder, machineId: machineId)) }
        let name = paneName(paneId, machineId: machineId)
        let pending = showPending(machineId: machineId, runtimeId: p.runtimeId, workspaceId: t.workspaceId, tabId: t.id,
                                  place: .split(origin: paneId, direction: direction), launch: launch, originTab: nil)
        let (trace, agentTrace) = beginCreateTraces("pane.split", pending, launch: launch)
        let r = await TraceScope.$id.withValue(trace) {
            await commands.perform(CommandIntent(
                machineId: machineId, runtimeId: p.runtimeId, kind: "pane.split",
                input: ["pane_id": .string(paneId), "direction": .string(direction.rawValue), "terminal": .object(terminal)],
                target: target(.pane, paneId, machineId), effect: .created(.pane, resultKey: "pane_id"), verb: .split,
                name: name, machineLabel: machineName(machineId)))
        }
        createAnswered(pending, r)
        traces.createAnswered([trace, agentTrace], r)
        await launchAfterCreate(launch, machineId: machineId, runtimeId: p.runtimeId, r, trace: agentTrace)
    }

    /// The header ×, ⇧⌘W and the pane menu: closing ends the terminal (Hide Pane keeps it).
    public func requestClosePane(_ machineId: String, _ paneId: String) async {
        guard canClosePane(machineId, paneId).isEnabled, let (p, t, c) = paneContext(machineId, paneId) else { return }
        let rt = c.runtime(p.runtimeId)
        let plan = ClosePlanner.closePane(paneId, in: c, keepCapable: rt?.supports("pane.close:keep") ?? false,
                                          tabKeepCapable: rt?.supports("tab.close:keep") ?? false)
        switch plan {
        case .closeWorkspace(let ws):
            requestCloseWorkspace(WorkspaceRef(machineId: machineId, workspaceId: ws))
        case .confirm:
            if t.paneIds.count <= 1 {
                present(confirm: CloseConfirmation(machineId: machineId, runtimeId: p.runtimeId, subject: .tab(t.id)))
            } else {
                present(confirm: CloseConfirmation(machineId: machineId, runtimeId: p.runtimeId, subject: .pane(paneId)))
            }
        case .direct:
            if t.paneIds.count <= 1 { await closeTab(machineId, t.id, keep: false) } else { await closePane(machineId, paneId, keep: false) }
        }
    }

    func closePane(_ machineId: String, _ paneId: String, keep: Bool) async {
        guard let (p, t, c) = paneContext(machineId, paneId) else { return }
        let name = paneName(paneId, machineId: machineId)
        let intent = CommandIntent(
            machineId: machineId, runtimeId: p.runtimeId, kind: "pane.close",
            input: ["pane_id": .string(paneId), "terminal": .string(keep ? "keep" : "end")],
            target: target(.pane, paneId, machineId), effect: .gone(.pane, paneId), verb: .close, name: name,
            machineLabel: machineName(machineId))
        let trace = traces.begin("pane.close") { $0.machineId = machineId; $0.subject = paneId }
        let r = await TraceScope.$id.withValue(trace) { await commands.perform(intent, reportFailure: false) }
        traces.closeAnswered(trace, r)
        routeGroupClose(intent, r, workspaceId: p.workspaceId)

        // Kept from the alert: a toast with Show, as Hide Pane, since the kept terminal is otherwise invisible.
        guard keep, case .done = r, let terminalId = p.terminalId else { return }
        var actions: [Toast.Action] = []
        if c.runtime(p.runtimeId)?.supports("pane.split:existing") == true {
            let tabId = t.id
            actions.append(Toast.Action(.show) { [weak self] in
                Task { await self?.place(terminalId: terminalId, machineId: machineId, tabId: tabId) }
            })
        }
        _ = commands.toasts.show(.info, L10n.t("toast.keptRunning", name), actions: actions)
    }

    /// Places an unplaced terminal beside a pane of `tabId` (nil: the displayed tab): `pane.split` with
    /// `terminal_id` on `paneId` (nil: the tab's focused pane), on its right or below it. The
    /// pane shows, focused, once the catalog lists it. Open Beside / Open Below, a drop on a plate's
    /// side or on a tab, the toast's Show.
    public func place(terminalId: String, machineId: String, tabId: String? = nil, paneId: String? = nil,
                      direction: SplitDirection = .right) async {
        guard canPlace(terminalId: terminalId, machineId: machineId, tabId: tabId).isEnabled,
              let c = catalog.catalog(machineId), let term = c.terminal(terminalId),
              let tab = placeTab(term, machineId: machineId, tabId: tabId),
              let anchor = paneId.flatMap({ tab.paneIds.contains($0) ? $0 : nil }) ?? window.focusedPane(in: tab) ?? tab.paneIds.first
        else { return }
        if peek?.machineId == machineId, peek?.terminalId == terminalId { closePeek() }
        let r = await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: term.runtimeId, kind: "pane.split",
            input: ["pane_id": .string(anchor), "direction": .string(direction.rawValue), "terminal": ["terminal_id": .string(terminalId)]],
            target: target(.terminal, terminalId, machineId), effect: .created(.pane, resultKey: "pane_id"), verb: .open,
            name: term.label, machineLabel: machineName(machineId)))
        if let id = r.resultField("pane_id") {
            showPlaced(WorkspaceRef(machineId: machineId, workspaceId: tab.workspaceId), tabId: tab.id, paneId: id)
        }
    }

    /// A terminal placed (Open in New Tab, Open Beside / Below, a drop): its workspace opens as any
    /// workspace the user is taken into (`openWorkspace`), on its tab, its pane focused.
    func showPlaced(_ ref: WorkspaceRef, tabId: String, paneId: String?) {
        openWorkspace(ref)
        window.selectTab(tabId, in: ref.workspaceId)
        if let paneId { window.focusPane(paneId, in: tabId) }
        focusArea = .panes
        if sidebar.terminalCursor != nil { sidebar.terminalCursor = nil }
    }

    /// Swap With ▸, ⌥⇧⌘ + arrow and drops; with a pane of another tab where the runtime swaps
    /// across tabs (`canSwapPane(_:_:acrossTo:)`). The runtime's answer (nil: not sent).
    @discardableResult
    public func swapPane(_ machineId: String, _ paneId: String, with other: String) async -> CommandResolution? {
        guard let (p, t, c) = paneContext(machineId, paneId), let o = c.pane(other), o.id != paneId,
              (o.tabId == t.id ? canSwapPane(machineId, paneId) : canSwapPane(machineId, paneId, acrossTo: o.tabId)).isEnabled
        else { return nil }
        return await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: p.runtimeId, kind: "pane.swap",
            input: ["pane_id": .string(paneId), "with_pane_id": .string(other)],
            target: target(.pane, paneId, machineId), verb: .move, name: paneName(paneId, machineId: machineId),
            machineLabel: machineName(machineId)))
    }

    public func swapPane(_ direction: PaneDirection) async {
        guard let ref = window.selectedWorkspace, let tab = displayedTab, let layout = tab.layout, let p = focusedPaneId,
              let other = PaneNavigation.neighbour(of: p, in: layout, direction, stacked: window.paneFit(in: tab.id)?.stacked ?? [])
        else { return }
        await swapPane(ref.machineId, p, with: other)
    }

    /// ⌥⌘ + arrow. In a tab zoomed in Herdr and shown as Herdr shows it, the
    /// zoom moves to the neighbour, as Herdr's own focus keys do there.
    public func focusPane(_ direction: PaneDirection) {
        guard let tab = displayedTab, let layout = tab.layout, let p = focusedPaneId,
              let other = PaneNavigation.neighbour(of: p, in: layout, direction, stacked: window.paneFit(in: tab.id)?.stacked ?? [])
        else { return }
        focusArea = .panes
        if let ref = window.selectedWorkspace, tab.sharedZoom != nil, maximize(in: tab, machineId: ref.machineId).local == nil {
            guard availability("pane.zoom", machineId: ref.machineId, runtimeId: tab.runtimeId,
                               target: target(.pane, other, ref.machineId)).isEnabled else { return }
            Task { await zoom(ref.machineId, other, true) }
            return
        }
        window.focusPane(other, in: tab.id)
    }

    public enum PaneDestination: Equatable, Sendable {
        case tab(String)
        /// Beside a pane, of its own tab or another (a drop on a plate's side).
        case beside(tabId: String, paneId: String, direction: PaneDirection)
        case newTab
        /// A new tab of another workspace of the pane's runtime (`pane.move:other_workspace`): Move to Workspace ▸
        /// (the window stays where it is) and a drop on a workspace's row.
        case newTabIn(String)
        case newWorkspace
    }

    /// Move to Tab ▸ and header drags; focus follows the (possibly new) pane id.
    /// `following`: a drop (pointer or touch) into a new tab of another workspace; the window follows the pane
    /// there as it does for a new tab of its own workspace. Move to Workspace ▸ leaves the window where it is.
    /// The runtime's answer (nil: not sent).
    @discardableResult
    public func movePane(_ machineId: String, _ paneId: String, to destination: PaneDestination,
                         following: Bool = false) async -> CommandResolution? {
        guard canMovePane(machineId, paneId).isEnabled, let (p, t, c) = paneContext(machineId, paneId) else { return nil }
        let dest: JSONValue
        switch destination {
        case .tab(let id):
            guard id != t.id else { return nil }
            dest = ["tab_id": .string(id)]
        case let .beside(tabId, other, direction):
            dest = ["tab_id": .string(tabId), "beside_pane_id": .string(other), "direction": .string(direction.rawValue)]
        case .newTab:
            dest = ["new_tab_in": .string(p.workspaceId)]
        case .newTabIn(let w):
            guard canMovePane(machineId, paneId, toWorkspace: WorkspaceRef(machineId: machineId, workspaceId: w)).isEnabled else { return nil }
            dest = ["new_tab_in": .string(w)]
        case .newWorkspace:
            dest = ["new_workspace": true]
        }
        // A new tab or workspace: the answer names the pane only, the window follows it through the catalog.
        let followed: Bool = switch destination {
        case .newTab, .newWorkspace: true
        case .newTabIn: following
        case .tab, .beside: false
        }
        let follow = followed ? startMoveFollow(machineId, paneId, from: t.id) : nil
        let toWorkspace: String? = switch destination {
        case .tab(let id), .beside(let id, _, _): c.tab(id)?.workspaceId
        case .newTab: p.workspaceId
        case .newTabIn(let w): w
        case .newWorkspace: ""
        }
        if toWorkspace != p.workspaceId { startHandOver(machineId, paneId) }
        let r = await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: p.runtimeId, kind: "pane.move",
            input: ["pane_id": .string(paneId), "destination": dest],
            target: target(.pane, paneId, machineId), verb: .move, name: paneName(paneId, machineId: machineId),
            machineLabel: machineName(machineId)))
        if let follow { moveAnswered(follow, r) }
        guard case .done = r else { endHandOver(machineId, paneId, to: nil); return r }
        let newId = r.resultField("pane_id") ?? paneId
        // A pane that changed workspace has a new id there (its terminal is the same): what is kept for it follows,
        // unless a catalog listing it there came first.
        endHandOver(machineId, paneId, to: newId)
        let destTab: String?
        switch destination {
        case .tab(let id): destTab = id
        case .beside(let id, _, _): destTab = id
        default: destTab = r.resultField("tab_id")
        }
        if let destTab {
            if let w = r.resultField("workspace_id") { select(workspace: WorkspaceRef(machineId: machineId, workspaceId: w)) }
            let ws = c.tab(destTab)?.workspaceId ?? r.resultField("workspace_id") ?? p.workspaceId
            window.selectTab(destTab, in: ws)
            window.focusPane(newId, in: destTab)
        }
        return r
    }

    /// Maximize / Restore (`MaximizePolicy`): a pane showing its
    /// terminal zooms in Herdr (every client sees it), a pane showing its
    /// chat maximizes in this window only. Restore drops this window's
    /// maximize first; a pane only Herdr zooms is unzoomed in Herdr.
    /// Every change shows at once. Herdr's zoom is one motion
    /// (`zoomChange`): the command goes once the plates are at rest, the
    /// tab's size right after Herdr's answer; its task ends with that
    /// answer (nil: a change in this window only, or taken back).
    @discardableResult
    public func toggleMaximize(_ machineId: String, _ paneId: String) -> Task<CommandResolution?, Never>? {
        guard let (_, t, _) = paneContext(machineId, paneId), t.paneIds.count > 1,
              canMaximize(machineId, paneId).isEnabled else { return nil }
        if takeBackZoomChange(t.id, paneId: paneId) { return nil }
        switch maximizeAction(machineId, paneId, in: t) {
        case .none: break
        case .dropLocal: window.setMaximized(nil, in: t.id)
        case .setLocal(let id): window.setMaximized(id, in: t.id)
        case .zoom(let id): return zoomChange(machineId, t, id, true)
        case .unzoom(let id): return zoomChange(machineId, t, id, false)
        }
        return nil
    }

    /// `pane.zoom`. After a zoom this window's maximize of another pane of
    /// the tab is dropped, so the window shows what Herdr shows.
    @discardableResult
    func zoom(_ machineId: String, _ paneId: String, _ zoomed: Bool) async -> CommandResolution? {
        guard let (p, t, _) = paneContext(machineId, paneId) else { return nil }
        let r = await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: p.runtimeId, kind: "pane.zoom",
            input: ["pane_id": .string(paneId), "zoomed": .bool(zoomed)],
            target: target(.pane, paneId, machineId), verb: .change, name: paneName(paneId, machineId: machineId),
            machineLabel: machineName(machineId)))
        guard zoomed, case .done = r, let local = window.maximizedPanes[t.id], local != paneId else { return r }
        window.setMaximized(nil, in: t.id)
        return r
    }

    /// The pane now shows its terminal (Show Terminal, the chat's "Open
    /// terminal"): this window's maximize of it becomes Herdr's zoom. The
    /// maximize stays until the catalog shows the zoom (`handOverMaximizes`),
    /// so the pane stays alone on screen meanwhile.
    func paneShowsTerminal(_ machineId: String, _ paneId: String) {
        // Herdr may zoom this pane already.
        handOverMaximizes()
        guard let (p, t, _) = paneContext(machineId, paneId), window.maximizedPane(in: t) == paneId,
              t.sharedZoom != paneId, sharesZoom(machineId, runtimeId: t.runtimeId),
              availability("pane.zoom", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId)).isEnabled
        else { return }
        Task { await zoom(machineId, paneId, true) }
    }

    /// Drops this window's maximizes that Herdr's zoom has taken over (the
    /// same pane, showing its terminal), so they do not come back when Herdr
    /// unzooms.
    func handOverMaximizes() {
        for (m, c) in catalog.catalogs {
            for t in c.tabs where window.maximizedPanes[t.id] != nil {
                if let z = t.sharedZoom, window.maximizedPanes[t.id] == z,
                   sharesZoom(m, runtimeId: t.runtimeId), paneMode(m, z) == .terminal {
                    window.setMaximized(nil, in: t.id)
                }
            }
        }
    }

    /// Hide Pane (Keep Running) on herdr-core: `terminal.unplace`, toast with Show.
    public func hidePane(_ machineId: String, _ paneId: String) async {
        guard canHidePane(machineId, paneId).isEnabled, let (p, t, c) = paneContext(machineId, paneId),
              let terminalId = p.terminalId else { return }
        let name = paneName(paneId, machineId: machineId)
        let r = await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: p.runtimeId, kind: "terminal.unplace", input: ["terminal_id": .string(terminalId)],
            target: target(.pane, paneId, machineId), effect: .gone(.pane, paneId), verb: .close, name: name,
            machineLabel: machineName(machineId)))
        guard case .done = r else { return }
        var actions: [Toast.Action] = []
        if c.runtime(p.runtimeId)?.supports("pane.split:existing") == true {
            let tabId = t.id
            actions.append(Toast.Action(.show) { [weak self] in
                Task { await self?.place(terminalId: terminalId, machineId: machineId, tabId: tabId) }
            })
        }
        _ = commands.toasts.show(.info, L10n.t("toast.keptRunning", name), actions: actions)
    }

    /// The gap drag's command, `layout.set_ratio` (the ratio rounded as Herdr keeps it,
    /// `RatioDrag.rounded`). A conflict toasts; the preview falls back to the catalog. Its
    /// resolution (nil: not sent).
    @discardableResult
    public func setRatio(tabId: String, path: [SplitStep], ratio: Double) async -> CommandResolution? {
        guard let ref = window.selectedWorkspace, let (t, _) = tabContext(ref.machineId, tabId),
              availability("layout.set_ratio", machineId: ref.machineId, runtimeId: t.runtimeId).isEnabled else { return nil }
        return await commands.perform(CommandIntent(
            machineId: ref.machineId, runtimeId: t.runtimeId, kind: "layout.set_ratio",
            input: ["tab_id": .string(tabId), "path": .array(path.map { .string($0.rawValue) }),
                    "ratio": .number(RatioDrag.rounded(ratio))],
            target: target(.tab, tabId, ref.machineId), verb: .change, name: tabName(t), machineLabel: machineName(ref.machineId)))
    }

    public var canSetRatio: Bool {
        guard let ref = window.selectedWorkspace, let t = displayedTab else { return false }
        return availability("layout.set_ratio", machineId: ref.machineId, runtimeId: t.runtimeId).isEnabled
    }
}

// MARK: - Status alert mutes

extension AppModel {
    /// The pane's terminal is muted by its own flag (`TerminalInfo.muted`, what Mute Pane sets): the pane
    /// menu says Unmute Pane. A muted tab alone leaves it Mute Pane, though its alerts are muted all the same.
    public func isPaneMuted(_ machineId: String, _ paneId: String) -> Bool {
        guard let (p, _, c) = paneContext(machineId, paneId), let terminalId = p.terminalId else { return false }
        return c.terminal(terminalId)?.muted ?? false
    }

    /// The tab is muted (`TabInfo.muted`): the tab menu says Unmute Tab.
    public func isTabMuted(_ machineId: String, _ tabId: String) -> Bool {
        catalog.catalog(machineId)?.tab(tabId)?.muted ?? false
    }

    /// Mute Pane / Unmute Pane (`terminal.mute` on the pane's terminal): hidden for a pane without a terminal
    /// and where the runtime lacks the capability; disabled with the reason, as every command.
    public func canMutePane(_ machineId: String, _ paneId: String) -> Availability {
        guard let (p, _, _) = paneContext(machineId, paneId), p.terminalId != nil else { return .hidden }
        return availability("terminal.mute", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
    }

    /// Mute Tab / Unmute Tab (`tab.mute`).
    public func canMuteTab(_ machineId: String, _ tabId: String) -> Availability {
        guard let (t, _) = tabContext(machineId, tabId) else { return .hidden }
        return availability("tab.mute", machineId: machineId, runtimeId: t.runtimeId, target: target(.tab, tabId, machineId))
    }

    /// Sets the own mute of the pane's terminal (it follows the terminal to other panes). The command is the
    /// intent: the menu's title and the glyph change when the catalog carries the flag.
    public func setPaneMuted(_ machineId: String, _ paneId: String, _ muted: Bool) async {
        guard canMutePane(machineId, paneId).isEnabled, let (p, _, _) = paneContext(machineId, paneId),
              let terminalId = p.terminalId else { return }
        await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: p.runtimeId, kind: "terminal.mute",
            input: ["terminal_id": .string(terminalId), "muted": .bool(muted)],
            target: target(.pane, paneId, machineId), verb: .change, name: paneName(paneId, machineId: machineId),
            machineLabel: machineName(machineId)))
    }

    /// Sets the tab's mute: every terminal its panes show, also panes added later.
    public func setTabMuted(_ machineId: String, _ tabId: String, _ muted: Bool) async {
        guard canMuteTab(machineId, tabId).isEnabled, let (t, _) = tabContext(machineId, tabId) else { return }
        await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: t.runtimeId, kind: "tab.mute",
            input: ["tab_id": .string(tabId), "muted": .bool(muted)],
            target: target(.tab, tabId, machineId), verb: .change, name: tabName(t), machineLabel: machineName(machineId)))
    }
}

// MARK: - Seen

extension AppModel {
    /// `terminal.seen`: the terminal's `done` is on screen and the user is at the window (SeenMarks.swift,
    /// `followSeen`). Nobody asked for it, so a failure is not reported; the status that comes back says the rest.
    func markSeen(_ machineId: String, runtimeId: String, terminalId: String) async {
        await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: runtimeId, kind: SeenMarks.kind, input: ["terminal_id": .string(terminalId)],
            target: target(.terminal, terminalId, machineId), verb: .change,
            name: catalog.catalog(machineId)?.terminal(terminalId)?.label ?? "", machineLabel: machineName(machineId)),
            reportFailure: false)
    }
}

// MARK: - Terminals (herdr-core)

extension AppModel {
    /// Unplaced terminals of a machine, by workspace when the catalog says (nil key: none).
    public func unplacedTerminals(machineId: String) -> [String?: [TerminalInfo]] {
        catalog.unplacedTerminals(machineId)
    }

    public func canEndTerminal(_ machineId: String, _ terminalId: String) -> Availability {
        guard let t = catalog.catalog(machineId)?.terminal(terminalId), t.live else { return .hidden }
        return availability("terminal.end", machineId: machineId, runtimeId: t.runtimeId, target: target(.terminal, terminalId, machineId))
    }

    /// The terminal while it is live and in no pane (nil: gone, placed or finished).
    func unplacedLive(_ machineId: String, _ terminalId: String) -> TerminalInfo? {
        guard let t = catalog.catalog(machineId)?.terminal(terminalId), t.live, t.unplaced else { return nil }
        return t
    }

    // MARK: Peek

    /// A click (or Return) on the terminal's row shows it live over the pane area: a live unplaced terminal.
    public func canPeek(terminalId: String, machineId: String) -> Bool { unplacedLive(machineId, terminalId) != nil }

    /// Shows the terminal live over the pane area, taking the keyboard; no layout changes anywhere.
    /// The keyboard's place in the sidebar, when it is on another terminal's line, moves to this one's.
    public func showPeek(terminalId: String, machineId: String) {
        guard canPeek(terminalId: terminalId, machineId: machineId) else { return }
        let p = TerminalPeek(machineId: machineId, terminalId: terminalId)
        if peek != p { peek = p }
        if let c = sidebar.terminalCursor, c.terminal != p {
            sidebar.terminalCursor = SidebarTerminalCursor(line: SidebarItem.terminalId(machineId, terminalId), terminal: p)
        }
        focusArea = .panes
    }

    /// Return in the sidebar on the line the keyboard is on: its terminal shown. False when the
    /// keyboard is on no terminal's line, or on one no longer live and unplaced (the line is then
    /// left); Return then goes to the selected row.
    public func showPeekAtCursor() -> Bool {
        guard let c = sidebar.terminalCursor else { return false }
        guard canPeek(terminalId: c.terminal.terminalId, machineId: c.terminal.machineId) else {
            sidebar.terminalCursor = nil
            return false
        }
        showPeek(terminalId: c.terminal.terminalId, machineId: c.terminal.machineId)
        return true
    }

    /// The peek goes (its close control, a click outside it, its terminal placed).
    public func closePeek() { if peek != nil { peek = nil } }

    /// The peeked terminal while it is still live and unplaced: once it is placed or ends, nothing is peeked.
    public var peekedTerminal: TerminalInfo? { peek.flatMap { unplacedLive($0.machineId, $0.terminalId) } }

    // MARK: Open in New Tab

    /// The workspace Open in New Tab puts the terminal in: the one it is grouped under (its label),
    /// else the displayed workspace when that is on the terminal's machine and runtime, else the
    /// runtime's first workspace as the sidebar draws them (`SidebarTree.allRows`); nil: the runtime
    /// has no workspace.
    public func newTabWorkspace(terminalId: String, machineId: String) -> WorkspaceRef? {
        guard let c = catalog.catalog(machineId), let t = c.terminal(terminalId) else { return nil }
        if let w = t.workspaceId.flatMap({ c.workspace($0) }), w.runtimeId == t.runtimeId {
            return WorkspaceRef(machineId: machineId, workspaceId: w.id)
        }
        if let shown = window.selectedWorkspace, shown.machineId == machineId, c.workspace(shown.workspaceId)?.runtimeId == t.runtimeId {
            return shown
        }
        let first = sidebar.tree.allRows.lazy.compactMap { r in r.kind == .workspace && r.machineId == machineId ? r.workspaceId : nil }
            .first { c.workspace($0)?.runtimeId == t.runtimeId }
        return first.map { WorkspaceRef(machineId: machineId, workspaceId: $0) }
    }

    /// Open in New Tab (`tab.create` with `terminal_id`, the runtime's `tab.create:existing`) into `ws`,
    /// or (nil) into `newTabWorkspace`: hidden off a live unplaced terminal, where the runtime cannot,
    /// and for a workspace of another machine or runtime (a drop there is refused); greyed when the
    /// runtime has no workspace.
    public func canOpenInNewTab(terminalId: String, machineId: String, in ws: WorkspaceRef? = nil) -> Availability {
        guard let t = unplacedLive(machineId, terminalId) else { return .hidden }
        if let ws, ws.machineId != machineId || workspace(ws)?.runtimeId != t.runtimeId { return .hidden }
        let a = availability("tab.create:existing", machineId: machineId, runtimeId: t.runtimeId, target: target(.terminal, terminalId, machineId))
        guard a.isEnabled else { return a }
        guard let dest = ws ?? newTabWorkspace(terminalId: terminalId, machineId: machineId) else {
            return .disabled(L10n.t("availability.noWorkspaceForTerminal"))
        }
        if let r = commands.blockedReason(target(.workspace, dest.workspaceId, machineId)) { return .disabled(r) }
        return .enabled
    }

    /// Open in New Tab: a new tab of `ws` (nil: `newTabWorkspace`) holding the terminal; the new tab
    /// shows, its pane focused, once the catalog lists it.
    public func openInNewTab(terminalId: String, machineId: String, in ws: WorkspaceRef? = nil) async {
        guard canOpenInNewTab(terminalId: terminalId, machineId: machineId, in: ws).isEnabled,
              let t = unplacedLive(machineId, terminalId),
              let dest = ws ?? newTabWorkspace(terminalId: terminalId, machineId: machineId) else { return }
        if peek?.machineId == machineId, peek?.terminalId == terminalId { closePeek() }
        let r = await commands.perform(CommandIntent(
            machineId: machineId, runtimeId: t.runtimeId, kind: "tab.create",
            input: ["workspace_id": .string(dest.workspaceId), "terminal_id": .string(terminalId)],
            target: target(.terminal, terminalId, machineId), effect: .created(.tab, resultKey: "tab_id"), verb: .open,
            name: t.label, machineLabel: machineName(machineId)))
        guard case .done = r, let tab = r.resultField("tab_id") else { return }
        showPlaced(dest, tabId: tab, paneId: r.resultField("pane_id") ?? catalog.catalog(machineId)?.tab(tab)?.paneIds.first)
    }

    // MARK: Open Beside / Open Below, drops on plates

    /// The tab a placement splits: `tabId` (nil: the displayed tab) when it is on the terminal's machine and runtime.
    func placeTab(_ t: TerminalInfo, machineId: String, tabId: String?) -> TabInfo? {
        if tabId == nil, window.selectedWorkspace?.machineId != machineId { return nil }
        // The catalog's tab: a pending pane is no anchor.
        guard let tab = (tabId ?? displayedTab?.id).flatMap({ catalog.catalog(machineId)?.tab($0) }),
              tab.runtimeId == t.runtimeId, !tab.paneIds.isEmpty else { return nil }
        return tab
    }

    /// Open Beside / Open Below and a drop beside a plate of `tabId` (nil: the displayed tab):
    /// `pane.split` with `terminal_id` (the runtime's `pane.split:existing`). Hidden off a live unplaced
    /// terminal and where the runtime cannot; greyed when the tab is not on its machine and runtime.
    public func canPlace(terminalId: String, machineId: String, tabId: String? = nil) -> Availability {
        guard let t = unplacedLive(machineId, terminalId) else { return .hidden }
        let a = availability("pane.split:existing", machineId: machineId, runtimeId: t.runtimeId, target: target(.terminal, terminalId, machineId))
        guard a.isEnabled else { return a }
        guard let tab = placeTab(t, machineId: machineId, tabId: tabId) else { return .disabled(L10n.t("availability.noTabForTerminal")) }
        if let r = commands.blockedReason(target(.tab, tab.id, machineId)) { return .disabled(r) }
        return .enabled
    }

    /// A live unplaced terminal dragged over a plate of `tabId`: its right and bottom sides take it
    /// (`pane.split` takes `right` and `down` only, protocol/workspace-management.md), its centre
    /// nothing; whether the split can run now. The pointer's drop and touch's both ask this.
    public func terminalDropTarget(terminalId: String, machineId: String, overTab tabId: String) -> PaneDropTarget {
        let a = canPlace(terminalId: terminalId, machineId: machineId, tabId: tabId)
        guard !a.isHidden else { return .none }
        return PaneDropTarget(offer: PaneDropOffer(swap: false, sides: [.right, .down]), swap: .hidden, move: a)
    }

    /// The split a drop on side `d` of a plate makes (nil: a side `pane.split` does not take).
    public nonisolated static func splitDirection(_ d: PaneDirection) -> SplitDirection? {
        switch d {
        case .right: .right
        case .down: .down
        case .left, .up: nil
        }
    }

    /// End Terminal: an alert only when an agent works in it.
    public func requestEndTerminal(_ machineId: String, _ terminalId: String) async {
        guard canEndTerminal(machineId, terminalId).isEnabled, let t = catalog.catalog(machineId)?.terminal(terminalId) else { return }
        if t.stopsWork {
            present(confirm: CloseConfirmation(machineId: machineId, runtimeId: t.runtimeId, subject: .endTerminal(terminalId)))
        } else {
            await endTerminal(machineId, terminalId)
        }
    }

    func endTerminal(_ machineId: String, _ terminalId: String) async {
        guard let t = catalog.catalog(machineId)?.terminal(terminalId) else { return }
        await commands.perform(CommandIntent(machineId: machineId, runtimeId: t.runtimeId, kind: "terminal.end",
                                             input: ["terminal_id": .string(terminalId)], target: target(.terminal, terminalId, machineId),
                                             verb: .end, name: t.label, machineLabel: machineName(machineId)))
    }
}

// MARK: - Selection of results

extension AppModel {
    /// After a workspace create: the new workspace, its tab and pane become the
    /// selection, shown at once, before the catalog lists them (`showCreatedWorkspace`).
    func selectCreated(_ machineId: String, _ r: CommandResolution, runtimeId: String, launch: AgentLaunchRequest? = nil) {
        guard case .done = r else { return }
        showCreatedWorkspace(machineId, runtimeId: runtimeId, r, launch: launch)
        if let w = r.resultField("workspace_id") { openWorkspace(WorkspaceRef(machineId: machineId, workspaceId: w)) }
        guard let ws = r.resultField("workspace_id") ?? window.selectedWorkspace?.workspaceId else { return }
        if let t = r.resultField("tab_id") {
            window.selectTab(t, in: ws)
            if let p = r.resultField("pane_id") { window.focusPane(p, in: t) }
        }
        focusArea = .panes
    }

    /// The user is taken into `ref`: it becomes the selection, and a layout that shows one
    /// workspace at a time opens it (`WindowState.openRequest`).
    func openWorkspace(_ ref: WorkspaceRef) {
        select(workspace: ref)
        window.requestOpen(ref)
    }

    func isShown(_ machineId: String, _ kind: TargetKind, _ id: String) -> Bool {
        guard window.selectedWorkspace?.machineId == machineId else { return false }
        switch kind {
        case .workspace: return window.selectedWorkspace?.workspaceId == id
        case .tab: return displayedTab?.id == id
        case .pane: return displayedTab?.paneIds.contains(id) ?? false
        case .terminal, .machine: return false
        }
    }

    func showObject(_ machineId: String, _ kind: TargetKind, _ id: String) {
        guard let c = catalog.catalog(machineId) else { return }
        switch kind {
        case .workspace:
            openWorkspace(WorkspaceRef(machineId: machineId, workspaceId: id))
        case .tab:
            guard let t = c.tab(id) else { return }
            openWorkspace(WorkspaceRef(machineId: machineId, workspaceId: t.workspaceId))
            window.selectTab(id, in: t.workspaceId)
        case .pane:
            guard let p = c.pane(id) else { return }
            openWorkspace(WorkspaceRef(machineId: machineId, workspaceId: p.workspaceId))
            window.selectTab(p.tabId, in: p.workspaceId)
            window.focusPane(id, in: p.tabId)
        case .terminal, .machine:
            break
        }
    }
}

/// A copy a command made for a pane, for its copy pill: `serial` tells one copy from the next of the same text.
public struct PaneCopy: Equatable, Sendable {
    public let machineId: String
    public let paneId: String
    public let text: String
    public let serial: Int
}
