#if DEBUG
import AppState
import Foundation

/// A synthetic fleet for the performance runs (debug builds,
/// `--perf-fleet=MACHINES,WORKSPACES,PANES[,AGENT_EVERY][,marks]`): machines,
/// workspaces with two tabs each, panes with one terminal each, every
/// AGENT_EVERY-th terminal an agent. With `marks` (two machines or more), the
/// rows' marks as the library gives them: each workspace a hue; the first
/// machine's home folder holds its home workspace `~` (the machine's Home row,
/// the others under it) and two more; `carousel` is on the first two machines
/// (one project while projects are grouped, led by the first machine's
/// workspace's hue). No backend: the catalogs and the
/// sidebar projection are built here, agents change status on `churn`, and
/// terminal views stream output on `stream`. Splits, closes and ratios
/// change the catalog as Herdr would, so the shell reacts as it does live.
final class PerfFleetClient: ClientAPI, @unchecked Sendable {
    struct Spec {
        var machines = 10, workspaces = 200, panes = 500, agentEvery = 3
        var marks = false

        init(_ text: String) {
            marks = text.split(separator: ",").contains("marks")
            let n = text.split(separator: ",").compactMap { Int($0) }
            if n.count > 0 { machines = max(1, n[0]) }
            if n.count > 1 { workspaces = max(machines, n[1]) }
            if n.count > 2 { panes = max(2 * workspaces, n[2]) }
            if n.count > 3 { agentEvery = max(1, n[3]) }
        }
    }

    private let lock = NSLock()
    private var catalogs: [String: CatalogSnapshot] = [:]
    private var machineList: [MachineInfo] = []
    private var tree = SidebarTree()
    private let marks: Bool
    /// With `marks`: each workspace's hue, the home folder's workspaces, the project's (machine, workspace) pairs.
    private var hues: [String: Int] = [:]
    private var homes: [String: [String]] = [:]
    private var project: [(String, String)] = []
    private var continuation: AsyncStream<ClientSignal>.Continuation?
    /// Agent terminals: (machine, terminal id).
    private var agents: [(String, String)] = []
    private var revision = 1
    private var nextId = 1
    private var rng: UInt64 = 0x9E37_79B9_7F4A_7C15
    private var churnTimer: DispatchSourceTimer?
    private var views: [PerfView] = []
    /// Status changes applied (the driver reads it).
    private(set) var changes = 0
    static let states = ["working", "idle", "working", "blocked", "done", "idle"]
    static let capabilities = ["tab.create", "tab.rename", "tab.move", "tab.close", "pane.split", "pane.close",
                               "layout.set_ratio", "workspace.rename", "workspace.move", "workspace.close", "pane.rename"]

