import Foundation
import Observation
import Testing
@testable import AppState

/// The workspaces this device showed in the last 24 hours (one input of the Recent filter): kept in
/// this device's preferences, with a clock the tests set; Recent itself is the client's projection.
@Suite("Workspace visits") @MainActor
struct WorkspaceVisitsTests {
    final class Clock {
        var t = Date(timeIntervalSinceReferenceDate: 800_000_000)
        func advance(hours: Double) { t = t.addingTimeInterval(hours * 3600) }
    }

    static let a = WorkspaceRef(machineId: "machine-a", workspaceId: "w1")
    static let b = WorkspaceRef(machineId: "machine-b", workspaceId: "w1")
    static let c = WorkspaceRef(machineId: "machine-a", workspaceId: "w2")

    @Test func aVisitIsRecentFor24Hours() {
        let clock = Clock()
        let v = WorkspaceVisits(storage: MemoryStorage(), now: { clock.t })
        #expect(v.recent.isEmpty)
        v.visit(Self.a)
        let first = clock.t
        clock.advance(hours: 1)
        v.visit(Self.b)
        #expect(v.recent == [Self.a, Self.b], "the same workspace id on two machines is two workspaces")
        #expect(v.lastVisit(Self.a) == first)
        clock.advance(hours: 22.9)
        #expect(v.recent == [Self.a, Self.b], "23.9 hours after the first visit")
        clock.advance(hours: 0.1)
        #expect(v.recent == [Self.b], "24 hours after it: gone when read, without a write")
        #expect(v.lastVisit(Self.a) == nil)
        v.visit(Self.a)
        #expect(v.recent == [Self.a, Self.b] && v.lastVisit(Self.a) == clock.t, "a new visit brings it back with its time")
    }

    @Test func persistedInThisDevicesPreferences() {
        let clock = Clock()
        let storage = MemoryStorage()
        let v = WorkspaceVisits(storage: storage, now: { clock.t })
        v.visit(Self.a)
        clock.advance(hours: 2)
        v.visit(Self.c)
        let again = WorkspaceVisits(storage: storage, now: { clock.t })
        #expect(again.recent == [Self.a, Self.c])
        #expect(again.lastVisit(Self.a) == clock.t.addingTimeInterval(-2 * 3600) && again.lastVisit(Self.c) == clock.t)
        // Another device has its own preferences: its visits are not this one's.
        let other = WorkspaceVisits(storage: MemoryStorage(), now: { clock.t })
        other.visit(Self.b)
        #expect(WorkspaceVisits(storage: storage, now: { clock.t }).recent == [Self.a, Self.c])
        #expect(storage.values.keys.sorted() == [WorkspaceVisits.key])
    }

    @Test func aWritePrunesOldVisits() throws {
        let clock = Clock()
        let storage = MemoryStorage()
        let v = WorkspaceVisits(storage: storage, now: { clock.t })
        v.visit(Self.a)
        clock.advance(hours: 25)
        v.visit(Self.b)
        let saved = try #require(storage.load([WorkspaceVisits.Visit].self, forKey: WorkspaceVisits.key))
        #expect(saved.map(\.workspace) == [Self.b], "the visit older than 24 hours is not written again")
        clock.advance(hours: 1)
        v.visit(Self.a)
        v.visit(Self.c)
        let order = try #require(storage.load([WorkspaceVisits.Visit].self, forKey: WorkspaceVisits.key)).map(\.workspace)
        #expect(Set(order) == [Self.a, Self.b, Self.c] && order.last == Self.b, "the latest first")
    }

    @Test func savedOldVisitsAreNotRecent() {
        let clock = Clock()
        let storage = MemoryStorage()
        storage.save([WorkspaceVisits.Visit(workspace: Self.a, at: clock.t.addingTimeInterval(-25 * 3600)),
                      WorkspaceVisits.Visit(workspace: Self.b, at: clock.t.addingTimeInterval(-3600))], forKey: WorkspaceVisits.key)
        #expect(WorkspaceVisits(storage: storage, now: { clock.t }).recent == [Self.b])
    }

