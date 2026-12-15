import AppState
import Foundation
import Testing
@testable import PhoneState

// What the iPhone's screens draw as chat (03.03 §8.2): the pane screen's pane only.

@MainActor @Suite struct PhoneOnScreenTests {
    let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1")

    func t(_ c: String) -> PreloadTarget { PreloadTarget(machineId: "m1", conversationId: c) }

    /// w1 (active tab t1): t1 [p1 a, p2 b (zoomed in Herdr), p3 shell], t2 [p4 c]. The phone keeps its own
    /// focused pane and does not follow Herdr's zoom, as PhoneEnvironment sets it.
    func model(reachable: Bool = true) -> AppModel {
        let rt = RuntimeInfo(id: "r1", backend: "herdr")
        func pane(_ id: String, _ tab: String, _ term: String) -> PaneInfo {
            PaneInfo(id: id, runtimeId: "r1", workspaceId: "w1", tabId: tab, content: .terminal(term))
        }
        func agent(_ id: String, _ pane: String, _ conv: String) -> TerminalInfo {
            var t = TerminalInfo(id: id, runtimeId: "r1", agentKind: "claude", paneIds: [pane])
            t.chatBinding = .bound(conversationId: conv, token: "t", agentKind: "claude", agentName: nil)
            return t
        }
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "alpha", tabIds: ["t1", "t2"], activeTabId: "t1")],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", paneIds: ["p1", "p2", "p3"], zoomedPaneId: "p2"),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "two", order: 1, paneIds: ["p4"])],
            panes: [pane("p1", "t1", "x1"), pane("p2", "t1", "x2"), pane("p3", "t1", "x3"), pane("p4", "t2", "x4")],
            terminals: [agent("x1", "p1", "a"), agent("x2", "p2", "b"), TerminalInfo(id: "x3", runtimeId: "r1", paneIds: ["p3"]),
                        agent("x4", "p4", "c")])
        let m = AppModel(storage: MemoryStorage())
        m.window.followsSharedZoom = false
        m.attach(StaticClient(catalogs: ["m1": c], tree: SidebarTree(),
                              machines: [MachineInfo(id: "m1", label: "studio", reachable: reachable)]))
        m.flushNow()
        return m
    }

    /// The pane PaneScreen shows for a workspace (PaneScreen.swift: the displayed tab, then its focused pane).
    func paneScreensPane(_ m: AppModel, _ ref: WorkspaceRef) -> String? {
        m.window.displayedTab(in: m.shownTabs(ref), workspace: m.catalog.workspace(ref)).flatMap { m.window.focusedPane(in: $0) }
    }

    /// The pane the phone remembers, not the one Herdr zooms in that tab: the one the pane screen shows.
    @Test func theConversationOnScreenIsThePaneScreensPane() {
        let m = model()
        m.window.focusPane("p1", in: "t1")
        #expect(paneScreensPane(m, w1) == "p1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == OnScreen(focused: t("a"), visible: []), "t1's other chat pane is not visible")
        // Nothing remembered: the tab's first pane, still not Herdr's zoomed one.
        let fresh = model()
        #expect(paneScreensPane(fresh, w1) == "p1")
        #expect(PhoneOnScreen.of(fresh, workspace: w1) == OnScreen(focused: t("a"), visible: []))
    }

    @Test func aTabSwipeOrAnotherPaneMovesIt() {
        let m = model()
        m.window.selectTab("t2", in: "w1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == OnScreen(focused: t("c"), visible: []))
        m.window.selectTab("t1", in: "w1")
        m.window.focusPane("p2", in: "t1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == OnScreen(focused: t("b"), visible: []))
    }

    @Test func aTerminalHomeOrTheBackgroundShowNoChat() {
        let m = model()
        m.window.focusPane("p3", in: "t1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == .nothing, "a shell pane")
        m.window.focusPane("p1", in: "t1")
        m.chats.setMode(.terminal, machineId: "m1", paneId: "p1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == .nothing, "an agent's pane showing its terminal")
        m.chats.setMode(.chat, machineId: "m1", paneId: "p1")
        #expect(PhoneOnScreen.of(m, workspace: nil) == .nothing, "Home's lists")
        m.window.windowVisible = false
        #expect(PhoneOnScreen.of(m, workspace: w1) == .nothing, "in the background")
    }

    /// A sub-agent's sheet opened from the pane screen's chat (`AppModel.showSubagent`) is visible
    /// with it; one opened from another pane is not on screen.
    @Test func aSubagentsSheetIsVisibleWithItsPane() {
        let m = model()
        m.window.focusPane("p1", in: "t1")
        m.showSubagent("s1", machineId: "m1", paneId: "p1")
        m.showSubagent("s2", machineId: "m1", paneId: "p2")
        #expect(PhoneOnScreen.of(m, workspace: w1) == OnScreen(focused: t("a"), visible: [t("s1")]))
        m.chats.setMode(.terminal, machineId: "m1", paneId: "p1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == .nothing, "its pane shows its terminal")
        m.chats.setMode(.chat, machineId: "m1", paneId: "p1")
        m.showSubagent(nil, machineId: "m1", paneId: "p1")
        #expect(PhoneOnScreen.of(m, workspace: w1) == OnScreen(focused: t("a"), visible: []), "its sheet closed")
    }

    /// While the lock covers the app (locked, or its cover while the app is not active) nothing is on
    /// screen: not the pane screen's pane, not the iPad's window.
    @Test func nothingWhileTheLockCoversTheApp() async {
        let m = model()
        m.select(workspace: w1)
        m.window.focusPane("p1", in: "t1")
        let storage = MemoryStorage()
        storage.save(true, forKey: AppLock.key)
        let lock = AppLock(storage: storage)
        func now(window: Bool) -> OnScreen { PhoneOnScreen.of(m, lock: lock, window: window, workspace: w1) }
        #expect(lock.locked)
        #expect(now(window: false) == .nothing, "locked")
        #expect(now(window: true) == .nothing, "locked: the iPad's window")
        await lock.unlock(reason: "r") { _ in nil }
        #expect(now(window: false) == OnScreen(focused: t("a"), visible: []))
        #expect(now(window: true) == m.windowOnScreen() && m.windowOnScreen() != .nothing)
        lock.resignActive(background: false)
        #expect(lock.covered)
        #expect(now(window: false) == .nothing, "covered while not active")
        #expect(now(window: true) == .nothing, "covered: the iPad's window")
    }

    @Test func anUnreachableMachinesPaneStillCounts() {
        let m = model(reachable: false)
        #expect(PhoneOnScreen.of(m, workspace: w1) == OnScreen(focused: t("a"), visible: []))
    }
}
