import AppState
import Foundation
import Testing
@testable import PhoneState

/// Reorder on the iPhone's Home: the menu item in place of Move Up and Move Down, the list's edit state (its
/// sections, which rows have a drag handle), what a drop sends, and every way out of the edit state.
@MainActor @Suite struct HomeReorderTests {
    private func ref(_ m: String, _ w: String) -> WorkspaceRef { WorkspaceRef(machineId: m, workspaceId: w) }

    private func model(_ c: ReorderClient = ReorderClient()) -> AppModel {
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        return m
    }

    /// Machines: each machine's own workspaces (a repository with its linked worktree as one row), then its
    /// Home group; a machine with two runtimes one section per runtime, named as the list names it; an offline
    /// machine's rows without handles; a row alone in its section, or on a runtime without `workspace.move`,
    /// without one too.
    @Test func machinesListsTheSectionsTheWorkspacesMoveAmong() {
        let m = model()
        let sets = HomeReorder.machines(model: m)
        #expect(sets.map(\.title) == ["machine-a", "machine-a · Home", "machine-b · herdr · main", "machine-b · herdr · nightly", "machine-c"])
        #expect(sets.map { $0.rows.map(\.ref.workspaceId) } == [["w1", "w2", "w3"], ["h1"], ["v1", "v2"], ["v3"], ["u1", "u2"]])
        #expect(sets.map { $0.rows.map(\.movable) } == [[true, true, true], [false], [true, true], [false], [false, false]])
        let alpha = sets[0].rows[0].row
        #expect(alpha.title == "alpha" && alpha.children.isEmpty, "the repository's row, its worktree moving with it")
        #expect(Set(sets.map(\.id)).count == sets.count, "each section its own id")
        // Each section is what a workspace moves among (`AppModel.siblings`, Move Up and Move Down's).
        for s in sets { for r in s.rows { #expect(m.siblings(r.ref) == s.rows.map(\.ref), "\(r.ref.workspaceId)") } }
    }

    /// The sections' headers as the lists write a machine and its runtime (`RuntimeLabel`): the runtime whole,
    /// the machine's name (after a project's) the piece that gives way first, a group after the runtime.
    @Test func headersKeepTheRuntimeWhole() {
        let m = model()
        let sets = HomeReorder.machines(model: m)
        #expect(sets[0].label == RuntimeLabel(machine: "machine-a"))
        #expect(sets[1].label == RuntimeLabel(machine: "machine-a", after: "Home"))
        #expect(sets[2].label == RuntimeLabel(machine: "machine-b", runtime: "herdr · main"))
        #expect(sets[2].label.pieces == [RuntimeLabel.Piece(text: "machine-b", fit: .givesFirst),
                                         RuntimeLabel.Piece(text: " · herdr · main", fit: .whole)])
        #expect(HomeReorder.projects(model: m).map(\.label) == [RuntimeLabel(machine: "proj · machine-a")])
    }

