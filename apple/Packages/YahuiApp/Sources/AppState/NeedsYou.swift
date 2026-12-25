import Foundation

/// One agent that waits on the user: an entry of the Mac control channel's `needs_you` snapshot (`NeedsYou.sections`).
public struct NeedsYouEntry: Equatable, Hashable, Sendable, Identifiable {
    /// `needs/<agent row id>`.
    public var id: String
    /// The agent's row in the sidebar tree (`SidebarTree.agents`).
    public var agentRowId: String
    public var workspace: WorkspaceRef
    public var tabId: String
    public var paneId: String
    /// "pane · tab" (`NeedsYou.needsTitle`).
    public var title: String
    /// The workspace when it is not the project's own, then "Agent needs you".
    public var subtitle: String
    public var agentKind: String?
    /// The machine cannot take it now (offline, upgrade, stale).
    public var disabled: Bool

    public init(id: String, agentRowId: String, workspace: WorkspaceRef, tabId: String, paneId: String, title: String,
                subtitle: String, agentKind: String? = nil, disabled: Bool = false) {
        self.id = id; self.agentRowId = agentRowId; self.workspace = workspace; self.tabId = tabId; self.paneId = paneId
        self.title = title; self.subtitle = subtitle; self.agentKind = agentKind; self.disabled = disabled
    }
}

/// The agents of one project that wait on the user.
public struct NeedsYouSection: Equatable, Hashable, Sendable, Identifiable {
    /// `needs/<project row id>`.
    public var id: String
    /// The project's name (a machine's Home: "machine · Home").
    public var title: String
    public var entries: [NeedsYouEntry]

    public init(id: String, title: String, entries: [NeedsYouEntry]) { self.id = id; self.title = title; self.entries = entries }
}

/// Needs You: who waits on the user (`waitingRows`, `count`: every platform) and, by project, the agents that do
/// (`sections`: read only by the Mac control channel's `needs_you` snapshot). Every platform's Needs You list draws the
/// agent groups (`SidebarAgentGroups`).
@MainActor public enum NeedsYou {
    /// The agents that wait on the user, each opening its workspace on its
    /// pane, one section per project, in the order the projects first come.
    public static func sections(model: AppModel) -> [NeedsYouSection] {
        let places = projectIndex(model.sidebar.tree)
        var order: [String] = []
        var sections: [String: NeedsYouSection] = [:]
        for row in model.sidebar.tree.agents.flatMap(\.flattened) where row.kind == .agent {
            guard let m = row.machineId, let tid = row.terminalId, let c = model.catalog.catalog(m), let t = c.terminal(tid) else { continue }
            let t2 = model.withRequests(t, machineId: m)
            guard t2.needsAttention, let pid = t.paneIds.first, let pane = c.pane(pid) else { continue }
            let ws = c.workspace(pane.workspaceId)
            let place = places["\(m)/\(pane.workspaceId)"] ?? (id: "workspace:\(m)/\(pane.workspaceId)", title: ws?.label ?? row.title)
            let name = t.agentName ?? t.agentKind.map(ChatSession.displayName) ?? row.title
            let what = t2.request?.caption ?? SidebarCaption.statusWord(t.status ?? "")
            // The workspace only when it is not the project's own (a worktree, a Home workspace).
            let wsLabel = ws.flatMap { $0.label == place.title ? nil : $0.label }
            let entry = NeedsYouEntry(id: "needs/" + row.id, agentRowId: row.id,
                                      workspace: WorkspaceRef(machineId: m, workspaceId: pane.workspaceId), tabId: pane.tabId, paneId: pid,
                                      title: needsTitle(pane: pane.title, terminal: t.label, agent: name, tab: c.tab(pane.tabId)?.label),
                                      subtitle: [wsLabel, "\(name) \(what)"].compactMap { $0 }.joined(separator: " · "),
                                      agentKind: t.agentKind, disabled: row.disabled)
            if sections[place.id] == nil {
                order.append(place.id)
                sections[place.id] = NeedsYouSection(id: "needs/" + place.id, title: place.title, entries: [])
            }
            sections[place.id]?.entries.append(entry)
        }
        return order.compactMap { sections[$0] }
    }

    /// How many agents wait on the user (the Needs You button's count, the phone's badge).
    public static func count(model: AppModel) -> Int { waitingRows(model: model).count }

    /// The agent rows (`SidebarTree.agents`) whose agents wait on the user: the ones `count` counts, and the ones the
    /// agent groups put first (`SidebarAgentGroups.waitingFirst`).
    public static func waitingRows(model: AppModel) -> Set<String> {
        // Neither project grouping nor formatted labels. Follow the same agent rows as
        // sections, including nested agents and disconnected machines.
        var out: Set<String> = []
        func visit(_ rows: [SidebarRow]) {
            for row in rows {
                if row.kind == .agent, let m = row.machineId, let tid = row.terminalId,
                   let value = model.catalog.attention(m, tid), model.withRequests(value, machineId: m).needed {
                    out.insert(row.id)
                }
                if !row.children.isEmpty { visit(row.children) }
            }
        }
        visit(model.sidebar.shape.agents)
        return out
    }

    /// The Mac's Dock badge: `count`, the same number as the Needs You button's; nil for none.
    public static func badge(model: AppModel) -> String? {
        let n = count(model: model)
        return n > 0 ? "\(n)" : nil
    }

    /// A Needs-you row's title: "pane · tab". The pane is
    /// its own title, else its terminal's label, else the agent's name; the
    /// tab's label follows unless it is empty or says the same.
    public nonisolated static func needsTitle(pane: String?, terminal: String?, agent: String, tab: String?) -> String {
        let name = [pane, terminal].lazy.compactMap { $0?.trimmingCharacters(in: .whitespaces) }.first { !$0.isEmpty } ?? agent
        let t = tab?.trimmingCharacters(in: .whitespaces) ?? ""
        return t.isEmpty || t == name ? name : "\(name) · \(t)"
    }

    /// The project each workspace (machine/workspace) is in, as the sidebar
    /// groups them: a project on several machines; else the row under its
    /// machine that holds it (a repository with its worktrees, a workspace,
    /// or the machine's Home, named with its machine: every machine has one).
    public nonisolated static func projectIndex(_ tree: SidebarTree) -> [String: (id: String, title: String)] {
        var out: [String: (id: String, title: String)] = [:]
        func mark(_ rows: [SidebarRow], _ place: (id: String, title: String)) {
            for r in rows {
                if r.kind == .workspace, let m = r.machineId, let w = r.workspaceId { out["\(m)/\(w)"] = place }
                mark(r.children, place)
            }
        }
        for p in tree.sharedProjects { mark(p.children, (p.id, p.title)) }
        for m in tree.machines where m.kind == .machine {
            for top in m.children { mark([top], (top.id, top.kind == .home ? "\(m.title) · \(top.title)" : top.title)) }
        }
        return out
    }

    /// Where a touch Needs-you row leads: its workspace, with the agent's tab and pane selected.
    /// `rowId`: the entry's id (`needs/…`) or the agent's row id.
    public static func focusAgent(model: AppModel, rowId: String) {
        let id = rowId.hasPrefix("needs/") ? String(rowId.dropFirst(6)) : rowId
        guard let row = model.sidebar.tree.row(id), let m = row.machineId, let tid = row.terminalId,
              let c = model.catalog.catalog(m), let pid = c.terminal(tid)?.paneIds.first, let pane = c.pane(pid) else { return }
        model.window.selectTab(pane.tabId, in: pane.workspaceId)
        model.window.focusPane(pid, in: pane.tabId)
    }
}
