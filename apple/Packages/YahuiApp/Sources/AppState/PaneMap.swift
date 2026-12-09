import Foundation

/// A rectangle in unit coordinates (0…1, top-left origin).
public struct UnitRect: Equatable, Sendable {
    public var x: Double, y: Double, w: Double, h: Double
    public init(x: Double, y: Double, w: Double, h: Double) { self.x = x; self.y = y; self.w = w; self.h = h }
    public var midX: Double { x + w / 2 }
    public var midY: Double { y + h / 2 }
}

/// The pane map: the tab's real Herdr split
/// tree as rectangles at their true proportions, with a gap, and the
/// neighbour of a pane in a direction by real geometry.
public enum PaneMap {
    /// Every pane's rectangle; `gap` is a fraction of the map's size.
    public static func rects(_ layout: LayoutTree?, paneIds: [String], gap: Double = 0.04) -> [(String, UnitRect)] {
        guard let layout else {
            // No layout from the source: the panes side by side.
            let n = Double(max(paneIds.count, 1))
            return paneIds.enumerated().map { i, p in
                (p, UnitRect(x: Double(i) / n + (i > 0 ? gap / 2 : 0), y: 0, w: 1 / n - (paneIds.count > 1 ? gap / 2 : 0), h: 1))
            }
        }
        var out: [(String, UnitRect)] = []
        place(layout, UnitRect(x: 0, y: 0, w: 1, h: 1), gap: gap, into: &out)
        return out
    }

    static func place(_ t: LayoutTree, _ r: UnitRect, gap: Double, into out: inout [(String, UnitRect)]) {
        switch t {
        case .pane(let id):
            out.append((id, r))
        case let .split(axis, ratio, first, second):
            let k = min(max(ratio, 0.05), 0.95)
            // `horizontal`: left/right (AppState's `SplitAxis`).
            if axis == .horizontal {
                let w1 = (r.w - gap) * k
                place(first, UnitRect(x: r.x, y: r.y, w: w1, h: r.h), gap: gap, into: &out)
                place(second, UnitRect(x: r.x + w1 + gap, y: r.y, w: r.w - w1 - gap, h: r.h), gap: gap, into: &out)
            } else {
                let h1 = (r.h - gap) * k
                place(first, UnitRect(x: r.x, y: r.y, w: r.w, h: h1), gap: gap, into: &out)
                place(second, UnitRect(x: r.x, y: r.y + h1 + gap, w: r.w, h: r.h - h1 - gap), gap: gap, into: &out)
            }
        }
    }

    public enum Direction: Sendable { case left, right, up, down }

    /// The pane next to `from` in a direction: the nearest one whose centre
    /// lies that way and that overlaps it across; nil at the edge.
    public static func neighbour(of from: String, _ d: Direction, in rects: [(String, UnitRect)]) -> String? {
        guard let a = rects.first(where: { $0.0 == from })?.1 else { return nil }
        func overlaps(_ b: UnitRect) -> Bool {
            switch d {
            case .left, .right: return b.y < a.y + a.h && a.y < b.y + b.h
            case .up, .down: return b.x < a.x + a.w && a.x < b.x + b.w
            }
        }
        let cands = rects.filter { $0.0 != from }.filter { (_, b) in
            switch d {
            case .left: b.midX < a.midX && b.x + b.w <= a.x + 0.001
            case .right: b.midX > a.midX && b.x >= a.x + a.w - 0.001
            case .up: b.midY < a.midY && b.y + b.h <= a.y + 0.001
            case .down: b.midY > a.midY && b.y >= a.y + a.h - 0.001
            }
        }
        let best = cands.filter { overlaps($0.1) }.min { dist(a, $0.1) < dist(a, $1.1) }
            ?? cands.min { dist(a, $0.1) < dist(a, $1.1) }
        return best?.0
    }

    static func dist(_ a: UnitRect, _ b: UnitRect) -> Double { hypot(a.midX - b.midX, a.midY - b.midY) }

    /// The direction of a drag (points), or nil for a short one.
    public static func direction(dx: Double, dy: Double, minimum: Double = 18) -> Direction? {
        guard hypot(dx, dy) >= minimum else { return nil }
        return abs(dx) > abs(dy) ? (dx < 0 ? .left : .right) : (dy < 0 ? .up : .down)
    }
}

/// The tab capsule: the current tab in the middle,
/// its neighbours at the edges; a swipe that passes a third of the width
/// changes tab, a shorter one springs back.
public enum TabCarousel {
    public static func neighbours(of current: String?, in tabs: [String]) -> (previous: String?, next: String?) {
        guard let current, let i = tabs.firstIndex(of: current) else { return (nil, nil) }
        return (i > 0 ? tabs[i - 1] : nil, i + 1 < tabs.count ? tabs[i + 1] : nil)
    }