    init(spec: Spec) {
        marks = spec.marks && spec.machines > 1
        let perMachine = spec.workspaces / spec.machines
        var extra = spec.panes - 2 * perMachine * spec.machines
        var pane = 0
        for mi in 0..<spec.machines {
            let m = "m\(mi)", rt = "\(m)-r"
            machineList.append(MachineInfo(id: m, label: "machine-\(mi)", reachable: true, link: "online"))
            var c = CatalogSnapshot(machineId: m, runtimes: [RuntimeInfo(id: rt, backend: "herdr", sessionName: "default",
                                                                          epoch: "e1", live: true, capabilities: Self.capabilities)])
            for wi in 0..<perMachine {
                let w = "\(m)-w\(wi)"
                var tabIds: [String] = []
                for ti in 0..<2 {
                    let t = "\(w)-t\(ti)"
                    tabIds.append(t)
                    let count = ti == 0 && extra > 0 ? 2 : 1
                    if count == 2 { extra -= 1 }
                    var ids: [String] = []
                    for pi in 0..<count {
                        let p = "\(t)-p\(pi)", x = "\(p)-x"
                        ids.append(p)
                        c.panes.append(PaneInfo(id: p, runtimeId: rt, workspaceId: w, tabId: t, content: .terminal(x)))
                        let agent = pane % spec.agentEvery == 0
                        let kind = ["claude", "codex", "opencode"][pane % 3]
                        c.terminals.append(TerminalInfo(id: x, runtimeId: rt, label: agent ? kind : "zsh", cwd: "/Users/example/src/workspace-project-\(wi)",
                                                        agentKind: agent ? kind : nil, status: agent ? "idle" : nil, paneIds: [p],
                                                        workspaceId: w))
                        if agent { agents.append((m, x)) }
                        pane += 1
                    }
                    let layout: LayoutTree = ids.count == 2 ? .split(.horizontal, ratio: 0.5, first: .pane(ids[0]), second: .pane(ids[1])) : .pane(ids[0])
                    c.tabs.append(TabInfo(id: t, workspaceId: w, runtimeId: rt, label: ti == 0 ? "main" : "logs", order: ti, paneIds: ids, layout: layout))
                }
                c.workspaces.append(WorkspaceInfo(id: w, runtimeId: rt, label: "workspace-project-\(mi)-\(wi)", order: wi, tabIds: tabIds,
                                                  activeTabId: tabIds[0], branch: "main", checkoutPath: "/Users/example/project-\(wi)"))
                if marks { hues[w] = (mi * 97 + wi * 47) % 360 }
            }
            if marks && mi < 2 {
                var order = perMachine
                func add(_ id: String, _ label: String, _ path: String, hue: Int) {
                    let t = "\(id)-t0", p = "\(t)-p0"
                    c.panes.append(PaneInfo(id: p, runtimeId: rt, workspaceId: id, tabId: t, content: .terminal("\(p)-x")))
                    c.terminals.append(TerminalInfo(id: "\(p)-x", runtimeId: rt, label: "zsh", cwd: path, paneIds: [p], workspaceId: id))
                    c.tabs.append(TabInfo(id: t, workspaceId: id, runtimeId: rt, label: "main", order: 0, paneIds: [p], layout: .pane(p)))
                    c.workspaces.append(WorkspaceInfo(id: id, runtimeId: rt, label: label, order: order, tabIds: [t], activeTabId: t,
                                                      checkoutPath: path))
                    hues[id] = hue
                    order += 1
                }
                add("\(m)-carousel", "carousel", "/Users/example/carousel", hue: mi == 0 ? 330 : 55)
                project.append((m, "\(m)-carousel"))
                if mi == 0 {
                    for (id, label, hue) in [("home", "~", 200), ("notes", "notes", 95), ("scratch", "scratch", 20)] {
                        add("\(m)-\(id)", label, "/Users/example", hue: hue)
                        homes[m, default: []].append("\(m)-\(id)")
                    }
                }
            }
            catalogs[m] = c
        }
        rebuildTree(groupProjects: false)
    }

    // MARK: - The sidebar projection (what the library computes from the catalogs)

