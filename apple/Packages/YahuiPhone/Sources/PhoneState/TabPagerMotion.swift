import AppState
import Foundation

/// The iPhone tab pager's motion without UI (design: Tabs › iPhone, the
/// swipe frame): a drag on the tab capsule moves the pages with the finger;
/// on release the tab changes at once when the drag says so
/// (`TabSwipe.settle`) and the pages are rebased on the new tab where they
/// are on screen, then a spring brings them to rest; a touch during the
/// spring catches it where it is and drags on from the new tab. So quick
/// swipes, one after another, each move on one tab without waiting for the
/// settle. The pane screen's `TabPager` runs it on a display link. Offsets
/// in points, negative toward the next tab; the numbers are `TabSwipe`'s.
public struct TabPagerMotion: Equatable, Sendable {
    /// The pages' offset on screen.
    public private(set) var offset: Double = 0
    /// A finger is on the capsule, or the spring runs.
    public private(set) var moving = false
    /// The spring runs (a touch catches it).
    public private(set) var settling = false
    /// One page: the pane area's width.
    public var width: Double
    /// Reduce Motion: nothing slides; a release that changes tab changes it.
    public var reduceMotion = false
    /// Tab changes, and touches that caught a running spring (diagnostics).
    public private(set) var commits = 0
    public private(set) var catches = 0

    private var hasPrevious = false
    private var hasNext = false
    /// Where the finger's drag started (raw offset), and where it is now.
    private var base = 0.0
    private var raw = 0.0
    private var velocity = 0.0

    public init(width: Double = 390) { self.width = width }

    /// A finger came down on the capsule (or its drag was recognised), on
    /// the shown tab with these neighbours. A running spring stops where it is.
    public mutating func begin(hasPrevious: Bool, hasNext: Bool) {
        if settling { catches += 1 }
        settling = false
        velocity = 0
        self.hasPrevious = hasPrevious
        self.hasNext = hasNext
        base = TabSwipe.raw(offset, width: width, hasPrevious: hasPrevious, hasNext: hasNext)
        raw = base
        moving = true
    }

    /// The finger moved `dx` from where it came down.
    public mutating func change(_ dx: Double) {
        raw = base + dx
        guard !reduceMotion else { return }
        offset = TabSwipe.displayed(raw, width: width, hasPrevious: hasPrevious, hasNext: hasNext)
    }

    /// The finger lifted at `velocity` (points per second). Returns the tab
    /// change to make now (nil: none); the offset is then the new tab's, so
    /// the page that came in stays where it is on screen (unless it was
    /// more than a page away).
    public mutating func end(velocity v: Double) -> TabSwipe.Settle? {
        let s = settle(velocity: v)
        let change: TabSwipe.Settle? = s == .stay ? nil : s
        if change != nil { commits += 1 }
        if reduceMotion {
            offset = 0
            moving = false
            settling = false
            return change
        }
        // Past an edge the finger's speed is not the page's.
        velocity = (raw < 0 ? hasNext : hasPrevious) ? v : 0
        // At most a page away: the pager holds the shown tab and its two
        // neighbours, so a swipe caught early brings the pages that far first.
        offset = min(max(offset - TabSwipe.target(s, width: width), -width), width)
        settling = true
        return change
    }

    /// Where a release goes. A flick (fast, the way the finger moved since
    /// it came down) moves one tab on from the shown one wherever the pages
    /// are, so a swipe that caught the spring counts as a swipe of its own;
    /// otherwise the pages' position decides (`TabSwipe.settle`).
    private func settle(velocity v: Double) -> TabSwipe.Settle {
        let dx = raw - base
        if abs(v) > TabSwipe.flick, abs(dx) > 4, v * dx > 0 {
            if v < 0, hasNext { return .next }
            if v > 0, hasPrevious { return .previous }
        }
        return TabSwipe.settle(offset: raw, velocity: v, width: width, hasPrevious: hasPrevious, hasNext: hasNext)
    }

    /// One frame of the spring, `dt` seconds on; true when it arrived (the pages at rest).
    public mutating func step(dt: Double) -> Bool {
        guard settling else { return false }
        let r = TabSwipe.spring(x: offset, v: velocity, target: 0, dt: dt)
        if TabSwipe.arrived(x: r.x, v: r.v, target: 0) {
            offset = 0
            velocity = 0
            settling = false
            moving = false
            return true
        }
        offset = r.x
        velocity = r.v
        return false
    }
}
