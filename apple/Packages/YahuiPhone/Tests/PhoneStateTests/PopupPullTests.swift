import Foundation
import Testing
@testable import PhoneState

// A popup pulled out by the finger that stays down (the tab list from the tab capsule, the pane switcher from
// the pane button): the progress the popup and the dim follow, both ways; the phase; what a release does.

@Suite struct PopupPullTests {
    typealias Pull = PopupPull

    /// A pane button on a phone's pane screen (its coordinate space: y 0 at the safe area's top, the status bar
    /// above it), and a finger down at `down` (the button's middle unless given).
    struct Screen {
        var width = 402.0
        /// The status bar's height (over y 0): 62 with the Dynamic Island, 47 with a notch, 0 in landscape.
        var statusBar = 62.0
        var button: (minX: Double, minY: Double, maxX: Double, maxY: Double) {
            (width - 56, 4, width - 12, 48)
        }
        var centre: (x: Double, y: Double) { ((button.minX + button.maxX) / 2, (button.minY + button.maxY) / 2) }
        func zone(down: (x: Double, y: Double)? = nil) -> Pull.StillZone {
            let d = down ?? centre
            return Pull.StillZone(buttonMinX: button.minX, minY: button.minY, maxY: button.maxY, width: width, downAt: d.x, d.y)
        }
    }
    static let island = Screen()
    static let notch = Screen(width: 375, statusBar: 47)
    static let landscape = Screen(width: 750, statusBar: 0)

    /// The pane switcher's pull from the middle of the island phone's pane button.
    func away() -> Pull { Pull(.away(Self.island.zone())) }

    /// A pull down that went through `points` (dy), over `target` at the last one.
    func pulled(_ points: [Double], over target: String? = nil, _ direction: Pull.Direction = .down, reduceMotion: Bool = false) -> Pull {
        var p = Pull(direction, reduceMotion: reduceMotion)
        for (i, dy) in points.enumerated() { p.move(dx: 0, dy: dy, over: i == points.count - 1 ? target : nil) }
        return p
    }

    /// Down from where it came down: nothing in the start region, then the popup follows the finger to fully in front.
    @Test func aPullOpensFollowingTheFinger() {
        var p = Pull(.down)
        p.move(dx: 0, dy: Pull.startRadius, over: nil)
        #expect(p.progress == 0 && p.phase == .closed, "the start region: nothing drawn")
        p.move(dx: 0, dy: Pull.openDistance + 6, over: nil)
        let mid = p.progress
        #expect(p.phase == .open && mid > 0 && mid < 1)
        p.move(dx: 0, dy: Pull.travel - 4, over: nil)
        #expect(p.progress > mid, "further down, further in front")
        p.move(dx: 0, dy: Pull.travel + 200, over: nil)
        #expect(p.progress == 1)
    }

    /// Down, then back up into the start region: the popup gone with the finger (progress 0), and a release
    /// changes nothing but closing it, whatever was under the finger on the way.
    @Test func backIntoTheStartRegionAndReleasedClosesAndChangesNothing() {
        let p = pulled([40, 120, 60, 8], over: nil)
        #expect(p.phase == .closed && p.progress == 0 && p.target == nil)
        #expect(p.release == .close)
        let onRow = pulled([120, 3], over: "t2")
        #expect(onRow.target == nil && onRow.release == .close, "a target under the finger in the start region is not picked")
        // A finger above where it came down (the tab capsule's pull) is in the start region too.
        #expect(pulled([120, -30]).release == .close)
    }

    /// In the same gesture: down, back up, down again: open again, following the finger the same way.
    @Test func downAgainOpensAgain() {
        var p = pulled([120, 5])
        #expect(p.phase == .closed && p.progress == 0)
        p.move(dx: 0, dy: 40, over: nil)
        #expect(p.phase == .open && p.progress == pulled([40]).progress, "the progress is the finger's, not the path's")
        p.move(dx: 0, dy: 150, over: "t3")
        #expect(p.progress == 1 && p.release == .pick("t3"))
    }

