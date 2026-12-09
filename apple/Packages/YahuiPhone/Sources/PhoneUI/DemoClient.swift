#if os(iOS) && DEBUG
import AppState
import Foundation

/// Debug builds with `YAHUI_UITEST_DEMO` (PhoneTabsTests: Home's tabs and
/// their screenshots without a hub): three machines with projects, a
/// repository with two worktrees, a project on two machines, a Home
/// workspace, agents that wait on the user, an offline machine and two
/// Workspace Groups (one kept on an offline machine). The
/// catalogs and the sidebar projection are made here the way the library
/// makes them (rules 1–5 of `yahui_client::sidebar`, machine order included,
/// so a drag in Settings › Machines reorders the Machines tab). One
/// conversation (kingfish's agent, DemoConversation); commands and views
/// fail. All names are made up.
final class DemoClient: ClientAPI, @unchecked Sendable {
    /// `chat`: the pane's terminal is bound to the demo conversation (DemoConversation: the chat page and the
    /// native message box, PhoneComposerTests).
    private struct Pane { var title: String? = nil; var agent: String? = nil; var status: String? = nil; var chat = false }
    private struct Work {
        let label: String
        var repo: String? = nil
        var linked = false
        var home = false
        let tabs: [(String, Pane)]
    }
    private struct Machine { let id, label: String; let reachable: Bool; let route: MachineRouteKind?; let work: [Work] }

    private static let fleet: [Machine] = [
        Machine(id: "m-studio", label: "studio", reachable: true, route: .direct, work: [
            Work(label: "~", home: true, tabs: [("1", Pane())]),
            Work(label: "yahui", repo: "yahui", tabs: [("review", Pane(title: "Tab bar", agent: "claude", status: "blocked")),
                                                       ("2", Pane())]),
            Work(label: "tab-bar", repo: "yahui", linked: true, tabs: [("1", Pane(agent: "codex", status: "blocked"))]),
            Work(label: "fix-sync", repo: "yahui", linked: true, tabs: [("sync", Pane(title: "Sync", agent: "claude", status: "working"))]),
            Work(label: "meadow", repo: "meadow", tabs: [("bench", Pane(title: "Compaction", agent: "claude", status: "blocked")),
                                                         ("logs", Pane()), ("notes", Pane()), ("deploy", Pane()), ("docs", Pane())]),
            Work(label: "carousel", repo: "carousel", tabs: [("main", Pane(agent: "codex", status: "working"))]),
        ]),
        Machine(id: "m-build", label: "build-box", reachable: true, route: .viaHub, work: [
            Work(label: "carousel", repo: "carousel", tabs: [("index", Pane(title: "Index build", agent: "codex", status: "blocked"))]),
            Work(label: "kingfish", repo: "kingfish", tabs: [("1", Pane(agent: "claude", status: "idle", chat: true))]),
        ]),
        Machine(id: "m-pi", label: "pi-lab", reachable: false, route: nil, work: [
            Work(label: "sensors", tabs: [("1", Pane())]),
        ]),
    ]

    /// The tab and pane commands the pane screen offers (they are submitted and fail: the debug state names the last one).
    private static let capabilities = ["tab.create", "tab.rename", "tab.close", "pane.rename", "pane.close", "pane.split"]

    private let catalogs: [String: CatalogSnapshot]
    private let lock = NSLock()
    private var continuation: AsyncStream<ClientSignal>.Continuation?

