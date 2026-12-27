import AppState
import Foundation
import Testing
@testable import TerminalSession

/// Machine A: workspace w1 with t1 (p1, an agent's terminal bound to a conversation, so it shows its
/// chat; p2 a shell) and t2 (p3, a shell). Views come from a `FakeViewClient` that can hide them.
private final class ChatTabClient: ClientAPI, @unchecked Sendable {
    let fake = FakeViewClient()
    private let lock = NSLock()
    private var continuation: AsyncStream<ClientSignal>.Continuation?

    init() {
        fake.mode = .rendered
        fake.visibility = true
    }

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { c in lock.withLock { continuation = c } } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
    func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "Mac A", reachable: true, link: "online")] }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? {
        guard machineId == "A" else { return nil }
        let rt = RuntimeInfo(id: "r1", backend: "herdr", live: true, capabilities: [])
        var x1 = TerminalInfo(id: "x1", runtimeId: "r1", label: "codex", agentKind: "codex", paneIds: ["p1"])
        x1.chatBinding = .bound(conversationId: "c1", token: "test", agentKind: "codex", agentName: nil)
        return CatalogSnapshot(
            machineId: "A", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1", "t2"], activeTabId: "t1")],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1", "p2"],
                           layout: .split(.horizontal, ratio: 0.5, first: .pane("p1"), second: .pane("p2"))),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "2", order: 1, paneIds: ["p3"], layout: .pane("p3"))],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x3"))],
            terminals: [x1, TerminalInfo(id: "x2", runtimeId: "r1", label: "shell", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", label: "shell", paneIds: ["p3"])])
    }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree { SidebarTree() }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        SubmitOutcome(commandId: "c", status: .accepted)
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
        CommandRecordInfo(id: commandId, kind: "", state: .submitted)
    }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        try await fake.openView(machineId: machineId, tabId: tabId, cols: cols, rows: rows, theme: theme, terminals: terminals)
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        try await fake.openTerminalView(machineId: machineId, terminalId: terminalId, cols: cols, rows: rows, theme: theme)
    }
    func shutdown() {}
}

/// A screen of the pool: the iPhone's pane screen, or the iPad's window.
@MainActor private final class Screen: SessionScreen {
    func terminalFocused(_ terminalId: String) {}
}

@MainActor
private func waitFor(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
    let deadline = ContinuousClock.now + .seconds(20)
    while ContinuousClock.now < deadline {
        if cond() { return }
        await Task.yield()
        try? await Task.sleep(for: .milliseconds(2))
    }
    if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
}

/// The screens that show one pane of a tab (the iPhone's) hold a view of the displayed tab only while
/// that pane is drawn as a terminal: when it is not, the tab's views close, and are not hidden (a
/// hidden view keeps the tab's size in the runtime). A tab swiped away from keeps its view hidden.
@Suite("One pane's tab views") @MainActor
struct OnePaneViewsTests {
    /// The surfaces the sessions make.
    let surf = Surfaces()

    /// A model on w1's tab t1, and the shared pool the iPhone's screens show.
    private func started() async throws -> (ChatTabClient, AppModel, SharedSessionPool) {
        let c = ChatTabClient()
        let model = AppModel(storage: MemoryStorage())
        model.attach(c)
        await waitFor { model.catalog.catalog("A") != nil }
        try #require(model.catalog.catalog("A") != nil, "the catalog arrived")
        model.select(workspace: WorkspaceRef(machineId: "A", workspaceId: "w1"))
        model.window.selectTab("t1", in: "w1")
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        shared.follow(c)
        return (c, model, shared)
    }

    /// Opens t1's view for the pane screen.
    private func show(_ shared: SharedSessionPool, _ c: ChatTabClient, _ screen: Screen) async -> TabTerminalSession {
        let s = shared.display(for: screen, client: c, machineId: "A", tabId: "t1", theme: .test)!
        s.open(cols: 40, rows: 30)
        await waitFor { s.phase == .open }
        return s
    }

    /// The shown pane switched to its chat: the pane screen leaves the terminal and the tab's view
    /// closes at once, never hidden first.
    @Test func aPaneSwitchedToItsChatClosesTheTabsView() async throws {
        let (c, model, shared) = try await started()
        let views = OnePaneViews(model: model, sessions: shared, on: true)
        let screen = Screen()
        model.window.focusPane("p1", in: "t1")
        // p1's terminal, chosen over its chat.
        model.togglePaneMode("A", "p1")
        #expect(model.onePaneTabWithoutTerminal == nil)
        _ = await show(shared, c, screen)

        model.togglePaneMode("A", "p1")
        #expect(model.onePaneTabWithoutTerminal == "t1")
        views.leave(screen)
        #expect(shared.pool.current == nil && shared.pool.hidden.isEmpty, "closed, not hidden")
        let view = c.fake.views[0]
        await waitFor { view.closed }
        #expect(!view.inputs.contains("visibility false"))

        // Back to its terminal: a new view, opened as any other.
        model.togglePaneMode("A", "p1")
        _ = await show(shared, c, screen)
        #expect(c.fake.opened.map(\.tab) == ["t1", "t1"])
    }

    /// The user moves to a chat pane of the tab: its view closes without waiting for the screen to
    /// leave (the rule follows the model), and the screen's leave after it changes nothing.
    @Test func movingToAChatPaneOfTheTabClosesItsView() async throws {
        let (c, model, shared) = try await started()
        let views = OnePaneViews(model: model, sessions: shared, on: true)
        let screen = Screen()
        model.window.focusPane("p2", in: "t1")
        _ = await show(shared, c, screen)

        model.window.focusPane("p1", in: "t1")
        await waitFor { shared.pool.current == nil }
        let view = c.fake.views[0]
        await waitFor { view.closed }
        #expect(!view.inputs.contains("visibility false") && shared.pool.hidden.isEmpty)
        views.leave(screen)
        #expect(c.fake.opened.count == 1 && view.closes == 1)
    }