    /// The model's visits are this device's, in its preferences; the Recent filter reads them.
    @Test func theModelsRecentListReadsTheVisits() {
        let m = AppModel(storage: MemoryStorage())
        m.attach(Fixture.client())
        m.flushNow()
        m.window.setSidebarFilter(.recent)
        #expect(m.sidebarFilter == .recent)
        #expect(m.sidebarItems(filter: .recent, search: "").map(\.id) == ["empty:recent"])
        guard let row = m.sidebar.tree.allRows.first(where: { $0.kind == .workspace }), let mid = row.machineId,
              let wid = row.workspaceId else {
            Issue.record("the fixture has a workspace")
            return
        }
        m.visits.visit(WorkspaceRef(machineId: mid, workspaceId: wid))
        #expect(m.sidebarItems(filter: .recent, search: "").contains { $0.id == row.id })
    }

    /// The fixture's machine and a second one with a workspace (`n-v1`).
    static func twoMachines() -> FakeClient {
        let c = Fixture.client()
        c.machineList.append(MachineInfo(id: "m2", label: "box", reachable: true, link: "online"))
        c.tree.machines.append(SidebarRow(id: "n-m2", kind: .machine, title: "box", machineId: "m2", children: [
            SidebarRow(id: "n-v1", kind: .workspace, title: "gamma", machineId: "m2", runtimeId: "r2", workspaceId: "v1")
        ]))
        return c
    }

    /// The Recent filter takes the client's projection: the second machine's workspace, shown on
    /// another device (its machine's time), is listed though this device never showed it, with the
    /// rows that lead to it; this device's own visit still counts.
    @Test func theRecentFilterTakesTheClientsProjection() {
        let c = Self.twoMachines()
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        #expect(m.sidebarItems(filter: .recent, search: "").map(\.id) == ["empty:recent"])
        c.lock.withLock { c.shownElsewhere = [WorkspaceRef(machineId: "m2", workspaceId: "v1")] }
        let ids = m.sidebarItems(filter: .recent, search: "").map(\.id)
        #expect(ids.contains("n-v1") && !ids.contains("n-w1") && !ids.contains("n-w2"), "\(ids)")
        m.visits.visit(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        let both = m.sidebarItems(filter: .recent, search: "").map(\.id)
        #expect(both.contains("n-v1") && both.contains("n-w1") && !both.contains("n-w2"), "\(both)")
    }

    final class Flag: @unchecked Sendable { var on = false }

    /// A machine's new time alone (another device showed a workspace) recomputes what reads Recent;
    /// another catalog change does not.
    @Test func aNewTimeAloneRecomputesRecent() {
        let c = Fixture.client()
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        let flag = Flag()
        withObservationTracking { _ = m.recentWorkspaces } onChange: { flag.on = true }
        var other = Fixture.catalog(revision: "2")
        other.terminals[0].status = "working"
        c.lock.withLock { c.catalogs["m1"] = other }
        m.refreshAll()
        #expect(!flag.on, "a status change is not a new time")
        var shown = other
        shown.revision = "3"
        shown.workspaces[1].shownAt = "2026-12-01T09:05:00.000Z"
        c.lock.withLock { c.catalogs["m1"] = shown }
        m.refreshAll()
        #expect(flag.on)
        #expect(m.catalog.shownTimes("m1") == ["w2": "2026-12-01T09:05:00.000Z"])
    }

    /// A visit is told to the client, which sends `workspace.shown` (at most once a minute: the
    /// library's rule); a peek and a preload are not visits and send nothing.
    @Test func aVisitIsSentAPeekOrAPreloadIsNot() {
        let c = Fixture.client()
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        m.showPeek(terminalId: "x1", machineId: "m1")
        m.preloads.schedule()
        m.flushNow()
        #expect(c.lock.withLock { c.shownCalls }.isEmpty)
        let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        m.visits.visit(w1)
        m.visits.visit(w1)
        #expect(c.lock.withLock { c.shownCalls } == [w1, w1], "each visit; the library keeps the sends to one a minute")
    }
}