    /// Between the start region and the open distance the phase stays what it was: a finger shaking at one
    /// line does not open and close it.
    @Test func thePhaseHasHysteresis() {
        let band = (Pull.startRadius + Pull.openDistance) / 2
        #expect(pulled([band]).phase == .closed, "not yet out")
        #expect(pulled([band, band + 1, band - 1, band]).phase == .closed)
        #expect(pulled([80, band]).phase == .open, "on the way back, still open")
        #expect(pulled([80, band, band - 1, band + 1]).phase == .open)
        #expect(pulled([80, Pull.startRadius]).phase == .closed, "back at the start region: closed")
    }

    /// Letting go on a row, a tile or a recent capsule picks it.
    @Test func aReleaseOnATargetPicksIt() {
        #expect(pulled([30, 90], over: "t2").release == .pick("t2"))
        #expect(pulled([30, 90], over: "+").release == .pick("+"), "the tab list's new tab")
        var s = away()
        s.move(dx: -60, dy: 90, over: "recent:switcher:all:m1/w1")
        #expect(s.release == .pick("recent:switcher:all:m1/w1"))
    }

    /// Let go out of the start region with nothing under the finger: each popup stays open (a tap then picks).
    @Test func aReleaseWithNoTargetLeavesEachPopupOpen() {
        #expect(pulled([30, 200], over: nil, .down).release == .stay, "the tab list")
        var s = away()
        s.move(dx: -120, dy: 260, over: nil)
        #expect(s.release == .stay, "the pane switcher")
        // A target seen on the way does not stay picked once the finger left it.
        var t = Pull(.down)
        t.move(dx: 0, dy: 90, over: "t2")
        t.move(dx: 0, dy: 300, over: nil)
        #expect(t.release == .stay)
    }

    /// The pane switcher's pull counts the finger's way out of the pane button's still zone, in any direction but
    /// up; the tab list's only down.
    @Test func theDirections() {
        var p = away()
        p.move(dx: -40, dy: 0, over: nil)
        // Left of the button's edge and its margin by 40 - 22 - 4 = 14: the finger's own distance.
        #expect(p.phase == .open && p.distance == 40)
        p.move(dx: -28, dy: 0, over: nil)
        // 2 pt out of the zone: the way out grows from the zone's edge.
        #expect(p.distance == Pull.startRadius + Pull.edgeGrowth * 2)
        p.move(dx: 6, dy: -6, over: nil)
        #expect(p.phase == .closed && p.progress == 0)
        var down = Pull(.down)
        down.move(dx: -40, dy: 0, over: nil)
        #expect(down.phase == .closed && down.progress == 0, "sideways is not down")
        down.move(dx: 0, dy: -80, over: nil)
        #expect(down.distance == 0)
    }

    /// Every point, at 1 pt steps, of the straight line from `from` to `to` (the screen's coordinates), for a finger
    /// that came down at `from` on the pane button of `screen`: what the pull is there, and where.
    func along(_ screen: Screen, from: (x: Double, y: Double), to: (x: Double, y: Double)) -> [(Pull, String)] {
        var p = Pull(.away(screen.zone(down: from)))
        let length = hypot(to.x - from.x, to.y - from.y)
        let steps = Int(length.rounded(.up))
        return (0...steps).map { i in
            let f = Double(i) / Double(steps)
            let dx = (to.x - from.x) * f, dy = (to.y - from.y) * f
            p.move(dx: dx, dy: dy, over: "t1")
            return (p, "\(screen.width) wide, down at \(from), at \(dx), \(dy)")
        }
    }

    /// From the pane button up into the status bar, in a straight line at 1 pt steps, the switcher never comes:
    /// not up to the top of the screen, not to its top right corner, not up-left to where the signal and the
    /// battery are, on a phone with the Dynamic Island, one with a notch and in landscape (no status bar); from the
    /// button's middle and from 8 pt off it each way. Nothing drawn, closed, a release changes nothing.
    @Test func theButtonAndTheStatusBarAboveItNeverPull() {
        for screen in [Self.island, Self.notch, Self.landscape] {
            let c = screen.centre, top = -screen.statusBar
            var targets = [(x: c.x, y: top), (x: screen.width, y: top)]
            if screen.statusBar > 0 {
                // The signal (up-left of the button), and the status bar's right part further left.
                targets += [(x: screen.width - 98, y: top * 0.55), (x: screen.width - 77, y: top / 2),
                            (x: screen.width * 0.7, y: top / 2)]
            } else {
                // Up-left to the screen's top edge at 45°.
                targets += [(x: c.x + top - c.y, y: top)]
            }
            for down in [c, (x: c.x - 8, y: c.y), (x: c.x + 8, y: c.y), (x: c.x, y: c.y - 8), (x: c.x, y: c.y + 8)] {
                for to in targets {
                    for (p, at) in along(screen, from: down, to: to) {
                        #expect(p.distance <= Pull.startRadius && p.progress == 0 && p.phase == .closed && p.release == .close, "\(at)")
                    }
                }
            }
        }
    }

