import AppState
import Foundation
import Testing
@testable import PhoneState

// Home's one search field: with text every tab lists the client's hits (the library ranks them; the hits here are
// constructed), what a hit opens, the hardware keyboard's keys in the field.

@MainActor @Suite struct HomeSearchTests {
    static func hit(_ kind: SearchKind, _ target: SearchTarget, _ texts: [String] = ["x"]) -> SearchHit {
        SearchHit(kind: kind, segments: texts.map { SearchSegment(role: kind, text: $0) }, target: target)
    }

    static let hits = [hit(.tab, SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t2"), ["mbp-studio", "yahui", "notes"]),
                       hit(.machine, SearchTarget(machineId: "m1", rowId: "m"), ["mbp-studio"])]

    func model() -> (AppModel, StaticClient) {
        let m = HomeTests().model()
        let client = StaticClient(catalogs: ["m1": m.catalog.catalog("m1")!], tree: m.sidebar.tree,
                                  machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true)])
        client.searchHits = Self.hits
        let model = AppModel(storage: MemoryStorage())
        model.attach(client)
        model.flushNow()
        return (model, client)
    }

    /// One text for every tab: with it each tab shows the same hits, the client's, in its order; with none (or only
    /// white space) each tab its own list.
    @Test func everyTabShowsTheHitsOfTheOneText() {
        let (m, client) = model()
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.search = "stud notes"
        for tab in [HomeTab.needsYou, .projects, .machines, .groups] {
            nav.tab = tab
            #expect(nav.search == "stud notes", "the text stays when the tab changes")
            #expect(HomeModel.content(tab, model: m, search: nav.search) == .hits(Self.hits), "\(tab): the hits")
        }
        #expect(client.searches.allSatisfy { $0 == "stud notes" })
        for tab in [HomeTab.needsYou, .machines] {
            #expect(HomeModel.content(tab, model: m, search: "") == .sections(HomeModel.sections(tab, model: m)), "\(tab): its list")
            #expect(HomeModel.content(tab, model: m, search: "  ") == .sections(HomeModel.sections(tab, model: m)), "white space")
        }
        #expect(HomeModel.content(.machines, model: m, search: "").sectionsTitles == ["mbp-studio"])
    }

    /// Reorder puts the list in its edit state, which lists every workspace: the text goes.
    @Test func reorderClearsTheText() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tab = .machines
        nav.search = "yahui"
        nav.beginReorder()
        #expect(nav.reordering == .machines && nav.search.isEmpty)
    }

    /// Each kind of hit: a workspace, tab or pane opens its panes on the shown tab's stack (the text kept for Back),
    /// its tab and pane chosen; a terminal in no pane the peek; a machine, a project, a group their tab's list at
    /// them, the text cleared.
    @Test func eachKindOfHitOpensItsPlace() throws {
        let (m, _) = model()
        let nav = PhoneNavigation(storage: MemoryStorage())
        let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        nav.tab = .needsYou
        nav.search = "notes"

        #expect(nav.open(Self.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w1")), model: m) == .workspace(w1))
        #expect(nav.path == [.workspace(w1)] && nav.search == "notes")

        nav.popToHome()
        #expect(nav.open(Self.hit(.tab, SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t2")), model: m) == .tab(w1, tabId: "t2"))
        #expect(m.window.selectedTabs["w1"] == "t2" && nav.path == [.workspace(w1)])

        nav.popToHome()
        let agent = SearchTarget(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p1", terminalId: "x1")
        #expect(nav.open(Self.hit(.agent, agent), model: m) == .pane(PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p1")))
        let t1 = try #require(m.catalog.catalog("m1")?.tabs.first { $0.id == "t1" })
        #expect(m.window.selectedTabs["w1"] == "t1" && m.window.focusedPane(in: t1) == "p1" && nav.path == [.workspace(w1)],
                "an agent: its tab, its pane focused, as a Needs-you row")

        nav.popToHome()
        let loose = Self.hit(.terminal, SearchTarget(machineId: "m1", terminalId: "gone"))
        #expect(nav.open(loose, model: m) == .peek(TerminalPeek(machineId: "m1", terminalId: "gone")))
        #expect(m.peek == nil && nav.path.isEmpty, "a terminal no longer listed: nothing opens")

        nav.search = "studio"
        #expect(nav.open(Self.hit(.machine, SearchTarget(machineId: "m1", rowId: "m")), model: m) == .machine("m1"))
        #expect(nav.tab == .machines && nav.search.isEmpty && nav.reveal == .machine("m1") && nav.path.isEmpty)
        nav.revealed()
        #expect(nav.reveal == nil)

        m.preferences.groupProjects = true
        nav.search = "shared"
        #expect(nav.open(Self.hit(.project, SearchTarget(rowId: "project:shared")), model: m) == .project("project:shared"))
        #expect(nav.tab == .projects && nav.search.isEmpty && nav.reveal == .row("project:shared") && nav.isExpanded("project:shared"))
        m.preferences.groupProjects = false
        nav.open(Self.hit(.project, SearchTarget(rowId: "project:shared")), model: m)
        #expect(nav.tab == .machines, "projects not grouped: no Projects tab")

        nav.search = "release"
        #expect(nav.open(Self.hit(.group, SearchTarget(machineId: "m1", rowId: "group:m1/g1")), model: m) == .group("group:m1/g1"))
        #expect(nav.tab == .groups && nav.group == "group:m1/g1" && nav.search.isEmpty)

        // The iPad's window opens panes itself.
        nav.tab = .machines
        nav.search = "notes"
        #expect(nav.open(Self.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w1")), model: m, opensPanes: false)?.workspace == w1)
        #expect(nav.path.isEmpty && nav.search == "notes")
    }

    /// A hardware keyboard in the field: ↓ ↑ through the hits (stopping at the ends), Return the highlighted one (the
    /// first when none), Esc the text, then the field; with no text the list keys stay the field's.
    @Test func theKeyboardsKeysInTheField() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        let ids = ["a", "b", "c"]
        #expect(!nav.searchKey(.down, ids: ids).taken && !nav.searchKey(.open, ids: ids).taken, "no text: the field's own")
        nav.search = "x"
        #expect(nav.searchKey(.open, ids: ids).open == "a", "none chosen: the first")
        _ = nav.searchKey(.up, ids: ids)
        #expect(nav.searchHighlight == "a", "↑ on the first: it stays")
        nav.search = "xz"
        _ = nav.searchKey(.down, ids: ids)
        #expect(nav.searchHighlight == "b", "the first ↓ takes the second: the first is drawn highlighted already")
        _ = nav.searchKey(.down, ids: ids)
        _ = nav.searchKey(.down, ids: ids)
        #expect(nav.searchHighlight == "c", "stops at the end")
        _ = nav.searchKey(.up, ids: ids)
        let open = nav.searchKey(.open, ids: ids)
        #expect(open.taken && open.open == "b")
        #expect(nav.searchKey(.open, ids: ["a", "c"]).open == "a", "a highlight no longer listed: the first")
        nav.search = "xy"
        #expect(nav.searchHighlight == nil, "a new text drops the highlight")
        nav.searchFocused = true
        #expect(nav.searchKey(.cancel, ids: ids).taken && nav.search.isEmpty && nav.searchFocused, "Esc: the text first")
        #expect(nav.searchKey(.cancel, ids: ids).taken && !nav.searchFocused, "then the field")
    }
}

extension HomeContent {
    var sectionsTitles: [String]? { if case .sections(let s) = self { s.map(\.title) } else { nil } }
}