    /// With `marks`, the shape the library gives (`sidebar.rs` rules 5, 9 and 10): the Home row first, the project
    /// lifted out of its machines while projects are grouped.
    private func rebuildTree(groupProjects: Bool) {
        var machines: [SidebarRow] = [], agentRows: [SidebarRow] = []
        let lifted = groupProjects ? Set(project.map(\.1)) : []
        var projectMachines: [SidebarRow] = []
        for m in machineList {
            guard let c = catalogs[m.id] else { continue }
            let rt = c.runtimes.first?.id
            var rows: [SidebarRow] = []
            let home = homes[m.id] ?? []
            for w in c.workspaces {
                let terms = c.terminals.filter { $0.workspaceId == w.id && $0.agentKind != nil }
                let blocked = terms.filter { $0.status == "blocked" }.count
                let top = terms.max { Self.rank($0.status) < Self.rank($1.status) }
                let row = SidebarRow(id: "n-\(w.id)", kind: .workspace, title: w.label, machineId: m.id, runtimeId: rt, workspaceId: w.id,
                                     backend: "herdr", attentionCount: blocked,
                                     status: top.map { SidebarRowStatus(state: $0.status ?? "idle", attention: $0.status == "blocked", terminalId: $0.id) },
                                     hue: hues[w.id])
                if lifted.contains(w.id) {
                    projectMachines.append(SidebarRow(id: "project:carousel/\(m.id)", kind: .machine, title: m.label, machineId: m.id,
                                                      backend: "herdr", children: [row]))
                } else if !home.contains(w.id) {
                    rows.append(row)
                }
                for t in terms {
                    agentRows.append(SidebarRow(id: "a-\(m.id)-\(t.id)", kind: .agent, title: t.label, subtitle: w.label, machineId: m.id,
                                                runtimeId: rt, workspaceId: w.id, terminalId: t.id, backend: "herdr",
                                                attentionCount: t.status == "blocked" ? 1 : 0,
                                                status: SidebarRowStatus(state: t.status ?? "idle", attention: t.status == "blocked", terminalId: t.id)))
                }
            }
            if let first = home.first, let w = c.workspace(first) {
                // Rule 10: the home workspace `~` is the Home row, the other home-folder workspaces under it.
                let kids = home.dropFirst().compactMap { c.workspace($0) }.map {
                    SidebarRow(id: "n-\($0.id)", kind: .workspace, title: $0.label, machineId: m.id, runtimeId: rt, workspaceId: $0.id,
                               backend: "herdr", hue: hues[$0.id])
                }
                rows.insert(SidebarRow(id: "machine:\(m.id)/home/\(rt ?? "")", kind: .workspace, title: "Home", machineId: m.id, runtimeId: rt,
                                       workspaceId: w.id, backend: "herdr", children: kids, hue: hues[w.id], home: true), at: 0)
            }
            machines.append(SidebarRow(id: "n-\(m.id)", kind: .machine, title: m.label, machineId: m.id, backend: "herdr", children: rows))
        }
        // Rule 9: the project carries its first main workspace's hue.
        let projects = projectMachines.isEmpty ? [] : [SidebarRow(id: "project:carousel", kind: .project, title: "carousel",
                                                                  children: projectMachines, hue: projectMachines.first?.children.first?.hue)]
        tree = SidebarTree(sharedProjects: projects, machines: machines, agents: agentRows)
    }

    private static func rank(_ s: String?) -> Int {
        switch s { case "blocked": 4; case "working": 3; case "done": 2; case "idle": 1; default: 0 }
    }

    /// One agent's status changes: its catalog and its two sidebar rows (its workspace's, its own).
    private func changeOne(exclude: String? = nil, only: String? = nil) -> String {
        rng = rng &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
        let pool = agents.filter { $0.0 != exclude && (only == nil || $0.0 == only) }
        guard !pool.isEmpty else { return "" }
        let (m, tid) = pool[Int((rng >> 33) % UInt64(pool.count))]
        guard var c = catalogs[m], let i = c.terminals.firstIndex(where: { $0.id == tid }) else { return m }
        let next = Self.states[Int((rng >> 17) % UInt64(Self.states.count))]
        c.terminals[i].status = next
        revision += 1
        c.revision = "\(revision)"
        catalogs[m] = c
        changes += 1
        let w = c.terminals[i].workspaceId
        // Rebuild only the rows the change touches.
        if let mi = tree.machines.firstIndex(where: { $0.machineId == m }),
           let ri = tree.machines[mi].children.firstIndex(where: { $0.workspaceId == w }) {
            let terms = c.terminals.filter { $0.workspaceId == w && $0.agentKind != nil }
            let top = terms.max { Self.rank($0.status) < Self.rank($1.status) }
            tree.machines[mi].children[ri].attentionCount = terms.filter { $0.status == "blocked" }.count
            tree.machines[mi].children[ri].status = top.map { SidebarRowStatus(state: $0.status ?? "idle", attention: $0.status == "blocked", terminalId: $0.id) }
        }
        if let ai = tree.agents.firstIndex(where: { $0.id == "a-\(m)-\(tid)" }) {
            tree.agents[ai].status = SidebarRowStatus(state: next, attention: next == "blocked", terminalId: tid)
            tree.agents[ai].attentionCount = next == "blocked" ? 1 : 0
        }
        return m
    }

    // MARK: - Driver