    /// The other ways out are as before: down onto the tiles, left along the bar's row (also along its upper half),
    /// down-left; back onto the button the switcher has gone, out again it is back; up into the status bar from an
    /// open pull it has gone too.
    @Test func theOtherWaysStillPull() {
        for (dx, dy) in [(0.0, 90.0), (-60, 0), (-80, -10), (-80, 140), (-120, 40)] {
            var p = away()
            p.move(dx: dx, dy: dy, over: nil)
            #expect(p.phase == .open && p.progress > 0, "\(dx), \(dy)")
        }
        // Far enough, fully in front, along the bar's row (under the status bar's part of the zone) too.
        for (dx, dy) in [(0.0, 120.0), (-170, 0), (-120, 6), (-80, 140), (-300, 0)] {
            var p = away()
            p.move(dx: dx, dy: dy, over: nil)
            #expect(p.progress == 1, "\(dx), \(dy): \(p.progress)")
        }
        var p = away()
        p.move(dx: -60, dy: 0, over: nil)
        let onRow = p.progress
        p.move(dx: 0, dy: 0, over: "t1")
        #expect(p.phase == .closed && p.progress == 0 && p.release == .close, "back on the button")
        p.move(dx: -60, dy: 0, over: nil)
        #expect(p.phase == .open && p.progress == onRow, "out again")
        p.move(dx: -30, dy: -60, over: "recent:switcher:all:m1/w1")
        #expect(p.phase == .closed && p.progress == 0 && p.target == nil && p.release == .close, "up into the status bar")
        // Down onto the tiles: the popup grows with the finger once it is past the button and its margin.
        var d = away()
        d.move(dx: 0, dy: 22 + Pull.StillZone.margin, over: nil)
        #expect(d.progress == 0, "at the zone's lower edge: nothing yet")
        d.move(dx: 0, dy: 22 + Pull.StillZone.margin + 20, over: nil)
        #expect(d.phase == .open && d.progress > 0)
    }

    /// The zone's edge belongs to the zone, and a finger trembling by 2 pt either way round where the pull closed
    /// (coming back) or opened (going out) does not change it: the way out is 12 pt between closing and opening.
    @Test func noFlickerAtTheZonesEdge() {
        let tremble: [(Double, Double)] = [(-2, 0), (2, 0), (0, -2), (0, 2), (-2, -2), (2, 2), (-2, 2), (2, -2), (0, 0)]
        // Out to the left on the row, then back toward the button a point at a time until it closes.
        var p = away()
        p.move(dx: -80, dy: 0, over: nil)
        var x = -80.0
        while p.phase == .open, x < 0 { x += 1; p.move(dx: x, dy: 0, over: nil) }
        #expect(p.phase == .closed && x < -20, "closed at \(x)")
        for _ in 0..<5 {
            for (tx, ty) in tremble {
                p.move(dx: x + tx, dy: ty, over: nil)
                #expect(p.phase == .closed && p.release == .close, "trembling at \(x + tx), \(ty)")
            }
        }
        // Out again a point at a time until it opens; trembling there keeps it open.
        while p.phase == .closed, x > -200 { x -= 1; p.move(dx: x, dy: 0, over: nil) }
        #expect(p.phase == .open, "open at \(x)")
        for _ in 0..<5 {
            for (tx, ty) in tremble {
                p.move(dx: x + tx, dy: ty, over: nil)
                #expect(p.phase == .open, "trembling at \(x + tx), \(ty)")
            }
        }
        // The same up at the status bar's edge over the row beside the button: down from it, up again.
        var q = away()
        q.move(dx: -100, dy: 60, over: nil)
        var y = 60.0
        while q.phase == .open, y > -100 { y -= 1; q.move(dx: -100, dy: y, over: nil) }
        #expect(q.phase == .closed, "closed going up at \(y)")
        for (tx, ty) in tremble {
            q.move(dx: -100 + tx, dy: y + ty, over: nil)
            #expect(q.phase == .closed, "trembling at -100 \(tx), \(y + ty)")
        }
    }

