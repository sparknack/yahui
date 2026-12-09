import Foundation
import Observation

/// A pane this window shows the moment a create is confirmed (New Tab,
/// Split), or the moment a create answered (New Workspace, New Worktree:
/// their sheet waits for the answer), until the catalog lists the pane the
/// create made: the starting chat of the agent chosen, else an empty
/// terminal. Local presentation only: never sent, and the catalog stays the
/// record of what exists (the create's answer names the pane; the catalog
/// shows it).
public struct PendingPane: Equatable, Sendable, Identifiable {
    public enum Place: Equatable, Sendable {
        /// Beside `origin` in its tab (Split Right / Down): the new pane comes after it.
        case split(origin: String, direction: AppModel.SplitDirection)
        /// The only pane of a new tab, after the workspace's tabs.
        case newTab
    }

    /// This window's id for the pane until the create names it.
    public let id: String
    public let machineId: String
    public let runtimeId: String
    public let workspaceId: String
    /// The split pane's tab, or the new tab (this window's id until the create names it).
    public internal(set) var tabId: String
    public let place: Place
    /// The agent being started and its launcher's name; nil: a shell.
    public internal(set) var agent: String?
    public let agentName: String?
    /// The pane and terminal the create made, once it answered.
    public internal(set) var paneId: String?
    public internal(set) var terminalId: String?
    /// The tab a New Tab was asked from (selected again if the create fails).
    let originTab: String?
    var started: Date

    /// The id the pane is shown and focused under: the create's once it
    /// answered (the selection needs no change when the catalog lists it),
    /// else this window's.
    public var shownId: String { paneId ?? id }

    /// The starting chat this window draws for the agent (`setLaunch` with no id).
    public var launch: TerminalLaunchInfo? {
        agent.map { TerminalLaunchInfo.placeholder(agent: $0, name: agentName ?? $0) }
    }

    /// The header's and the tab's name: the agent's, else the shell's.
    public var name: String { agent.map { agentName ?? $0 } ?? L10n.t("agents.shell") }
}

/// This window's pending panes, and how they show in a workspace's tabs.
@MainActor @Observable public final class PendingPaneStore {
    public private(set) var panes: [PendingPane] = []
    @ObservationIgnored private var next = 1
    @ObservationIgnored var now: () -> Date = Date.init
    /// How long a pane the create named may wait for the catalog: one closed
    /// elsewhere before this device saw it is never listed.
    @ObservationIgnored public var limit: TimeInterval = 30

    public init() {}

    func add(machineId: String, runtimeId: String, workspaceId: String, tabId: String?, place: PendingPane.Place,
             launch: AgentLaunchRequest?, originTab: String?) -> PendingPane {
        let n = next
        next += 1
        let p = PendingPane(id: "pending-pane-\(n)", machineId: machineId, runtimeId: runtimeId, workspaceId: workspaceId,
                            tabId: tabId ?? "pending-tab-\(n)", place: place, agent: launch?.agent, agentName: launch?.name,
                            originTab: originTab, started: now())
        panes.append(p)
        return p
    }

    /// By this window's id or the id it is shown under.
    public func pane(_ machineId: String, _ id: String) -> PendingPane? {
        panes.first { $0.machineId == machineId && ($0.id == id || $0.shownId == id) }
    }

    func pane(local id: String) -> PendingPane? { panes.first { $0.id == id } }

    /// The create named its pane (and its tab, for a New Tab).
    func named(_ id: String, paneId: String, terminalId: String?, tabId: String?) {
        guard let i = panes.firstIndex(where: { $0.id == id }) else { return }
        panes[i].paneId = paneId
        panes[i].terminalId = terminalId
        if let tabId { panes[i].tabId = tabId }
        panes[i].started = now()
    }

    func remove(_ id: String) { panes.removeAll { $0.id == id } }

    /// The agent's launch was refused or its outcome is unknown: the pane shows its terminal.
    func launchEnded(_ machineId: String, terminalId: String) {
        for i in panes.indices where panes[i].machineId == machineId && panes[i].terminalId == terminalId { panes[i].agent = nil }
    }

    /// Panes the catalog lists go.
    func catalogChanged(_ catalogs: [String: CatalogSnapshot]) {
        let listed = { (p: PendingPane) in p.paneId.map { catalogs[p.machineId]?.pane($0) != nil } ?? false }
        if panes.contains(where: listed) { panes.removeAll(where: listed) }
    }

    /// Panes past `limit` since they were made or named.
    func expired() -> [PendingPane] {
        let t = now()
        return panes.filter { t.timeIntervalSince($0.started) >= limit }
    }

    /// A workspace's tabs as this window shows them: the catalog's, with a
    /// split pane beside the pane it was split from and a new tab after the others.
    func shown(_ tabs: [TabInfo], machineId: String, workspaceId: String) -> [TabInfo] {
        let mine = panes.filter { $0.machineId == machineId && $0.workspaceId == workspaceId }
        guard !mine.isEmpty else { return tabs }
        var out = tabs
        for p in mine {
            let id = p.shownId
            switch p.place {
            case let .split(origin, direction):
                guard let i = out.firstIndex(where: { $0.id == p.tabId }), !out[i].paneIds.contains(id),
                      let layout = out[i].layout, layout.paneIds.contains(origin) else { continue }
                out[i].layout = layout.splitting(origin, direction == .right ? .horizontal : .vertical, adding: id)
                let at = out[i].paneIds.firstIndex(of: origin).map { $0 + 1 } ?? out[i].paneIds.count
                out[i].paneIds.insert(id, at: at)
            case .newTab:
                guard !out.contains(where: { $0.id == p.tabId }) else { continue }
                out.append(TabInfo(id: p.tabId, workspaceId: workspaceId, runtimeId: p.runtimeId, label: p.name,
                                   order: (out.map(\.order).max() ?? -1) + 1, paneIds: [id], layout: .pane(id)))
            }
        }
        return out
    }

