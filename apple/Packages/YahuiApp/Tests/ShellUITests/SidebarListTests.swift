#if os(macOS)
import AppKit
import AppState
import DesignSystem
import PaneLayout
import SwiftUI
import TerminalKit
import Testing
@testable import ShellUI

/// The suites that host the shell's views in a window, one at a time: every shell window records its
/// frames into the shared `DebugFrames` (while `recordsAll`), so two at once read each other's.
@Suite(.serialized) @MainActor enum ShellWindowSuites {}

extension ShellWindowSuites {
/// The sidebar hosted in a window as the app shows it, through the tree changes that broke it
/// (macOS 27.2.1): SwiftUI's outline list (`List`, an `NSOutlineView`) raised
/// inside its row updates there and drew rows over rows, blank rows and stale rows. The sidebar
/// draws its own lines now: no table or outline view in it, and after every change
/// each row shown is drawn exactly once, in order, without overlapping another.
@Suite("Sidebar list", .serialized) @MainActor
struct SidebarListTests {
    final class Stub: ClientAPI, @unchecked Sendable {
        let lock = NSLock()
        var tree: SidebarTree
        /// The machines' catalogs (none by default).
        var catalogs: [String: CatalogSnapshot] = [:]
        var offline: Set<String> = []
        /// The machines listed (their ids are their labels).
        var machineIds = ["A", "B"]
        func setOffline(_ id: String, _ value: Bool) {
            lock.withLock { if value { offline.insert(id) } else { offline.remove(id) } }
            continuation?.yield(.machines)
        }
        private var continuation: AsyncStream<ClientSignal>.Continuation?
        init(_ tree: SidebarTree) { self.tree = tree }

        func set(_ t: SidebarTree) {
            lock.withLock { tree = t }
            continuation?.yield(.lagged)
        }
        func signals() -> AsyncStream<ClientSignal> { AsyncStream { c in lock.withLock { continuation = c } } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] {
            lock.withLock {
                machineIds.map { MachineInfo(id: $0, label: $0, reachable: !offline.contains($0), link: offline.contains($0) ? "reconnecting" : "online") }
            }
        }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? { lock.withLock { catalogs[machineId] } }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree {
            var t = lock.withLock { tree }
            func mark(_ r: inout SidebarRow) {
                r.collapsed = preferences.collapsed.contains(r.id)
                for i in r.children.indices { mark(&r.children[i]) }
            }
            for i in t.machines.indices { mark(&t.machines[i]) }
            for i in t.sharedProjects.indices { mark(&t.sharedProjects[i]) }
            return t
        }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
            CommandRecordInfo(id: commandId, kind: "", state: .accepted)
        }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func shutdown() {}
    }

    static let runtime: GhosttyRuntime? = try? GhosttyRuntime()

    static func ws(_ id: String, _ m: String, linked: Bool = false, children: [SidebarRow] = []) -> SidebarRow {
        SidebarRow(id: "workspace:\(id)", kind: .workspace, title: "ws \(id)", machineId: m, runtimeId: "rt-\(m)", workspaceId: id,
                   linkedWorktree: linked, children: children)
    }

    static func agent(_ t: String, _ state: String = "idle") -> SidebarRow {
        SidebarRow(id: "agent:\(t)", kind: .agent, title: "agent \(t)", subtitle: "ws / 1", machineId: "A", terminalId: t,
                   status: SidebarRowStatus(state: state, attention: state == "blocked", terminalId: t))
    }