    init() {
        var out: [String: CatalogSnapshot] = [:]
        for m in Self.fleet {
            let rt = m.id + "-r"
            var c = CatalogSnapshot(machineId: m.id, stale: !m.reachable,
                                    runtimes: [RuntimeInfo(id: rt, backend: "herdr", sessionName: "default", epoch: "e1", live: m.reachable,
                                                           capabilities: Self.capabilities)],
                                    home: "/Users/example")
            for (wi, w) in m.work.enumerated() {
                let wid = Self.workspaceId(m, wi)
                var tabIds: [String] = []
                for (ti, (label, p)) in w.tabs.enumerated() {
                    let tid = "\(wid)-t\(ti)", pid = "\(tid)-p", xid = "\(tid)-x"
                    tabIds.append(tid)
                    c.tabs.append(TabInfo(id: tid, workspaceId: wid, runtimeId: rt, label: label, order: ti, paneIds: [pid], layout: .pane(pid)))
                    c.panes.append(PaneInfo(id: pid, runtimeId: rt, workspaceId: wid, tabId: tid, title: p.title, content: .terminal(xid)))
                    var t = TerminalInfo(id: xid, runtimeId: rt, label: p.agent ?? "zsh", cwd: "/Users/example/src/\(w.label)",
                                         agentKind: p.agent, status: p.status, paneIds: [pid], workspaceId: wid)
                    if p.chat, let kind = p.agent { t.chatBinding = .bound(conversationId: DemoConversation.id, token: "demo", agentKind: kind, agentName: nil) }
                    c.terminals.append(t)
                }
                c.workspaces.append(WorkspaceInfo(id: wid, runtimeId: rt, label: w.label, order: wi, tabIds: tabIds,
                                                  activeTabId: tabIds.first, branch: w.repo == nil ? nil : "main",
                                                  checkoutPath: "/Users/example/src/\(w.label)", isLinkedWorktree: w.linked,
                                                  repoKey: w.repo))
            }
            out[m.id] = c
        }
        catalogs = out
    }

    private static func workspaceId(_ m: Machine, _ i: Int) -> String { "\(m.id)-w\(i)" }

    // MARK: - The projection

    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        // Rule 4: the saved order first, the others after them in the fleet's order.
        var machines = preferences.machineOrder.compactMap { id in Self.fleet.first { $0.id == id } }
        machines += Self.fleet.filter { m in !machines.contains { $0.id == m.id } }
        // Rule 1: a linked worktree is in its main workspace's project.
        func project(_ m: Machine, _ w: Work) -> String {
            guard w.linked else { return w.label }
            return m.work.first { !$0.linked && $0.repo == w.repo }?.label ?? w.label
        }
        // Rule 2: a project on two machines or more is lifted out of them.
        var on: [String: Set<String>] = [:]
        for m in machines { for w in m.work where !w.home { on[project(m, w), default: []].insert(m.id) } }
        // Rule 2 only while projects are grouped across machines.
        let shared = preferences.groupProjects ? Set(on.filter { $0.value.count > 1 }.keys) : []

