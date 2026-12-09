import AppState
import Foundation
import Testing
@testable import PhoneState

// The tab pager's motion (drag the tab capsule): the tab changes on release, the pages rebased on it where
// they are on screen, so a swipe during the settle moves on from the new tab. Width 400, tabs 0…4.

@Suite struct TabPagerMotionTests {
    let w = 400.0

    /// A pager over five tabs: the shown one, and the changes the motion asks for.
    struct Pager {
        var m: TabPagerMotion
        var shown = 0
        let count = 5
        init(width: Double) { m = TabPagerMotion(width: width) }

        mutating func touch() { m.begin(hasPrevious: shown > 0, hasNext: shown < count - 1) }
        mutating func apply(_ s: TabSwipe.Settle?) {
            if s == .next { shown += 1 } else if s == .previous { shown -= 1 }
        }
        mutating func release(_ v: Double) { apply(m.end(velocity: v)) }
        /// A short fast swipe toward the next tab (or the previous one).
        mutating func flick(next: Bool = true) {
            touch()
            m.change(next ? -60 : 60)
            release(next ? -1400 : 1400)
        }
        /// `n` frames of the settle, 1/60 s each; true once at rest.
        @discardableResult mutating func frames(_ n: Int) -> Bool {
            for _ in 0..<n {
                if m.step(dt: 1.0 / 60) { return true }
            }
            return !m.moving
        }
        mutating func settle() { _ = frames(600) }
    }

    @Test func aFlickChangesTabOnReleaseWithoutAJump() {
        var p = Pager(width: w)
        p.touch()
        p.m.change(-60)
        // The next page's place on screen: one page right of the pages' offset.
        let nextPage = w + p.m.offset
        p.release(-1400)
        #expect(p.shown == 1 && p.m.commits == 1, "the tab changes on release")
        #expect(abs(p.m.offset - nextPage) < 0.001, "the page that came in stays where it was: \(p.m.offset)")
        #expect(p.m.settling && p.m.moving)
        p.settle()
        #expect(p.m.offset == 0 && !p.m.moving && !p.m.settling && p.m.commits == 1)
    }

    /// Fast swipes, one after another: each moves on one tab, without waiting for the settle.
    @Test func swipesDuringTheSettleMoveOnFromTheNewTab() {
        var p = Pager(width: w)
        for i in 0..<3 {
            if i > 0 { p.frames(3) }
            p.flick()
            // The pager holds three pages: the shown one never more than a page away.
            #expect(abs(p.m.offset) <= w, "flick \(i + 1): \(p.m.offset)")
        }
        p.settle()
        #expect(p.shown == 3, "three swipes, three tabs: \(p.shown)")
        #expect(p.m.commits == 3 && p.m.catches == 2)
        #expect(p.m.offset == 0 && !p.m.moving)
    }

    /// A touch during the settle that drags back: the tab it came from.
    @Test func caughtAndDraggedBackReturns() {
        var p = Pager(width: w)
        p.flick()
        p.frames(4)
        p.touch()
        p.m.change(300)
        p.release(200)
        p.settle()
        #expect(p.shown == 0 && p.m.commits == 2 && p.m.catches == 1)
    }

    @Test func shortSlowDragStays() {
        var p = Pager(width: w)
        p.touch()
        p.m.change(-120)
        p.release(-50)
        #expect(p.shown == 0 && p.m.commits == 0)
        p.settle()
        #expect(p.m.offset == 0 && !p.m.moving)
    }

    /// Toward a side without a tab: rubber band, no change; at the last tab, swipes stop there.
    @Test func edgesRubberBand() {
        var p = Pager(width: w)
        p.touch()
        p.m.change(200)
        #expect(p.m.offset > 0 && p.m.offset < 200, "resisted: \(p.m.offset)")
        p.release(1400)
        p.settle()
        #expect(p.shown == 0 && p.m.commits == 0)
        for _ in 0..<6 { p.flick(); p.frames(2) }
        p.settle()
        #expect(p.shown == 4 && p.m.commits == 4, "the last tab: \(p.shown)")
    }

    /// Reduce Motion: nothing slides; a release that changes tab changes it at once.
    @Test func reduceMotion() {
        var p = Pager(width: w)
        p.m.reduceMotion = true
        p.touch()
        p.m.change(-300)
        #expect(p.m.offset == 0)
        p.release(-100)
        #expect(p.shown == 1 && p.m.commits == 1 && p.m.offset == 0 && !p.m.moving && !p.m.settling)
    }
}
