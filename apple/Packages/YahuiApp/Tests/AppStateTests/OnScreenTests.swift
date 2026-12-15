import Foundation
import Observation
import Testing
@testable import AppState

// What the window draws as chat, told to the client for the order in which
// watches ask again after a reconnect (03.03 §8.2).

@Suite("On screen: the window")
struct OnScreenWindowTests {
    typealias Pane = PreloadScene.Pane

    func t(_ c: String) -> PreloadTarget { PreloadTarget(machineId: "m", conversationId: c) }

    /// The displayed tab: [p1 a (current), p2 b, p3 c].
    static let tab = PreloadScene.Tab(id: "t1", panes: [Pane(id: "p1", conversationId: "a"), Pane(id: "p2", conversationId: "b"),
                                                        Pane(id: "p3", conversationId: "c")], current: "p1")

    func window(_ tab: PreloadScene.Tab, alone: String? = nil, subagents: [String: String] = [:]) -> OnScreen {
        OnScreen.window(machineId: "m", tab: tab, alone: alone, subagents: subagents)
    }

    @Test func theFocusedChatPaneAndTheOtherPlates() {
        #expect(window(Self.tab) == OnScreen(focused: t("a"), visible: [t("b"), t("c")]))
    }

    @Test func focusOnATerminalPaneLeavesTheChatPanesVisible() {
        var tab = Self.tab
        tab.panes[0].conversationId = nil
        #expect(window(tab) == OnScreen(focused: nil, visible: [t("b"), t("c")]))
        // A pane showing its terminal is not visible either.
        tab.current = "p2"
        tab.panes[2].conversationId = nil
        #expect(window(tab) == OnScreen(focused: t("b"), visible: []))
    }

    @Test func aClosedSplitLeavesTheScreen() {
        var tab = Self.tab
        tab.panes.removeLast()
        #expect(window(tab) == OnScreen(focused: t("a"), visible: [t("b")]))
    }

    @Test func aPaneShownAloneIsTheOnlyOneDrawn() {
        var tab = Self.tab
        tab.current = "p2"
        #expect(window(tab, alone: "p2") == OnScreen(focused: t("b"), visible: []))
        tab.current = "p1"
        #expect(window(tab, alone: "p2") == OnScreen(focused: nil, visible: [t("b")]), "the focused pane is not drawn")
    }

    @Test func aConversationInTwoPanesIsListedOnce() {
        var tab = Self.tab
        tab.panes[2].conversationId = "a"
        tab.panes.append(Pane(id: "p6", conversationId: "b"))
        #expect(window(tab) == OnScreen(focused: t("a"), visible: [t("b")]))
    }

    /// A sub-agent shown with a drawn chat (its page's side view, the sheet opened from it) is visible, after
    /// its pane; with a pane showing its terminal, or a pane not drawn, it is not.
    @Test func aSubagentShownWithADrawnChatIsVisible() {
        #expect(window(Self.tab, subagents: ["p1": "s1", "p2": "s2"]) == OnScreen(focused: t("a"), visible: [t("s1"), t("b"), t("s2"), t("c")]))
        var tab = Self.tab
        tab.panes[1].conversationId = nil
        #expect(window(tab, subagents: ["p2": "s2"]) == OnScreen(focused: t("a"), visible: [t("c")]), "its pane shows its terminal")
        #expect(window(Self.tab, alone: "p1", subagents: ["p2": "s2"]) == OnScreen(focused: t("a"), visible: []), "its pane is not drawn")
        #expect(window(Self.tab, subagents: ["p2": "a"]) == OnScreen(focused: t("a"), visible: [t("b"), t("c")]), "listed once")
    }
}

/// How often what is on screen was read (a reader that wraps the window's).
@MainActor final class OnScreenReads { var count = 0 }

@Suite("On screen: told to the client") @MainActor
struct OnScreenModelTests {
    /// w1: t1 [p1 conv-1, p2 conv-2], t2 [p3 conv-3] (the workspace's active tab).
    func model() async -> (FakeClient, AppModel) {
        let c = managedClient { cat in
            cat.terminals[0].chatBinding = .bound(conversationId: "conv-1", token: "t", agentKind: "claude", agentName: nil)
            cat.terminals[1].chatBinding = .bound(conversationId: "conv-2", token: "t", agentKind: "claude", agentName: nil)
            cat.terminals[2].chatBinding = .bound(conversationId: "conv-3", token: "t", agentKind: "claude", agentName: nil)
        }
        return (c, await startedModel(c))
    }

    /// A few main-actor turns: a change the model follows has been read by then.
    func turns() async {
        for _ in 0..<20 { await Task.yield() }
        try? await Task.sleep(for: .milliseconds(20))
        for _ in 0..<20 { await Task.yield() }
    }

    /// Reads what is on screen through a counting reader (the window's own).
    func counted(_ m: AppModel) -> OnScreenReads {
        let reads = OnScreenReads()
        m.onScreenReader = { reads.count += 1; return m.windowOnScreen() }
        return reads
    }