    /// A pane button in the system's bar on a side of the screen (the bar's room 48 wide at the right edge of a
    /// 466 pt screen, the content 382 wide beside it): nothing comes while the finger stays in the bar's column, up
    /// to the back circle and the status marks or down the bar; the switcher comes as the finger goes into the
    /// content, at any height, and has gone again back in the column.
    @Test func aButtonInABarOnTheSideKeepsTheBarsColumnStill() {
        let button = (minX: 396.0, maxX: 440.0)
        func pull() -> Pull { Pull(.away(.init(sideBarButtonMinX: button.minX, maxX: button.maxX, onRight: true, downAt: 418))) }
        for (dx, dy) in [(0.0, -250.0), (0, -52), (20, -120), (-20, -200), (0, 300), (-22, 180), (40, 0)] {
            var p = pull()
            p.move(dx: dx, dy: dy, over: "t1")
            #expect(p.distance == 0 && p.phase == .closed && p.release == .close, "in the column at \(dx), \(dy)")
        }
        for (dx, dy) in [(-60.0, 0.0), (-80, -150), (-80, 200), (-200, -40)] {
            var p = pull()
            p.move(dx: dx, dy: dy, over: "t1")
            #expect(p.phase == .open && p.progress > 0 && p.release == .pick("t1"), "in the content at \(dx), \(dy)")
        }
        var p = pull()
        p.move(dx: -150, dy: -100, over: nil)
        #expect(p.progress == 1)
        p.move(dx: -10, dy: -100, over: "t1")
        #expect(p.phase == .closed && p.progress == 0 && p.release == .close, "back in the column")
        // The same with the bar at the screen's left edge.
        var l = Pull(.away(.init(sideBarButtonMinX: 26, maxX: 70, onRight: false, downAt: 48)))
        l.move(dx: 0, dy: -200, over: "t1")
        #expect(l.phase == .closed && l.distance == 0)
        l.move(dx: 80, dy: 100, over: "t1")
        #expect(l.phase == .open && l.release == .pick("t1"))
    }

    /// The tab capsule, the other control on the bar with a press-and-slide: its pull counts only down, so up into
    /// the status bar and sideways toward the back button or the pane button never pull its list.
    @Test func theTabCapsulesPullNeverGoesUpOrSideways() {
        for (tx, ty) in [(0.0, -80.0), (-150, 0), (150, 0), (-100, -60), (120, -70)] {
            var p = Pull(.down)
            let steps = Int(hypot(tx, ty).rounded(.up))
            for i in 0...steps {
                let f = Double(i) / Double(steps)
                p.move(dx: tx * f, dy: ty * f, over: "t1")
                #expect(p.distance == 0 && p.progress == 0 && p.release == .close, "\(tx * f), \(ty * f)")
            }
        }
    }

    /// Reduce Motion: no progress in between: the popup and the dim are there (1) or not (0), at the same
    /// thresholds; a release does the same.
    @Test func reduceMotionShowsOrHidesAtTheThresholds() {
        for dy in [0.0, Pull.startRadius, Pull.openDistance - 1] {
            #expect(pulled([dy], reduceMotion: true).progress == 0, "\(dy)")
        }
        for dy in [Pull.openDistance, 40, Pull.travel, 300] {
            #expect(pulled([dy], reduceMotion: true).progress == 1, "\(dy)")
        }
        let back = pulled([120, Pull.openDistance - 1], reduceMotion: true)
        #expect(back.progress == 1 && back.phase == .open, "the same hysteresis")
        let start = pulled([120, 4], over: "t2", reduceMotion: true)
        #expect(start.progress == 0 && start.release == .close)
        #expect(pulled([30, 90], over: "t2", reduceMotion: true).release == .pick("t2"))
        #expect(pulled([30, 200], reduceMotion: true).release == .stay)
    }
}
