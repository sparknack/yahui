import Foundation
import Testing
@testable import AppState

// Maximize in two layers: Herdr's zoom for a pane showing its
// terminal (shared), this window's maximize for a pane showing its chat.

@Suite("Maximize policy")
struct MaximizePolicyTests {
    let ids = ["a", "b", "c"]

    @Test func localWinsOverHerdrsZoom() {
        let s = MaximizePolicy.resolve(paneIds: ids, local: "a", shared: "b", localHandedOver: false)
        #expect(s == TabMaximize(shown: "a", local: "a", shared: "b"))
        #expect(s.sharedElsewhere == "b", "the tab's quiet note names Herdr's pane")
        let h = MaximizePolicy.resolve(paneIds: ids, local: nil, shared: "b", localHandedOver: false)
        #expect(h == TabMaximize(shown: "b", local: nil, shared: "b"))
        #expect(h.sharedElsewhere == nil)
    }

    @Test func herdrTakesOverAMaximizeShowingItsTerminal() {
        let s = MaximizePolicy.resolve(paneIds: ids, local: "a", shared: "a", localHandedOver: true)
        #expect(s == TabMaximize(shown: "a", local: nil, shared: "a"))
        // The same pane in its chat: still this window's.
        let c = MaximizePolicy.resolve(paneIds: ids, local: "a", shared: "a", localHandedOver: false)
        #expect(c.local == "a")
    }

    /// Herdr gives a zoomed pane the whole tab surface: the size the grid
    /// reports for a zoomed tab is one plate's (`.pane(zoomed)`), so the
    /// zoomed terminal fills its plate.
    @Test func aZoomedTabReportsOnePlatesSize() {
        let split: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))
        func size(_ t: LayoutTree?) -> (cols: Int, rows: Int) {
            PaneGeometry.viewSize(t, areaWidth: 1008, areaHeight: 616, gap: 8, header: 40, inset: 6, cellWidth: 8, cellHeight: 16)
        }
        let zoomed = size(.pane("b")), plate = size(nil), whole = size(split)
        #expect(zoomed.cols == plate.cols && zoomed.rows == plate.rows)
        #expect(zoomed.cols == 122 && zoomed.rows == 34)
        #expect(whole.cols < zoomed.cols, "the split's size leaves the zoomed terminal narrower than its plate")
    }

    @Test func goneOrLonePanesAreIgnored() {
        #expect(MaximizePolicy.resolve(paneIds: ids, local: "x", shared: "y", localHandedOver: false) == TabMaximize())
        #expect(MaximizePolicy.resolve(paneIds: ["a"], local: "a", shared: "a", localHandedOver: false) == TabMaximize())
    }

    @Test func toggleChoosesTheLayer() {
        let none = TabMaximize()
        #expect(MaximizePolicy.toggle("a", state: none, terminalView: true, canZoom: true) == .zoom("a"))
        #expect(MaximizePolicy.toggle("a", state: none, terminalView: false, canZoom: true) == .setLocal("a"))
        #expect(MaximizePolicy.toggle("a", state: none, terminalView: true, canZoom: false) == .setLocal("a"),
                "herdr-core: local for both views")
        // Restore: this window's maximize first, then Herdr's zoom.
        let both = TabMaximize(shown: "a", local: "a", shared: "a")
        #expect(MaximizePolicy.toggle("a", state: both, terminalView: false, canZoom: true) == .dropLocal)
        let shared = TabMaximize(shown: "a", local: nil, shared: "a")
        #expect(MaximizePolicy.toggle("a", state: shared, terminalView: false, canZoom: true) == .unzoom("a"),
                "a zoomed pane showing its chat stays Herdr's: Restore unzooms")
        #expect(MaximizePolicy.toggle("a", state: shared, terminalView: true, canZoom: true) == .unzoom("a"))
    }
}

@MainActor
func zoomClient(zoomed: String? = nil, chatOn p2: Bool = true) -> FakeClient {
    managedClient(extra: ["pane.zoom"]) { cat in
        if p2 {
            cat.terminals[1].chatBinding = .bound(conversationId: "conv-2", token: "t", agentKind: "claude", agentName: nil)
        }
        cat.tabs[0].zoomedPaneId = zoomed
    }
}

@MainActor
func zoomModel(_ c: FakeClient) async -> AppModel {
    let m = await startedModel(c)
    // A gate of its own: a zoom holds it until the catalog shows the zoom.
    m.zoomChanges.rest = LayoutRest()
    m.select(rowId: "n-w1")
    m.window.selectTab("t1", in: "w1")
    return m
}

@Suite("Maximize in two layers") @MainActor
struct MaximizeModelTests {
    @Test func aTerminalPaneZoomsInHerdr() async {
        let c = zoomClient()
        let m = await zoomModel(c)
        let t1 = m.displayedTab!
        #expect(m.canMaximize("m1", "p1") == .enabled)
        m.toggleMaximize("m1", "p1")
        await settle { !c.submits.isEmpty }
        #expect(c.submits.last?.kind == "pane.zoom")
        #expect(c.submits.last?.input == #"{"pane_id":"p1","zoomed":true}"#)
        #expect(m.window.maximizedPane(in: t1) == nil, "no maximize of this window")
        // The catalog shows the zoom: p1 alone, focused, Restore unzooms.
        await change(c, m) { $0.tabs[0].zoomedPaneId = "p1" }
        let z = m.displayedTab!
        #expect(m.shownAlone(in: z) == "p1")
        #expect(m.window.focusedPane(in: z) == "p1")
        #expect(m.tabSubtitle(z)?.contains("+1 pane") == true)
        m.toggleMaximize("m1", "p1")
        await settle { c.submits.count == 2 }
        #expect(c.submits.last?.input == #"{"pane_id":"p1","zoomed":false}"#)
    }

