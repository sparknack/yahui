import Foundation
import Testing
@testable import AppState

/// The sidebar's flat list: one line per row shown, in display order, every id
/// unique, a collapsed row's lines below it absent.
@Suite("Sidebar lines")
struct SidebarItemsTests {
    static func ws(_ id: String, _ m: String, rt: String = "rt-a", linked: Bool = false, children: [SidebarRow] = []) -> SidebarRow {
        SidebarRow(id: "workspace:\(id)", kind: .workspace, title: id, machineId: m, runtimeId: rt, workspaceId: id,
                   linkedWorktree: linked, children: children)
    }

    /// A shared project on A and B; A with Home (one runtime's, as the client library gives it), a
    /// repository with two worktrees and a plain workspace; B reachable, its one workspace in the
    /// project; C unreachable and empty; two agents (Active, Idle).
    static let tree: SidebarTree = {
        let project = SidebarRow(id: "project:alpha", kind: .project, title: "alpha", children: [
            SidebarRow(id: "project:alpha/machine:A", kind: .machine, title: "A", machineId: "A",
                       children: [ws("a1", "A"), ws("a1-wt", "A", linked: true)]),
            SidebarRow(id: "project:alpha/machine:B", kind: .machine, title: "B", machineId: "B", children: [ws("b1", "B")]),
        ])
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "A", machineId: "A", children: [
            SidebarRow(id: "machine:A/home/rt-a", kind: .home, title: "Home", machineId: "A", runtimeId: "rt-a", children: [ws("h1", "A")]),
            ws("r1", "A", children: [ws("r1-wt1", "A", linked: true), ws("r1-wt2", "A", linked: true)]),
            ws("l1", "A"),
        ])
        let b = SidebarRow(id: "machine:B", kind: .machine, title: "B", machineId: "B")
        let c = SidebarRow(id: "machine:C", kind: .machine, title: "C", machineId: "C", reachable: false)
        let agents = [SidebarRow(id: "agent:t1", kind: .agent, title: "claude", subtitle: "r1 / 1", machineId: "A", terminalId: "t1"),
                      SidebarRow(id: "agent:t2", kind: .agent, title: "codex", subtitle: "l1 / 1", machineId: "A", terminalId: "t2")]
        return SidebarTree(sharedProjects: [project], machines: [a, b, c], agents: agents,
                           agentGroups: [SidebarAgentGroupRow(kind: .active, agents: ["agent:t1"]),
                                         SidebarAgentGroupRow(kind: .idle, agents: ["agent:t2"])])
    }()

    static func flat(_ tree: SidebarTree = tree, collapsed: Set<String> = [], open: Set<String> = [],
                     runtimes: [String: [RuntimeInfo]] = [:], unplaced: [String: [String?: [TerminalInfo]]] = [:]) -> [SidebarItem] {
        SidebarItems.flatten(tree, collapsed: collapsed, expandedUnplaced: open,
                             runtimes: { runtimes[$0] ?? [] }, unplaced: { unplaced[$0] ?? [:] })
    }

    static func lines(_ items: [SidebarItem]) -> [String] { items.map { "\($0.depth) \($0.id)" } }

    @Test func everythingOpenInDisplayOrder() {
        let items = Self.flat()
        #expect(Self.lines(items) == [
            "0 section:projects",
            "0 project:alpha",
            "1 project:alpha/machine:A",
            "1 workspace:a1", "1 workspace:a1-wt",
            "1 project:alpha/machine:B",
            "1 workspace:b1",
            "0 section:machines",
            "0 machine:A",
            "0 machine:A/home/rt-a",
            "1 workspace:h1",
            "0 workspace:r1",
            "1 workspace:r1-wt1", "1 workspace:r1-wt2",
            "0 workspace:l1",
            "0 machine:B",
            "0 machine:C",
        ])
        #expect(Set(items.map(\.id)).count == items.count, "ids are unique")
        // Chevrons: machines always; rows with children; leaves none.
        let expanded = Dictionary(uniqueKeysWithValues: items.map { ($0.id, $0.expanded) })
        #expect(expanded["machine:C"] == .some(true) && expanded["machine:B"] == .some(true))
        #expect(expanded["workspace:r1"] == .some(true) && expanded["workspace:l1"] == .some(nil))
        // A line carries its row without children (cheap to compare), ids the tree's own.
        #expect(items.compactMap(\.row).allSatisfy { $0.children.isEmpty })
        #expect(items.filter { $0.kind == .row || $0.kind == .machine }.allSatisfy { $0.row?.id == $0.id })
        // Every machine is a header line, no row of the tree.
        #expect(items.filter { $0.kind == .machine }.map(\.id)
                    == ["project:alpha/machine:A", "project:alpha/machine:B", "machine:A", "machine:B", "machine:C"])
        #expect(!items.contains { $0.kind == .row && $0.row?.kind == .machine })
    }

    /// A machine adds no level: in a project on two machines each machine's header is one level below the project
    /// and its workspaces at the header's own level; in the Machines section the headers and their workspaces are
    /// at the first level, a repository's worktrees one below it.
    @Test func aMachinesHeaderIsAtTheLevelOfItsRows() {
        let items = Self.flat()
        let depth = Dictionary(uniqueKeysWithValues: items.map { ($0.id, $0.depth) })
        #expect(depth["project:alpha"] == 0)
        for (header, rows) in [("project:alpha/machine:A", ["workspace:a1", "workspace:a1-wt"]), ("project:alpha/machine:B", ["workspace:b1"])] {
            #expect(depth[header] == 1, "\(header): one below the project")
            for r in rows { #expect(depth[r] == depth[header], "\(r) at its header's level") }
        }
        #expect(depth["machine:A"] == 0)
        for r in ["machine:A/home/rt-a", "workspace:r1", "workspace:l1"] { #expect(depth[r] == 0, "\(r): the first level") }
        #expect(depth["workspace:r1-wt1"] == 1 && depth["workspace:h1"] == 1)
    }

    /// Closing a header hides exactly its machine's lines; the header stays, closed, and every other line keeps
    /// its place.
    @Test func aClosedHeaderHidesExactlyItsMachinesLines() {
        let all = Self.flat().map(\.id)
        for (header, own) in [("project:alpha/machine:A", ["workspace:a1", "workspace:a1-wt"]),
                              ("machine:A", ["machine:A/home/rt-a", "workspace:h1", "workspace:r1", "workspace:r1-wt1",
                                             "workspace:r1-wt2", "workspace:l1"])] {
            let items = Self.flat(collapsed: [header])
            #expect(items.map(\.id) == all.filter { !own.contains($0) }, "\(header) closed")
            let line = items.first { $0.id == header }
            #expect(line?.kind == .machine && line?.expanded == false)
        }
    }

    /// A header is never selected: the arrow keys step past it and no line it draws is selectable.
    @Test func aHeaderIsNeverSelectable() {
        let items = Self.flat()
        #expect(!SidebarItems.selectable(items).contains { $0.kind == .machine })
        #expect(SidebarItems.step(items, from: "project:alpha", by: 1)?.id == "workspace:a1", "past machine A's header")
        #expect(SidebarItems.step(items, from: "workspace:a1-wt", by: 1)?.id == "workspace:b1", "past machine B's header")
        #expect(SidebarItems.step(items, from: "workspace:b1", by: 1)?.id == "machine:A/home/rt-a", "past the section and machine A's header")
    }

    /// The header of one of a machine's two runtimes names the runtime without its session; one runtime, no name.
    /// The touch lists keep the runtime with its session (`SidebarGroup.header`), as before.
    @Test func aRuntimesHeaderNamesTheRuntimeWithoutItsSession() {
        let a = Self.machineA(Self.flat(Self.twoRuntimeTree, runtimes: ["A": Self.twoRuntimes]))
        #expect(a.filter { $0.kind == .machine }.map(\.runtime) == ["herdr", "herdr-core"])
        let one = Self.machineA(Self.flat(runtimes: ["A": [Self.twoRuntimes[0]]]))
        #expect(one.filter { $0.kind == .machine }.map(\.runtime) == [nil])
        let groups = SidebarGrouping.groups(of: Self.twoRuntimeTree.machines[0], runtimes: Self.twoRuntimes)
        #expect(groups.map(\.header) == ["herdr · default", "herdr-core · default"], "the touch lists' section titles")
        #expect(groups.map(\.name) == ["herdr", "herdr-core"])
    }

    @Test func aCollapsedRowsLinesAreAbsent() {
        let items = Self.flat(collapsed: ["machine:A", "project:alpha/machine:B"])
        let ids = items.map(\.id)
        for gone in ["machine:A/home/rt-a", "workspace:h1", "workspace:r1", "workspace:r1-wt1", "workspace:l1", "workspace:b1"] {
            #expect(!ids.contains(gone), "\(gone) is under a collapsed row")
        }
        #expect(items.first { $0.id == "machine:A" }?.expanded == false)
        #expect(items.first { $0.id == "project:alpha/machine:B" }?.expanded == false)
        // Its neighbours keep their places.
        #expect(ids.firstIndex(of: "machine:A")! + 1 == ids.firstIndex(of: "machine:B")!)
        #expect(ids.contains("workspace:a1") && ids.contains("machine:C"))

        let nested = Self.flat(collapsed: ["workspace:r1"]).map(\.id)
        #expect(!nested.contains("workspace:r1-wt1") && !nested.contains("workspace:r1-wt2"))
        #expect(nested.firstIndex(of: "workspace:r1")! + 1 == nested.firstIndex(of: "workspace:l1")!)
    }

    static let twoRuntimes = [RuntimeInfo(id: "rt-a", backend: "herdr", sessionName: "default", epoch: "e", live: true, capabilities: []),
                              RuntimeInfo(id: "rt-b", backend: "herdr-core", sessionName: "default", epoch: "e", live: true, capabilities: [])]

    /// Machine A runs two runtimes, as the client library gives them: a Home row in each (rt-b's
    /// with a workspace done and unseen), then rt-a's workspaces, then rt-b's own workspace; rt-b
    /// also has two terminals in no workspace.
    static let twoRuntimeTree: SidebarTree = {
        var t = tree
        var home = SidebarRow(id: "machine:A/home/rt-b", kind: .home, title: "Home", machineId: "A", runtimeId: "rt-b",
                              children: [ws("hc", "A", rt: "rt-b")])
        home.status = SidebarRowStatus(state: "done", attention: true, terminalId: "t-hc")
        home.attentionCount = 1
        t.machines[0].children.insert(home, at: 1)
        t.machines[0].children.append(ws("core1", "A", rt: "rt-b"))
        return t
    }()

    static func looseTerminal(_ id: String, rt: String = "rt-a", label: String? = nil, parent: String? = nil, ws: String? = nil) -> TerminalInfo {
        TerminalInfo(id: id, runtimeId: rt, label: label ?? id, live: true, paneIds: [], workspaceId: ws, parentTerminalId: parent)
    }

    static let twoRuntimeLoose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [looseTerminal("x1", rt: "rt-b"), looseTerminal("x2", rt: "rt-b")]]]

    /// The lines of machine A (from its first row to machine B's).
    static func machineA(_ items: [SidebarItem]) -> [SidebarItem] {
        Array(items.drop { $0.section != .machines || $0.row?.machineId != "A" }.prefix { $0.id != "machine:B" })
    }

    /// A machine with two runtimes is one machine row per runtime, the runtime after the name;
    /// each holds its runtime's rows (Home included, as the library gave them) and its Unplaced
    /// group, and opens on its own.
    @Test func aMachineWithTwoRuntimesHasARowPerRuntime() {
        let items = Self.flat(Self.twoRuntimeTree, open: ["machine:A#rt-b#unplaced"], runtimes: ["A": Self.twoRuntimes],
                              unplaced: Self.twoRuntimeLoose)
        let a = Self.machineA(items)
        #expect(Self.lines(a) == [
            "0 machine:A#rt-a",
            "0 machine:A/home/rt-a", "1 workspace:h1",
            "0 workspace:r1", "1 workspace:r1-wt1", "1 workspace:r1-wt2",
            "0 workspace:l1",
            "0 machine:A#rt-b",
            "0 machine:A/home/rt-b", "1 workspace:hc",
            "0 workspace:core1",
            "0 machine:A#rt-b#unplaced", "1 terminal:A:x1", "1 terminal:A:x2",
        ])
        #expect(a.filter { $0.row?.kind == .machine }.map(\.runtime) == ["herdr", "herdr-core"])
        // Each is the machine's row (title, machine, menu) of its runtime, opened and closed on its own.
        let rt = a.first { $0.id == "machine:A#rt-b" }
        #expect(rt?.kind == .machine && rt?.row?.kind == .machine && rt?.row?.title == "A" && rt?.row?.machineId == "A")
        #expect(rt?.row?.runtimeId == "rt-b" && rt?.row?.id == "machine:A#rt-b" && rt?.expanded == true)
        #expect(Set(items.map(\.id)).count == items.count)
        // The Home row's status and attention are the library's, not summed again here.
        let home = a.first { $0.id == "machine:A/home/rt-b" }?.row
        #expect(home?.status == SidebarRowStatus(state: "done", attention: true, terminalId: "t-hc") && home?.attentionCount == 1)
        // Selection and the inspector find a runtime's row as a row of the tree.
        #expect(Self.twoRuntimeTree.row("machine:A#rt-b") == rt?.row)
        #expect(Self.twoRuntimeTree.row("machine:A#rt-b#unplaced") == nil)

        // A search keeps a hit's runtime row and Unplaced group above it.
        let found = SidebarItems.flatten(Self.twoRuntimeTree, filter: .all, search: SidebarSearch(terminals: ["A/x2"]), collapsed: [], expandedUnplaced: [],
                                         runtimes: { $0 == "A" ? Self.twoRuntimes : [] }, unplaced: { Self.twoRuntimeLoose[$0] ?? [:] })
        #expect(found.map(\.id) == ["section:machines", "machine:A#rt-b", "machine:A#rt-b#unplaced", "terminal:A:x2"])
    }

    /// A runtime's row is the library's row of that runtime (`SidebarRow.runtimes`): its own status
    /// and attention, and stale while its runtime is offline and its sibling live, then without the
    /// "No workspaces" line.
    @Test func aRuntimesRowIsTheLibrarysRowOfItsRuntime() {
        var t = Self.tree
        var a = SidebarRow(id: "machine:A#rt-a", kind: .machine, title: "A", machineId: "A", runtimeId: "rt-a")
        a.status = SidebarRowStatus(state: "working", attention: false, terminalId: "t1")
        let b = SidebarRow(id: "machine:A#rt-b", kind: .machine, title: "A", machineId: "A", runtimeId: "rt-b", stale: true)
        t.machines[0].status = SidebarRowStatus(state: "blocked", attention: true, terminalId: "t9")
        t.machines[0].attentionCount = 1
        t.machines[0].runtimes = [a, b]
        let items = Self.machineA(Self.flat(t, runtimes: ["A": Self.twoRuntimes]))
        #expect(items.filter { $0.row?.kind == .machine }.compactMap(\.row) == [a, b])
        #expect(!items.contains { $0.id == "empty:machine:A#rt-b" })
        #expect(t.row("machine:A#rt-b") == b && t.row("machine:A#rt-a")?.status == a.status)
    }

    /// A runtime that is not online: with nothing to show it has no row (one row for the machine
    /// beside an online one); with known workspaces it keeps its row, offline, without "No
    /// workspaces"; with no runtime online the machine is one row.
    @Test func anOfflineRuntimeHasARowOnlyWithSomethingToShow() {
        var offline = Self.twoRuntimes
        offline[1].live = false
        var t = Self.tree
        t.machines[0].runtimes = [SidebarRow(id: "machine:A#rt-a", kind: .machine, title: "A", machineId: "A", runtimeId: "rt-a"),
                                  SidebarRow(id: "machine:A#rt-b", kind: .machine, title: "A", machineId: "A", runtimeId: "rt-b",
                                             stale: true)]
        let empty = Self.machineA(Self.flat(t, runtimes: ["A": offline]))
        #expect(empty.filter { $0.row?.kind == .machine }.map(\.id) == ["machine:A"])
        #expect(!empty.contains { $0.kind == .noWorkspaces })

        var known = t
        known.machines[0].children.append(Self.ws("core1", "A", rt: "rt-b"))
        let kept = Self.machineA(Self.flat(known, runtimes: ["A": offline]))
        #expect(kept.filter { $0.row?.kind == .machine }.map(\.id) == ["machine:A#rt-a", "machine:A#rt-b"])
        #expect(kept.first { $0.id == "machine:A#rt-b" }?.row?.disabled == true)
        #expect(!kept.contains { $0.kind == .noWorkspaces })

        var none = offline
        none[0].live = false
        var down = known
        down.machines[0].stale = true
        let one = Self.machineA(Self.flat(down, runtimes: ["A": none]))
        #expect(one.filter { $0.row?.kind == .machine }.map(\.id) == ["machine:A"])
        #expect(one.first?.row?.disabled == true && !one.contains { $0.kind == .noWorkspaces })
    }

    /// Every runtime has its row: one with nothing has the "No workspaces" line of an empty
    /// machine (reachable, not stale) for that runtime; one with only unplaced terminals has it
    /// too, above its Unplaced group.
    @Test func aRuntimeWithoutWorkspacesHasItsRowAndTheEmptyLine() {
        let empty = Self.machineA(Self.flat(runtimes: ["A": Self.twoRuntimes]))
        #expect(Array(Self.lines(empty).suffix(2)) == ["0 machine:A#rt-b", "0 empty:machine:A#rt-b"])
        let line = empty.last
        #expect(line?.kind == .noWorkspaces && line?.machineId == "A" && line?.runtimeId == "rt-b")
        #expect(empty.first?.id == "machine:A#rt-a" && !empty.contains { $0.id == "empty:machine:A#rt-a" })

        let loose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [Self.looseTerminal("x1", rt: "rt-b")]]]
        let ids = Self.flat(runtimes: ["A": Self.twoRuntimes], unplaced: loose).map(\.id)
        let a = ids.drop { $0 != "machine:A#rt-a" }.prefix { $0 != "machine:B" }
        #expect(Array(a.suffix(3)) == ["machine:A#rt-b", "empty:machine:A#rt-b", "machine:A#rt-b#unplaced"])
        #expect(!ids.contains("machine:A#unplaced") && !ids.contains("machine:A"))

        // Not reachable or stale: the rows without the line.
        var t = Self.tree
        t.machines[0].reachable = false
        let off = Self.machineA(Self.flat(t, runtimes: ["A": Self.twoRuntimes])).map(\.id)
        #expect(off.contains("machine:A#rt-b") && !off.contains("empty:machine:A#rt-b"))
        t.machines[0].reachable = true
        t.machines[0].stale = true
        #expect(!Self.flat(t, runtimes: ["A": Self.twoRuntimes]).contains { $0.id == "empty:machine:A#rt-b" })
    }

    /// A runtime or machine whose workspaces are all in Projects (a project on two machines) keeps
    /// its row, without the "No workspaces" line: it is not empty. Projects not grouped, the
    /// workspace is under its runtime's row. A runtime with no workspace anywhere keeps the line.
    @Test func aRuntimeWhoseWorkspacesAreInProjectsHasNoEmptyLine() {
        var t = Self.tree
        t.sharedProjects[0].children[0].children.append(Self.ws("p2", "A", rt: "rt-b"))
        let items = Self.flat(t, runtimes: ["A": Self.twoRuntimes])
        let ids = items.map(\.id)
        #expect(ids.contains("project:alpha/machine:A#rt-b") && ids.contains("workspace:p2"))
        #expect(items.first { $0.id == "machine:A#rt-b" }?.expanded == true)
        #expect(ids.contains("machine:B"))
        #expect(!items.contains { $0.kind == .noWorkspaces }, "\(ids.filter { $0.hasPrefix("empty:") })")

        // Not grouped: the library puts each workspace under its machine and runtime.
        var off = Self.tree
        off.sharedProjects = []
        off.machines[0].children.append(Self.ws("p2", "A", rt: "rt-b"))
        off.machines[1].children = [Self.ws("b1", "B")]
        let flat = Self.lines(Self.flat(off, runtimes: ["A": Self.twoRuntimes]))
        let rtb = flat.firstIndex(of: "0 machine:A#rt-b")!
        #expect(flat[rtb + 1] == "0 workspace:p2")
        #expect(flat[flat.firstIndex(of: "0 machine:B")! + 1] == "0 workspace:b1")
        #expect(!flat.contains { $0.contains("empty:machine") })

        // No workspace at all: the line stays, for a runtime and for a machine.
        let none = Self.flat(runtimes: ["A": Self.twoRuntimes]).map(\.id)
        #expect(none.contains("empty:machine:A#rt-b"))
        var bare = Self.tree
        bare.sharedProjects = []
        #expect(Self.flat(bare).map(\.id).contains("empty:machine:B"))
    }

    /// One runtime: one machine row, no runtime text.
    @Test func aMachineWithOneRuntimeIsOneRowWithoutText() {
        let a = Self.machineA(Self.flat(runtimes: ["A": [Self.twoRuntimes[0]]]))
        #expect(a.first?.id == "machine:A" && a.first?.runtime == nil)
        #expect(a.filter { $0.row?.kind == .machine }.count == 1)
    }

    /// "Show backends" off: a machine is one row without runtime text, holding every runtime's
    /// rows in the runtimes' order (each runtime's Home, then its workspaces) and all its
    /// unplaced terminals in one group, as given.
    @Test func showBackendsOffIsOneRowWithEveryRuntimesRowsInOrder() {
        let loose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [Self.looseTerminal("x1", rt: "rt-b"), Self.looseTerminal("y1")]]]
        let items = SidebarItems.flatten(Self.twoRuntimeTree, collapsed: [], expandedUnplaced: ["machine:A#unplaced"],
                                         runtimes: { $0 == "A" ? Self.twoRuntimes : [] }, unplaced: { loose[$0] ?? [:] }, backends: false)
        let a = Self.machineA(items)
        #expect(Self.lines(a) == [
            "0 machine:A",
            "0 machine:A/home/rt-a", "1 workspace:h1",
            "0 workspace:r1", "1 workspace:r1-wt1", "1 workspace:r1-wt2",
            "0 workspace:l1",
            "0 machine:A/home/rt-b", "1 workspace:hc",
            "0 workspace:core1",
            "0 machine:A#unplaced", "1 terminal:A:x1", "1 terminal:A:y1",
        ])
        #expect(a.allSatisfy { $0.runtime == nil })
    }

    /// Each runtime's row has its own collapse id; the machine's own id is the row of a machine
    /// with one runtime (and of any machine with "Show backends" off).
    @Test func collapseIdsArePerRow() {
        let ids = Self.flat(Self.twoRuntimeTree, collapsed: ["machine:A#rt-b"], runtimes: ["A": Self.twoRuntimes]).map(\.id)
        #expect(ids.contains("workspace:r1") && !ids.contains("workspace:core1") && !ids.contains("machine:A/home/rt-b"))
        let items = Self.flat(Self.twoRuntimeTree, collapsed: ["machine:A#rt-b"], runtimes: ["A": Self.twoRuntimes])
        #expect(items.first { $0.id == "machine:A#rt-b" }?.expanded == false)
        #expect(items.first { $0.id == "machine:A#rt-a" }?.expanded == true)
        // The machine's id does not close its runtimes' rows.
        let both = Self.flat(Self.twoRuntimeTree, collapsed: ["machine:A"], runtimes: ["A": Self.twoRuntimes]).map(\.id)
        #expect(both.contains("workspace:r1") && both.contains("workspace:core1"))
        let off = SidebarItems.flatten(Self.twoRuntimeTree, collapsed: ["machine:A"], expandedUnplaced: [],
                                       runtimes: { $0 == "A" ? Self.twoRuntimes : [] }, unplaced: { _ in [:] }, backends: false).map(\.id)
        #expect(off.contains("machine:A") && !off.contains("workspace:r1"))
    }

    /// A project's machine on a machine with two runtimes: one row per runtime that has the
    /// project's workspaces, with the runtime after the name; no empty runtime row there.
    @Test func aProjectsMachineFollowsTheSameRule() {
        var t = Self.twoRuntimeTree
        t.sharedProjects[0].children[0].children.append(Self.ws("a2", "A", rt: "rt-b"))
        let items = Self.flat(t, runtimes: ["A": Self.twoRuntimes])
        let p = items.prefix { $0.id != "section:machines" }
        #expect(Self.lines(Array(p)) == [
            "0 section:projects",
            "0 project:alpha",
            "1 project:alpha/machine:A#rt-a",
            "1 workspace:a1", "1 workspace:a1-wt",
            "1 project:alpha/machine:A#rt-b",
            "1 workspace:a2",
            "1 project:alpha/machine:B",
            "1 workspace:b1",
        ])
        #expect(p.first { $0.id == "project:alpha/machine:A#rt-b" }?.runtime == "herdr-core")
        #expect(t.row("project:alpha/machine:A#rt-a")?.runtimeId == "rt-a")
        // Only one runtime with this project's workspaces: its row still names it.
        let one = Self.flat(runtimes: ["A": Self.twoRuntimes]).map(\.id)
        #expect(one.contains("project:alpha/machine:A#rt-a") && !one.contains("project:alpha/machine:A#rt-b"))
    }

    /// Recent: only the runtimes' rows that lead to a kept workspace.
    @Test func recentKeepsOnlyTheRuntimesRowsWithAKeptWorkspace() {
        let items = SidebarItems.flatten(Self.twoRuntimeTree, filter: .recent, search: nil, collapsed: [], expandedUnplaced: [],
                                         runtimes: { $0 == "A" ? Self.twoRuntimes : [] }, unplaced: { _ in [:] },
                                         recent: [WorkspaceRef(machineId: "A", workspaceId: "core1")])
        #expect(items.map(\.id) == ["section:machines", "machine:A#rt-b", "workspace:core1"])
    }

    /// The grouping takes the rows as they come: one group per runtime with that runtime's rows,
    /// in the library's order, none changed.
    @Test func groupsHoldTheLibrarysRowsByTheirRuntime() {
        let machine = Self.twoRuntimeTree.machines[0]
        let groups = SidebarGrouping.groups(of: machine, runtimes: Self.twoRuntimes)
        #expect(groups.map(\.runtimeId) == ["rt-a", "rt-b"])
        #expect(groups.flatMap(\.rows).count == machine.children.count)
        for g in groups { #expect(g.rows == machine.children.filter { $0.runtimeId == g.runtimeId }) }
    }

    @Test func unplacedGroupsStartClosed() {
        func term(_ id: String, parent: String? = nil, ws: String? = nil) -> TerminalInfo {
            TerminalInfo(id: id, runtimeId: "rt-a", label: id, live: true, paneIds: [], workspaceId: ws, parentTerminalId: parent)
        }
        let loose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [term("x1"), term("x2", parent: "x1")], "l1": [term("y1", ws: "l1")]]]
        let closed = Self.flat(unplaced: loose)
        let ids = closed.map(\.id)
        #expect(ids.contains("machine:A#unplaced") && ids.contains("workspace:l1#unplaced"))
        #expect(!ids.contains { $0.hasPrefix("terminal:") }, "closed groups show no terminals")
        // A leaf workspace with unplaced terminals opens and closes.
        #expect(closed.first { $0.id == "workspace:l1" }?.expanded == true)

        let open = Self.flat(open: ["machine:A#unplaced", "workspace:l1#unplaced"], unplaced: loose)
        let lines = Self.lines(open)
        let i = lines.firstIndex(of: "0 machine:A#unplaced")!
        #expect(Array(lines[i...].prefix(3)) == ["0 machine:A#unplaced", "1 terminal:A:x1", "2 terminal:A:x2"])
        #expect(lines.contains("1 workspace:l1#unplaced") && lines.contains("2 terminal:A:y1"))
        #expect(Set(open.map(\.id)).count == open.count)
    }

    @Test func emptyStates() {
        let none = Self.flat(SidebarTree())
        #expect(none.map(\.id) == ["section:machines", "empty:machines"])
        #expect(!none.contains { $0.section == .projects }, "no Projects section without shared projects")
    }

    @Test func aRepeatedIdStillGetsLinesOfItsOwn() {
        var t = Self.tree
        t.machines[0].children.append(Self.ws("l1", "A"))
        let items = Self.flat(t)
        #expect(Set(items.map(\.id)).count == items.count)
        #expect(items.filter { $0.row?.id == "workspace:l1" }.count == 2)
    }

    @Test func arrowKeysStepThroughRowsOnly() {
        let items = Self.flat(collapsed: ["machine:A"])
        #expect(SidebarItems.step(items, from: nil, by: 1)?.id == "project:alpha")
        #expect(SidebarItems.step(items, from: nil, by: -1)?.id == "workspace:b1")
        #expect(SidebarItems.step(items, from: "workspace:a1-wt", by: 1)?.id == "workspace:b1", "past the headers")
        #expect(SidebarItems.step(items, from: "workspace:b1", by: 1)?.id == "workspace:b1", "stays at the end, past the collapsed rows")
        #expect(SidebarItems.step(items, from: "workspace:h1", by: 1)?.id == "project:alpha", "a hidden selection starts over")
    }
}

