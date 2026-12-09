import Foundation
import Observation
import Testing
@testable import AppState

/// How narrowly the stores' observation reaches: a view reading one
/// machine is not invalidated by another machine's change.
@Suite("Invalidation") @MainActor
struct InvalidationTests {
    /// Two machines, each with the fixture's catalog.
    private func twoMachines() async -> (FakeClient, AppModel) {
        let c = Fixture.client()
        var other = Fixture.catalog()
        other.machineId = "m2"
        c.machineList = [Fixture.machine, MachineInfo(id: "m2", label: "other", reachable: true, link: "online")]
        c.catalogs["m2"] = other
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        for _ in 0..<200 where m.catalog.catalog("m2") == nil {
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(2))
        }
        return (c, m)
    }

    /// Whether reading `read` would be invalidated by `change`.
    private func invalidates(_ read: () -> Void, by change: () -> Void) -> Bool {
        final class Flag: @unchecked Sendable { var fired = false }
        let flag = Flag()
        withObservationTracking(read) { flag.fired = true }
        change()
        return flag.fired
    }

    @Test func oneMachinesReadersIgnoreAnotherMachine() async {
        let (c, m) = await twoMachines()
        #expect(m.catalog.catalog("m2") != nil)
        let other = {
            c.catalogs["m2"]?.revision = "\(Int.random(in: 10...99_999))"
            m.catalog.refresh(["m2"], from: c)
        }
        #expect(!invalidates({ _ = m.catalog.catalog("m1") }, by: other))
        #expect(!invalidates({ _ = m.catalog.workspace(WorkspaceRef(machineId: "m1", workspaceId: "w1")) }, by: other))
        #expect(!invalidates({ _ = m.catalog.tabs(WorkspaceRef(machineId: "m1", workspaceId: "w1")) }, by: other))
        // Its own machine, and every machine, still do.
        #expect(invalidates({ _ = m.catalog.catalog("m2") }, by: other))
        #expect(invalidates({ _ = m.catalog.catalogs }, by: other))
    }

    @Test func aMachineWithoutCatalogYetIsNotifiedWhenItArrives() async {
        let (c, m) = await twoMachines()
        c.machineList.append(MachineInfo(id: "m3", label: "third", reachable: true, link: "online"))
        var third = Fixture.catalog()
        third.machineId = "m3"
        #expect(m.catalog.catalog("m3") == nil)
        #expect(invalidates({ _ = m.catalog.catalog("m3") }, by: {
            c.catalogs["m3"] = third
            m.refreshAll()
        }))
        #expect(m.catalog.catalog("m3") != nil)
        #expect(m.catalog.catalogs.keys.sorted() == ["m1", "m2", "m3"])
    }

    /// The unplaced terminals are worked out once per catalog and follow it when it changes.
    @Test func unplacedTerminalsFollowTheCatalog() async {
        let (c, m) = await twoMachines()
        #expect(m.unplacedTerminals(machineId: "m1").isEmpty)
        var cat = c.catalogs["m1"]!
        cat.runtimes[0].capabilities.append("terminal.unplace")
        cat.terminals.append(TerminalInfo(id: "x9", runtimeId: "r1", label: "loose", workspaceId: "w1"))
        cat.revision = "2"
        c.catalogs["m1"] = cat
        #expect(invalidates({ _ = m.unplacedTerminals(machineId: "m1") }, by: { m.catalog.refresh(["m1"], from: c) }))
        #expect(m.unplacedTerminals(machineId: "m1")["w1"]?.map(\.id) == ["x9"])
        #expect(!invalidates({ _ = m.unplacedTerminals(machineId: "m1") }, by: {
            c.catalogs["m2"]?.revision = "7"
            m.catalog.refresh(["m2"], from: c)
        }))
        cat.terminals.removeLast()
        cat.revision = "3"
        c.catalogs["m1"] = cat
        m.catalog.refresh(["m1"], from: c)
        #expect(m.unplacedTerminals(machineId: "m1").isEmpty)
    }

    /// An agent's status change reaches its row's status only: the sidebar's shape (its list)
    /// and the other rows are not invalidated; a renamed row changes the shape.
    @Test func aStatusChangeInvalidatesThatRowOnly() async {
        let (c, m) = await twoMachines()
        #expect(m.sidebar.live(m.sidebar.shape.machines[0].children[0]) == m.sidebar.tree.machines[0].children[0])
        #expect(m.sidebar.shape.machines[0].children[0].status == nil)
        var t = c.tree
        t.machines[0].children[0].status = SidebarRowStatus(state: "working", attention: false, terminalId: "x2")
        t.machines[0].children[0].attentionCount = 0
        let change = {
            c.tree = t
            m.sidebar.refresh(from: c)
        }
        let (other, this) = (m.sidebar.status("n-w2"), m.sidebar.status("n-w1"))
        #expect(!invalidates({ _ = m.sidebar.shape }, by: change))
        // (Applied already: set the old tree back, then the new one, for each reader.)
        let back = { c.tree = Fixture.tree; m.sidebar.refresh(from: c) }
        back()
        #expect(!invalidates({ _ = other.status; _ = other.attentionCount }, by: change))
        back()
        #expect(invalidates({ _ = this.status }, by: change))
        #expect(m.sidebar.status("n-w1").status?.state == "working")
        #expect(m.sidebar.live(m.sidebar.shape.machines[0].children[0]) == m.sidebar.tree.machines[0].children[0])
        t.machines[0].children[0].title = "renamed"
        #expect(invalidates({ _ = m.sidebar.shape }, by: change))
    }

    /// Readers of a machine's runtimes, agents, conversations and remotes are not invalidated by
    /// a status change in its catalog.
    @Test func derivedCatalogValuesIgnoreStatusChanges() async {
        let (c, m) = await twoMachines()
        #expect(m.catalog.agentKind("m1", "x2") == "claude")
        #expect(m.catalog.runtimes("m1").map(\.id) == ["r1"])
        let status = {
            c.catalogs["m1"]?.terminals[1].status = "working"
            c.catalogs["m1"]?.revision = "9"
            m.catalog.refresh(["m1"], from: c)
        }
        #expect(!invalidates({
            _ = m.catalog.agentKind("m1", "x2"); _ = m.catalog.runtimes("m1"); _ = m.catalog.conversationId("m1", "x2")
            _ = m.catalog.remoteURL(WorkspaceRef(machineId: "m1", workspaceId: "w1")); _ = m.unplacedTerminals(machineId: "m1")
            _ = m.catalog.isMovable(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        }, by: status))
        #expect(m.catalog.catalog("m1")?.terminal("x2")?.status == "working")
        #expect(invalidates({ _ = m.catalog.agentKind("m1", "x2") }, by: {
            c.catalogs["m1"]?.terminals[1].agentKind = "codex"
            c.catalogs["m1"]?.revision = "10"
            m.catalog.refresh(["m1"], from: c)
        }))
        #expect(m.catalog.agentKind("m1", "x2") == "codex")
    }

    /// The sidebar footer and the menus read the selected row and New Workspace's availability:
    /// neither follows an agent's status (both were evaluated again on every one).
    @Test func selectionAndNewWorkspaceIgnoreStatusChanges() async {
        let (c, m) = await twoMachines()
        m.select(rowId: "n-w1")
        #expect(m.selectedRow?.id == "n-w1")
        var t = c.tree
        t.machines[0].children[0].status = SidebarRowStatus(state: "working", attention: false, terminalId: "x2")
        let status = {
            c.tree = t
            m.sidebar.refresh(from: c)
            c.catalogs["m1"]?.terminals[1].status = "working"
            c.catalogs["m1"]?.revision = "9"
            m.catalog.refresh(["m1"], from: c)
        }
        #expect(!invalidates({ _ = m.selectedRow; _ = m.canNewWorkspace; _ = m.menuWorkspace }, by: status))
        #expect(m.sidebar.status("n-w1").status?.state == "working")
        #expect(m.selectedRow?.id == "n-w1" && m.selectedRow?.status == nil)
    }

    @Test func anUnchangedRefreshInvalidatesNothing() async {
        let (c, m) = await twoMachines()
        #expect(!invalidates({ _ = m.catalog.catalogs }, by: { m.catalog.refresh(["m1", "m2"], from: c) }))
    }
}
