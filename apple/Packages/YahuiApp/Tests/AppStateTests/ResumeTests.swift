import Foundation
import Testing
@testable import AppState

/// Back in the foreground (`AppModel.resumed`): the client checks its links at
/// once, and a link that died while the app was suspended is not shown as
/// down unless it is still down after the grace.
@Suite("Back in the foreground") @MainActor
struct ResumeTests {
    private func started() async -> (AppModel, FakeClient) {
        let c = Fixture.client()
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        for _ in 0..<200 where m.refreshCount == 0 {
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(2))
        }
        return (m, c)
    }

    /// What the library says while it re-makes a link that died: the hub is
    /// down, the machine unreachable, its catalog stale.
    private func drop(_ c: FakeClient) {
        c.hubList = [HubInfo(index: 0, gatewayId: "g1", connected: false)]
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: false, link: "offline")]
        var stale = Fixture.catalog()
        stale.stale = true
        c.catalogs["m1"] = stale
    }

    /// The link is back, with a newer catalog.
    private func heal(_ c: FakeClient) {
        c.hubList = [HubInfo(index: 0, gatewayId: "g1", connected: true)]
        c.machineList = [Fixture.machine]
        c.catalogs["m1"] = Fixture.catalog(revision: "2")
    }

    private func slot(_ m: AppModel) -> ConnectionSlot {
        ConnectionSlot.of(phase: m.connection.phase, hubs: m.connection.hubs,
                          machines: m.connection.machines, settled: m.connection.discoverySettled)
    }

    /// Shown as before the app left: hub connected, machine reachable, catalog current.
    private func showsLive(_ m: AppModel) -> Bool {
        m.connection.hubs.first?.connected == true && m.connection.machine("m1")?.reachable == true
            && m.catalog.catalog("m1")?.stale == false && slot(m) == .healthy
    }

    @Test func theLinksAreCheckedAtOnce() async {
        let (m, c) = await started()
        m.resumed()
        #expect(c.lock.withLock { c.calls.contains("recheck") })
    }

    @Test func aLinkBackWithinTheGraceIsNeverShownDown() async {
        let (m, c) = await started()
        var t = Date(timeIntervalSince1970: 1_000)
        m.now = { t }
        m.resumed()
        drop(c)
        m.refreshAll()
        #expect(showsLive(m))
        t += 0.6
        heal(c)
        m.refreshAll()
        #expect(showsLive(m))
        #expect(m.catalog.catalog("m1")?.revision == "2")
    }

    @Test func aLinkStillDownAfterTheGraceIsShown() async {
        let (m, c) = await started()
        var t = Date(timeIntervalSince1970: 1_000)
        m.now = { t }
        m.resumed()
        drop(c)
        m.refreshAll()
        #expect(showsLive(m))
        t += AppModel.resumeGrace
        m.refreshAll()
        #expect(m.connection.allHubsDown)
        #expect(slot(m) == .offline)
        #expect(m.catalog.catalog("m1")?.stale == true)
    }

    /// A link that looked alive but does not answer the check's ping is
    /// dropped up to two seconds after the return: held back too.
    @Test func aDropTheCheckFindsLaterIsHeldBackToo() async {
        let (m, c) = await started()
        var t = Date(timeIntervalSince1970: 1_000)
        m.now = { t }
        m.resumed()
        t += 2
        drop(c)
        m.refreshAll()
        #expect(showsLive(m))
        t += 0.5
        heal(c)
        m.refreshAll()
        #expect(showsLive(m))
    }

    @Test func withoutAReturnADropShowsAtOnce() async {
        let (m, c) = await started()
        drop(c)
        m.refreshAll()
        #expect(m.connection.allHubsDown)
        #expect(slot(m) == .offline)
    }

    @Test func longAfterTheReturnADropShowsAtOnce() async {
        let (m, c) = await started()
        var t = Date(timeIntervalSince1970: 1_000)
        m.now = { t }
        m.resumed()
        t += AppModel.resumeWindow
        drop(c)
        m.refreshAll()
        #expect(m.connection.allHubsDown)
    }
}