/// A machine's rows per runtime in the model: the setting, selection, status and New Workspace.
@Suite("Sidebar: a machine's runtime rows") @MainActor
struct RuntimeRowModelTests {
    /// The fixture's machine with a second runtime, herdr-core, that has no workspace.
    static func twoRuntimeModel() async -> AppModel {
        let c = managedClient { cat in
            var rt = cat.runtimes[0]
            rt.id = "r2"
            rt.backend = "herdr-core"
            cat.runtimes.append(rt)
        }
        // The machine's status and counts, of all its runtimes, and each runtime's own, as the library
        // rolls them up: the blocked agent is in r1.
        let blocked = SidebarRowStatus(state: "blocked", attention: true, terminalId: "x2")
        var m = c.tree.machines[0]
        m.status = blocked
        m.attentionCount = 1
        var r1 = SidebarRow(id: "\(m.id)#r1", kind: .machine, title: m.title, machineId: m.machineId, runtimeId: "r1",
                            actions: m.actions.filter { $0.runtimeId == "r1" })
        r1.status = blocked
        r1.attentionCount = 1
        let r2 = SidebarRow(id: "\(m.id)#r2", kind: .machine, title: m.title, machineId: m.machineId, runtimeId: "r2",
                            actions: m.actions.filter { $0.runtimeId == "r2" })
        m.runtimes = [r1, r2]
        c.tree.machines[0] = m
        return await startedModel(c)
    }