    /// Two machines: A with Home, a repository with worktrees and plain workspaces; B with two; three agents.
    static func tree(worktrees: Int = 3, agents: [SidebarRow] = [agent("t1"), agent("t2"), agent("t3")]) -> SidebarTree {
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "Mac A", machineId: "A", children: [
            SidebarRow(id: "machine:A/home", kind: .home, title: "Home", machineId: "A", children: [ws("h1", "A"), ws("h2", "A")]),
            ws("meadow", "A", children: (0..<worktrees).map { ws("wt\($0)", "A", linked: true) }),
            ws("support", "A"), ws("docs", "A"),
        ])
        let b = SidebarRow(id: "machine:B", kind: .machine, title: "Mac B", machineId: "B", children: [ws("b1", "B"), ws("b2", "B")])
        return SidebarTree(machines: [a, b], agents: agents)
    }

    /// Lets the main actor run for `seconds`: the model's flushes are tasks on it. A run loop spun
    /// inside the test never runs them (the test is itself a job on the main queue), so the stub's
    /// tree never reached the model and the list stayed empty.
    private func pump(_ seconds: Double = 0.3) async {
        try? await Task.sleep(for: .seconds(seconds))
    }

    private func host(_ stub: Stub) async throws -> (NSWindow, AppModel) {
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        DebugFrames.recordsAll = true
        let model = AppModel(storage: MemoryStorage())
        model.attach(stub)
        for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { await pump(0.05) }
        try #require(!model.sidebar.shape.machines.isEmpty, "the stub's tree reached the model")
        let shell = Shell(model: model, runtime: runtime)
        let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 900)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 900), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: root)
        window.orderFront(nil)
        await pump(0.6)
        return (window, model)
    }

    /// The rows All shows, in order: the tree depth first, without the rows below a collapsed one. No agent's row:
    /// those are Needs You's.
    private func visibleRows(_ model: AppModel) -> [String] {
        let collapsed = Set(model.sidebar.preferences.collapsed)
        var out: [String] = []
        func walk(_ r: SidebarRow) {
            out.append(r.id)
            if !collapsed.contains(r.id) { r.children.forEach(walk) }
        }
        let t = model.sidebar.shape
        t.sharedProjects.forEach(walk)
        t.machines.forEach(walk)
        return out
    }

    /// Every row the model shows is drawn once, in its order, none over another; no row that is
    /// not shown keeps a frame. Returns what differs, empty when nothing does.
    private func drawnMismatches(_ model: AppModel) -> [String] {
        let rows = visibleRows(model)
        let frames = DebugFrames.shared.frames.filter { $0.key.hasPrefix("row:") }
        var out: [String] = []
        let drawn = rows.compactMap { id in frames["row:\(id)"].map { (id, $0) } }
        if drawn.count != rows.count { out.append("drawn \(drawn.count) of \(rows.count) rows: missing \(rows.filter { frames["row:\($0)"] == nil })") }
        let stale = frames.keys.filter { !rows.contains(String($0.dropFirst(4))) }
        if !stale.isEmpty { out.append("frames of rows not shown: \(stale.sorted())") }
        for (a, b) in zip(drawn, drawn.dropFirst()) where a.1.maxY > b.1.minY + 0.5 {
            out.append("\(a.0) \(a.1) overlaps or follows \(b.0) \(b.1)")
        }
        return out
    }

    /// The pictures of the machines' headers, light and dark, when `YAHUI_SIDEBAR_SHOTS_DIR` is set: a project on two
    /// machines, machine A with two runtimes, machine C offline; then machine B's header closed; then a pane of A
    /// carried (the other machines' headers dimmed).
    @Test func shots() async throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_SIDEBAR_SHOTS_DIR"], !dir.isEmpty else { return }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        func w(_ id: String, _ m: String, rt: String, _ title: String, linked: Bool = false, branch: String? = nil) -> SidebarRow {
            SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, subtitle: branch, machineId: m, runtimeId: rt, workspaceId: id,
                       linkedWorktree: linked)
        }
        var blocked = w("a2", "A", rt: "rt-A", "meadow", linked: true, branch: "fix-tests")
        blocked.status = SidebarRowStatus(state: "blocked", attention: true, terminalId: "t9")
        blocked.ownStatus = blocked.status
        blocked.attentionCount = 1
        blocked.ownAttentionCount = 1
        var projectA = SidebarRow(id: "project:meadow/machine:A", kind: .machine, title: "machine-a", machineId: "A",
                                  children: [w("a1", "A", rt: "rt-A", "meadow"), blocked])
        projectA.status = blocked.status
        projectA.attentionCount = 1
        let projectB = SidebarRow(id: "project:meadow/machine:B", kind: .machine, title: "machine-b", machineId: "B",
                                  children: [w("b1", "B", rt: "rt-B", "meadow")])
        var project = SidebarRow(id: "project:meadow", kind: .project, title: "meadow", children: [projectA, projectB])
        project.status = blocked.status
        project.attentionCount = 1
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "machine-a", machineId: "A", children: [
            SidebarRow(id: "machine:A/home/rt-A", kind: .home, title: "Home", machineId: "A", runtimeId: "rt-A", children: [w("h1", "A", rt: "rt-A", "~")]),
            w("a3", "A", rt: "rt-A", "support"), w("a4", "A", rt: "rt-core", "notes"),
        ], runtimes: [SidebarRow(id: "machine:A#rt-A", kind: .machine, title: "machine-a", machineId: "A", runtimeId: "rt-A"),
                      SidebarRow(id: "machine:A#rt-core", kind: .machine, title: "machine-a", machineId: "A", runtimeId: "rt-core")])
        let b = SidebarRow(id: "machine:B", kind: .machine, title: "machine-b", machineId: "B",
                           children: [w("b2", "B", rt: "rt-B", "docs"), w("b3", "B", rt: "rt-B", "release")])
        let c = SidebarRow(id: "machine:C", kind: .machine, title: "machine-c", machineId: "C", reachable: false, stale: true,
                           children: [w("c1", "C", rt: "rt-C", "archive")])
        let stub = Stub(SidebarTree(sharedProjects: [project], machines: [a, b, c], agents: [Self.agent("t1")]))
        stub.machineIds = ["A", "B", "C"]
        stub.offline = ["C"]
        stub.catalogs = ["A": CatalogSnapshot(machineId: "A", runtimes: [RuntimeInfo(id: "rt-A", backend: "herdr", sessionName: "default"),
                                                                       RuntimeInfo(id: "rt-core", backend: "herdr-core", sessionName: "default")])]
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            DebugFrames.recordsAll = true
            let model = AppModel(storage: MemoryStorage())
            model.preferences.groupProjects = true
            model.attach(stub)
            for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { await pump(0.05) }
            let theme = Theme.system(for: dark ? .dark : .light)
            let shell = Shell(model: model, runtime: runtime)
            let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 860)
                .background(theme.color(.nativeCanvas))
                .environment(\.theme, theme)
                .environment(\.colorScheme, theme.appearance.colorScheme)
            let hosting = NSHostingView(rootView: root)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 860), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFront(nil)
            defer { window.close() }
            await pump(0.8)
            try save(hosting, to: "\(dir)/open-\(mode).png")
            model.sidebar.setCollapsed("project:meadow/machine:B", true)
            model.sidebar.setCollapsed("machine:B", true)
            await pump(0.6)
            try save(hosting, to: "\(dir)/folded-\(mode).png")
            model.sidebar.setCollapsed("project:meadow/machine:B", false)
            model.sidebar.setCollapsed("machine:B", false)
            model.window.carriedPane = WindowState.CarriedPane(machineId: "A", paneId: "p1")
            await pump(1.2)
            try save(hosting, to: "\(dir)/carried-\(mode).png")
            model.window.carriedPane = nil
        }
    }

    /// The workspaces' colour blocks, light and dark, when `YAHUI_SIDEBAR_SHOTS_DIR` is set: a dozen rows with the hues
    /// a source gives them in turn, a linked worktree with its own, a workspace from an older source (the folder), and
    /// an offline machine's row (dimmed).
    @Test func tintShots() async throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_SIDEBAR_SHOTS_DIR"], !dir.isEmpty else { return }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        func w(_ id: String, _ m: String, _ title: String, hue: Int?, linked: Bool = false, branch: String? = nil,
               reachable: Bool = true, children: [SidebarRow] = []) -> SidebarRow {
            SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, subtitle: branch, machineId: m, runtimeId: "rt-\(m)",
                       workspaceId: id, reachable: reachable, stale: !reachable, linkedWorktree: linked, children: children, hue: hue)
        }
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "machine-a", machineId: "A", children: [
            w("a1", "A", "meadow", hue: 5, children: [w("a2", "A", "meadow-fix", hue: 185, linked: true, branch: "fix-tests")]),
            w("a3", "A", "support", hue: 35), w("a4", "A", "notes", hue: 215), w("a5", "A", "harbor", hue: 65),
            w("a6", "A", "lantern", hue: 245), w("a7", "A", "orchard", hue: 95), w("a8", "A", "quarry", hue: 275),
            w("a9", "A", "ribbon", hue: 125), w("a10", "A", "summit", hue: 305), w("a11", "A", "tundra", hue: 155),
            w("a12", "A", "willow", hue: 335),
        ])
        let b = SidebarRow(id: "machine:B", kind: .machine, title: "machine-b", machineId: "B",
                           children: [w("b1", "B", "docs", hue: nil), w("b2", "B", "release", hue: 5)])
        let c = SidebarRow(id: "machine:C", kind: .machine, title: "machine-c", machineId: "C", reachable: false, stale: true,
                           // An offline machine's rows are unreachable too, as the library sends them.
                           children: [w("c1", "C", "archive", hue: 185, reachable: false), w("c2", "C", "drafts", hue: nil, reachable: false)])
        let stub = Stub(SidebarTree(machines: [a, b, c]))
        stub.machineIds = ["A", "B", "C"]
        stub.offline = ["C"]
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            DebugFrames.recordsAll = true
            let model = AppModel(storage: MemoryStorage())
            model.attach(stub)
            for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { await pump(0.05) }
            let theme = Theme.system(for: dark ? .dark : .light)
            let shell = Shell(model: model, runtime: runtime)
            let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 760)
                .background(theme.color(.nativeCanvas))
                .environment(\.theme, theme)
                .environment(\.colorScheme, theme.appearance.colorScheme)
            let hosting = NSHostingView(rootView: root)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 760), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFront(nil)
            defer { window.close() }
            await pump(0.8)
            #expect(DebugFrames.shared.frames["workspace-block:meadow-fix"] != nil, "the worktree's own block")
            #expect(DebugFrames.shared.frames["workspace-block:docs"] == nil, "an older source's workspace keeps the folder")
            #expect(DebugFrames.shared.frames["workspace-block:archive"] != nil, "an offline machine's row keeps its block, dimmed")
            try save(hosting, to: "\(dir)/tint-\(mode).png")
        }
    }

    private func save(_ view: NSView, to path: String) throws {
        let rep = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        let png = try #require(rep.representation(using: .png, properties: [:]))
        try png.write(to: URL(fileURLWithPath: path))
    }

    static func marks(_ m: [(String, String, String?, String)]) -> [SidebarRowAgent] {
        m.map { SidebarRowAgent(terminalId: $0.0, kind: $0.2, state: $0.1, title: $0.3) }
    }

    /// A row with agents to show: its marks, own and below alike, and the most urgent status.
    static func marked(_ row: SidebarRow, _ m: [SidebarRowAgent], own: Bool = true) -> SidebarRow {
        var r = row
        r.marks = m
        r.ownMarks = own ? m : []
        if let first = m.first {
            let s = SidebarRowStatus(state: first.state, attention: first.state != "working", terminalId: first.terminalId)
            r.status = s
            r.ownStatus = own ? s : nil
            r.attentionCount = m.filter { $0.state != "working" }.count
            r.ownAttentionCount = own ? r.attentionCount : 0
        }
        return r
    }

    /// Machine A: workspaces with one to three agents to show (one with a long name), one without; B folded with its
    /// rows' marks rolled up on its header; a project on both folded the same way; one Agents row.
    static func markedTree() -> SidebarTree {
        func w(_ id: String, _ m: String, _ title: String) -> SidebarRow {
            SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, machineId: m, runtimeId: "rt-\(m)", workspaceId: id)
        }
        let one = marked(w("one", "A", "api"), marks([("t1", "working", "claude", "Refactor")]))
        let two = marked(w("two", "A", "web"), marks([("t2", "done", "codex", "Review"), ("t3", "working", "claude", "Tests")]))
        let three = marked(w("three", "A", "support"), marks([("t4", "blocked", "claude", "Fix tests"), ("t5", "done", "pi", ""),
                                                              ("t6", "working", "aider", "Docs")]))
        let long = marked(w("long", "A", "release-candidate-notes"), marks([("t7", "error", "opencode", "Build"),
                                                                            ("t8", "working", "omp", "Lint"), ("t9", "working", nil, "make")]))
        let busy = marked(w("busy", "A", "build"), marks([("t10", "working", "pi", "Bench"), ("t11", "working", "codex", "Lint"),
                                                          ("t12", "working", "claude", "Tests")]))
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "machine-a", machineId: "A",
                           children: [one, two, three, long, busy, w("plain", "A", "notes")])
        let bRows = marks([("t20", "blocked", "codex", "Deploy"), ("t21", "working", "claude", "Migrate")])
        let b = marked(SidebarRow(id: "machine:B", kind: .machine, title: "machine-b", machineId: "B",
                                  children: [marked(w("b1", "B", "ops"), bRows)]), bRows, own: false)
        let pm = marks([("t30", "done", "claude", "Notes"), ("t31", "working", "codex", "Scan")])
        let pa = marked(SidebarRow(id: "project:meadow/machine:A", kind: .machine, title: "machine-a", machineId: "A",
                                   children: [marked(w("m1", "A", "meadow"), pm)]), pm, own: false)
        let project = marked(SidebarRow(id: "project:meadow", kind: .project, title: "meadow", children: [pa]), pm, own: false)
        var tree = SidebarTree(sharedProjects: [project], machines: [a, b], agents: [agent("t1", "working"), agent("t4", "blocked")])
        tree.agentGroups = [SidebarAgentGroupRow(kind: .active, agents: ["agent:t4", "agent:t1"])]
        return tree
    }

    /// The Mac's rows draw their agents' marks where the status dot was, in the room kept for three stacked; an agent's
    /// row (under Needs You) has no stack and draws its mark only when the agent waits for the user. A folded header shows its rows' marks; an open one (none of its own) gives the room to its
    /// hairline. The mark under the pointer spreads the stack (three take room from the name) and names its pane.
    @Test func theMacRowsShowTheirAgentsMarks() async throws {
        let stub = Stub(Self.markedTree())
        let (window, model) = try await host(stub)
        defer { window.close() }
        model.sidebar.setCollapsed("machine:B", true)
        model.sidebar.setCollapsed("project:meadow", true)
        await pump()
        let f = { (id: String) in DebugFrames.shared.frames[id] }
        let m = SidebarAgentStack.metrics
        for id in ["one", "two", "three", "plain"] {
            let stack = try #require(f("agent-stack:workspace:\(id)"), "\(id)'s stack")
            #expect(abs(stack.width - m.reserved) < 0.5, "\(id): \(stack.width)")
            #expect(f("row-mark:workspace:\(id)") == nil, "\(id): no status dot")
        }
        #expect(abs((f("agent-stack:machine:B")?.width ?? 0) - m.reserved) < 0.5, "a folded header")
        #expect(f("agent-stack:machine:A")?.width == 0, "an open header")
        #expect(abs((f("agent-stack:project:meadow")?.width ?? 0) - m.reserved) < 0.5, "a folded project")
        #expect(f("row:agent:t1") == nil, "All lists no agent")
        model.window.setSidebarFilter(.needsYou)
        await pump()
        #expect(f("row:agent:t1") != nil, "Needs You lists every agent")
        #expect(f("row-mark:agent:t4") != nil, "an agent waiting on the user keeps its mark")
        #expect(f("row-mark:agent:t1") == nil, "the group says a working agent's state")
        #expect(f("agent-stack:agent:t1") == nil)
        #expect(f("agent-stack:agent:t4") == nil)
        model.window.setSidebarFilter(.all)
        await pump()

        let name = try #require(f("row:workspace:long"))
        SidebarAgentStack.pinnedHover = "t8"
        defer { SidebarAgentStack.pinnedHover = nil }
        model.sidebar.setCollapsed("machine:B", false)
        await pump(0.8)
        let spread = try #require(f("agent-stack:workspace:long"))
        #expect(abs(spread.width - m.width(3, progress: 1)) < 0.5, "spread: \(spread.width)")
        #expect(abs((f("row:workspace:long")?.width ?? 0) - name.width) < 0.5, "the row keeps its frame")
        let tip = try #require(f("hover-tip"), "the pane's name")
        #expect(tip.minY >= spread.maxY - 1, "below the mark")
    }

    /// The Mac's rows show their titles only: a linked worktree's row draws no branch under its title; a group
    /// member's machine and an agent row's line stay.
    @Test func aMacRowShowsNoBranch() {
        let model = AppModel(storage: MemoryStorage())
        let worktree = SidebarRow(id: "workspace:w2", kind: .workspace, title: "feature-x", subtitle: "Feature-X", machineId: "A",
                                  runtimeId: "rt-A", workspaceId: "w2", linkedWorktree: true)
        #expect(SidebarLabel(model: model, row: worktree, expanded: false).caption == nil)
        #expect(SidebarLabel(model: model, row: worktree, expanded: false, machine: "machine-a").caption == "machine-a")
        let agent = SidebarRow(id: "agent:t1", kind: .agent, title: "Codex", subtitle: "feature-x / 1", machineId: "A", terminalId: "t1")
        #expect(SidebarLabel(model: model, row: agent, expanded: false).caption == "feature-x / 1")
    }

    /// A line takes the click that brings its window to the front (`SidebarFirstClick`): a mouse-down in a window that
    /// is not key reaches a view only when the view under the pointer accepts the first mouse, otherwise the click only
    /// activates the window. The sidebar's machine header and a plain view with a tap and the modifier accept it; the
    /// same plain view without the modifier does not.
    @Test func aLineAcceptsTheFirstClick() async throws {
        let (window, _) = try await host(Stub(Self.markedTree()))
        defer { window.close() }
        /// What the view under `point` (top-left in the content view) answers, and the answers up to the content view.
        func reading(_ window: NSWindow, _ point: CGPoint) throws -> (hit: Bool, chain: [String]) {
            let content = try #require(window.contentView)
            let p = content.convert(NSPoint(x: point.x, y: content.isFlipped ? point.y : content.bounds.height - point.y), to: nil)
            let down = try #require(NSEvent.mouseEvent(with: .leftMouseDown, location: p, modifierFlags: [],
                                                       timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                                       context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
            let hit = try #require(content.hitTest(content.superview?.convert(p, from: nil) ?? p), "a view under \(point)")
            var chain: [String] = []
            var v: NSView? = hit
            while let view = v {
                chain.append("\(type(of: view)): \(view.acceptsFirstMouse(for: down))")
                v = view === content ? nil : view.superview
            }
            return (hit.acceptsFirstMouse(for: down), chain)
        }
        func plain(firstClick: Bool) async throws -> (hit: Bool, chain: [String]) {
            let tap = Color.gray.frame(width: 200, height: 40).onTapGesture {}
            let root = firstClick ? AnyView(tap.modifier(SidebarFirstClick())) : AnyView(tap)
            let w = NSWindow(contentRect: NSRect(x: 300, y: 0, width: 200, height: 40), styleMask: [.titled], backing: .buffered, defer: false)
            w.isReleasedWhenClosed = false
            w.contentView = NSHostingView(rootView: root)
            w.orderFront(nil)
            defer { w.close() }
            await pump(0.4)
            return try reading(w, CGPoint(x: 100, y: 20))
        }
        #expect(!window.isKeyWindow)
        let header = try #require(DebugFrames.shared.frames["row:machine:B"], "machine B's header drawn")
        let line = try reading(window, CGPoint(x: header.midX, y: header.midY))
        let with = try await plain(firstClick: true)
        let without = try await plain(firstClick: false)
        #expect(line.hit, "the header: \(line.chain)")
        #expect(with.hit, "a plain view with the modifier: \(with.chain)")
        #expect(!without.hit, "a plain view without it: \(without.chain)")
    }

    /// The pictures of the agent marks, light and dark, when `YAHUI_SIDEBAR_SHOTS_DIR` is set: one, two and three marks
    /// stacked (done before working, a blocked one, an error), a folded header and project, a selected row; then the
    /// long row's stack spread with its tip.
    @Test func agentMarkShots() async throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_SIDEBAR_SHOTS_DIR"], !dir.isEmpty else { return }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        defer { SidebarAgentStack.pinnedHover = nil }
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            SidebarAgentStack.pinnedHover = nil
            let model = AppModel(storage: MemoryStorage())
            model.preferences.groupProjects = true
            model.attach(Stub(Self.markedTree()))
            for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { await pump(0.05) }
            model.sidebar.setCollapsed("machine:B", true)
            model.sidebar.setCollapsed("project:meadow", true)
            model.select(rowId: "workspace:three")
            let theme = Theme.system(for: dark ? .dark : .light)
            let shell = Shell(model: model, runtime: runtime)
            let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 520)
                .background(theme.color(.nativeCanvas))
                .environment(\.theme, theme)
                .environment(\.colorScheme, theme.appearance.colorScheme)
            let hosting = NSHostingView(rootView: root)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 520), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFront(nil)
            defer { window.close() }
            await pump(0.8)
            try save(hosting, to: "\(dir)/marks-\(mode).png")
            SidebarAgentStack.pinnedHover = "t8"
            model.sidebar.setCollapsed("machine:A", true)
            model.sidebar.setCollapsed("machine:A", false)
            await pump(0.8)
            try save(hosting, to: "\(dir)/marks-spread-\(mode).png")
            // One mark under the pointer.
            SidebarAgentStack.pinnedHover = "t1"
            model.sidebar.setCollapsed("machine:A", true)
            model.sidebar.setCollapsed("machine:A", false)
            await pump(0.8)
            try save(hosting, to: "\(dir)/marks-one-\(mode).png")
        }
    }

    /// The pictures of Needs You's agent groups, light and dark, when `YAHUI_SIDEBAR_SHOTS_DIR` is set: all three with
    /// rows (a blocked one, long titles cut), Idle folded (its default) and open, and only Idle.
    @Test func agentGroupShots() async throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_SIDEBAR_SHOTS_DIR"], !dir.isEmpty else { return }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        func a(_ t: String, _ state: String?, _ title: String?, _ place: String, reason: String? = nil) -> SidebarRow {
            SidebarRow(id: "agent:\(t)", kind: .agent, title: "codex", subtitle: place, machineId: "A", terminalId: t,
                       status: state.map { SidebarRowStatus(state: $0, reason: reason, attention: ["blocked", "done"].contains($0), terminalId: t) },
                       conversationTitle: title)
        }
        let agents = [
            a("t1", "blocked", "Allow the migration to run", "ClickHouse / 1", reason: "permission"),
            a("t2", "working", "Rewrite the sidebar's agent groups so that long titles are cut at the end", "ClickHouse / 2"),
            a("t3", "done", "Review the parser change", "meadow / 1"),
            a("t4", "idle", nil, "support / 1"),
            a("t5", "idle", "Notes for the release", "docs / 3"),
        ]
        func groups(_ g: [(SidebarAgentGroupKind, [String])]) -> [SidebarAgentGroupRow] {
            g.map { SidebarAgentGroupRow(kind: $0.0, agents: $0.1.map { "agent:\($0)" }) }
        }
        var all = Self.tree(agents: agents)
        all.machines = [all.machines[0]]
        all.machines[0].collapsed = true
        all.agentGroups = groups([(.active, ["t1", "t2"]), (.done, ["t3"]), (.idle, ["t4", "t5"])])
        var onlyIdle = all
        onlyIdle.agentGroups = groups([(.idle, ["t1", "t2", "t3", "t4", "t5"])])
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            let model = AppModel(storage: MemoryStorage())
            model.sidebar.setCollapsed("machine:A", true)
            model.window.setSidebarFilter(.needsYou)
            let stub = Stub(all)
            model.attach(stub)
            for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { await pump(0.05) }
            let theme = Theme.system(for: dark ? .dark : .light)
            let shell = Shell(model: model, runtime: runtime)
            let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 600)
                .background(theme.color(.nativeCanvas))
                .environment(\.theme, theme)
                .environment(\.colorScheme, theme.appearance.colorScheme)
            let hosting = NSHostingView(rootView: root)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFront(nil)
            defer { window.close() }
            await pump(0.8)
            try save(hosting, to: "\(dir)/agent-groups-\(mode).png")
            model.sidebar.setAgentGroupOpen(.idle, true)
            await pump(0.8)
            try save(hosting, to: "\(dir)/agent-groups-idle-open-\(mode).png")
            model.sidebar.setAgentGroupOpen(.idle, false)
            stub.set(onlyIdle)
            await pump(0.8)
            try save(hosting, to: "\(dir)/agent-groups-only-idle-\(mode).png")
        }
    }

    /// The pictures of Codex's marks in the sidebar, light and dark, when `YAHUI_SIDEBAR_SHOTS_DIR` is set: Codex alone
    /// (working, done), on top of a stack beside Claude's and omp's and under them, a folded machine rolling them up.
    @Test func codexMarkShots() async throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_SIDEBAR_SHOTS_DIR"], !dir.isEmpty else { return }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        func w(_ id: String, _ m: String, _ title: String) -> SidebarRow {
            SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, machineId: m, runtimeId: "rt-\(m)", workspaceId: id)
        }
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "machine-a", machineId: "A", children: [
            Self.marked(w("c1", "A", "api"), Self.marks([("c1", "working", "codex", "Refactor")])),
            Self.marked(w("c2", "A", "web"), Self.marks([("c2", "done", "codex", "Review")])),
            Self.marked(w("c3", "A", "support"), Self.marks([("c3", "blocked", "codex", "Fix"), ("c4", "working", "claude", "Tests"),
                                                             ("c5", "working", "omp", "Lint")])),
            Self.marked(w("c6", "A", "notes"), Self.marks([("c6", "done", "claude", "Notes"), ("c7", "working", "omp", "Docs"),
                                                           ("c8", "working", "codex", "Scan")])),
            Self.marked(w("c11", "A", "harbor"), Self.marks([("c11", "done", "claude", "Plan"), ("c12", "done", "codex", "Check"),
                                                             ("c13", "done", "pi", "Read")])),
        ])
        let bRows = Self.marks([("c9", "working", "codex", "Deploy"), ("c10", "working", "claude", "Migrate")])
        let b = Self.marked(SidebarRow(id: "machine:B", kind: .machine, title: "machine-b", machineId: "B",
                                       children: [Self.marked(w("b1", "B", "ops"), bRows)]), bRows, own: false)
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            let model = AppModel(storage: MemoryStorage())
            model.attach(Stub(SidebarTree(machines: [a, b], agents: [])))
            for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { await pump(0.05) }
            model.sidebar.setCollapsed("machine:B", true)
            let theme = Theme.system(for: dark ? .dark : .light)
            let shell = Shell(model: model, runtime: runtime)
            let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 480)
                .background(theme.color(.nativeCanvas))
                .environment(\.theme, theme)
                .environment(\.colorScheme, theme.appearance.colorScheme)
            let hosting = NSHostingView(rootView: root)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 480), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFront(nil)
            defer { window.close() }
            await pump(0.8)
            try save(hosting, to: "\(dir)/codex-sidebar-\(mode).png")
        }
    }

    private func outlineViews(_ v: NSView) -> [String] {
        (v is NSTableView ? [String(describing: type(of: v))] : []) + v.subviews.flatMap(outlineViews)
    }

    @Test func resourcePreferenceImmediatelyRemovesAndRestoresTheLine() async throws {
        let (window, model) = try await host(Stub(Self.tree()))
        defer { window.close() }
        let key = "machine-resources:A"
        #expect(DebugFrames.shared.frames[key] == nil, "off by default")
        model.preferences.showMachineResources = true
        await pump(0.4)
        #expect(DebugFrames.shared.frames[key] != nil)
        model.preferences.showMachineResources = false
        await pump(0.4)
        #expect(DebugFrames.shared.frames[key] == nil)
        model.preferences.showMachineResources = true
        await pump(0.4)
        #expect(DebugFrames.shared.frames[key] != nil)
    }

    @Test func resourcesDisappearOfflineAndReturnOnReconnect() async throws {
        let stub = Stub(Self.tree())
        let (window, model) = try await host(stub)
        defer { window.close() }
        model.preferences.showMachineResources = true
        await pump(0.4)
        let key = "machine-resources:A"
        #expect(DebugFrames.shared.frames[key] != nil)
        stub.setOffline("A", true)
        await pump(0.4)
        #expect(DebugFrames.shared.frames[key] == nil, "offline machines have no resource line")
        stub.setOffline("A", false)
        await pump(0.4)
        #expect(DebugFrames.shared.frames[key] != nil)
    }

    @Test func noOutlineViewDrawsTheSidebar() async throws {
        let (window, _) = try await host(Stub(Self.tree()))
        defer { window.close() }
        #expect(outlineViews(window.contentView!).isEmpty, "the sidebar's rows are drawn by an outline or table view")
    }

    @Test func rowsStayInPlaceThroughCollapsesAndTreeChanges() async throws {
        let stub = Stub(Self.tree())
        let (window, model) = try await host(stub)
        defer { window.close() }
        #expect(drawnMismatches(model) == [], "first draw")

        model.sidebar.setCollapsed("machine:A", true)
        await pump()
        #expect(drawnMismatches(model) == [], "machine A collapsed")
        #expect(DebugFrames.shared.frames["row:workspace:meadow"] == nil)

        model.sidebar.setCollapsed("machine:A", false)
        model.sidebar.setCollapsed("workspace:meadow", true)
        await pump()
        #expect(drawnMismatches(model) == [], "A open, its repository closed")

        // Worktrees come and go, an agent leaves, another one's status changes, all at once.
        model.sidebar.setCollapsed("workspace:meadow", false)
        stub.set(Self.tree(worktrees: 1, agents: [Self.agent("t1", "blocked"), Self.agent("t3")]))
        await pump()
        #expect(drawnMismatches(model) == [], "fewer worktrees and agents")

        stub.set(Self.tree(worktrees: 5, agents: [Self.agent("t4", "working"), Self.agent("t1"), Self.agent("t3")]))
        model.sidebar.setCollapsed("machine:B", true)
        await pump()
        #expect(drawnMismatches(model) == [], "more worktrees, a new agent, B closed")
    }

    /// A workspace row that can move (its press is the app's own) keeps its frame through its rename begun and
    /// ended, then its machine closed and opened: the order of a row menu's Rename, Esc, and the machine's chevron
    /// clicked twice. The row is drawn throughout; a frame lost on the way left the walkthrough nothing to click.
    /// (Only this row's frame is read: a window of an earlier test leaves the frames of its rows.)
    @Test func aMovableRowKeepsItsFrameThroughARenameAndItsMachineClosedAndOpened() async throws {
        let stub = Stub(Self.tree())
        var c = SidebarRowDragTests.catalog()
        for i in c.runtimes.indices { c.runtimes[i].capabilities.append("workspace.rename") }
        stub.catalogs = ["A": c]
        let (window, model) = try await host(stub)
        defer { window.close() }
        let support = SidebarRowDragTests.support
        for _ in 0..<60 where !model.catalog.isMovable(support) || !model.canRenameWorkspace(support).isEnabled { await pump(0.05) }
        try #require(model.catalog.isMovable(support) && model.canRenameWorkspace(support).isEnabled, "the stub's catalog reached the model")
        await pump()
        let id = "row:workspace:support"
        var seen: [String: Bool] = ["first draw": DebugFrames.shared.frames[id] != nil]

        model.beginRename(.workspace, machineId: "A", id: "support")
        await pump()
        try #require(model.dialogs.rename != nil, "the rename began")
        seen["renaming"] = DebugFrames.shared.frames[id] != nil
        model.cancelRename()
        await pump()
        seen["rename ended"] = DebugFrames.shared.frames[id] != nil

        model.sidebar.setCollapsed("machine:A", true)
        await pump()
        #expect(DebugFrames.shared.frames[id] == nil, "machine A closed")
        model.sidebar.setCollapsed("machine:A", false)
        await pump()
        seen["machine open again"] = DebugFrames.shared.frames[id] != nil
        #expect(seen.values.allSatisfy { $0 }, "the row's frame at each step: \(seen)")
    }

    /// The app's own hub (a machine store): no machines, no Herdr.
    final class NoMachines: MachineManaging, @unchecked Sendable {
        private let none = SetupProblem(code: "none", message: "")
        func herdrProfiles() async -> [HerdrProfile] { [] }
        func backendStatus() async -> Result<BackendPresence, SetupProblem> { .failure(none) }
        func addThisMac() async -> Result<ManagedMachine, SetupProblem> { .failure(none) }
        func add(target: String, label: String?, progress: @escaping @Sendable (SetupProgress) -> Void) async -> Result<ManagedMachine, SetupProblem> {
            .failure(none)
        }
        func list() async -> Result<[ManagedMachine], SetupProblem> { .success([]) }
        func rename(id: String, label: String) async -> Result<ManagedMachine, SetupProblem> { .failure(none) }
        func remove(id: String, deleteRemoteFiles: Bool) async -> Result<MachineRemoval, SetupProblem> { .failure(none) }
    }

    /// The main window's sidebar footer has no Add Machine… row (a machine is added from Settings › Machines, and
    /// from the window with no machine): with the app's own hub, the store set before the window is drawn or after
    /// it, the footer draws the Settings gear at the window's bottom and nothing with the row's id; also while the
    /// first-launch sheet is over the window. (Each case in a window of its own height: a closed window's frames
    /// stay.)
    @Test(arguments: [false, true])
    func theFooterHasNoAddMachineRow(storeAfterTheWindow: Bool) async throws {
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        DebugFrames.recordsAll = true
        let height: CGFloat = storeAfterTheWindow ? 720 : 760
        let store = MachineStore(manager: NoMachines())
        let model = AppModel(storage: MemoryStorage())
        model.machineStore = storeAfterTheWindow ? nil : store
        model.attach(Stub(Self.tree()))
        model.window.sidebarVisible = true
        let shell = Shell(model: model, runtime: runtime)
        let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 1200, height: height),
                              styleMask: [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingController(rootView: MainWindow(shell: shell))
        host.sceneBridgingOptions = [.toolbars, .title]
        host.sizingOptions = []
        window.contentViewController = host
        window.setContentSize(NSSize(width: 1200, height: height))
        window.orderFront(nil)
        defer { window.close() }
        await pump(1)
        if storeAfterTheWindow {
            model.machineStore = store
            await pump()
        }
        func footer(_ when: String) {
            let add = DebugFrames.shared.frames["footer-add-machine"], gear = DebugFrames.shared.frames["footer-settings"]
            #expect(add == nil && gear.map { $0.minY > height - 80 && $0.maxY <= height } == true,
                    "\(when): Add Machine… \(String(describing: add)), the gear \(String(describing: gear))")
        }
        footer("drawn")
        store.beginSetup()
        await pump(1)
        footer("the first-launch sheet shown")
        store.endSetup()
        await pump(1)
        footer("the first-launch sheet closed")
    }

    /// Machine A's catalog for the support workspace: a shell in tab `main`, and in tab `review`
    /// a shell and a Claude Code pane titled "Fix tests" that waits on the user (terminal t2).
    static func catalogA() -> CatalogSnapshot {
        let rt = "rt-A"
        return CatalogSnapshot(
            machineId: "A", runtimes: [RuntimeInfo(id: rt, backend: "herdr")],
            workspaces: [WorkspaceInfo(id: "support", runtimeId: rt, label: "ws support", tabIds: ["tab1", "tab2"])],
            tabs: [TabInfo(id: "tab1", workspaceId: "support", runtimeId: rt, label: "main", paneIds: ["p1"]),
                   TabInfo(id: "tab2", workspaceId: "support", runtimeId: rt, label: "review", paneIds: ["p2", "p3"])],
            panes: [PaneInfo(id: "p1", runtimeId: rt, workspaceId: "support", tabId: "tab1", content: .terminal("t1")),
                    PaneInfo(id: "p2", runtimeId: rt, workspaceId: "support", tabId: "tab2", content: .terminal("t3")),
                    PaneInfo(id: "p3", runtimeId: rt, workspaceId: "support", tabId: "tab2", title: "Fix tests", content: .terminal("t2"))],
            terminals: [TerminalInfo(id: "t1", runtimeId: rt, label: "zsh", status: "idle", paneIds: ["p1"], workspaceId: "support"),
                        TerminalInfo(id: "t3", runtimeId: rt, label: "zsh", status: "idle", paneIds: ["p2"], workspaceId: "support"),
                        TerminalInfo(id: "t2", runtimeId: rt, label: "claude", agentKind: "claude", status: "blocked", paneIds: ["p3"],
                                     workspaceId: "support")])
    }

    /// Changing the filter changes only the list: the selected workspace and row stay, and the
    /// list drawn is the filter's.
    @Test func aFilterChangeKeepsTheSelectedWorkspace() async throws {
        let (window, model) = try await host(Stub(Self.tree()))
        defer { window.close() }
        model.select(rowId: "workspace:b1")
        let ref = WorkspaceRef(machineId: "B", workspaceId: "b1")
        #expect(model.window.selectedWorkspace == ref)

        for filter in [SidebarFilter.needsYou, .projects, .machines, .group("group:A/none"), .all] {
            SidebarFilterRow.choose(filter, model: model)
            await pump()
            #expect(model.window.sidebarFilter == filter)
            #expect(model.window.selectedWorkspace == ref, "the selected workspace stays under \(filter.key)")
            #expect(model.window.selectedRowId == "workspace:b1", "the selected row stays under \(filter.key)")
        }
        SidebarFilterRow.choose(.needsYou, model: model)
        await pump()
        #expect(DebugFrames.shared.frames["row:workspace:b1"] == nil, "Needs You does not list workspaces")
        SidebarFilterRow.choose(.machines, model: model)
        await pump()
        #expect(DebugFrames.shared.frames["row:workspace:b1"] != nil, "Machines lists it again")
        #expect(DebugFrames.shared.frames["agents-header"] == nil, "Machines alone: no Agents section")
    }

    /// Needs You lists the agents in their groups, without a section title; All lists none. An agent's row selects
    /// it, which opens its workspace on the agent's tab and pane, and the selection shows on that row.
    @Test func aNeedsYouRowOpensTheAgentsWorkspaceTabAndPane() async throws {
        var tree = Self.tree(agents: [Self.agent("t1"), Self.agent("t2", "blocked")])
        tree.agentGroups = [SidebarAgentGroupRow(kind: .active, agents: ["agent:t2"]), SidebarAgentGroupRow(kind: .idle, agents: ["agent:t1"])]
        let stub = Stub(tree)
        stub.catalogs = ["A": Self.catalogA()]
        let (window, model) = try await host(stub)
        defer { window.close() }
        model.select(rowId: "workspace:b1")
        await pump()
        #expect(DebugFrames.shared.frames["agent-group:active"] == nil && DebugFrames.shared.frames["row:agent:t2"] == nil,
                "All lists no agent")
        SidebarFilterRow.choose(.needsYou, model: model)
        await pump()

        let items = model.sidebarItems(filter: model.sidebarFilter, search: "")
        #expect(items.map(\.id) == ["agents:active", "agent:t2", "agents:idle"])
        let line = try #require(items.first { $0.id == "agent:t2" })
        #expect(DebugFrames.shared.frames["agent-group:active"] != nil && DebugFrames.shared.frames["row:agent:t2"] != nil,
                "the group and its row are drawn")
        #expect(DebugFrames.shared.frames["agents-header"] == nil, "no section title")

        // What a click on the line does (`SidebarContent.pick`): the line's row is selected.
        let row = try #require(SidebarPick.row(line))
        model.select(rowId: row.id)
        #expect(model.window.selectedWorkspace == WorkspaceRef(machineId: "A", workspaceId: "support"))
        #expect(model.window.selectedTabs["support"] == "tab2")
        #expect(model.window.focusedPanes["tab2"] == "p3")
        #expect(model.window.sidebarFilter == .needsYou, "the filter stays")
        #expect(SidebarPick.line(items, selectedRowId: model.window.selectedRowId) == line.id)
    }

    /// Next Workspace with its modifiers held: the capsule is lifted onto the next row while the window's workspace
    /// stays; once they are let go both are the next one's. Before: the switch was made at the key.
    @Test func aPendingWorkspaceSwitchLiftsTheCapsuleOntoItsRow() async throws {
        let (window, model) = try await host(Stub(Self.tree()))
        defer { window.close() }
        model.select(rowId: "workspace:support")
        await pump()
        let support = WorkspaceRef(machineId: "A", workspaceId: "support"), docs = WorkspaceRef(machineId: "A", workspaceId: "docs")
        func onRow(_ id: String) -> Bool {
            guard let capsule = DebugFrames.shared.frames["sidebar-selection-capsule"], let row = DebugFrames.shared.frames["row:\(id)"]
            else { return false }
            return capsule.midY > row.minY && capsule.midY < row.maxY
        }
        #expect(onRow("workspace:support"))
        model.stepWorkspace(1, modifiers: [.option, .command])
        await pump(0.8)
        #expect(model.workspaceStepping.target == docs)
        #expect(model.window.selectedWorkspace == support, "the window stays")
        #expect(onRow("workspace:docs"), "the capsule on the pending row")
        model.workspaceStepModifiers([.command])
        await pump(0.8)
        #expect(model.window.selectedWorkspace == docs)
        #expect(onRow("workspace:docs"))
    }

    /// An arrow key onto an unplaced terminal's line gives the keyboard's place, not a selection; a tree
    /// row gives none.
    @Test func aTerminalsLineIsTheKeyboardsPlaceOnly() {
        func line(_ id: String, live: Bool) -> SidebarItem {
            SidebarItem(id: "terminal:m1:\(id)", kind: .terminal, section: .machines, depth: 1, machineId: "m1",
                        terminal: TerminalInfo(id: id, runtimeId: "r1", label: id, live: live))
        }
        let live = line("x7", live: true)
        #expect(SidebarPick.cursor(live) == SidebarTerminalCursor(line: live.id, terminal: TerminalPeek(machineId: "m1", terminalId: "x7")))
        #expect(SidebarPick.row(live) == nil, "it selects no row")
        #expect(SidebarPick.cursorLine([live], cursor: SidebarPick.cursor(live)) == live.id)
        #expect(SidebarPick.cursorLine([], cursor: SidebarPick.cursor(live)) == nil, "a line the list no longer shows")
    }

    /// A machine's header selects nothing, and a selected machine row shows on no line: the capsule never goes
    /// under a header.
    @Test func aMachinesHeaderSelectsNothing() {
        let tree = Self.tree()
        let items = SidebarItems.flatten(tree, collapsed: [], expandedUnplaced: [], runtimes: { _ in [] }, unplaced: { _ in [:] })
        let header = items.first { $0.id == "machine:A" }
        #expect(header?.kind == .machine)
        #expect(header.flatMap(SidebarPick.row) == nil)
        #expect(SidebarPick.line(items, selectedRowId: "machine:A") == nil)
        #expect(SidebarPick.line(items, selectedRowId: "workspace:b1") == "workspace:b1")
    }

    /// The keyboard's place on a terminal's line is drawn as the selection, and the selected workspace's row is
    /// then not; without it, or when the list no longer shows its line, the selected row's line is.
    @Test func theKeyboardsPlaceIsDrawnAsTheSelection() {
        let ws = SidebarItem(id: "workspace:b1", kind: .row, section: .machines, depth: 1, row: Self.ws("b1", "B"), machineId: "B")
        let term = SidebarItem(id: "terminal:B:x7", kind: .terminal, section: .machines, depth: 2, machineId: "B",
                               terminal: TerminalInfo(id: "x7", runtimeId: "rt-B", label: "x7", live: true))
        let items = [ws, term]
        func drawn(_ cursor: SidebarTerminalCursor?) -> [String] {
            let line = SidebarPick.cursorLine(items, cursor: cursor)
            return items.filter {
                SidebarPick.marks(line: $0.id, row: SidebarPick.row($0)?.id, cursorLine: line, selectedRowId: "workspace:b1")
            }.map(\.id)
        }
        #expect(drawn(SidebarPick.cursor(term)) == [term.id])
        #expect(drawn(nil) == [ws.id])
        let gone = SidebarTerminalCursor(line: "terminal:B:x9", terminal: TerminalPeek(machineId: "B", terminalId: "x9"))
        #expect(drawn(gone) == [ws.id])
    }

    /// A muted agent's Agents row (the library gives it no status) draws the muted glyph with its
    /// terminal's state in the glyph's words only; line 2 has no state, and it does not count as waiting.
    @Test func aMutedAgentsRowShowsTheGlyphAndNoState() async throws {
        let muted = SidebarRow(id: "agent:t2", kind: .agent, title: "agent t2", subtitle: "ws / 1", machineId: "A", terminalId: "t2",
                               muted: true)
        let stub = Stub(Self.tree(agents: [Self.agent("t1"), muted]))
        var c = Self.catalogA()
        let i = try #require(c.terminals.firstIndex { $0.id == "t2" })
        c.terminals[i].muted = true
        c.terminals[i].alertsMuted = true
        stub.catalogs = ["A": c]
        let (window, model) = try await host(stub)
        defer { window.close() }

        let row = try #require(model.sidebar.shape.agents.first { $0.id == "agent:t2" })
        #expect(row.muted && model.preferences.showAgentStatus)
        let label = SidebarLabel(model: model, row: row, expanded: false)
        #expect(label.mark == StatusMark(state: .blocked, attention: 0, muted: true), "\(String(describing: label.mark))")
        #expect(label.mark?.text == "Needs you", "the glyph's words")
        #expect(label.caption == "ws / 1", "line 2 without the state")
        #expect(!NeedsYou.waitingRows(model: model).contains("agent:t2") && NeedsYou.count(model: model) == 0, "it does not wait")
    }
}
}