    /// The tab a horizontal swipe of `dx` over a capsule `width` wide lands on.
    public static func target(of current: String?, in tabs: [String], dx: Double, width: Double, velocity: Double = 0) -> String? {
        let n = neighbours(of: current, in: tabs)
        let far = abs(dx) > width / 3 || (abs(velocity) > 600 && abs(dx) > 24)
        guard far else { return nil }
        return dx < 0 ? n.next : n.previous
    }
}

/// The iPhone's tab pager: a drag
/// on the tab capsule moves the capsule and the pane under it with the
/// finger; on release it settles on the next or previous tab, or back, with
/// a spring. The numbers, without UI.
public enum TabSwipe {
    public enum Settle: Equatable, Sendable { case previous, stay, next }

    /// How far a release's velocity carries (seconds of it), as a scroll
    /// view's normal deceleration roughly does.
    public static let projection = 0.2
    /// A release faster than this (points per second) in the drag's own
    /// direction changes tab even when short.
    public static let flick = 500.0

    /// Where a released drag settles: `offset` is the page's offset in points
    /// (negative toward the next tab), `velocity` the finger's in points per
    /// second. Past half the page (counting the velocity's projection), or a
    /// flick in the drag's direction, changes tab when there is one that way.
    /// A drag that came back (velocity against the offset) stays unless it
    /// is still past half the page after the projection.
    public static func settle(offset: Double, velocity: Double, width: Double,
                              hasPrevious: Bool, hasNext: Bool) -> Settle {
        guard width > 0 else { return .stay }
        let projected = offset + velocity * projection
        var direction = 0.0
        if abs(projected) > width / 2 {
            direction = projected
        } else if abs(velocity) > flick, abs(offset) > 4, velocity * offset > 0 {
            direction = velocity
        }
        if direction < 0, hasNext { return .next }
        if direction > 0, hasPrevious { return .previous }
        return .stay
    }

    /// The offset a page settles to.
    public static func target(_ s: Settle, width: Double) -> Double {
        switch s {
        case .next: -width
        case .previous: width
        case .stay: 0
        }
    }

    /// The offset shown for the finger's `raw` offset: free toward a
    /// neighbour (up to one page), rubber-banded toward an edge without one
    /// and beyond one page.
    public static func displayed(_ raw: Double, width: Double, hasPrevious: Bool, hasNext: Bool) -> Double {
        guard width > 0 else { return 0 }
        let free = raw < 0 ? hasNext : hasPrevious
        let s: Double = raw < 0 ? -1 : 1
        if !free { return s * rubber(abs(raw), width) }
        if abs(raw) > width { return s * (width + rubber(abs(raw) - width, width)) }
        return raw
    }

    /// The finger offset that shows `displayed` (a touch catching a settling
    /// page takes it where it is).
    public static func raw(_ displayed: Double, width: Double, hasPrevious: Bool, hasNext: Bool) -> Double {
        guard width > 0 else { return 0 }
        let free = displayed < 0 ? hasNext : hasPrevious
        let s: Double = displayed < 0 ? -1 : 1
        if !free { return s * unrubber(abs(displayed), width) }
        if abs(displayed) > width { return s * (width + unrubber(abs(displayed) - width, width)) }
        return displayed
    }

    static let rubberK = 0.55

    /// UIScrollView-like resistance: `x` points of drag show as less, never more than `d`.
    public static func rubber(_ x: Double, _ d: Double) -> Double {
        (1 - 1 / (x * rubberK / d + 1)) * d
    }

    static func unrubber(_ y: Double, _ d: Double) -> Double {
        let f = min(y / d, 0.999)
        return (d / rubberK) * (1 / (1 - f) - 1)
    }

    /// One step of the settle spring (semi-implicit Euler): position and
    /// velocity after `dt` seconds toward `target`. `response` is the
    /// period of the undamped spring, `damping` the damping ratio.
    public static func spring(x: Double, v: Double, target: Double, dt: Double,
                              response: Double = 0.38, damping: Double = 0.86) -> (x: Double, v: Double) {
        let k = pow(2 * Double.pi / response, 2)
        let c = 2 * damping * sqrt(k)
        var x = x, v = v
        // Sub-steps keep it stable on a slow frame.
        let n = max(1, Int((dt / (1.0 / 240)).rounded(.up)))
        let h = dt / Double(n)
        for _ in 0..<n {
            v += (-k * (x - target) - c * v) * h
            x += v * h
        }
        return (x, v)
    }

    /// The spring has arrived (within half a point, nearly still).
    public static func arrived(x: Double, v: Double, target: Double) -> Bool {
        abs(x - target) < 0.5 && abs(v) < 20
    }

    /// The capsule strip's offset for the page's: the same progress over the
    /// capsules' pitch (capsule and page arrive together).
    public static func capsuleOffset(pageOffset: Double, pageWidth: Double, pitch: Double) -> Double {
        pageWidth > 0 ? pageOffset * pitch / pageWidth : 0
    }
}
