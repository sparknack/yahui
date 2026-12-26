import Foundation
import Testing
@testable import AppState

@MainActor
private func settle(_ model: AppModel, until: () -> Bool = { false }) async {
    for _ in 0..<200 {
        await Task.yield()
        if until() { return }
        try? await Task.sleep(for: .milliseconds(2))
    }
}

@MainActor
private func started(_ client: FakeClient = Fixture.client(), storage: MemoryStorage = MemoryStorage(),
                     groups: Bool = false) async -> AppModel {
    let model = AppModel(storage: storage)
    model.sidebar.groupsOffered = groups
    model.attach(client)
    await settle(model) { model.refreshCount > 0 }
    return model
}

@Suite("Stores fed by the bridge") @MainActor
struct BridgeTests {
    @Test func homeIndexKeepsPaneOrderAndRefreshesWithoutPruningForStatus() async {
        let c = NeedsYouTests.muteClient()
        let m = await started(c)
        let ref = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        let revision = m.catalog.navigationRevision
        #expect(m.catalog.tabCount(ref) == 2)
        #expect(m.catalog.placedTerminals("m1", workspaces: ["w1"]).map(\.id) == ["x1", "x2", "x3"])
        c.catalogs["m1"]?.terminals[1].status = "working"
        m.catalog.refresh(["m1"], from: c)
        #expect(m.catalog.navigationRevision == revision)
        #expect(m.catalog.placedTerminals("m1", workspaces: ["w1"])[1].status == "working")
        c.catalogs["m1"]?.panes[1].workspaceId = "w2"
        c.catalogs["m1"]?.tabs.removeLast()
        m.catalog.refresh(["m1"], from: c)
        #expect(m.catalog.navigationRevision != revision)
        #expect(m.catalog.tabCount(ref) == 1)
        #expect(m.catalog.placedTerminals("m1", workspaces: ["w1"]).map(\.id) == ["x1", "x3"])
        #expect(m.catalog.placedTerminals("m1", workspaces: ["w2", "w1"]).map(\.id) == ["x1", "x2", "x3"])
    }