    /// `rate` status changes per second (0 stops), on a background queue as the library's would arrive.
    func churn(rate: Double, exclude: String? = nil) {
        lock.withLock {
            churnTimer?.cancel()
            churnTimer = nil
            guard rate > 0 else { return }
            let t = DispatchSource.makeTimerSource(queue: .global(qos: .userInitiated))
            t.schedule(deadline: .now(), repeating: 1 / rate)
            t.setEventHandler { [weak self] in
                guard let self else { return }
                let m = self.lock.withLock { self.changeOne(exclude: exclude) }
                self.continuation?.yield(.catalogs([m]))
            }
            churnTimer = t
            t.resume()
        }
    }

    /// `count` status changes at once (one signal per machine touched).
    func burst(_ count: Int, machine: String? = nil) {
        let touched = lock.withLock { Set((0..<count).map { _ in changeOne(only: machine) }) }
        continuation?.yield(.catalogs(Array(touched)))
    }

    var changeCount: Int { lock.withLock { changes } }

    /// Every open view streams `linesPerSecond` lines of output (0 stops).
    func stream(linesPerSecond: Double) {
        let vs = lock.withLock { views }
        for v in vs { v.stream(linesPerSecond: linesPerSecond) }
    }

    // MARK: - ClientAPI

    func signals() -> AsyncStream<ClientSignal> {
        AsyncStream { c in lock.withLock { continuation = c } }
    }

    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "perf", connected: true)] }
    func machines() -> [MachineInfo] { lock.withLock { machineList } }
    func discoverySettled() -> Bool { true }
    /// A copy in new storage, as every value the library hands over is (decoded per read):
    /// equal values from two reads are not the same memory.
    private static func fresh(_ s: String) -> String { String(decoding: Array(s.utf8), as: UTF8.self) }
    private static func fresh(_ s: String?) -> String? { s.map { fresh($0) } }

    private static func fresh(_ r: SidebarRow) -> SidebarRow {
        var r = r
        r.id = fresh(r.id); r.title = fresh(r.title); r.subtitle = fresh(r.subtitle)
        r.machineId = fresh(r.machineId); r.workspaceId = fresh(r.workspaceId); r.terminalId = fresh(r.terminalId)
        r.children = r.children.map { fresh($0) }
        return r
    }

    func catalog(machineId: String) -> CatalogSnapshot? {
        PerfProbe.interval("fleet.catalog") { makeCatalog(machineId) }
    }

    private func makeCatalog(_ machineId: String) -> CatalogSnapshot? {
        guard var c = lock.withLock({ catalogs[machineId] }) else { return nil }
        c.workspaces = c.workspaces.map { var w = $0; w.id = Self.fresh(w.id); w.label = Self.fresh(w.label); w.checkoutPath = Self.fresh(w.checkoutPath); return w }
        c.tabs = c.tabs.map { var t = $0; t.id = Self.fresh(t.id); t.label = Self.fresh(t.label); return t }
        c.terminals = c.terminals.map { var t = $0; t.label = Self.fresh(t.label); t.cwd = Self.fresh(t.cwd); return t }
        return c
    }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}

    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        PerfProbe.interval("fleet.sidebar") { makeSidebar(preferences) }
    }

    private func makeSidebar(_ preferences: SidebarPreferences) -> SidebarTree {
        lock.withLock {
            if marks { rebuildTree(groupProjects: preferences.groupProjects) }
            var t = tree
            t.machines = t.machines.map { Self.fresh($0) }
            t.agents = t.agents.map { Self.fresh($0) }
            if !preferences.collapsed.isEmpty {
                let collapsed = Set(preferences.collapsed)
                for i in t.sharedProjects.indices { t.sharedProjects[i].collapsed = collapsed.contains(t.sharedProjects[i].id) }
                for i in t.machines.indices {
                    t.machines[i].collapsed = collapsed.contains(t.machines[i].id)
                    for j in t.machines[i].children.indices where collapsed.contains(t.machines[i].children[j].id) {
                        t.machines[i].children[j].collapsed = true
                    }
                }
            }
            return t
        }
    }

    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any] ?? [:]
        let result: String? = lock.withLock {
            guard var c = catalogs[machineId] else { return nil }
            var out: String? = "{}"
            switch kind {
            case "pane.split":
                guard let p = input["pane_id"] as? String, let pane = c.pane(p), let ti = c.tabs.firstIndex(where: { $0.id == pane.tabId }),
                      let layout = c.tabs[ti].layout else { return nil }
                let id = "\(pane.tabId)-n\(nextId)"
                nextId += 1
                let axis: SplitAxis = (input["direction"] as? String) == "down" ? .vertical : .horizontal
                c.tabs[ti].layout = Self.replacing(p, in: layout, with: .split(axis, ratio: 0.5, first: .pane(p), second: .pane(id)))
                c.tabs[ti].paneIds.append(id)
                c.panes.append(PaneInfo(id: id, runtimeId: pane.runtimeId, workspaceId: pane.workspaceId, tabId: pane.tabId, content: .terminal("\(id)-x")))
                c.terminals.append(TerminalInfo(id: "\(id)-x", runtimeId: pane.runtimeId, label: "zsh", paneIds: [id], workspaceId: pane.workspaceId))
                out = #"{"pane_id":"\#(id)"}"#
            case "pane.close":
                guard let p = input["pane_id"] as? String, let pane = c.pane(p), let ti = c.tabs.firstIndex(where: { $0.id == pane.tabId }),
                      let layout = c.tabs[ti].layout, let rest = Self.removing(p, from: layout) else { return nil }
                c.tabs[ti].layout = rest
                c.tabs[ti].paneIds.removeAll { $0 == p }
                c.panes.removeAll { $0.id == p }
                c.terminals.removeAll { $0.paneIds == [p] }
            case "layout.set_ratio":
                guard let t = input["tab_id"] as? String, let ti = c.tabs.firstIndex(where: { $0.id == t }), let layout = c.tabs[ti].layout,
                      let ratio = input["ratio"] as? Double else { return nil }
                let path = (input["path"] as? [String] ?? []).compactMap(SplitStep.init(rawValue:))
                c.tabs[ti].layout = layout.settingRatio(ratio, at: path)
            default:
                out = "{}"
            }
            revision += 1
            c.revision = "\(revision)"
            catalogs[machineId] = c
            return out
        }
        guard let result else {
            return SubmitOutcome(commandId: "perf-\(UUID().uuidString)", status: .rejected, errorCode: "invalid", errorMessage: "perf fleet")
        }
        continuation?.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "perf-\(UUID().uuidString)", status: .accepted, resultJSON: result)
    }

    private static func replacing(_ id: String, in tree: LayoutTree, with new: LayoutTree) -> LayoutTree {
        switch tree {
        case .pane(let p): p == id ? new : tree
        case let .split(a, r, f, s): .split(a, ratio: r, first: replacing(id, in: f, with: new), second: replacing(id, in: s, with: new))
        }
    }

    private static func removing(_ id: String, from tree: LayoutTree) -> LayoutTree? {
        switch tree {
        case .pane(let p): return p == id ? nil : tree
        case let .split(a, r, f, s):
            let f2 = removing(id, from: f), s2 = removing(id, from: s)
            guard let f2 else { return s2 }
            guard let s2 else { return f2 }
            return .split(a, ratio: r, first: f2, second: s2)
        }
    }

    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }

    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
        CommandRecordInfo(id: commandId, kind: "", state: .submitted)
    }

    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        let members: [String] = lock.withLock {
            guard let c = catalogs[machineId], let t = c.tab(tabId) else { return [] }
            return t.paneIds.compactMap { c.pane($0)?.terminalId }
        }
        let v = PerfView(terminals: members, cols: Int(cols), rows: Int(rows))
        lock.withLock {
            views.removeAll { $0.closed }
            views.append(v)
        }
        return v
    }

    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        let v = PerfView(terminals: [terminalId], cols: Int(cols), rows: Int(rows))
        lock.withLock {
            views.removeAll { $0.closed }
            views.append(v)
        }
        return v
    }

    func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        throw ChatSendError(code: "not_supported", message: "perf fleet")
    }

    func shutdown() {
        churn(rate: 0)
        continuation?.finish()
    }
}

