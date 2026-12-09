import Testing
@testable import PhoneState

// Home's tab bar on the way back from the pane screen: shown alongside the transition (back circle or
// edge swipe), hidden again when the swipe is let go short, the leaving pane's bottom kept still.

@Suite struct PaneTabBarTests {
    @Test func theBarComesInAlongsideTheWayBack() {
        #expect(PaneTabBar.revealsAlongside(leavingStack: true, barHidden: true))
        // Before: nothing moved it; SwiftUI showed it once the transition had ended.
    }

    @Test func onlyWhenTheScreenLeavesItsStackAndTheBarIsHidden() {
        #expect(!PaneTabBar.revealsAlongside(leavingStack: false, barHidden: true), "another tab, a cover: SwiftUI's")
        #expect(!PaneTabBar.revealsAlongside(leavingStack: true, barHidden: false), "already showing")
    }

    @Test func aCancelledSwipeHidesItAgainAFinishedOneKeepsIt() {
        #expect(PaneTabBar.hiddenAfter(cancelled: true))
        #expect(!PaneTabBar.hiddenAfter(cancelled: false))
    }

    @Test func theLeavingPaneKeepsItsBottom() {
        #expect(PaneTabBar.heldInset(before: 34, after: 83) == 49, "the bar's share taken off")
        #expect(PaneTabBar.heldInset(before: 34, after: 34) == 0)
        #expect(PaneTabBar.heldInset(before: 83, after: 34) == 0, "never added")
    }
}
