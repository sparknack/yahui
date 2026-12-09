import Testing
@testable import AppState

@Suite("Back / Forward over focused panes")
struct NavigationHistoryTests {
    let all: (String) -> Bool = { _ in true }

    @Test func pushBackForward() {
        var h = NavigationHistory<String>()
        for p in ["a", "b", "c"] { h.visit(p) }
        #expect(h.current == "c")
        #expect(h.back(alive: all) == "b")
        #expect(h.back(alive: all) == "a")
        #expect(h.back(alive: all) == nil, "nothing before the first")
        #expect(h.current == "a")
        #expect(h.forward(alive: all) == "b")
        #expect(h.forward(alive: all) == "c")
        #expect(h.forward(alive: all) == nil)
    }

    @Test func aNewFocusAfterBackDropsTheForwardList() {
        var h = NavigationHistory<String>()
        for p in ["a", "b", "c"] { h.visit(p) }
        _ = h.back(alive: all)
        h.visit("b")  // the focus Back itself made: no new entry
        #expect(h.canGoForward(alive: all))
        h.visit("d")
        #expect(!h.canGoForward(alive: all))
        #expect(h.entries == ["a", "b", "d"])
        #expect(h.back(alive: all) == "b")
    }

    @Test func goneEntriesAreSkipped() {
        var h = NavigationHistory<String>()
        for p in ["a", "b", "c", "d"] { h.visit(p) }
        let alive: (String) -> Bool = { $0 != "c" && $0 != "b" }
        #expect(h.back(alive: alive) == "a")
        #expect(h.forward(alive: alive) == "d")
        let none: (String) -> Bool = { $0 == "d" }
        #expect(!h.canGoBack(alive: none))
        #expect(h.back(alive: none) == nil)
        #expect(h.current == "d", "nothing changes when nothing is live")
    }

    @Test func consecutiveDuplicatesCollapseAndTheListIsCapped() {
        var h = NavigationHistory<String>(limit: 3)
        for p in ["a", "a", "b", "b", "b"] { h.visit(p) }
        #expect(h.entries == ["a", "b"])
        for p in ["c", "d", "e"] { h.visit(p) }
        #expect(h.entries == ["c", "d", "e"])
        #expect(h.back(alive: all) == "d")
        #expect(h.back(alive: all) == "c")
        #expect(h.back(alive: all) == nil)
    }
}