    /// "Show backends": on by default, kept with the appearance toggles; off, the machine is one row again.
    @Test func showBackendsIsOnByDefaultPersistsAndShapesTheList() async {
        let m = await Self.twoRuntimeModel()
        #expect(m.preferences.showBackends)
        let on = m.sidebarItems.filter { $0.row?.kind == .machine }
        #expect(on.map(\.id) == ["n-m1#r1", "n-m1#r2"] && on.allSatisfy { $0.runtime != nil })
        #expect(m.sidebarItems.contains { $0.id == "empty:n-m1#r2" && $0.runtimeId == "r2" })
        m.preferences.showBackends = false
        #expect(m.sidebarItems.filter { $0.row?.kind == .machine }.map(\.id) == ["n-m1"])

        let storage = MemoryStorage()
        let p = AppPreferences(storage: storage)
        #expect(p.showBackends)
        p.showBackends = false
        #expect(!AppPreferences(storage: storage).showBackends)
    }

    /// A runtime's row is selected as itself, shows its own runtime's status and attention (not its
    /// sibling's, nor the machine's), and its New Workspace goes to its runtime.
    @Test func aRuntimesRowSelectsShowsItsOwnStatusAndCreatesOnItsRuntime() async {
        let m = await Self.twoRuntimeModel()
        m.select(rowId: "n-m1#r2")
        #expect(m.window.selectedRowId == "n-m1#r2")
        #expect(m.selectedRow?.kind == .machine && m.selectedRow?.runtimeId == "r2" && m.selectedRow?.machineId == "m1")
        let live = { (id: String) in m.sidebarItems.first { $0.id == id }?.row.map { m.sidebar.live($0) } }
        #expect(m.sidebar.live(m.sidebar.shape.machines[0]).attentionCount == 1)
        #expect(live("n-m1#r2")?.status == nil && live("n-m1#r2")?.attentionCount == 0)
        #expect(live("n-m1#r1")?.status?.state == "blocked" && live("n-m1#r1")?.attentionCount == 1)
        #expect(m.selectedRow?.status == nil && m.selectedRow?.attentionCount == 0)

        #expect(m.canNewWorkspace(on: "m1", runtimeId: "r2") == .enabled)
        m.openNewWorkspace(machineId: "m1", runtimeId: "r2")
        #expect(m.dialogs.newWorkspace?.runtimeId == "r2")
        m.openNewWorkspace(machineId: "m1", runtimeId: "r1")
        #expect(m.dialogs.newWorkspace?.runtimeId == "r1")
    }