    /// Projects: each project's machines, after the project's name; All: the Projects sections, then the machines';
    /// the lists without Reorder (Recent, Needs you, Groups) have no sections.
    @Test func projectsListsEachProjectsMachines() {
        let m = model()
        let sets = HomeReorder.projects(model: m)
        #expect(sets.map(\.title) == ["proj · machine-a"])
        #expect(sets.map { $0.rows.map(\.ref.workspaceId) } == [["p1", "p2"]])
        #expect(m.siblings(ref("m1", "p2")) == [ref("m1", "p1"), ref("m1", "p2")])
        #expect(HomeReorder.sets(.all, model: m) == sets + HomeReorder.machines(model: m))
        for t in [HomeTab.recent, .needsYou, .groups] { #expect(HomeReorder.sets(t, model: m).isEmpty, "\(t)") }
        #expect(HomeTab.allCases.filter { HomeReorder.offers(on: $0) } == [.all])
    }

    /// Reorder in a workspace's menu: hidden on a linked worktree and where the runtime has no
    /// `workspace.move`, disabled with the reason when the machine is offline or no other workspace moves
    /// beside it, enabled otherwise; Move Up and Move Down are disabled at the ends, Reorder is not.
    @Test func reorderInTheMenu() {
        let m = model()
        #expect(HomeReorder.availability(ref("m1", "w2"), model: m) == .enabled)
        #expect(HomeReorder.availability(ref("m1", "w1"), model: m) == .enabled)
        #expect(m.canMoveWorkspace(ref("m1", "w1"), up: true) == .disabled(L10n.t("availability.alreadyFirst")))
        #expect(HomeReorder.availability(ref("m1", "w1b"), model: m) == .hidden, "a linked worktree moves with its main")
        #expect(HomeReorder.availability(ref("m2", "v3"), model: m) == .hidden, "a runtime without workspace.move")
        #expect(HomeReorder.availability(ref("m1", "h1"), model: m) == .disabled(PL10n.t("home.reorder.alone")))
        let offline = HomeReorder.availability(ref("m3", "u1"), model: m)
        #expect(!offline.isEnabled && !offline.isHidden && offline.reason != PL10n.t("home.reorder.alone"), "\(offline)")
    }

    /// A drop (List's onMove) is the workspace and the one it now goes before, and the order drawn meanwhile.
    @Test func aDropIsOneMove() throws {
        let m = model()
        let rows = try #require(HomeReorder.machines(model: m).first).rows   // w1, w2, w3
        let ids = rows.map(\.id)
        #expect(HomeReorder.move(rows, from: [2], to: 0) == HomeReorder.Move(ref: ref("m1", "w3"), before: "w1", order: [ids[2], ids[0], ids[1]]))
        #expect(HomeReorder.move(rows, from: [0], to: 2) == HomeReorder.Move(ref: ref("m1", "w1"), before: "w3", order: [ids[1], ids[0], ids[2]]))
        #expect(HomeReorder.move(rows, from: [0], to: 3) == HomeReorder.Move(ref: ref("m1", "w1"), before: nil, order: [ids[1], ids[2], ids[0]]),
                "after the others: the end")
        #expect(HomeReorder.move(rows, from: [1], to: 1) == nil && HomeReorder.move(rows, from: [1], to: 2) == nil, "its own place")
        #expect(HomeReorder.move(rows, from: [5], to: 0) == nil && HomeReorder.move(rows, from: [0, 1], to: 3) == nil)
        // The order a drop holds is drawn while it holds the same rows; else the catalog's.
        let set = try #require(HomeReorder.machines(model: m).first)
        #expect(HomeReorder.rows(set, in: [ids[2], ids[0], ids[1]]).map(\.ref.workspaceId) == ["w3", "w1", "w2"])
        #expect(HomeReorder.rows(set, in: [ids[2], ids[0]]).map(\.ref.workspaceId) == ["w1", "w2", "w3"])
    }

    /// The move a drop sends, and whether it was carried out: refused, the held order lets go.
    @Test func aDropSendsWorkspaceMove() async {
        let c = ReorderClient()
        let m = model(c)
        #expect(await m.moveWorkspace(ref("m1", "w3"), before: "w1"))
        #expect(c.submits.last == #"workspace.move {"before_workspace_id":"w1","workspace_id":"w3"}"#)
        c.refuse = true
        #expect(await m.moveWorkspace(ref("m1", "w2"), before: nil) == false, "refused")
        let sent = c.submits.count
        #expect(await m.moveWorkspace(ref("m3", "u1"), before: "u2") == false, "offline: not sent")
        #expect(c.submits.count == sent)
    }

    /// The edit state: begun from the All list at its own screen, not kept; it ends with
    /// Done, another tab, a screen over the list (a workspace opened by a notice or made from Home), the
    /// layout handed to the window or back, and the app going to the background (`endReorder`).
    @Test func everyWayOutOfTheEditState() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        let w = ref("m1", "w1")
        for t in [HomeTab.recent, .needsYou, .groups] {
            nav.tab = t
            nav.beginReorder()
            #expect(nav.reordering == nil, "no Reorder on \(t)")
        }
        nav.tab = .all
        nav.beginReorder()
        #expect(nav.reordering == .all)
        nav.tab = .recent
        #expect(nav.reordering == nil, "another tab")
        nav.tab = .all
        nav.beginReorder()
        #expect(nav.reordering == .all)
        #expect(PhoneNavigation(storage: storage).reordering == nil, "not kept")
        nav.tapTab(.all)
        #expect(nav.reordering == .all, "a tap on the shown tab stays")
        nav.setPath([.workspace(w)], for: .needsYou)
        #expect(nav.reordering == .all, "another tab's stack")
        nav.endReorder()
        #expect(nav.reordering == nil, "Done; the app gone to the background")
        nav.beginReorder()
        nav.tapTab(.needsYou)
        #expect(nav.reordering == nil, "another tab from the bar")
        nav.tapTab(.all)
        nav.beginReorder()
        nav.followWindow(w, sidebarTab: .all)
        #expect(nav.reordering == nil, "a workspace opened over the list")
        nav.beginReorder()
        #expect(nav.reordering == nil, "not with a screen over the list")
        nav.setPath([], for: .all)
        nav.beginReorder()
        nav.layoutChanged(toWindow: true, sidebarTab: .all)
        #expect(nav.reordering == nil, "the layout handed to the window")
        nav.beginReorder()
        nav.layoutChanged(toWindow: false, sidebarTab: .all)
        #expect(nav.reordering == nil, "and back")
        nav.beginReorder()
        nav.openWorkspace(w)
        #expect(nav.reordering == nil, "a screen pushed over the list")
    }
}