        func node(_ m: Machine, _ i: Int) -> SidebarRow {
            let w = m.work[i]
            let wid = Self.workspaceId(m, i)
            let blocked = w.tabs.filter { $0.1.status == "blocked" }.count
            let lead = w.tabs.map(\.1).first { $0.status == "blocked" } ?? w.tabs.map(\.1).first { $0.agent != nil }
            let status = lead?.status.map { SidebarRowStatus(state: $0, attention: $0 == "blocked", terminalId: "\(wid)-t0-x") }
            return SidebarRow(id: "ws:\(wid)", kind: .workspace, title: w.label, machineId: m.id, runtimeId: m.id + "-r", workspaceId: wid,
                              backend: "herdr", reachable: m.reachable, stale: !m.reachable, linkedWorktree: w.linked,
                              attentionCount: blocked, status: status, ownStatus: status, ownAttentionCount: blocked)
        }
        // Rule 3: main workspaces with their linked worktrees as children.
        func groups(_ m: Machine, _ indices: [Int]) -> [SidebarRow] {
            indices.filter { !m.work[$0].linked }.map { i in
                var n = node(m, i)
                n.children = indices.filter { m.work[$0].linked && m.work[$0].repo == m.work[i].repo }.map { node(m, $0) }
                n.attentionCount += n.children.reduce(0) { $0 + $1.attentionCount }
                return n
            }
        }
        let sharedRows = shared.sorted { $0.lowercased() < $1.lowercased() }.map { name in
            SidebarRow(id: "project:\(name)", kind: .project, title: name, children: machines.compactMap { m in
                let ws = m.work.indices.filter { !m.work[$0].home && project(m, m.work[$0]) == name }
                guard !ws.isEmpty else { return nil }
                return SidebarRow(id: "project:\(name)/machine:\(m.id)", kind: .machine, title: m.label, machineId: m.id,
                                  reachable: m.reachable, stale: !m.reachable, children: groups(m, ws))
            })
        }
        let machineRows = machines.map { m in
            let own = m.work.indices.filter { !m.work[$0].home && !shared.contains(project(m, m.work[$0])) }
            var children = groups(m, own)
            // Rule 5: the machine's Home group, first.
            let home = m.work.indices.filter { m.work[$0].home }
            if !home.isEmpty {
                let row = SidebarRow(id: "machine:\(m.id)/home", kind: .home, title: "Home", machineId: m.id,
                                     reachable: m.reachable, stale: !m.reachable, children: home.map { node(m, $0) })
                if preferences.homeFirst { children.insert(row, at: 0) } else { children.append(row) }
            }
            return SidebarRow(id: "machine:\(m.id)", kind: .machine, title: m.label, machineId: m.id, runtimeId: m.id + "-r",
                              backend: "herdr", reachable: m.reachable, stale: !m.reachable, children: children)
        }
        var agents: [SidebarRow] = []
        for m in machines {
            for (wi, w) in m.work.enumerated() {
                for (ti, (label, p)) in w.tabs.enumerated() {
                    guard let kind = p.agent else { continue }
                    let xid = "\(Self.workspaceId(m, wi))-t\(ti)-x"
                    agents.append(SidebarRow(id: "agent:\(xid)", kind: .agent, title: p.title ?? kind, subtitle: "\(w.label) / \(label)",
                                             machineId: m.id, runtimeId: m.id + "-r", terminalId: xid, backend: "herdr",
                                             reachable: m.reachable, stale: !m.reachable,
                                             attentionCount: p.status == "blocked" ? 1 : 0,
                                             status: p.status.map { SidebarRowStatus(state: $0, attention: $0 == "blocked", terminalId: xid) }))
                }
            }
        }
        // Workspace Groups: "Release" kept on studio, members on two machines and one on a machine not in
        // the list; "Lab" kept on pi-lab, which is offline (its last snapshot).
        func member(_ machine: String, _ label: String) -> SidebarRow? {
            guard let m = Self.fleet.first(where: { $0.id == machine }), let i = m.work.firstIndex(where: { $0.label == label }) else { return nil }
            return node(m, i)
        }
        let groups = [
            SidebarGroupRow(id: "group:m-studio/grp-release", groupId: "grp-release", storeMachineId: "m-studio", name: "Release",
                            members: [member("m-studio", "yahui"), member("m-build", "carousel"), member("m-studio", "meadow")].compactMap { $0 },
                            unavailable: 1),
            SidebarGroupRow(id: "group:m-pi/grp-lab", groupId: "grp-lab", storeMachineId: "m-pi", name: "Lab", editable: false, offline: true,
                            members: [member("m-pi", "sensors"), member("m-build", "kingfish")].compactMap { $0 }),
        ]
        return SidebarTree(sharedProjects: sharedRows, machines: machineRows, agents: agents, groups: groups, groupHome: "m-studio")
    }

    // MARK: - ClientAPI

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { c in lock.withLock { continuation = c } } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "demo", connected: true, name: "studio")] }
    func machines() -> [MachineInfo] {
        Self.fleet.map { m in
            MachineInfo(id: m.id, label: m.label, reachable: m.reachable, link: m.reachable ? "online" : "offline",
                        route: m.route, routeAddress: m.route == nil ? nil : "192.168.1.\(m.label.count + 10):7480")
        }
    }
    func discoverySettled() -> Bool { true }
    func forgetMachine(_ machineId: String) {}
    func catalog(machineId: String) -> CatalogSnapshot? { catalogs[machineId] }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}

    struct Unavailable: Error {}
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        throw Unavailable()
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { throw Unavailable() }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo { throw Unavailable() }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16) async throws -> any TerminalViewHandle { throw Unavailable() }
    func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        guard conversationId == DemoConversation.id else { throw Unavailable() }
        return DemoConversation()
    }
    func shutdown() { lock.withLock { continuation?.finish(); continuation = nil } }
}
#endif
