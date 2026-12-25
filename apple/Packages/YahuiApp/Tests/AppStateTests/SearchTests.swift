import Foundation
import Testing
@testable import AppState

/// Search (docs/01-overview/01.03 › Search): what a hit opens, the palette's highlight, the sidebar's field over the
/// client's hits. The hits are constructed (the client library ranks them; its own tests cover the matching).
@Suite("Search")
@MainActor
struct SearchTests {
    static func hit(_ kind: SearchKind, _ target: SearchTarget, rows: [String] = []) -> SearchHit {
        SearchHit(kind: kind, segments: [SearchSegment(role: kind, text: kind.rawValue)], target: target, rows: rows)
    }

    @Test func eachKindOpensItsPlace() {
        let ws = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        #expect(SearchOpening(Self.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w1"))) == .workspace(ws))
        #expect(SearchOpening(Self.hit(.tab, SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t2"))) == .tab(ws, tabId: "t2"))
        let pane = SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p2", terminalId: "x2", rowId: "agent:x2")
        let at = PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p2")
        #expect(SearchOpening(Self.hit(.pane, pane)) == .pane(at))
        #expect(SearchOpening(Self.hit(.agent, pane)) == .pane(at), "an agent: its pane")
        let loose = SearchTarget(machineId: "m1", terminalId: "x9")
        #expect(SearchOpening(Self.hit(.terminal, loose)) == .peek(TerminalPeek(machineId: "m1", terminalId: "x9")))
        #expect(SearchOpening(Self.hit(.agent, SearchTarget(machineId: "m1", terminalId: "x9", rowId: "agent:x9")))
                == .peek(TerminalPeek(machineId: "m1", terminalId: "x9")), "an agent in no pane: the peek")
        #expect(SearchOpening(Self.hit(.machine, SearchTarget(machineId: "m1", rowId: "n-m1"))) == .row("n-m1"))
        #expect(SearchOpening(Self.hit(.project, SearchTarget(rowId: "project:alpha"))) == .row("project:alpha"))
        #expect(SearchOpening(Self.hit(.group, SearchTarget(machineId: "m1", rowId: "group:m1/g1"))) == .group("group:m1/g1"))
        #expect(SearchOpening(Self.hit(.tab, SearchTarget(machineId: "m1"))) == nil, "a hit without its place opens nothing")
    }

    /// The touch lists' two lines: the item's own segment first, the segments above it (outermost first) second; a
    /// machine, a project or a group has nothing above it.
    @Test func aHitOnTwoLines() {
        let machine = SearchSegment(role: .machine, text: "studio", matched: [SearchRange(start: 0, length: 3)])
        let ws = SearchSegment(role: .workspace, text: "meadow")
        let tab = SearchSegment(role: .tab, text: "bench", extra: SearchExtra(text: "Claude", matched: [SearchRange(start: 0, length: 6)]))
        let lines = SearchHitLines(SearchHit(kind: .tab, segments: [machine, ws, tab], target: SearchTarget()))
        #expect(lines.own == tab && lines.above == [machine, ws])
        let one = SearchHitLines(SearchHit(kind: .machine, segments: [machine], target: SearchTarget()))
        #expect(one.own == machine && one.above.isEmpty)
        #expect(SearchHitLines(SearchHit(kind: .group, segments: [], target: SearchTarget())).own == nil)
    }

    @Test func theHighlightStepsAndStopsAtTheEnds() {
        let ids = ["a", "b", "c"]
        #expect(SearchHighlight.resolved(ids, nil) == "a", "the first at the start")
        #expect(SearchHighlight.step(ids, from: nil, by: 1) == "b")
        #expect(SearchHighlight.step(ids, from: "c", by: 1) == "c", "no wrap at the end")
        #expect(SearchHighlight.step(ids, from: "a", by: -1) == "a", "no wrap at the start")
        #expect(SearchHighlight.resolved(["x", "b"], "b") == "b", "kept while listed")
        #expect(SearchHighlight.resolved(["x", "y"], "b") == "x", "the first once gone")
        #expect(SearchHighlight.step([], from: "a", by: 1) == nil)
    }

    static func lines(_ ids: [String], current: Int? = nil) -> SearchPlaces {
        SearchPlaces(lines: ids.map { SearchPlaceLine(hit: hit(.workspace, SearchTarget(machineId: "m1", workspaceId: $0, rowId: $0))) },
                     current: current)
    }

    @Test func eachListsHighlightStartsWhereThatListStarts() {
        let p = Self.lines(["w1", "w2", "w3"], current: 1)
        #expect(SearchHighlight.start(.recent, p) == p.lines[0].id, "Recent: its first line, the place before this one")
        #expect(SearchHighlight.start(.nearby, p) == p.lines[1].id, "Nearby: the place the window shows")
        #expect(SearchHighlight.start(.nearby, Self.lines(["w1", "w2"])) == Self.lines(["w1"]).lines[0].id, "no current: the first")
        #expect(SearchHighlight.start(.recent, SearchPlaces()) == nil)
        let ids = p.lines.map(\.id)
        #expect(SearchHighlight.resolved(ids, nil, start: ids[1]) == ids[1], "the start until a key moves it")
        #expect(SearchHighlight.resolved(ids, ids[2], start: ids[1]) == ids[2])
        #expect(SearchHighlight.move(ids, from: nil, .step(1), page: 5, start: ids[1]) == ids[2], "↓ from the start")
    }

    @Test func pageAndEndKeysMoveByAScreenfulAndToTheEnds() {
        let ids = (0..<30).map { "l\($0)" }
        #expect(SearchHighlight.move(ids, from: "l2", .page(1), page: 11) == "l13")
        #expect(SearchHighlight.move(ids, from: "l25", .page(1), page: 11) == "l29", "stops at the last")
        #expect(SearchHighlight.move(ids, from: "l13", .page(-1), page: 11) == "l2")
        #expect(SearchHighlight.move(ids, from: "l5", .page(-1), page: 11) == "l0", "stops at the first")
        #expect(SearchHighlight.move(ids, from: "l5", .last, page: 11) == "l29")
        #expect(SearchHighlight.move(ids, from: "l5", .first, page: 11) == "l0")
        #expect(SearchHighlight.move(ids, from: "l0", .step(-1), page: 11) == "l0", "↑ on the first stays")
        #expect(SearchHighlight.move([], from: nil, .last, page: 11) == nil)
    }

    @Test func tabSwitchesTheListOnlyWithAnEmptyField() {
        #expect(SearchHighlight.tab(.recent, text: "") == .nearby)
        #expect(SearchHighlight.tab(.nearby, text: "") == .recent)
        #expect(SearchHighlight.tab(.recent, text: "a") == nil, "with text Tab does nothing")
    }

    /// The lists come from the client, around the workspace the window shows.
    @Test func theListsAreTheClientsAroundTheShownWorkspace() {
        let (m, c) = Self.model()
        c.placeLists[.nearby] = Self.lines(["w1", "w2"], current: 1)
        m.select(workspace: WorkspaceRef(machineId: "m1", workspaceId: "w2"))
        #expect(m.places(.nearby) == Self.lines(["w1", "w2"], current: 1))
        #expect(c.placeCalls.last?.list == .nearby && c.placeCalls.last?.current == WorkspaceRef(machineId: "m1", workspaceId: "w2"))
        #expect(m.places(.recent) == SearchPlaces())
        #expect(c.placeCalls.last?.list == .recent)
    }

    static func model() -> (AppModel, FakeClient) {
        let c = Fixture.client()
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        return (m, c)
    }

    /// The panel leads a workspace's or a project's line with its sidebar row's mark; the other kinds have none.
    @Test func aWorkspaceHitTakesItsSidebarRowsMark() {
        let (m, _) = Self.model()
        let at = SearchTarget(machineId: "m1", workspaceId: "w2", rowId: "n-w2")
        #expect(m.leadingRow(of: Self.hit(.workspace, at))?.id == "n-w2")
        #expect(m.leadingRow(of: Self.hit(.tab, at)) == nil, "a tab keeps its kind's symbol")
        #expect(m.leadingRow(of: Self.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w9", rowId: "n-w9"))) == nil,
                "a row that is gone: the symbol")
    }

    @Test func openingAHitShowsItAndGoesIntoBackAndForward() {
        let (m, _) = Self.model()
        m.open(Self.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w2", rowId: "n-w2")))
        #expect(m.window.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w2"))
        m.recordLocation()
        m.open(Self.hit(.tab, SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t2")))
        #expect(m.window.selectedWorkspace?.workspaceId == "w1" && m.displayedTab?.id == "t2")
        m.recordLocation()
        let toPanes = m.open(Self.hit(.pane, SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p2", terminalId: "x2")))
        #expect(toPanes && m.focusArea == .panes)
        #expect(m.displayedTab?.id == "t1" && m.focusedPaneId == "p2")
        m.recordLocation()
        #expect(m.canGoBack, "a jump like any other")
        m.goBack()
        #expect(m.displayedTab?.id == "t2")
    }

    @Test func aMachineHitIsShownInTheSidebar() {
        let (m, _) = Self.model()
        m.window.setSidebarFilter(.needsYou)
        m.sidebar.setCollapsed("n-m1", true)
        let toPanes = m.open(Self.hit(.machine, SearchTarget(machineId: "m1", rowId: "n-m1")))
        #expect(!toPanes && m.focusArea == .sidebar)
        #expect(m.window.sidebarFilter == .all, "the filter that lists it")
        #expect(!m.sidebar.preferences.collapsed.contains("n-m1"), "unfolded")
        #expect(m.window.selectedRowId == "n-m1" && m.sidebar.reveal == "n-m1", "selected and scrolled to")
        #expect(m.sidebarItems(filter: m.sidebarFilter, search: "").contains { $0.row?.id == "n-w1" })
    }

    @Test func aGroupHitSelectsItsFilter() {
        let (m, c) = Self.model()
        c.tree.groups = [SidebarGroupRow(id: "group:m1/g1", groupId: "g1", storeMachineId: "m1", name: "Release")]
        m.open(Self.hit(.group, SearchTarget(machineId: "m1", rowId: "group:m1/g1")))
        #expect(m.window.sidebarFilter == .group("group:m1/g1") && m.window.sidebarVisible)
    }

    /// The sidebar's field lists the client's hits (every one, no cap) from everything, whatever the filter: a
    /// workspace Needs You does not list is found. Before: it narrowed Needs You's own lines.
    @Test func theSidebarsFieldListsTheClientsHitsUnderAnyFilter() {
        let (m, c) = Self.model()
        c.searchHits = [Self.hit(.tab, SearchTarget(machineId: "m1", workspaceId: "w2", tabId: "t3"), rows: ["n-w2"])]
        m.window.setSidebarFilter(.needsYou)
        let ids = m.sidebarItems(filter: m.sidebarFilter, search: " three ").map(\.id)
        #expect(ids == ["section:machines", "n-m1", "n-w2"])
        #expect(c.searches.last?.query == " three " && c.searches.last?.limit == nil)
        #expect(m.sidebarSearch("   ") == nil, "blank is no search")
        c.searchHits = []
        #expect(m.sidebarItems(filter: m.sidebarFilter, search: "x").map(\.kind) == [.noResults])
    }
}