    /// A tab swiped away from keeps its view hidden, as before; displayed again with its chat pane
    /// shown, that hidden view closes.
    @Test func aTabSwipedAwayFromStaysHidden() async throws {
        let (c, model, shared) = try await started()
        let views = OnePaneViews(model: model, sessions: shared, on: true)
        let screen = Screen()
        model.window.focusPane("p2", in: "t1")
        _ = await show(shared, c, screen)

        // The pager shows t2 (a shell): t1's page stops being the shown one and leaves its view.
        model.window.selectTab("t2", in: "w1")
        views.leave(screen)
        #expect(shared.pool.hidden.map(\.tabId) == ["t1"])
        let view = c.fake.views[0]
        #expect(view.inputs.contains("visibility false") && view.closes == 0, "hidden, kept connected")

        // Back on t1, now on its chat pane: the hidden view closes.
        model.window.focusPane("p1", in: "t1")
        model.window.selectTab("t1", in: "w1")
        await waitFor { shared.pool.hidden.isEmpty }
        await waitFor { view.closed }
        withExtendedLifetime(views) {}
    }

    /// While the iPad's window shows (`on` false), its shell keeps the rule: the screens' rule closes
    /// nothing until they show again.
    @Test func theWindowShowingLeavesTheRuleToItsShell() async throws {
        let (c, model, shared) = try await started()
        let views = OnePaneViews(model: model, sessions: shared, on: false)
        let window = Screen()
        model.window.focusPane("p2", in: "t1")
        _ = await show(shared, c, window)
        model.window.focusPane("p1", in: "t1")
        try? await Task.sleep(for: .milliseconds(50))
        #expect(shared.pool.current?.tabId == "t1", "the window's view stays")

        // The window left (it hid its view); the screens show again: the tab's view closes.
        shared.leave(window)
        #expect(shared.pool.hidden.map(\.tabId) == ["t1"])
        views.on = true
        #expect(shared.pool.hidden.isEmpty && shared.pool.current == nil)
    }

    /// The tab pager's neighbour opens its tab's view in the background only when the pane it shows
    /// is drawn as a terminal: a neighbour that shows a chat pane has none.
    @Test func aNeighbourShowingItsChatIsNotWarmed() async throws {
        let (c, model, shared) = try await started()
        let views = OnePaneViews(model: model, sessions: shared, on: true)
        // t2 displayed; t1 is the neighbour, showing p1 (its chat).
        model.window.selectTab("t2", in: "w1")
        model.window.focusPane("p1", in: "t1")
        views.warm(client: c, machineId: "A", tabId: "t1", paneId: "p1", slot: -1, cols: 80, rows: 24, theme: .test)
        #expect(shared.pool.warming.isEmpty)
        try? await Task.sleep(for: .milliseconds(50))
        #expect(c.fake.opened.isEmpty, "no view of a neighbour that shows its chat")

        // The neighbour shows p2, a shell: its view warms.
        model.window.focusPane("p2", in: "t1")
        views.warm(client: c, machineId: "A", tabId: "t1", paneId: "p2", slot: -1, cols: 80, rows: 24, theme: .test)
        #expect(shared.pool.warming.map(\.tabId) == ["t1"])
        await waitFor { c.fake.opened.map(\.tab) == ["t1"] }
    }

    /// The tab pager keeps two pages on each side, but only a direct neighbour's view opens in the
    /// background: a page two away opens none (it switched to its terminal, or got a new area), and a
    /// neighbour's view still opening stops when its page moves two away. Back beside the shown tab, it
    /// opens again; a move that keeps it beside the shown tab stops nothing.
    @Test func onlyADirectNeighbourWarms() async throws {
        let (c, model, shared) = try await started()
        let views = OnePaneViews(model: model, sessions: shared, on: true)
        // t2 displayed; t1's page shows p2, a shell.
        model.window.selectTab("t2", in: "w1")
        model.window.focusPane("p2", in: "t1")
        #expect(OnePaneViews.warms(slot: 0) && OnePaneViews.warms(slot: 1) && OnePaneViews.warms(slot: -1))
        #expect(!OnePaneViews.warms(slot: 2) && !OnePaneViews.warms(slot: -2))

        views.warm(client: c, machineId: "A", tabId: "t1", paneId: "p2", slot: -2, cols: 80, rows: 24, theme: .test)
        #expect(shared.pool.warming.isEmpty, "two away: nothing opens")
        try? await Task.sleep(for: .milliseconds(50))
        #expect(c.fake.opened.isEmpty)

        views.warm(client: c, machineId: "A", tabId: "t1", paneId: "p2", slot: -1, cols: 80, rows: 24, theme: .test)
        #expect(shared.pool.warming.map(\.tabId) == ["t1"], "a direct neighbour warms")
        views.moved(machineId: "A", tabId: "t1", slot: 1)
        #expect(shared.pool.warming.map(\.tabId) == ["t1"], "still beside the shown tab: it goes on opening")
        views.moved(machineId: "A", tabId: "t1", slot: -2)
        #expect(shared.pool.warming.isEmpty, "moved two away: it stops opening")
        try? await Task.sleep(for: .milliseconds(50))
        #expect(shared.pool.hidden.isEmpty, "and is not kept once it would have opened")

        views.warm(client: c, machineId: "A", tabId: "t1", paneId: "p2", slot: -1, cols: 80, rows: 24, theme: .test)
        #expect(shared.pool.warming.map(\.tabId) == ["t1"], "back beside the shown tab: it opens again")
    }
}
