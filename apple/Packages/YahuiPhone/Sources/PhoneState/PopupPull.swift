import Foundation

/// A popup of the iPhone's pane screen pulled out by the finger that stays
/// down on what opens it: the tab list, pulled down from the tab capsule, and
/// the pane switcher, dragged out of the pane button. One rule for both. The
/// popup, the dim behind it and the content stepping back follow one
/// progress, the finger's way out of the start region, both ways: back in
/// the start region the popup has gone again, and out once more it comes back,
/// in the same gesture. The tab list's pull counts only down; the pane
/// switcher's down and sideways, never on the button or up above it
/// (`Direction`). Letting go picks what is under the finger (a row, a tile,
/// a recent workspace); with nothing there the popup stays open (a tap then
/// picks); in the start region the popup closes and nothing else changes.
/// With Reduce Motion nothing grows or slides: the popup and the dim are there
/// or not, by the phase, and fade.
public struct PopupPull: Equatable, Sendable {
    /// How the finger's way out is measured.
    public enum Direction: Equatable, Sendable {
        /// Down only (the tab capsule: the list comes down under it); a finger above where it came down is in the start region.
        case down
        /// Out of a region of the screen (the pane button's `StillZone`): anywhere in it is the start region (the
        /// way out is never over `startRadius`); outside it the way out is the finger's distance from where it came
        /// down, but no more than `startRadius` plus `edgeGrowth` times its distance from the zone, so the popup
        /// grows from nothing at the zone's edge. That bound changes by under 4 pt per point the finger moves, so a
        /// finger trembling by 2 pt either way at the zone's edge cannot open and close the pull (`openDistance` is
        /// 12 pt further out).
        case away(StillZone)
    }

    /// Where a press on the pane button never pulls the switcher: the button with `margin` round it and its
    /// whole column above that, out to the screen's right edge and up to its top, the column's left edge leaning
    /// out by a point per point above the button's middle (the way up-left to the signal); and over the button's
    /// top edge, the status bar's right part (from `statusShare` of the screen's width), where the signal and
    /// battery are. Decided by the finger's position against the button's own edges, so no strip between the
    /// button and the status bar pulls, at any safe-area height or orientation. Below the button's middle the
    /// column's edge is upright: a finger beside the button on the bar's row is out (the tiles are below and
    /// beside it). Points relative to where the finger came down (x right, y down).
    public struct StillZone: Equatable, Sendable {
        /// The column: right of `left` (less the lean above `middle`), above `bottom`.
        public let left: Double
        public let middle: Double
        public let bottom: Double
        /// Over the button's top edge: right of `upperLeft`, above `top`.
        public let upperLeft: Double
        public let top: Double
        /// 1: the zone reaches to the screen's right edge; -1: to its left edge (a bar on the left), the sideways
        /// measures mirrored.
        public let side: Double

        /// Round the button, beside it and under it.
        public static let margin = 4.0
        /// Where the status bar's right part begins, as a share of the screen's width from its left edge.
        public static let statusShare = 0.6

        /// The zone of the button whose frame is `minX`, `minY`, `maxY` on a screen `width` wide, for a finger that came
        /// down at `x`, `y` (one coordinate space for all; `width` 0: not known, the column only).
        public init(buttonMinX minX: Double, minY: Double, maxY: Double, width: Double, downAt x: Double, _ y: Double) {
            side = 1
            left = minX - Self.margin - x
            middle = (minY + maxY) / 2 - y
            bottom = maxY + Self.margin - y
            upperLeft = min(minX - Self.margin, width * Self.statusShare) - x
            top = minY - y
        }

        /// The zone of a pane button that stands in the system's bar on a side of the screen (`PaneSideControls`),
        /// its frame `minX` to `maxX`, for a finger that came down at `x`: the bar's whole column, the button with
        /// `margin` beside it, the back circle and the status marks above it and the bar's room under it. The
        /// switcher comes as the finger leaves the bar for the content beside it, where the tiles are; no lean and no
        /// status bar's part (the status marks are in the column). `onRight`: the bar is at the screen's right edge.
        public init(sideBarButtonMinX minX: Double, maxX: Double, onRight: Bool, downAt x: Double) {
            side = onRight ? 1 : -1
            left = onRight ? minX - Self.margin - x : x - maxX - Self.margin
            middle = -.infinity
            bottom = .infinity
            upperLeft = .infinity
            top = -.infinity
        }