/// ⌘W closes a window of the app other than the main one (Settings), never the main window: the
/// app quits when its main window closes.
@Suite("Close Tab and windows") @MainActor
struct CloseWindowTests {
    @Test func theMainWindowIsNeverClosedByCloseTab() throws {
        let runtime = try #require(ShellWindowSuites.SidebarListTests.runtime, "a Ghostty runtime for the shell")
        let shell = Shell(model: AppModel(storage: MemoryStorage()), runtime: runtime)
        let main = NSWindow(contentRect: .zero, styleMask: [.titled, .closable], backing: .buffered, defer: true)
        main.identifier = NSUserInterfaceItemIdentifier(shell.windowIdentifier)
        let settings = NSWindow(contentRect: .zero, styleMask: [.titled, .closable], backing: .buffered, defer: true)
        // Before the shell knows its window (or after it lost it): no window is closed at all.
        #expect(!ShellCommands.closesWindow(main, shell))
        #expect(!ShellCommands.closesWindow(settings, shell))
        shell.window = main
        #expect(!ShellCommands.closesWindow(main, shell))
        #expect(ShellCommands.closesWindow(settings, shell))
        // A main window known by its identifier only (another object than the one the shell holds).
        let again = NSWindow(contentRect: .zero, styleMask: [.titled, .closable], backing: .buffered, defer: true)
        again.identifier = main.identifier
        #expect(!ShellCommands.closesWindow(again, shell))
    }
}
#endif