/// A view whose terminals show a prompt, and stream numbered lines while asked.
final class PerfView: TerminalViewHandle, @unchecked Sendable {
    private let lock = NSLock()
    private let terminals: [String]
    private var cols: Int, rows: Int
    private var pending: [ViewEventValue] = []
    private var waiter: CheckedContinuation<[ViewEventValue]?, Never>?
    private(set) var closed = false
    private var timer: DispatchSourceTimer?
    private var line = 0
    private var item: UInt64 = 0
    /// Bytes fed so far (the driver reads it).
    private(set) var bytes = 0

    init(terminals: [String], cols: Int, rows: Int) {
        self.terminals = terminals
        self.cols = cols; self.rows = rows
        let prompt = Data("\u{1b}[2J\u{1b}[H$ ".utf8)
        pending = terminals.map { .output(terminalId: $0, full: true, cols: nil, rows: nil, data: prompt) }
    }

    func describe() -> ViewDescription {
        ViewDescription(viewId: "perf", mode: .stream, members: terminals.map { ViewMemberSize(terminalId: $0) }, visibility: true)
    }

    private func push(_ e: [ViewEventValue]) {
        lock.lock()
        guard !closed else { lock.unlock(); return }
        pending.append(contentsOf: e)
        guard let w = waiter else { lock.unlock(); return }
        waiter = nil
        let out = pending
        pending = []
        lock.unlock()
        w.resume(returning: out)
    }