    /// The tabs and workspaces pending panes show (the window keeps their selection).
    var tabIds: Set<String> { Set(panes.map(\.tabId)) }
    var workspaceIds: Set<String> { Set(panes.map(\.workspaceId)) }
}

extension LayoutTree {
    /// The tree with the pane `id` split along `axis`, `added` second, half and half.
    func splitting(_ id: String, _ axis: SplitAxis, adding added: String) -> LayoutTree {
        switch self {
        case .pane(let p):
            return p == id ? .split(axis, ratio: 0.5, first: self, second: .pane(added)) : self
        case let .split(a, r, first, second):
            return .split(a, ratio: r, first: first.splitting(id, axis, adding: added), second: second.splitting(id, axis, adding: added))
        }
    }
}

// MARK: - The window's pending panes

extension AppModel {
    /// A workspace's tabs as this window shows them: the catalog's, with the
    /// panes being created here (`PendingPane`).
    public func shownTabs(_ ref: WorkspaceRef) -> [TabInfo] {
        pendingPanes.shown(catalog.tabs(ref), machineId: ref.machineId, workspaceId: ref.workspaceId)
    }

    /// The pending pane shown under `paneId` (or this window's id for it), while the catalog does not list it.
    public func pendingPane(_ machineId: String, _ paneId: String) -> PendingPane? {
        guard let p = pendingPanes.pane(machineId, paneId) else { return nil }
        if let id = p.paneId, catalog.catalog(machineId)?.pane(id) != nil { return nil }
        return p
    }

    /// A pending pane for a create confirmed now, focused at once (a new tab also selected, in its workspace).
    func showPending(machineId: String, runtimeId: String, workspaceId: String, tabId: String?, place: PendingPane.Place,
                     launch: AgentLaunchRequest?, originTab: String?) -> PendingPane {
        let p = pendingPanes.add(machineId: machineId, runtimeId: runtimeId, workspaceId: workspaceId, tabId: tabId, place: place,
                                 launch: launch, originTab: originTab)
        if place == .newTab {
            let ref = WorkspaceRef(machineId: machineId, workspaceId: workspaceId)
            if window.selectedWorkspace != ref { select(workspace: ref) }
            window.selectTab(p.tabId, in: workspaceId)
        }
        window.focusPane(p.id, in: p.tabId)
        focusArea = .panes
        scheduleSweep()
        return p
    }

    /// The create answered. Done: the pane takes the ids it made, and the
    /// selection moves with it where it is still on the pane. Otherwise the
    /// pane goes and the pane or tab the create was asked from is shown again
    /// (the command runner says why).
    func createAnswered(_ pending: PendingPane, _ r: CommandResolution) {
        guard let p = pendingPanes.pane(local: pending.id) else { return }
        guard case .done = r, let paneId = r.resultField("pane_id") else {
            pendingPanes.remove(p.id)
            restoreOrigin(p)
            return
        }
        let tabId = r.resultField("tab_id") ?? p.tabId
        let selected = window.selectedTabs[p.workspaceId] == p.tabId
        let focused = window.focusedPanes[p.tabId] == p.id
        pendingPanes.named(p.id, paneId: paneId, terminalId: r.resultField("terminal_id"), tabId: tabId)
        if selected { window.selectTab(tabId, in: p.workspaceId) }
        if focused { window.focusPane(paneId, in: tabId) }
        pendingPanes.catalogChanged(catalog.catalogs)
        scheduleSweep()
    }

    /// A New Workspace or New Worktree answered with the workspace, tab and
    /// pane it made: they show at once (the catalog lists them a moment later).
    func showCreatedWorkspace(_ machineId: String, runtimeId: String, _ r: CommandResolution, launch: AgentLaunchRequest?) {
        guard case .done = r, let ws = r.resultField("workspace_id"), let tab = r.resultField("tab_id"),
              let pane = r.resultField("pane_id"), catalog.catalog(machineId)?.pane(pane) == nil else { return }
        let p = pendingPanes.add(machineId: machineId, runtimeId: runtimeId, workspaceId: ws, tabId: tab, place: .newTab,
                                 launch: launch, originTab: nil)
        pendingPanes.named(p.id, paneId: pane, terminalId: r.resultField("terminal_id"), tabId: tab)
        scheduleSweep()
    }

    private func scheduleSweep() {
        Task { [weak self, limit = pendingPanes.limit] in
            try? await Task.sleep(for: .seconds(limit))
            self?.sweepPending()
        }
    }

    /// Pending panes the catalog never listed go after `limit`.
    func sweepPending() {
        for p in pendingPanes.expired() {
            pendingPanes.remove(p.id)
            restoreOrigin(p)
        }
    }

    /// Where a pending pane that went was asked from: its split pane, or the tab a New Tab was asked from.
    private func restoreOrigin(_ p: PendingPane) {
        switch p.place {
        case .split(let origin, _):
            if window.focusedPanes[p.tabId] == p.shownId { window.focusPane(origin, in: p.tabId) }
        case .newTab:
            if window.selectedTabs[p.workspaceId] == p.tabId, let t = p.originTab { window.selectTab(t, in: p.workspaceId) }
        }
    }
}