    /// Whether a view whose body runs `read` would be evaluated again after `change`.
    func invalidates(_ read: () -> Void, by change: () -> Void) -> Bool {
        final class Flag: @unchecked Sendable { var fired = false }
        let flag = Flag()
        withObservationTracking(read) { flag.fired = true }
        change()
        return flag.fired
    }

    @Test func toldWhenWhatIsOnScreenChangesAndOnlyThen() async {
        let (c, m) = await model()
        await turns()
        let n = c.visibleCalls.count
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.count == n + 1 }
        #expect(c.visibleCalls.last == "visible m1/conv-3 []", "the active tab t2: t1's panes are not drawn")
        // A tab switch: t1's focused pane (its first) and the other plate.
        m.window.selectTab("t1", in: "w1")
        await settle { c.visibleCalls.count == n + 2 }
        #expect(c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2]")
        // Changes that leave what is on screen as it was: no call.
        m.window.focusPane("p1", in: "t1")
        m.window.sidebarVisible.toggle()
        await change(c, m) { $0.tabs[0].label = "renamed" }
        await turns()
        #expect(c.visibleCalls.count == n + 2)
        // Focus moves to the other plate.
        m.window.focusPane("p2", in: "t1")
        await settle { c.visibleCalls.count == n + 3 }
        #expect(c.visibleCalls.last == "visible m1/conv-2 [m1/conv-1]")
        // The focused pane shows its terminal: no chat pane has the focus, the other plate is still visible.
        m.chats.setMode(.terminal, machineId: "m1", paneId: "p2")
        await settle { c.visibleCalls.count == n + 4 }
        #expect(c.visibleCalls.last == "visible - [m1/conv-1]")
        // The window hidden, then shown.
        m.window.windowVisible = false
        await settle { c.visibleCalls.count == n + 5 }
        #expect(c.visibleCalls.last == "visible - []")
        m.window.windowVisible = true
        await settle { c.visibleCalls.count == n + 6 }
        #expect(c.visibleCalls.last == "visible - [m1/conv-1]")
        // The split closed: p1 leaves the tab.
        await change(c, m) { cat in
            cat.tabs[0].paneIds = ["p2"]
            cat.tabs[0].layout = .pane("p2")
            cat.panes.removeAll { $0.id == "p1" }
            cat.terminals.removeAll { $0.id == "x1" }
        }
        await settle { c.visibleCalls.count == n + 7 }
        #expect(c.visibleCalls.last == "visible - []")
        await turns()
        #expect(c.visibleCalls.count == n + 7)
    }

    /// A change and the watch of the pane it shows in one turn (the view is evaluated before the
    /// follow reads the change again): the client is told before the watch opens.
    @Test func aNewlyShownPanesWatchAsksAfterTheClientWasTold() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        await turns()
        c.conversation = PreloadFake("conv-1")
        m.window.selectTab("t1", in: "w1")
        _ = m.chatSession("m1", "p1")
        #expect(Array(c.onScreenLog.suffix(2)) == ["visible m1/conv-1 [m1/conv-2]", "watch conv-1"])
        // Its watch open, a later change is followed as before.
        let n = c.visibleCalls.count
        m.window.focusPane("p2", in: "t1")
        await settle { c.visibleCalls.count == n + 1 }
        #expect(c.visibleCalls.last == "visible m1/conv-2 [m1/conv-1]")
    }

    /// A sub-agent shown with a chat pane (`showSubagent`, as the chat page's side view and the sheet do
    /// before they watch it) is told before its watch opens, and counts while its pane draws its chat.
    @Test func aSubagentShownWithAChatIsToldBeforeItsWatchOpens() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        await settle { c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2]" }
        await turns()
        m.showSubagent("conv-9", machineId: "m1", paneId: "p2")
        _ = try? c.watchConversation(machineId: "m1", conversationId: "conv-9")
        #expect(Array(c.onScreenLog.suffix(2)) == ["visible m1/conv-1 [m1/conv-2,m1/conv-9]", "watch conv-9"])
        // Its pane shows its terminal: the sub-agent leaves the screen with it, and comes back with its chat.
        m.chats.setMode(.terminal, machineId: "m1", paneId: "p2")
        await settle { c.visibleCalls.last == "visible m1/conv-1 []" }
        #expect(c.visibleCalls.last == "visible m1/conv-1 []")
        m.chats.setMode(.chat, machineId: "m1", paneId: "p2")
        await settle { c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2,m1/conv-9]" }
        #expect(c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2,m1/conv-9]")
        // Closed.
        m.showSubagent(nil, machineId: "m1", paneId: "p2")
        await settle { c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2]" }
        #expect(c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2]")
    }

    /// A view's body opens a watch while the client has what is on screen: nothing is read for it,
    /// so the view does not depend on what it does not show (here the focus within the tab).
    @Test func aViewOpeningAWatchGainsNoDependencyOnWhatIsOnScreen() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        await settle { c.visibleCalls.last == "visible m1/conv-1 [m1/conv-2]" }
        await turns()
        c.conversation = PreloadFake("conv-2")
        #expect(!invalidates({ _ = m.chatSession("m1", "p2") }, by: { m.window.focusPane("p2", in: "t1") }))
        #expect(c.onScreenLog.last == "watch conv-2", "nothing to tell before it")
        await settle { c.visibleCalls.last == "visible m1/conv-2 [m1/conv-1]" }
    }

    /// A connection change: what is on screen does not depend on it, so it is not read again (an
    /// unreachable machine's chat pane still counts: it is what shows once the machine is back).
    @Test func aConnectionChangeIsNotFollowed() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        await turns()
        let reads = counted(m)
        #expect(reads.count == 1)
        c.machineList[0].reachable = false
        c.send(.machines)
        await settle { m.connection.machine("m1")?.reachable == false }
        await turns()
        #expect(reads.count == 1, "the connection is not read")
        #expect(c.visibleCalls.last == "visible m1/conv-3 []")
    }

    /// While the window is hidden only its showing is read: a tab switch, a pane's mode, a binding
    /// changed in a tab not displayed are not read until it shows.
    @Test func whileTheWindowIsHiddenOnlyItsShowingIsFollowed() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        let reads = counted(m)
        m.window.windowVisible = false
        await settle { c.visibleCalls.last == "visible - []" }
        await turns()
        let hidden = reads.count
        m.window.selectTab("t1", in: "w1")
        m.chats.setMode(.terminal, machineId: "m1", paneId: "p1")
        await change(c, m) {
            $0.terminals[2].chatBinding = .bound(conversationId: "conv-9", token: "t", agentKind: "claude", agentName: nil)
        }
        await turns()
        #expect(reads.count == hidden)
        // Shown: t1, its focused pane p1 shows its terminal, p2 its chat.
        m.window.windowVisible = true
        await settle { c.visibleCalls.last == "visible - [m1/conv-2]" }
        #expect(c.visibleCalls.last == "visible - [m1/conv-2]")
    }

    /// The window and preloading read the one displayed tab (here not the workspace's active one,
    /// with a pane shown alone), and preloading reads what it read before: every tab, the
    /// conversation each pane draws as chat, each tab's focused pane.
    @Test func theWindowAndPreloadingReadOneDisplayedTab() async {
        let (_, m) = await model()
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        m.window.focusPane("p2", in: "t1")
        m.window.setMaximized("p2", in: "t1")
        #expect(m.displayedTab?.id == "t1")
        #expect(m.windowOnScreen() == OnScreen(focused: PreloadTarget(machineId: "m1", conversationId: "conv-2"), visible: []))
        typealias Tab = PreloadScene.Tab
        typealias Pane = PreloadScene.Pane
        #expect(m.preloadScene() == PreloadScene(machineId: "m1", reachable: true, tabs: [
            Tab(id: "t1", panes: [Pane(id: "p1", conversationId: "conv-1"), Pane(id: "p2", conversationId: "conv-2")], current: "p2"),
            Tab(id: "t2", panes: [Pane(id: "p3", conversationId: "conv-3")], current: "p3")
        ], displayedTab: "t1"))
    }

    /// A return to the foreground with the window still hidden (on the Mac: a wake with the screen
    /// locked) tells nothing on screen; once the window shows, the client is told. The iPhone's
    /// return shows the window first: told in that turn, before the links are checked.
    @Test func aReturnWithTheWindowHiddenIsToldWhenItShows() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        m.window.windowVisible = false
        await settle { c.visibleCalls.last == "visible - []" }
        m.resumed()
        #expect(c.visibleCalls.last == "visible - []")
        m.window.windowVisible = true
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        #expect(c.visibleCalls.last == "visible m1/conv-3 []")
        m.window.windowVisible = false
        await settle { c.visibleCalls.last == "visible - []" }
        m.window.windowVisible = true
        m.resumed()
        #expect(c.visibleCalls.last == "visible m1/conv-3 []", "in the same turn")
    }

    /// A new client is told once, whatever is on screen: nothing (no workspace selected) included,
    /// and the same value the last client was told (at its attach, before its first flush).
    @Test func aNewClientIsToldOnce() async {
        let (c, m) = await model()
        await turns()
        #expect(c.visibleCalls == ["visible - []"])
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        let again = managedClient()
        m.stop()
        m.attach(again)
        #expect(again.visibleCalls == ["visible m1/conv-3 []"])
    }

    @Test func aPlatformReaderReplacesTheWindow() async {
        let (c, m) = await model()
        m.select(rowId: "n-w1")
        await settle { c.visibleCalls.last == "visible m1/conv-3 []" }
        m.onScreenReader = { OnScreen(focused: PreloadTarget(machineId: "m1", conversationId: "conv-9"), visible: []) }
        #expect(c.visibleCalls.last == "visible m1/conv-9 []", "told at once")
    }
}