    @Test func sidebarMarksTrackRuntimesChildrenAndGroupCopies() {
        let c = FakeClient()
        let row = SidebarRow(id: "w", kind: .workspace, title: "workspace")
        let runtime = SidebarRow(id: "r", kind: .machine, title: "runtime")
        c.tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "machine", children: [row], runtimes: [runtime])],
                             groups: [SidebarGroupRow(id: "g", groupId: "g", storeMachineId: "m", name: "group", members: [row])])
        let store = SidebarStore(storage: MemoryStorage())
        store.groupsOffered = true
        store.refresh(from: c)
        let shape = store.shape
        store.apply([1, 2, 3].map { .init(index: $0, status: nil, ownStatus: nil, attention: $0, ownAttention: 0) })
        #expect(store.tree.machines[0].runtimes[0].attentionCount == 1)
        #expect(store.live(row).attentionCount == 2)
        #expect(store.tree.groups[0].members[0].attentionCount == 3)
        #expect(store.shape == shape)
    }

    /// Workspace Groups not offered: the store keeps no group, and the marks of the group members (the last in the
    /// projection's order) are dropped; the other rows' still arrive.
    @Test func groupsNotOfferedDropTheMembersMarks() {
        let c = FakeClient()
        let row = SidebarRow(id: "w", kind: .workspace, title: "workspace")
        c.tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "machine", children: [row])],
                             groups: [SidebarGroupRow(id: "g", groupId: "g", storeMachineId: "m", name: "group", members: [row])],
                             groupHome: "m")
        let store = SidebarStore(storage: MemoryStorage())
        store.refresh(from: c)
        #expect(store.tree.groups.isEmpty && store.tree.groupHome == nil && store.groupIDs.isEmpty)
        store.apply([1, 2].map { .init(index: $0, status: nil, ownStatus: nil, attention: $0, ownAttention: 0) })
        #expect(store.live(row).attentionCount == 1)
    }

    @Test func commandOutcomeAloneDoesNotReadSidebar() async {
        let c = Fixture.client()
        let m = await started(c)
        let reads = c.sidebarPrefs.count
        let before = m.refreshCount
        c.send(.commandUnconfirmed(machineId: "m1", commandId: "command", reason: "timeout"))
        await settle(m) { m.refreshCount > before }
        #expect(m.refreshCount > before)
        #expect(c.sidebarPrefs.count == reads)
        c.send(.groups)
        await settle(m) { c.sidebarPrefs.count > reads }
        #expect(c.sidebarPrefs.count == reads + 1)
    }

    @Test func initialWatchReadsEachCatalogOnce() async {
        let c = Fixture.client()
        let m = await started(c)
        #expect(m.catalog.catalog("m1") != nil)
        #expect(c.catalogReads == 1)
    }

    @Test func firstRefreshReadsEverything() async {
        let c = Fixture.client()
        let m = await started(c)
        #expect(m.connection.phase == .ready)
        #expect(m.connection.machines.map(\.id) == ["m1"])
        #expect(m.catalog.watched == ["m1"])
        #expect(m.catalog.catalog("m1")?.revision == "1")
        #expect(m.sidebar.tree.machines.first?.children.count == 2)
    }

    @Test func signalsInOneTurnApplyOnce() async {
        let c = Fixture.client()
        let m = await started(c)
        let before = m.refreshCount
        c.catalogs["m1"] = Fixture.catalog(revision: "2")
        for _ in 0..<10 { c.send(.catalogs(["m1"])) }
        c.send(.hubs)
        await settle(m) { m.catalog.catalog("m1")?.revision == "2" }
        await settle(m)
        #expect(m.catalog.catalog("m1")?.revision == "2")
        #expect(m.refreshCount - before <= 2, "eleven signals sent in one go are folded (\(m.refreshCount - before) refreshes)")
    }

    @Test func connectingUntilDiscoverySettles() async {
        let c = Fixture.client()
        c.settled = false
        c.machineList = []
        let m = await started(c)
        #expect(m.connection.phase == .connecting)
        c.settled = true
        c.machineList = [Fixture.machine]
        c.send(.discoverySettled)
        c.send(.machines)
        await settle(m) { m.connection.phase == .ready }
        #expect(m.connection.phase == .ready)
        #expect(m.catalog.watched == ["m1"])
    }

    @Test func watchesOnlyDisplayedMachines() async {
        let c = Fixture.client()
        c.machineList = [Fixture.machine, MachineInfo(id: "m2", label: "other", reachable: false)]
        let m = await started(c)
        #expect(m.catalog.watched == ["m1", "m2"])
        c.machineList = [Fixture.machine]
        c.send(.machines)
        await settle(m) { m.catalog.watched == ["m1"] }
        #expect(m.catalog.watched == ["m1"])
        #expect(c.calls.contains("unwatch m2"))
        #expect(c.watched == ["m1"])
    }

    @Test func shutdownOnStop() async {
        let c = Fixture.client()
        let m = await started(c)
        m.stop()
        #expect(c.isShutdown)
        #expect(m.client == nil)
    }

    @Test func badInviteIsAFailedPhase() async {
        let m = AppModel(storage: MemoryStorage())
        struct Bad: Error {}
        m.start(invites: "{", source: nil) { _ in throw Bad() }
        if case .failed = m.connection.phase {} else { Issue.record("expected failed, got \(m.connection.phase)") }
    }
}

@Suite("Sidebar and window preferences") @MainActor
struct PreferenceTests {
    @Test func collapsedRowsPersistAndReachTheProjection() async {
        let storage = MemoryStorage()
        let c = Fixture.client()
        let m = await started(c, storage: storage)
        m.sidebar.setCollapsed("n-m1", true)
        #expect(m.sidebar.tree.machines.first?.collapsed == true)
        #expect(c.sidebarPrefs.last?.collapsed == ["n-m1"])
        let again = SidebarStore(storage: storage)
        #expect(again.isCollapsed("n-m1"))
        m.sidebar.setCollapsed("n-m1", false)
        #expect(SidebarStore(storage: storage).isCollapsed("n-m1") == false)
    }