    func nextEvents() async -> [ViewEventValue]? {
        await withCheckedContinuation { (c: CheckedContinuation<[ViewEventValue]?, Never>) in
            lock.lock()
            if closed { lock.unlock(); c.resume(returning: nil); return }
            if !pending.isEmpty {
                let out = pending
                pending = []
                lock.unlock()
                c.resume(returning: out)
                return
            }
            waiter = c
            lock.unlock()
        }
    }

    func stream(linesPerSecond: Double) {
        lock.withLock {
            timer?.cancel()
            timer = nil
            guard linesPerSecond > 0, !closed else { return }
            // Batches of lines every 10 ms, as a busy program's output arrives.
            let perTick = max(1, Int(linesPerSecond / 100))
            let t = DispatchSource.makeTimerSource(queue: .global(qos: .userInitiated))
            t.schedule(deadline: .now(), repeating: .milliseconds(10))
            t.setEventHandler { [weak self] in self?.tick(perTick) }
            timer = t
            t.resume()
        }
    }

    private func tick(_ n: Int) {
        var out: [ViewEventValue] = []
        lock.withLock {
            for tid in terminals {
                var s = ""
                for _ in 0..<n {
                    line += 1
                    s += "\u{1b}[32m\(line)\u{1b}[0m compiling module_\(line % 97) ... ok (\(line % 13) ms)\r\n"
                }
                bytes += s.utf8.count
                out.append(.output(terminalId: tid, full: false, cols: nil, rows: nil, data: Data(s.utf8)))
            }
        }
        push(out)
    }

    func close() async {
        let w: CheckedContinuation<[ViewEventValue]?, Never>? = lock.withLock {
            closed = true
            timer?.cancel()
            timer = nil
            defer { waiter = nil }
            return waiter
        }
        w?.resume(returning: nil)
    }

    private func next() -> UInt64 { lock.withLock { item += 1; return item } }
    func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64 { next() }
    func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64 {
        // Echo, as a shell would.
        push([.output(terminalId: terminalId, full: false, cols: nil, rows: nil, data: Data(text.utf8))])
        return next()
    }
    func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { next() }
    func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 {
        push([.output(terminalId: terminalId, full: false, cols: nil, rows: nil, data: data)])
        return next()
    }
    func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { next() }
    func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64 { next() }
    func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64 { next() }
    func enqueueResize(cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) throws(ViewInputError) -> UInt64 {
        lock.withLock { self.cols = Int(cols); self.rows = Int(rows) }
        PerfCounters.resizes += 1
        return next()
    }
    func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64 { next() }
    func setTheme(_ theme: TerminalThemeValue) async {}
}

/// Counts the driver reads besides the view bodies.
enum PerfCounters {
    nonisolated(unsafe) static var resizes = 0
}
#endif