        /// How far the point `dx`, `dy` from where the finger came down is from the zone (0 in it). It changes by at
        /// most 1.5 pt per point the finger moves.
        public func distance(dx: Double, dy: Double) -> Double {
            let dx = dx * side
            let edge = left - max(0, middle - dy)
            let column = hypot(max(0, edge - dx), max(0, dy - bottom))
            let status = hypot(max(0, upperLeft - dx), max(0, dy - top))
            return min(column, status)
        }
    }

    public enum Phase: String, Equatable, Sendable {
        /// Not out of the start region yet, or back in it: a release closes the popup.
        case closed
        /// Out: a release picks the target, or leaves the popup open.
        case open
    }

    /// What letting go does.
    public enum Release: Equatable, Sendable {
        /// The popup closes; the tab, the pane and the workspace stay as they were.
        case close
        /// The popup stays open (nothing to pick under the finger).
        case stay
        /// The target under the finger.
        case pick(String)
    }

    /// The start region: within this way out the popup is not drawn (progress 0), and a finger that comes back into
    /// it closes the pull (`.down`: this far below where the finger came down; `.away`: the zone).
    public static let startRadius = 12.0
    /// A finger this far out opens the pull; between `startRadius` and this the phase stays what it was (hysteresis:
    /// it cannot flicker at one line).
    public static let openDistance = 24.0
    /// The way out at which the popup is fully in front (progress 1): about where the first row or tile is.
    public static let travel = 64.0
    /// Out of the pane button's still zone: how fast the way out may grow with the finger's distance from the zone.
    /// The finger beside the button on the bar's row is 22 pt under the status bar's part of the zone: 12 + 2.5 × 22
    /// is over `travel`, so the zone does not hold the switcher back there.
    public static let edgeGrowth = 2.5

    public let direction: Direction
    public let reduceMotion: Bool
    /// The finger's way out (`direction`'s measure).
    public private(set) var distance = 0.0
    public private(set) var phase = Phase.closed
    /// What a release picks: what is under the finger, only while the pull is open.
    public private(set) var target: String?

    public init(_ direction: Direction, reduceMotion: Bool = false) {
        self.direction = direction
        self.reduceMotion = reduceMotion
    }

    /// The finger's way out `dx`, `dy` (down) from where it came down, as `direction` measures it: over
    /// `startRadius` only out of the start region.
    public static func reach(_ direction: Direction, dx: Double, dy: Double) -> Double {
        switch direction {
        case .down:
            return max(0, dy)
        case .away(let zone):
            let d = zone.distance(dx: dx, dy: dy)
            return d > 0 ? min(hypot(dx, dy), startRadius + edgeGrowth * d) : 0
        }
    }

    /// The finger is `dx`, `dy` (down) from where it came down, over `target` (nil: nothing to pick there).
    public mutating func move(dx: Double, dy: Double, over target: String?) {
        distance = Self.reach(direction, dx: dx, dy: dy)
        if distance >= Self.openDistance {
            phase = .open
        } else if distance <= Self.startRadius {
            phase = .closed
        }
        self.target = phase == .open ? target : nil
    }

    /// How far in front the popup is, and so the dim behind it and the content stepping back: 0 in the start
    /// region … 1 at `travel`. Reduce Motion: 1 while open, 0 while closed (the views fade between them).
    public var progress: Double {
        if reduceMotion { return phase == .open ? 1 : 0 }
        return min(max((distance - Self.startRadius) / (Self.travel - Self.startRadius), 0), 1)
    }

    /// What letting go now does.
    public var release: Release {
        guard phase == .open else { return .close }
        return target.map(Release.pick) ?? .stay
    }
}