    /// "Show Home first" (Settings › Appearance › Sidebar): on by default, kept with the
    /// appearance toggles, and passed to the projection (which orders the Home groups).
    @Test func showHomeFirstIsOnByDefaultPersistsAndReachesTheProjection() async {
        let storage = MemoryStorage()
        let c = Fixture.client()
        let m = await started(c, storage: storage)
        #expect(m.preferences.showHomeFirst)
        #expect(c.sidebarPrefs.last?.homeFirst == true)
        m.preferences.showHomeFirst = false
        #expect(m.sidebar.preferences.homeFirst == false)
        #expect(c.sidebarPrefs.last?.homeFirst == false, "the toggle refreshes the sidebar at once")
        let again = AppModel(storage: storage)
        #expect(!again.preferences.showHomeFirst && !again.sidebar.preferences.homeFirst)
        again.preferences.showHomeFirst = true
        #expect(AppModel(storage: storage).sidebar.preferences.homeFirst)
    }

    /// "Group matching projects across machines" (Settings › Appearance › Sidebar): off by default,
    /// kept with the appearance toggles, and passed to the projection.
    @Test func groupProjectsIsOffByDefaultPersistsAndReachesTheProjection() async {
        let storage = MemoryStorage()
        let c = Fixture.client()
        let m = await started(c, storage: storage)
        #expect(!m.preferences.groupProjects)
        #expect(c.sidebarPrefs.last?.groupProjects == false)
        m.preferences.groupProjects = true
        #expect(m.sidebar.preferences.groupProjects)
        #expect(c.sidebarPrefs.last?.groupProjects == true, "the toggle refreshes the sidebar at once")
        let again = AppModel(storage: storage)
        #expect(again.preferences.groupProjects && again.sidebar.preferences.groupProjects)
        again.preferences.groupProjects = false
        #expect(!AppModel(storage: storage).sidebar.preferences.groupProjects)
    }