/// Three machines: machine-a (Home with one workspace; a repository with a linked worktree; two more; a
/// project on several machines), machine-b with two runtimes (the second without `workspace.move`), machine-c
/// offline.
private final class ReorderClient: ClientAPI, @unchecked Sendable {
    var submits: [String] = []
    var refuse = false

    private static func catalog(_ machine: String, runtimes: [RuntimeInfo], _ ws: [(String, String, String, Bool)]) -> CatalogSnapshot {
        CatalogSnapshot(machineId: machine, runtimes: runtimes,
                        workspaces: ws.enumerated().map { i, w in
                            WorkspaceInfo(id: w.0, runtimeId: w.1, label: w.2, order: i, tabIds: [], isLinkedWorktree: w.3)
                        },
                        home: "/Users/example")
    }

    private let catalogs: [String: CatalogSnapshot] = [
        "m1": ReorderClient.catalog("m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", capabilities: ["workspace.move"])],
                      [("h1", "r1", "~", false), ("w1", "r1", "alpha", false), ("w1b", "r1", "alpha-fix", true), ("w2", "r1", "beta", false),
                       ("w3", "r1", "gamma", false), ("p1", "r1", "proj", false), ("p2", "r1", "proj", false)]),
        "m2": ReorderClient.catalog("m2", runtimes: [RuntimeInfo(id: "r2", backend: "herdr", sessionName: "main", capabilities: ["workspace.move"]),
                                       RuntimeInfo(id: "r3", backend: "herdr", sessionName: "nightly", capabilities: [])],
                      [("v1", "r2", "delta", false), ("v2", "r2", "epsilon", false), ("v3", "r3", "zeta", false)]),
        "m3": ReorderClient.catalog("m3", runtimes: [RuntimeInfo(id: "r4", backend: "herdr", capabilities: ["workspace.move"])],
                      [("u1", "r4", "eta", false), ("u2", "r4", "theta", false)]),
    ]

    private static func ws(_ m: String, _ rt: String, _ w: String, _ title: String, linked: Bool = false,
                           children: [SidebarRow] = []) -> SidebarRow {
        SidebarRow(id: "ws:\(m)/\(w)", kind: .workspace, title: title, machineId: m, runtimeId: rt, workspaceId: w,
                   linkedWorktree: linked, children: children)
    }

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g1", connected: true)] }
    func machines() -> [MachineInfo] {
        [MachineInfo(id: "m1", label: "machine-a", reachable: true), MachineInfo(id: "m2", label: "machine-b", reachable: true),
         MachineInfo(id: "m3", label: "machine-c", reachable: false)]
    }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { catalogs[machineId] }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        let a = SidebarRow(id: "machine:m1", kind: .machine, title: "machine-a", machineId: "m1", children: [
            SidebarRow(id: "machine:m1/home", kind: .home, title: "Home", machineId: "m1", children: [Self.ws("m1", "r1", "h1", "~")]),
            Self.ws("m1", "r1", "w1", "alpha", children: [Self.ws("m1", "r1", "w1b", "alpha-fix", linked: true)]),
            Self.ws("m1", "r1", "w2", "beta"),
            Self.ws("m1", "r1", "w3", "gamma"),
        ])
        let b = SidebarRow(id: "machine:m2", kind: .machine, title: "machine-b", machineId: "m2", children: [
            Self.ws("m2", "r2", "v1", "delta"), Self.ws("m2", "r2", "v2", "epsilon"), Self.ws("m2", "r3", "v3", "zeta"),
        ])
        let c = SidebarRow(id: "machine:m3", kind: .machine, title: "machine-c", machineId: "m3", reachable: false, stale: true, children: [
            Self.ws("m3", "r4", "u1", "eta"), Self.ws("m3", "r4", "u2", "theta"),
        ].map { var r = $0; r.reachable = false; r.stale = true; return r })
        let project = SidebarRow(id: "project:proj", kind: .project, title: "proj", children: [
            SidebarRow(id: "project:proj/machine:m1", kind: .machine, title: "machine-a", machineId: "m1",
                       children: [Self.ws("m1", "r1", "p1", "proj"), Self.ws("m1", "r1", "p2", "proj")]),
        ])
        return SidebarTree(sharedProjects: [project], machines: [a, b, c])
    }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        submits.append("\(kind) \(inputJSON)")
        return refuse ? SubmitOutcome(commandId: "c", status: .rejected, errorCode: "invalid_input") : SubmitOutcome(commandId: "c", status: .accepted)
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo { CommandRecordInfo(id: commandId, kind: "", state: .dispatching) }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        throw ViewInputError.other("none")
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        throw ViewInputError.other("none")
    }
    func shutdown() {}
}
