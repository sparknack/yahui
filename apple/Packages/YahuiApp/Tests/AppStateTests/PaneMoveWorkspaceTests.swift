import Foundation
import Testing
@testable import AppState

/// A pane into another workspace: which workspaces can take it (the catalog and the runtime's capabilities only),
/// Move to Workspace ▸, what it sends, and what follows the pane to the new id the runtime gives it there.
@Suite("Pane into another workspace") @MainActor
struct PaneMoveWorkspaceTests {
    static let across = ["pane.move:other_workspace"]

    /// The pane p1 in w1; w2 and w5 of the same runtime (in their order); w7 of another runtime of the same machine.
    static func client(_ extra: [String] = across) -> FakeClient {
        managedClient(extra: extra) { cat in
            cat.workspaces.append(WorkspaceInfo(id: "w7", runtimeId: "r9", label: "elsewhere", order: 3))
        }
    }

    static func ref(_ w: String, on machine: String = "m1") -> WorkspaceRef { WorkspaceRef(machineId: machine, workspaceId: w) }

    @Test func theTargetsAreTheOtherWorkspacesOfThePanesRuntimeWithTheEntry() async {
        let m = await startedModel(Self.client())
        #expect(m.paneMoveWorkspaces("m1", "p1").map(\.id) == ["w2", "w5"])
        #expect(m.canMovePane("m1", "p1", toWorkspace: Self.ref("w5")) == .enabled)
        for w in ["w1", "w7", "nope"] {
            #expect(m.canMovePane("m1", "p1", toWorkspace: Self.ref(w)) == .hidden, "\(w): not a target")
        }
        #expect(m.canMovePane("m1", "p1", toWorkspace: Self.ref("w5", on: "m2")) == .hidden, "another machine")
        let without = await startedModel(Self.client([]))
        #expect(without.paneMoveWorkspaces("m1", "p1").isEmpty, "the runtime does not state the entry")
        #expect(without.canMovePane("m1", "p1", toWorkspace: Self.ref("w5")) == .hidden)
    }

