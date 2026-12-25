import Foundation

/// What the system keeps of the window for itself on an iPhone that folds, in the window's coordinates: the
/// interface reads it once at its root (SharedUI `readsScreenPlaces`) and lays its own controls out by it. All of
/// it is absent on a screen that does not fold.
public struct ScreenPlaces: Equatable, Sendable {
    /// The bar the system stands on a side of the window (its toolbars, tab bar and navigation controls, in place of
    /// the bars along the top and bottom): nil where it never does.
    public var sideBar: SideBar?
    /// The fold across the window: nil on a screen without one.
    public var fold: Fold?
    /// How far the device is open: nil on a device without a hinge.
    public var hinge: Hinge?

    public init(sideBar: SideBar? = nil, fold: Fold? = nil, hinge: Hinge? = nil) {
        self.sideBar = sideBar; self.fold = fold; self.hinge = hinge
    }

    public static let none = ScreenPlaces()

    /// The system's bar on a side.
    public struct SideBar: Equatable, Sendable {
        /// The room the system gives a bar there, clear of its own marks at that edge (the camera, the status items).
        public var frame: CGRect
        /// On the window's right side (else its left).
        public var onRight: Bool

        public init(frame: CGRect, onRight: Bool) { self.frame = frame; self.onRight = onRight }

        /// A round button's side, and from one button's middle to the next one's down the bar, as the system
        /// stacks its own bar buttons there.
        public static let buttonSize = 44.0
        public static let pitch = 52.0

        /// Where the app's own buttons stand in the bar, `count` of them down from its top: their middles, the
        /// first in a square of the bar's width at its top (where the system stands a bar's first button). Nil
        /// when the room does not take that many: they stay where they are without a bar.
        public func middles(_ count: Int) -> [CGPoint]? {
            let first = max(Self.buttonSize, Double(frame.width)) / 2
            guard count > 0, Double(frame.width) >= Self.buttonSize,
                  Double(frame.height) >= first + Double(count - 1) * Self.pitch + Self.buttonSize / 2 else { return nil }
            return (0..<count).map { CGPoint(x: Double(frame.midX), y: Double(frame.minY) + first + Double($0) * Self.pitch) }
        }
    }

    /// The fold: the strip of the window the system reserves around it (its margins included), and whether the device
    /// is partly open, so that content divides there. Open flat the strip is still known, and nothing divides.
    public struct Fold: Equatable, Sendable {
        public var frame: CGRect
        public var active: Bool

        public init(frame: CGRect, active: Bool) { self.frame = frame; self.active = active }

        /// The fold runs from the window's top to its bottom (the device held as a book): the two sides are left and
        /// right. Else it runs across (held as a laptop): above and below.
        public var upright: Bool { frame.height > frame.width }
    }

    public enum Hinge: String, Equatable, Sendable {
        case closed, partlyOpen, open
    }

    /// The fold while content divides at it (the device partly open).
    public var division: Fold? { fold.flatMap { $0.active ? $0 : nil } }

    /// The dividing fold as the plates' layout takes it (`PaneGeometry.Crease`), in the window's coordinates.
    public var crease: PaneGeometry.Crease? {
        division.map { f in
            f.upright ? .init(axis: .horizontal, at: f.frame.midX, width: f.frame.width)
                      : .init(axis: .vertical, at: f.frame.midY, width: f.frame.height)
        }
    }
}
