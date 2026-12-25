import Foundation

/// The touch inspector's panel at the window's right edge, moved by a finger (the swipe from the
/// right edge that opens it, the swipe right that closes it) or by Show / Hide Inspector, Esc and a
/// tap outside. `shown` is how much of it is on screen: 0 hidden, 1 in place.
///
/// It follows the finger from the first movement; a release settles by position or speed
/// (`TabSwipe`'s projection and flick, as the iPhone's pager), and a spring brings it to rest. A
/// touch during the spring catches it where it is. With Reduce Motion the view fades the panel
/// instead of sliding it (`shown` is then its opacity) and it goes to rest at once.
public struct PanelMotion: Equatable, Sendable {
    /// How far the panel moves between hidden and in place: its width and its inset from the edge.
    public var travel: Double
    public var reduceMotion = false
    /// Where it rests or goes to rest: in place, or hidden.
    public private(set) var open = false
    /// A finger moves it.
    public private(set) var dragging = false
    /// The spring runs.
    public private(set) var settling = false

    /// How far it is in, in points (0 hidden, `travel` in place; more while pulled past it).
    private var x = 0.0
    /// Points per second toward in place.
    private var velocity = 0.0
    /// Where the finger came down (`x`), and the finger's own position (before the rubber band).
    private var base = 0.0
    private var raw = 0.0

    public init(travel: Double) { self.travel = travel }

    /// The panel has another width: as much of it stays on screen as was (in place stays in place).
    public mutating func travels(_ t: Double) {
        guard t != travel else { return }
        let s = shown
        travel = t
        x = s * t
        base = x
        raw = x
    }

    /// How much of the panel is on screen (above 1 while pulled past its place).
    public var shown: Double { travel > 0 ? x / travel : (open ? 1 : 0) }

    /// A finger came down on the panel or at the edge: a running spring stops where it is.
    public mutating func begin() {
        settling = false
        velocity = 0
        base = x
        raw = x
        dragging = true
    }

    /// The finger moved `dx` points since it came down (negative: to the left, toward in place).
    public mutating func change(_ dx: Double) {
        guard dragging else { return }
        raw = base - dx
        // Past its place the panel follows less and less; it cannot go further out than hidden.
        x = raw > travel ? travel + TabSwipe.rubber(raw - travel, travel) : max(0, raw)
    }

    /// The finger lifted at `velocity` (points per second, negative to the left). Returns whether
    /// the panel settles in place.
    @discardableResult
    public mutating func end(velocity v: Double) -> Bool {
        guard dragging else { return open }
        dragging = false
        // Toward in place is positive here.
        let speed = -v
        let moved = raw - base
        if abs(speed) > TabSwipe.flick, abs(moved) > 4, speed * moved > 0 {
            open = speed > 0
        } else {
            open = x + speed * TabSwipe.projection >= travel / 2
        }
        velocity = speed
        rest(animated: true)
        return open
    }

    /// Show / Hide Inspector, Esc, a tap outside, a commit elsewhere: to rest in place or hidden,
    /// from where it is now (a running spring keeps its speed).
    public mutating func set(open o: Bool, animated: Bool) {
        if !dragging && o == open && (settling || x == target(o)) { return }
        dragging = false
        open = o
        rest(animated: animated)
    }

    /// One frame of the spring, `dt` seconds on; true when it arrived.
    public mutating func step(dt: Double) -> Bool {
        guard settling else { return false }
        let t = target(open)
        let r = TabSwipe.spring(x: x, v: velocity, target: t, dt: dt)
        if TabSwipe.arrived(x: r.x, v: r.v, target: t) {
            x = t
            velocity = 0
            settling = false
            return true
        }
        x = r.x
        velocity = r.v
        return false
    }

    private func target(_ open: Bool) -> Double { open ? travel : 0 }

    private mutating func rest(animated: Bool) {
        if animated && !reduceMotion && x != target(open) {
            settling = true
        } else {
            x = target(open)
            velocity = 0
            settling = false
        }
    }
}

extension FileViewerSnapshot {
    /// How `path` is open in this viewer (a diff tab of `diffSection` when given, else the file's
    /// own tab): nil when it is not open (or the page has not listed its tab yet), else whether its
    /// tab is kept open (false: the preview tab, which the next file opened replaces).
    public func keptOpen(path: String, diffSection: String?) -> Bool? {
        guard let id = files.first(where: { $0.value.path == path && $0.value.diff?.section == diffSection })?.key,
              let tab = pageTabs().tabs.first(where: { $0["tabId"] as? String == id }) else { return nil }
        return (tab["preview"] as? Bool) != true
    }
}