    /// A runtime that is not running keeps its row, but its menu offers no New Workspace: the sheet lists only
    /// the runtimes it can create in (`newWorkspaceTargets`). Its running sibling and the machine's row still do.
    @Test func aRuntimeThatIsNotRunningOffersNoNewWorkspace() async {
        let c = managedClient { cat in
            var rt = cat.runtimes[0]
            rt.id = "r2"
            rt.backend = "herdr-core"
            rt.live = false
            cat.runtimes.append(rt)
        }
        let m = await startedModel(c)
        #expect(m.newWorkspaceTargets.map(\.runtime.id) == ["r1"])
        #expect(m.canNewWorkspace(on: "m1", runtimeId: "r2") == .hidden)
        #expect(m.canNewWorkspace(on: "m1", runtimeId: "r1") == .enabled)
        #expect(m.canNewWorkspace(on: "m1") == .enabled)
    }
}

/// Where a terminal row cuts its label (`TerminalInfo.labelCut`).
@Suite("Sidebar: terminal labels")
struct TerminalLabelCutTests {
    /// A title (a shell's `user@machine-a: /Users/example/…/meadow`) or a folder is cut in the
    /// middle, so its end tells rows apart; a name or an agent's name at its end.
    @Test func aTitleOrFolderIsCutInTheMiddleANameOrAgentAtTheEnd() {
        var t = TerminalInfo(id: "t1", runtimeId: "rt-a", label: "user@machine-a: /Users/example/src/meadow")
        let sources: [TerminalInfo.LabelSource] = [.title, .folder, .name, .agent, .empty]
        let cuts = sources.map { s -> TerminalInfo.LabelCut in
            t.labelSource = s
            return t.labelCut
        }
        #expect(cuts == [.middle, .middle, .end, .end, .end])
    }
}