    @Test func sidebarPreferencesSavedBeforeHomeFirstStillLoad() {
        // What a build before the setting saved: machine order and collapsed rows are kept.
        let storage = MemoryStorage()
        storage.set(Data(#"{"machineOrder":["m2"],"collapsed":["n-m1"]}"#.utf8), forKey: PreferenceKey.sidebar)
        let s = SidebarStore(storage: storage)
        #expect(s.preferences.machineOrder == ["m2"] && s.isCollapsed("n-m1") && s.preferences.homeFirst)
        // The setting itself lives in the appearance toggles, not here.
        s.setCollapsed("n-m1", false)
        let saved = String(decoding: storage.data(forKey: PreferenceKey.sidebar) ?? Data(), as: UTF8.self)
        #expect(!saved.contains("homeFirst"))
    }

    @Test func machineOrderIsAClientPreference() async {
        let storage = MemoryStorage()
        let c = Fixture.client()
        var t = Fixture.tree
        t.machines.append(SidebarRow(id: "n-m2", kind: .machine, title: "b", machineId: "m2"))
        c.tree = t
        let m = await started(c, storage: storage)
        #expect(m.sidebar.tree.machines.map(\.id) == ["n-m1", "n-m2"])
        m.sidebar.moveMachine("m2", before: "m1")
        #expect(m.sidebar.preferences.machineOrder == ["m2", "m1"])
        #expect(m.sidebar.tree.machines.map(\.id) == ["n-m2", "n-m1"])
        #expect(SidebarStore(storage: storage).preferences.machineOrder == ["m2", "m1"])
    }

    @Test func windowStateIsRestored() async {
        let storage = MemoryStorage()
        let m = await started(storage: storage)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        m.window.focusPane("p2", in: "t1")
        m.window.toggleMaximized("p2", in: "t1")
        m.window.inspectorVisible = true
        let w = WindowState(id: "main", storage: storage)
        #expect(w.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(w.selectedRowId == "n-w1")
        #expect(w.selectedTabs == ["w1": "t1"])
        #expect(w.focusedPanes == ["t1": "p2"])
        #expect(w.maximizedPanes == ["t1": "p2"])
        #expect(w.inspectorVisible)
    }

    @Test func displayedTabRememberedElseActiveElseFirst() async {
        let m = await started()
        m.select(rowId: "n-w1")
        #expect(m.displayedTab?.id == "t2", "the source's active tab before any local choice")
        m.selectTab(m.tabs[0])
        #expect(m.displayedTab?.id == "t1")
        #expect(m.tabs.map(\.id) == ["t1", "t2"])
        m.window.selectTab("gone", in: "w1")
        #expect(m.displayedTab?.id == "t2")
    }

    /// A row selection round trip (the Mac's sidebar rows, the phone's Home rows): the Back / Forward history recorded
    /// at the end of each turn never takes a selection back, and each workspace is one visit.
    @Test func workspaceRoundTripKeepsEachSelectionAndRecordsIt() async {
        let m = await started()
        m.select(rowId: "n-w1")
        await Task.yield(); await Task.yield()
        m.select(rowId: "n-w2")
        #expect(m.window.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w2"))
        await Task.yield(); await Task.yield()
        #expect(m.window.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w2"), "the history's record kept it")
        m.select(rowId: "n-w1")
        await Task.yield(); await Task.yield()
        #expect(m.window.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(m.selectedRow?.id == "n-w1")
        #expect(m.canGoBack, "w1 → w2 → w1 are visits")
    }

    /// A pane focused as a split makes it, before the catalog lists it: the tab shows its
    /// first pane meanwhile, which is no history entry (Back from the new pane went there).
    @Test func aPaneNotListedYetIsNoHistoryEntry() async {
        let m = await started()
        m.select(rowId: "n-a2")
        m.recordLocation()
        #expect(m.history.entries.map(\.paneId) == ["p2"])
        m.window.focusPane("p9", in: "t1")  // the split's result; the catalog has no p9 yet
        #expect(m.currentLocation?.paneId == "p1", "the tab shows its first pane meanwhile")
        m.recordLocation()
        #expect(m.history.entries.map(\.paneId) == ["p2"], "the fallback is no visit")
        m.window.focusPane("p1", in: "t1")  // a real focus: recorded at once
        m.recordLocation()
        #expect(m.history.entries.map(\.paneId) == ["p2", "p1"])
        m.window.focusPane("p2", in: "t1")
        m.recordLocation()
        m.window.focusPane("p8", in: "t1")  // never listed: after a few seconds, the pane shown is a visit
        m.recordLocation()
        #expect(m.history.entries.map(\.paneId) == ["p2", "p1", "p2"])
        m.recordLocation(now: Date().addingTimeInterval(5))
        #expect(m.history.entries.map(\.paneId) == ["p2", "p1", "p2", "p1"])
    }

    @Test func agentRowSelectsItsWorkspaceTabAndPane() async {
        let m = await started()
        m.select(rowId: "n-a2")
        #expect(m.window.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(m.displayedTab?.id == "t1")
        #expect(m.window.focusedPanes["t1"] == "p2")
    }

    @Test func machineRowShowsNoWorkspace() async {
        let m = await started()
        m.select(rowId: "n-m1")
        #expect(m.selectedRow?.kind == .machine)
        #expect(m.displayedTab == nil)
        #expect(m.tabs.isEmpty)
    }

    @Test func maximizedOnlyWithMoreThanOnePane() async {
        let m = await started()
        m.window.toggleMaximized("p3", in: "t2")
        let c = m.catalog.catalog("m1")!
        #expect(m.window.maximizedPane(in: c.tab("t2")!) == nil)
        m.window.toggleMaximized("p1", in: "t1")
        #expect(m.window.maximizedPane(in: c.tab("t1")!) == "p1")
        m.window.toggleMaximized("p1", in: "t1")
        #expect(m.window.maximizedPane(in: c.tab("t1")!) == nil)
    }

    @Test func entriesOfRemovedTabsArePruned() async {
        let c = Fixture.client()
        let m = await started(c)
        m.window.selectTab("t3", in: "w2")
        m.window.focusPane("p1", in: "t1")
        var cat = Fixture.catalog(revision: "2")
        cat.tabs.removeAll { $0.id == "t1" }
        cat.workspaces.removeAll { $0.id == "w2" }
        c.catalogs["m1"] = cat
        c.send(.catalogs(["m1"]))
        await settle(m) { m.catalog.catalog("m1")?.revision == "2" }
        #expect(m.window.selectedTabs["w2"] == nil)
        #expect(m.window.focusedPanes["t1"] == nil)
    }
}

@Suite("Dragging a gap") @MainActor
struct RatioDragTests {
    /// A drag draws its ratio and sends nothing; the release sends it once, when the layout is at rest.
    @Test func aDragSendsOnceAfterTheRelease() async {
        var sent: [Double] = []
        let clock = ManualClock()
        let rest = LayoutRest(schedule: clock.schedule)
        let d = RatioDrag(settle: .seconds(1), rest: rest) { sent.append($0.ratio); return .done(resultJSON: nil) }
        // The gap's drag, then the plates' spring after the release, hold the layout.
        let motion = rest.hold()
        for r in stride(from: 0.5, through: 0.7, by: 0.02) {
            d.preview(tabId: "t1", path: [], ratio: r)
            #expect(d.ratio(tabId: "t1", path: [], catalog: 0.5) == r, "the preview follows the pointer")
        }
        #expect(d.ratio(tabId: "t1", path: [.first], catalog: 0.4) == 0.4, "other splits draw the catalog's ratio")
        d.ended(tabId: "t1", path: [], ratio: 0.72, catalog: 0.5)
        clock.advance(.seconds(1))
        for _ in 0..<20 { await Task.yield() }
        #expect(sent.isEmpty && d.sent == 0, "nothing while the layout moves")
        #expect(d.ratio(tabId: "t1", path: [], catalog: 0.5) == 0.72, "the released ratio is drawn meanwhile")
        motion.release()
        clock.advance()
        await settle { sent.count == 1 }
        #expect(sent == [0.72])
        #expect(d.ratio(tabId: "t1", path: [], catalog: 0.7) == 0.72,
                "an older catalog echo after the release is not drawn (the divider stayed under the pointer)")
        #expect(d.ratio(tabId: "t1", path: [], catalog: 0.72) == 0.72)
        for _ in 0..<100 where d.preview != nil { try? await Task.sleep(for: .milliseconds(50)) }
        #expect(d.preview == nil, "then (after `settle`) the catalog's ratio is drawn")
        #expect(d.ratio(tabId: "t1", path: [], catalog: 0.72) == 0.72)
    }

    /// A gap let go where it was sends nothing.
    @Test func aReleaseWhereItStartedSendsNothing() async {
        var sent: [Double] = []
        let clock = ManualClock()
        let rest = LayoutRest(schedule: clock.schedule)
        let d = RatioDrag(rest: rest) { sent.append($0.ratio); return .done(resultJSON: nil) }
        d.preview(tabId: "t1", path: [], ratio: 0.6)
        d.preview(tabId: "t1", path: [], ratio: 0.5)
        d.ended(tabId: "t1", path: [], ratio: 0.5, catalog: 0.5)
        clock.advance()
        for _ in 0..<20 { await Task.yield() }
        #expect(sent.isEmpty && d.sent == 0)
        #expect(d.preview == nil, "the catalog's ratio is drawn")
    }

    /// The divider helper (file viewer, plate gaps): 1:1 with the pointer, clamped,
    /// and the release value is the last value shown.
    @Test func dividerDragFollowsThePointer() {
        var w = DividerDrag(value: 460, pointer: 900, scale: -1, range: 320...800)
        #expect(w.move(to: 899) == 461, "a 1 pt move left widens a right-hand panel by 1 pt")
        #expect(w.move(to: 898) == 462)
        #expect(w.move(to: 901) == 459, "monotonic both ways")
        #expect(w.move(to: 0) == 800)
        #expect(w.move(to: 2000) == 320)
        let last = w.move(to: 880)
        #expect(last == 480 && w.value == last, "release commits the last value shown")
        var r = DividerDrag(value: 0.5, pointer: 100, scale: 1.0 / 1000, range: 0.05...0.95)
        #expect(abs(r.move(to: 101) - 0.501) < 1e-12, "a ratio: 1 pt is 1 pt of the split's extent")
    }

    @Test func oneInFlightNewestNext() async {
        var sent: [Double] = []
        let d = RatioDrag { p in
            sent.append(p.ratio)
            try? await Task.sleep(for: .milliseconds(60))
            return .done(resultJSON: nil)
        }
        d.ended(tabId: "t", path: [], ratio: 0.3)
        d.ended(tabId: "t", path: [], ratio: 0.4)
        d.ended(tabId: "t", path: [], ratio: 0.6)
        // Until the second send (a loaded machine ran past a fixed 250 ms), then a moment for any extra one.
        for _ in 0..<100 where sent.count < 2 { try? await Task.sleep(for: .milliseconds(20)) }
        try? await Task.sleep(for: .milliseconds(150))
        #expect(sent == [0.3, 0.6])
    }
}

@Suite("Launch configuration")
struct LaunchTests {
    @Test func arguments() {
        let c = LaunchConfiguration(arguments: ["YahuiMac", "--invites", "/x/inv.json", "--control", "/tmp/c.sock", "--window-size", "1200x800", "--fresh"])
        #expect(c.invitesPath == "/x/inv.json")
        #expect(c.controlPath == "/tmp/c.sock")
        #expect(c.windowSize?.width == 1200 && c.windowSize?.height == 800)
        #expect(c.fresh)
        #expect(LaunchConfiguration(arguments: ["YahuiMac"]).invitesPath == nil)
        let e = LaunchConfiguration(arguments: ["YahuiMac", "--invites=/a b/inv.json", "--window-size=900x560"])
        #expect(e.invitesPath == "/a b/inv.json")
        #expect(e.windowSize?.width == 900 && e.windowSize?.height == 560)
    }

