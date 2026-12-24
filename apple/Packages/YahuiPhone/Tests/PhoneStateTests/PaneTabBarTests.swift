import Testing
@testable import PhoneState

// Home's tab bar on the way back from the pane screen: shown alongside the transition (back circle or
// edge swipe), hidden again when the swipe is let go short, the leaving pane's bottom kept still, and the
// list's room for the bar kept while the bar is hidden.

@Suite struct PaneTabBarTests {
    @Test func theBarComesInAlongsideTheWayBack() {
        #expect(PaneTabBar.revealsAlongside(inTransition: true, barHidden: true))
    }

    @Test func onlyInATransitionAndWhenTheBarIsHidden() {
        #expect(!PaneTabBar.revealsAlongside(inTransition: false, barHidden: true), "another tab, the stack reset: SwiftUI's")
        #expect(!PaneTabBar.revealsAlongside(inTransition: true, barHidden: false), "already showing")
    }

    @Test func aCancelledSwipeHidesItAgainAFinishedOneKeepsIt() {
        #expect(PaneTabBar.hiddenAfter(cancelled: true))
        #expect(!PaneTabBar.hiddenAfter(cancelled: false))
    }

    @Test func theListKeepsTheBarsRoom() {
        #expect(PaneTabBar.listRoom(bar: 83, system: 34) == 49, "the bar hidden: its share added")
        #expect(PaneTabBar.listRoom(bar: 83, system: 83) == 0, "the bar shown: nothing added")
        #expect(PaneTabBar.listRoom(bar: 83, system: 120) == 0, "more than the bar (an accessory): nothing added")
    }

    @Test func theLeavingPaneKeepsItsBottom() {
        #expect(PaneTabBar.heldInset(before: 34, after: 83) == 49, "the bar's share taken off")
        #expect(PaneTabBar.heldInset(before: 34, after: 34) == 0)
        #expect(PaneTabBar.heldInset(before: 83, after: 34) == 0, "never added")
    }
}