    @Test func aChatPaneMaximizesInThisWindowOnly() async {
        let c = zoomClient()
        let m = await zoomModel(c)
        #expect(m.paneMode("m1", "p2") == .chat)
        m.toggleMaximize("m1", "p2")
        #expect(m.shownAlone(in: m.displayedTab!) == "p2")
        #expect(m.maximize(in: m.displayedTab!).local == "p2")
        m.toggleMaximize("m1", "p2")
        #expect(m.shownAlone(in: m.displayedTab!) == nil)
        try? await Task.sleep(for: .milliseconds(20))
        #expect(c.submits.isEmpty, "no command")
    }

    @Test func withoutZoomBothViewsMaximizeLocally() async {
        let c = managedClient()
        let m = await zoomModel(c)
        m.toggleMaximize("m1", "p1")
        #expect(m.shownAlone(in: m.displayedTab!) == "p1")
        try? await Task.sleep(for: .milliseconds(20))
        #expect(c.submits.isEmpty)
    }

    @Test func localWinsAndTheTabNamesHerdrsZoom() async {
        let c = zoomClient()
        let m = await zoomModel(c)
        m.toggleMaximize("m1", "p2")
        // Someone zooms p1 in Herdr.
        await change(c, m) { $0.tabs[0].zoomedPaneId = "p1" }
        let t = m.displayedTab!
        #expect(m.shownAlone(in: t) == "p2", "this window keeps its pane")
        #expect(m.tabSubtitle(t)?.contains("Herdr: shell") == true)
        #expect(m.herdrZoomNote(t) == "Zoomed in Herdr on shell. Restore to see it.")
        #expect(m.terminalFocusPane(in: t) == "p1", "this window does not move Herdr's zoom")
        // Restore drops this window's maximize: Herdr's state shows.
        m.toggleMaximize("m1", "p2")
        #expect(m.shownAlone(in: m.displayedTab!) == "p1")
        #expect(m.herdrZoomNote(m.displayedTab!) == nil)
        try? await Task.sleep(for: .milliseconds(20))
        #expect(c.submits.isEmpty)
    }

    @Test func showTerminalTurnsALocalMaximizeIntoHerdrsZoom() async {
        let c = zoomClient()
        let m = await zoomModel(c)
        m.toggleMaximize("m1", "p2")
        m.togglePaneMode("m1", "p2")
        #expect(m.paneMode("m1", "p2") == .terminal)
        await settle { !c.submits.isEmpty }
        #expect(c.submits.last?.input == #"{"pane_id":"p2","zoomed":true}"#)
        // Until the catalog shows the zoom, the pane stays alone on screen.
        #expect(m.shownAlone(in: m.displayedTab!) == "p2")
        await change(c, m) { $0.tabs[0].zoomedPaneId = "p2" }
        let t = m.displayedTab!
        #expect(m.shownAlone(in: t) == "p2")
        #expect(m.window.maximizedPane(in: t) == nil, "handed over to Herdr")
        // Herdr unzooms later: this window shows the split, not an old maximize.
        await change(c, m) { $0.tabs[0].zoomedPaneId = nil }
        #expect(m.shownAlone(in: m.displayedTab!) == nil)
    }

    @Test func aZoomedPaneShowingItsChatStaysZoomed() async {
        let c = zoomClient(zoomed: "p2")
        let m = await zoomModel(c)
        let t = m.displayedTab!
        #expect(m.paneMode("m1", "p2") == .chat)
        #expect(m.shownAlone(in: t) == "p2")
        #expect(m.maximize(in: t).local == nil)
        m.toggleMaximize("m1", "p2")
        await settle { !c.submits.isEmpty }
        #expect(c.submits.last?.input == #"{"pane_id":"p2","zoomed":false}"#)
    }

    @Test func aZoomedTabMovesItsZoomWithFocusAndRefusesMoves() async {
        let c = zoomClient(zoomed: "p1", chatOn: false)
        let m = await zoomModel(c)
        #expect(m.focusedPaneId == "p1")
        m.focusPane(.right)
        await settle { !c.submits.isEmpty }
        #expect(c.submits.last?.input == #"{"pane_id":"p2","zoomed":true}"#)
        #expect(m.canMovePane("m1", "p1") == .disabled("Herdr can’t move panes into or out of a zoomed tab"))
        #expect(m.canMovePane("m1", "p3", toTab: "t1") == .disabled("Herdr can’t move panes into or out of a zoomed tab"))
        // A tab of another workspace is a destination only where the runtime moves panes between workspaces.
        #expect(m.canMovePane("m1", "p3", toTab: "t3") == .hidden)
        let between = managedClient(extra: ["pane.zoom", "pane.move:other_workspace"]) { $0.tabs[0].zoomedPaneId = "p1" }
        let m2 = await zoomModel(between)
        #expect(m2.canMovePane("m1", "p3", toTab: "t3") == .enabled)
    }

    @Test func offlineDisablesTheZoomNotTheChatMaximize() async {
        let c = zoomClient()
        let m = await zoomModel(c)
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: false)]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.reachable == false }
        #expect(m.canMaximize("m1", "p1") == .disabled("mac is offline"))
        #expect(m.canMaximize("m1", "p2") == .enabled)
    }
}