    @Test func theAppsOwnHubIsTheDefault() {
        let c = LaunchConfiguration(arguments: ["YahuiMac", "--home=/t/app home", "--gateway=/t/yahui-gateway"])
        #expect(c.invitesPath == nil, "no invite: the app runs its own hub")
        #expect(c.homePath == "/t/app home")
        #expect(c.gatewayPath == "/t/yahui-gateway")
        #expect(c != LaunchConfiguration(arguments: ["YahuiMac", "--home=/other"]))
        #expect(c.prefsPath == nil, "UserDefaults unless a file is given")
        #expect(LaunchConfiguration(arguments: ["YahuiMac", "--prefs-file=/t/p.json"]).prefsPath == "/t/p.json")
    }

    @Test func preferencesInAFileSurviveARelaunch() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("prefs-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let url = dir.appendingPathComponent("sub/yahui-prefs.json")
        let a = FileStorage(url: url)
        #expect(a.data(forKey: PreferenceKey.setupDone) == nil)
        a.set(Data("1".utf8), forKey: PreferenceKey.setupDone)
        a.set(Data("x".utf8), forKey: "other")
        a.set(nil, forKey: "other")
        let b = FileStorage(url: url)
        #expect(b.data(forKey: PreferenceKey.setupDone) == Data("1".utf8))
        #expect(b.data(forKey: "other") == nil)
        let mode = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int
        #expect(mode == 0o600)
        try Data("not json".utf8).write(to: url)
        #expect(FileStorage(url: url).data(forKey: PreferenceKey.setupDone) == nil, "an unreadable file is empty")
    }
}

/// Workspace Group writes: each goes to the group's store through the client and changes
/// nothing on screen (the store's snapshot does); a refusal is a toast that says why.
@Suite("Workspace Group writes") @MainActor
struct GroupWriteTests {
    static let release = SidebarGroupRow(id: "group:m1/g1", groupId: "g1", storeMachineId: "m1", name: "Release",
                                         members: [Fixture.tree.machines[0].children[0]],
                                         closed: [WorkspaceRef(machineId: "m1", workspaceId: "w8"), WorkspaceRef(machineId: "m2", workspaceId: "w9")])

