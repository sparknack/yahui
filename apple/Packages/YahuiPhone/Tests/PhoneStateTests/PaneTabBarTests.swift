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

    @Test func aBarAlongTheBottomTakesItsHeight() {
        #expect(PaneTabBar.bottomRoom(barTop: 791, barWidth: 402, barHeight: 83, screenHeight: 874) == 83)
        #expect(PaneTabBar.bottomRoom(barTop: 900, barWidth: 402, barHeight: 83, screenHeight: 874) == 0, "below the screen: none")
    }

    /// The system stands the bar on the side of a screen that is short for its width: it is as high as the screen.
    @Test func aBarOnTheSideTakesNoRoomAtTheBottom() {
        let bar = PaneTabBar.bottomRoom(barTop: 0, barWidth: 69, barHeight: 678, screenHeight: 678)
        #expect(bar == 0)
        #expect(PaneTabBar.listRoom(bar: bar, system: 34) == 0, "the list keeps its whole height")
    }

    @Test func theLeavingPaneKeepsItsBottom() {
        #expect(PaneTabBar.heldInset(before: 34, after: 83) == 49, "the bar's share taken off")
        #expect(PaneTabBar.heldInset(before: 34, after: 34) == 0)
        #expect(PaneTabBar.heldInset(before: 83, after: 34) == 0, "never added")
    }
}