    @Test func theMenuSendsANewTabThereAndTheWindowStays() async {
        let c = Self.client()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"pane_id":"p9"}"#) }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        let workspace = m.window.selectedWorkspace, tabs = m.window.selectedTabs
        await m.movePane("m1", "p1", to: .newTabIn("w5"))
        #expect(c.submits.map(\.kind) == ["pane.move"])
        #expect(c.submits.last?.input == #"{"destination":{"new_tab_in":"w5"},"pane_id":"p1"}"#)
        #expect(m.window.selectedWorkspace == workspace && m.window.selectedTabs == tabs, "the window stays")
        await m.movePane("m1", "p1", to: .newTabIn("w7"))
        #expect(c.submits.count == 1, "not a target: nothing sent")
    }

    @Test func whatIsKeptForThePaneFollowsItsNewId() async {
        let c = Self.client()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"pane_id":"p9"}"#) }
        let m = await startedModel(c)
        m.chats.setMode(.chat, machineId: "m1", paneId: "p1")
        m.chats.setRenderer(.web, machineId: "m1", paneId: "p1")
        m.chats.setPosition(#"{"row":"r3"}"#, machineId: "m1", conversationId: "conv")
        m.chats.toggleComposerHidden(machineId: "m1", paneId: "p1")
        m.chats.setDraft("half a sentence", key: "m1/p1")
        await m.movePane("m1", "p1", to: .newTabIn("w5"))
        #expect(m.chats.modes["m1/p9"] == .chat && m.chats.modes["m1/p1"] == nil)
        #expect(m.chats.renderer(machineId: "m1", paneId: "p9") == .web)
        #expect(m.chats.renderers["m1/p1"] == nil)
        #expect(m.chats.position(machineId: "m1", conversationId: "conv") == #"{"row":"r3"}"#, "the conversation's, wherever its pane goes")
        #expect(m.chats.composerHidden(machineId: "m1", paneId: "p9") && !m.chats.composerHidden(machineId: "m1", paneId: "p1"))
        #expect(m.chats.draft(key: "m1/p9") == "half a sentence" && m.chats.draft(key: "m1/p1").isEmpty)
    }

    @Test func aRefusedMoveKeepsEverythingUnderTheOldId() async {
        let c = Self.client()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "command_not_supported", errorMessage: "no") }
        let m = await startedModel(c)
        m.chats.setMode(.chat, machineId: "m1", paneId: "p1")
        await m.movePane("m1", "p1", to: .newTabIn("w5"))
        #expect(m.chats.modes["m1/p1"] == .chat)
    }

    @Test func moveToWorkspaceListsTheWorkspacesThatTakeThePane() {
        var i = PaneMenuContent.Input(commands: [:], move: .enabled,
                                      workspaces: [.init(id: "w5", name: "feat-a"), .init(id: "w6", name: "docs")])
        func entry() -> PaneMenuEntry? { PaneMenuContent.sections(i).flatMap { $0 }.first { $0.id == "moveToWorkspace" } }
        #expect(entry()?.opens?.flatMap { $0 }.map(\.kind) == [.action(.move(.newTabIn("w5"))), .action(.move(.newTabIn("w6")))])
        #expect(entry()?.opens?.flatMap { $0 }.map(\.title) == ["feat-a", "docs"])
        i.move = .disabled("Offline")
        #expect(entry()?.availability == .disabled("Offline") && entry()?.opens == nil, "drawn disabled with its reason")
        i.workspaces = []
        #expect(entry() == nil, "no workspace can take it: no entry")
    }

    /// The catalog after p1 went into a new tab t9 of w5 as p9 (the same terminal).
    static func movedIntoW5(_ cat: inout CatalogSnapshot) {
        guard let i = cat.panes.firstIndex(where: { $0.id == "p1" }), let w = cat.workspaces.firstIndex(where: { $0.id == "w5" })
        else { return }
        cat.tabs[0].paneIds.removeAll { $0 == "p1" }
        cat.tabs[0].layout = .pane(cat.tabs[0].paneIds[0])
        cat.workspaces[w].tabIds.append("t9")
        cat.tabs.append(TabInfo(id: "t9", workspaceId: "w5", runtimeId: "r1", label: "shell", order: 2, paneIds: ["p9"], layout: .pane("p9")))
        cat.panes[i].id = "p9"; cat.panes[i].workspaceId = "w5"; cat.panes[i].tabId = "t9"
        for j in cat.terminals.indices where cat.terminals[j].paneIds.contains("p1") { cat.terminals[j].paneIds = ["p9"] }
    }

    @Test func aCatalogListingThePaneThereBeforeTheAnswerHandsItsStateOverFirst() async {
        let c = Self.client()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"pane_id":"p9"}"#) }
        let m = await startedModel(c)
        m.chats.setMode(.chat, machineId: "m1", paneId: "p1")
        m.chats.setDraft("half a sentence", key: "m1/p1")
        c.holds = ["pane.move"]
        let move = Task { await m.movePane("m1", "p1", to: .newTabIn("w5")) }
        await settle { !c.submits.isEmpty }
        await change(c, m, Self.movedIntoW5)
        #expect(m.chats.modes["m1/p9"] == .chat && m.chats.modes["m1/p1"] == nil, "no view of p9 is drawn without its mode")
        #expect(m.chats.draft(key: "m1/p9") == "half a sentence")
        m.chats.setDraft("more", key: "m1/p9")
        c.release("pane.move")
        await move.value
        #expect(m.chats.modes["m1/p9"] == .chat)
        #expect(m.chats.draft(key: "m1/p9") == "more", "the answer hands nothing over again")
    }

    @Test func theSharedRuleForARowAndForThePlusOfTheWorkspaceShown() {
        let p = TouchDrop.Pane(machineId: "m1", paneId: "p1", tabId: "t1", move: .enabled, workspaceId: "w1")
        #expect(TouchDrop.overWorkspace(p, workspace: "w5", machineId: "m1", toWorkspace: .enabled) == .newTabIn("w5"))
        #expect(TouchDrop.overWorkspace(p, workspace: "w1", machineId: "m1", toWorkspace: .hidden) == .home)
        #expect(TouchDrop.overWorkspace(p, workspace: "w7", machineId: "m1", toWorkspace: .hidden) == nil, "not a target")
        #expect(TouchDrop.overWorkspace(p, workspace: "w5", machineId: "m2", toWorkspace: .enabled) == nil, "another machine")
        #expect(TouchDrop.overWorkspace(p, workspace: "w5", machineId: "m1", toWorkspace: .disabled("Offline")) == .refused("Offline"))
        #expect(TouchDrop.overNewTab(p, machineId: "m1", workspace: "w5", toWorkspace: .enabled) == .newTabIn("w5"), "＋ names the workspace shown")
        #expect(TouchDrop.overNewTab(p, machineId: "m1", workspace: "w1", toWorkspace: .hidden) == .newTab)
        #expect(TouchDrop.command(.pane(p), .newTabIn("w5")) == .move(machineId: "m1", paneId: "p1", to: .newTabIn("w5")))
    }

    @Test func whileThePaneIsCarriedTheRowsItCannotGoToAreDimmed() async {
        let m = await startedModel(Self.client())
        func row(_ id: String, _ kind: SidebarRowKind, _ machine: String, _ w: String? = nil) -> SidebarRow {
            SidebarRow(id: id, kind: kind, title: id, machineId: machine, workspaceId: w)
        }
        #expect(!m.dimsWhileCarrying("m1", "p1", row: row("a", .workspace, "m1", "w1")), "its own workspace")
        #expect(!m.dimsWhileCarrying("m1", "p1", row: row("b", .workspace, "m1", "w5")))
        #expect(m.dimsWhileCarrying("m1", "p1", row: row("c", .workspace, "m1", "w7")), "another runtime")
        #expect(m.dimsWhileCarrying("m1", "p1", row: row("d", .workspace, "m2", "w5")), "another machine")
        #expect(!m.dimsWhileCarrying("m1", "p1", row: row("e", .machine, "m1")))
        #expect(m.dimsWhileCarrying("m1", "p1", row: row("f", .machine, "m2")))
        let without = await startedModel(Self.client([]))
        #expect(without.dimsWhileCarrying("m1", "p1", row: row("b", .workspace, "m1", "w5")), "no capability")
    }

    /// A machine's header, the line the sidebar draws for the machine, is dimmed while a pane of another machine
    /// is carried, and not for the pane's own machine.
    @Test func whileThePaneIsCarriedTheHeaderOfAnotherMachineIsDimmed() async {
        let m = await startedModel(Self.client())
        let tree = SidebarTree(machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "machine-a", machineId: "m1"),
                                          SidebarRow(id: "machine:m2", kind: .machine, title: "machine-b", machineId: "m2")])
        let headers = SidebarItems.flatten(tree, collapsed: [], expandedUnplaced: [], runtimes: { _ in [] }, unplaced: { _ in [:] })
            .filter { $0.kind == .machine }
        #expect(headers.map(\.id) == ["machine:m1", "machine:m2"])
        #expect(headers.compactMap { $0.row.map { m.dimsWhileCarrying("m1", "p1", row: $0) } } == [false, true])
    }

    @Test func aTabOfAnotherWorkspaceTakesThePaneOnlyWhereThatWorkspaceDoes() async {
        let m = await startedModel(Self.client())
        #expect(m.canMovePane("m1", "p1", toTab: "t5") == .enabled)
        #expect(m.paneDropTarget("m1", "p1", overTab: "t5").offer.swap == false, "no swap across workspaces")
        #expect(!m.paneDropTarget("m1", "p1", overTab: "t5").offer.sides.isEmpty)
        let without = await startedModel(Self.client([]))
        #expect(without.canMovePane("m1", "p1", toTab: "t5") == .hidden)
        #expect(without.paneDropTarget("m1", "p1", overTab: "t5") == .none)
    }

    /// The pointer over the sidebar's row of w5 (0…100 × 0…20), the window's tab row and plates elsewhere.
    static func drag(_ m: AppModel) -> PanePointerDrag {
        let d = PanePointerDrag()
        d.springDelay = .milliseconds(20)
        d.rowFrames = { [.init(workspace: Self.ref("w5"), rowId: "n-w5", frame: CGRect(x: 0, y: 0, width: 100, height: 20))] }
        return d
    }

    @Test func aRestOnARowShowsThatWorkspaceAndACancelGoesBack() async {
        let m = await startedModel(Self.client())
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        let d = Self.drag(m)
        d.begin("p1", model: m, at: CGPoint(x: 500, y: 500), springs: true)
        #expect(m.window.carriedPane == .init(machineId: "m1", paneId: "p1"))
        d.moved(to: CGPoint(x: 10, y: 10))
        #expect(d.preview?.outcome == .newTabIn("w5"))
        #expect(m.window.selectedWorkspace == w1, "not before the delay")
        await settle { m.window.selectedWorkspace == Self.ref("w5") }
        #expect(m.window.selectedRowId == "n-w5")
        d.moved(to: CGPoint(x: 500, y: 500))
        d.cancel()
        #expect(m.window.selectedWorkspace == w1 && m.window.selectedRowId == "n-w1" && m.window.selectedTabs["w1"] == "t1")
        #expect(m.window.carriedPane == nil, "the rows return in the frame the drag ends")
    }

    @Test func aDragLeavingTheRowBeforeTheDelayOpensNothing() async {
        let m = await startedModel(Self.client())
        m.select(rowId: "n-w1")
        let d = Self.drag(m)
        d.springDelay = .milliseconds(200)
        d.begin("p1", model: m, at: CGPoint(x: 500, y: 500), springs: true)
        d.moved(to: CGPoint(x: 10, y: 10))
        d.moved(to: CGPoint(x: 500, y: 500))
        try? await Task.sleep(for: .milliseconds(400))
        #expect(m.window.selectedWorkspace == w1)
        d.cancel()
    }

    /// The rule a touch sidebar's rows and ＋ ask (the pointer asks the same): a row that takes the pane, its own row,
    /// a row that refuses it or is no target; a rest that opens, and ＋ of the workspace a rest showed.
    @Test func aCarriedPaneOverARowOrThePlusOfTheWorkspaceShown() async {
        let c = Self.client()
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        func pane() -> TouchDrop.Pane {
            TouchDrop.Pane(machineId: "m1", paneId: "p1", tabId: "t1", move: m.canMovePane("m1", "p1"), workspaceId: "w1")
        }
        let p = pane()
        #expect(m.paneOverRow(p, Self.ref("w5")) == .newTabIn("w5"))
        #expect(m.paneOverRow(p, w1) == .home)
        #expect(m.paneOverRow(p, Self.ref("w7")) == nil && m.paneOverRow(p, Self.ref("w5", on: "m2")) == nil, "no target")
        #expect(m.paneRestOpens(p, Self.ref("w5")))
        #expect(!m.paneRestOpens(p, w1), "its own, shown: nothing to open")
        #expect(!m.paneRestOpens(p, Self.ref("w7")))
        #expect(m.paneOverNewTab(p) == .newTab)
        m.springOpen(workspace: Self.ref("w5"), sidebarOver: false)
        #expect(m.window.selectedWorkspace == Self.ref("w5") && m.window.selectedRowId == "n-w5", "the row selected with it")
        #expect(m.paneOverNewTab(p) == .newTabIn("w5"), "＋ names the workspace shown")
        #expect(m.paneRestOpens(p, w1), "a rest on its own row goes back there")
        m.window.endSpringOpen(taken: false)
        #expect(m.window.selectedWorkspace == w1 && m.window.selectedRowId == "n-w1" && m.window.selectedTabs["w1"] == "t1")
        var none = p
        none.move = .hidden
        #expect(m.paneOverRow(none, Self.ref("w5")) == nil && m.paneOverNewTab(none) == nil, "no pane.move: nothing")
        await change(c, m) { $0.tabs[0].zoomedPaneId = "p1" }
        let zoomed = pane()
        #expect(m.paneOverRow(zoomed, Self.ref("w5")) == .refused(L10n.t("availability.zoomedTab")))
        #expect(!m.paneRestOpens(zoomed, Self.ref("w5")), "a refusing row opens nothing")
    }

    /// Touch: a rest on a row that opens its workspace closes a sidebar lying over the plates, so its tabs, its ＋
    /// and its plates can be reached; it stays closed when the drag ends taking nothing or a drop. A sidebar beside
    /// the plates stays, and a rest that opens nothing closes nothing.
    @Test func aRestThatOpensAWorkspaceClosesASidebarOverThePlates() async {
        let m = await startedModel(Self.client())
        m.select(rowId: "n-w1")
        m.window.sidebarVisible = true
        m.springOpen(workspace: w1, sidebarOver: true)
        #expect(m.window.sidebarVisible, "its own workspace, shown: nothing opens, nothing closes")
        m.springOpen(workspace: Self.ref("w5"), sidebarOver: false)
        #expect(m.window.selectedWorkspace == Self.ref("w5") && m.window.sidebarVisible, "beside the plates it stays")
        m.window.endSpringOpen(taken: false)
        m.springOpen(workspace: Self.ref("w5"), sidebarOver: true)
        #expect(m.window.selectedWorkspace == Self.ref("w5") && !m.window.sidebarVisible)
        m.window.endSpringOpen(taken: false)
        #expect(m.window.selectedWorkspace == w1 && !m.window.sidebarVisible, "a cancel goes back with it closed")
        m.window.sidebarVisible = true
        m.springOpen(workspace: Self.ref("w5"), sidebarOver: true)
        m.window.endSpringOpen(taken: true)
        #expect(m.window.selectedWorkspace == Self.ref("w5") && !m.window.sidebarVisible, "a drop leaves it closed")
    }

    /// Touch: the window's carried pane comes from the carry once its drag is under way, not from a long press that
    /// may still bring the menu, and never from a tab; the touch sidebar dims from it.
    @Test func aTouchCarryDimsTheRowsOnlyWhileItsDragIsUnderWay() async {
        let p = TouchDrop.Pane(machineId: "m1", paneId: "p1", tabId: "t1", move: .enabled, workspaceId: "w1")
        var carry = TouchCarry()
        carry.lift(.pane(p), confirmed: false)
        #expect(carry.carriedPane == nil)
        carry.confirm()
        #expect(carry.carriedPane == .init(machineId: "m1", paneId: "p1"))
        _ = carry.end(now: 0)
        #expect(carry.carriedPane == nil)
        carry.lift(.tab(machineId: "m1", tabId: "t1"), confirmed: true)
        #expect(carry.carriedPane == nil, "a tab dims nothing")

        let m = await startedModel(Self.client())
        #expect(!m.carriedPaneDims(workspace: Self.ref("w7")) && !m.carriedPaneDims(machine: "m2"), "nothing carried")
        m.window.carriedPane = .init(machineId: "m1", paneId: "p1")
        #expect(m.carriedPaneDims(workspace: Self.ref("w7")), "another runtime")
        #expect(m.carriedPaneDims(workspace: Self.ref("w5", on: "m2")), "another machine")
        #expect(!m.carriedPaneDims(workspace: Self.ref("w5")) && !m.carriedPaneDims(workspace: w1))
        #expect(m.carriedPaneDims(machine: "m2") && !m.carriedPaneDims(machine: "m1"))
    }

    @Test func aDropOnARowSendsANewTabThere() async {
        let c = Self.client()
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        let d = Self.drag(m)
        d.begin("p1", model: m, at: CGPoint(x: 500, y: 500), springs: false)
        #expect(m.window.paneDropRow == nil)
        d.moved(to: CGPoint(x: 10, y: 10))
        #expect(d.preview?.row == Self.ref("w5"))
        #expect(m.window.paneDropRow == Self.ref("w5"), "the sidebar highlights the row")
        d.moved(to: CGPoint(x: 500, y: 500))
        #expect(m.window.paneDropRow == nil, "off the row: no highlight")
        d.moved(to: CGPoint(x: 10, y: 10))
        #expect(d.release(at: CGPoint(x: 10, y: 10)))
        #expect(m.window.paneDropRow == nil && m.window.carriedPane == nil, "both end with the drag")
        await settle { !c.submits.isEmpty }
        #expect(c.submits.last?.input == #"{"destination":{"new_tab_in":"w5"},"pane_id":"p1"}"#)
    }
}