    static func client() -> FakeClient {
        let c = Fixture.client()
        c.tree.groups = [release]
        c.tree.groupHome = "m1"
        return c
    }

    @Test func writesGoToTheGroupsStoreAndChangeNothingOnScreen() async {
        let c = Self.client()
        let m = await started(c, groups: true)
        let before = m.sidebar.tree
        let w2 = WorkspaceRef(machineId: "m1", workspaceId: "w2")
        #expect(await m.sidebar.createGroup(name: "Frontend", members: [w2]) == "grp_new")
        #expect(await m.sidebar.renameGroup(Self.release, to: "Ship"))
        #expect(await m.sidebar.addToGroup(Self.release, w2))
        #expect(await m.sidebar.removeFromGroup(Self.release, [w2]))
        #expect(await m.sidebar.removeClosed(from: Self.release))
        #expect(await m.sidebar.deleteGroup(Self.release))
        #expect(c.groupCalls == [
            "create m1 Frontend [m1/w2]",
            "rename m1 g1 Ship",
            "add m1 g1 [m1/w2]",
            "remove m1 g1 [m1/w2]",
            "remove m1 g1 [m1/w8,m2/w9]",
            "delete m1 g1",
        ], "Remove Closed Workspaces is one change with exactly the closed members")
        await settle(m)
        #expect(m.sidebar.tree == before, "the screen waits for the store's snapshot")
        #expect(m.commands.toasts.toasts.isEmpty)
    }

    @Test func theSnapshotIsWhatShows() async {
        let c = Self.client()
        let m = await started(c, groups: true)
        var renamed = Self.release
        renamed.name = "Ship"
        c.tree.groups = [renamed]
        c.send(.groups)
        await settle(m) { m.sidebar.tree.groups.first?.name == "Ship" }
        #expect(m.sidebar.tree.groups.map(\.name) == ["Ship"])
        #expect(m.sidebar.shape.groups.map(\.name) == ["Ship"], "the list is drawn from the shape")
        #expect(m.sidebar.shape.groups[0].members.allSatisfy { $0.status == nil && $0.attentionCount == 0 },
                "member rows read their status live, as under All")
    }

    @Test func aRefusalIsAToastThatSaysWhy() async {
        let c = Self.client()
        let m = await started(c, groups: true)
        c.groupError = GroupsError(code: "group_not_found")
        #expect(await m.sidebar.renameGroup(Self.release, to: "Ship") == false)
        #expect(m.commands.toasts.toasts.map(\.message) == ["Couldn’t rename the group “Release”: it was deleted on another device"])
        #expect(m.commands.toasts.toasts.first?.level == .error)

        c.groupError = GroupsError(code: "resource_limit", limit: "members", max: 1000)
        #expect(await m.sidebar.addToGroup(Self.release, WorkspaceRef(machineId: "m1", workspaceId: "w2")) == false)
        #expect(m.commands.toasts.toasts.last?.message == "Couldn’t add the workspace to “Release”: a group holds at most 1000 workspaces")

        c.groupError = GroupsError(code: "no_route")
        #expect(await m.sidebar.createGroup(name: "Later") == nil)
        #expect(m.commands.toasts.toasts.last?.message == "Couldn’t create the group “Later”: the machine that keeps it is offline")
        #expect(SidebarStore.reasonText(GroupsError(code: "forbidden")) == "this device can only view the machine that keeps it")
        #expect(SidebarStore.reasonText(GroupsError(code: "resource_limit", limit: "groups", max: 64)) == "a machine keeps at most 64 groups")
    }

    @Test func nothingIsCreatedWithoutAPlaceForIt() async {
        let c = Self.client()
        c.tree.groupHome = nil
        let m = await started(c, groups: true)
        #expect(await m.sidebar.createGroup(name: "Frontend") == nil)
        #expect(c.groupCalls.isEmpty)
        #expect(m.commands.toasts.toasts.map(\.message) == ["Couldn’t create the group “Frontend”: no reachable machine can keep groups"])
    }

    @Test func keepNewGroupsOnIsSavedAndPassedToTheProjection() async {
        let storage = MemoryStorage()
        let c = Self.client()
        let m = await started(c, storage: storage)
        m.sidebar.setGroupHome("m2")
        #expect(c.sidebarPrefs.last?.groupHome == "m2", "the projection picks the effective machine from it")
        #expect(SidebarStore(storage: storage).preferences.groupHome == "m2", "saved")
        m.sidebar.setGroupHome(nil)
        #expect(SidebarStore(storage: storage).preferences.groupHome == nil, "Automatic")
    }
}
