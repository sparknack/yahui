import Foundation

/// Where the pane screen's two buttons stand on a device whose system keeps
/// its bar on a side of the screen (beside the camera and the status marks,
/// outside the safe area): the back circle where the system stands a pushed
/// screen's own back button, at the top of that bar's room, and the pane
/// button under it, as the system stacks a bar's buttons down from there. The
/// tab capsule then has the top row to itself, the content's whole width, and
/// keeps its swipe, its tap and its pull down. Without such a bar (every
/// other iPhone) the two buttons stay at the ends of the top row.
public struct PaneSideControls: Equatable, Sendable {
    /// A button's side.
    public static let size = 44.0
    /// From one button's middle to the next one's, down the bar.
    public static let pitch = 52.0

    /// The back circle's middle (nil where the screen shows no back circle).
    public let back: CGPoint?
    /// The pane button's middle.
    public let paneButton: CGPoint

    /// For the system's bar room `bar` (nil: no bar on a side), in the coordinate space the buttons are placed in.
    /// Nil too where the room is too small for the buttons it has to take: they stay in the top row.
    public init?(bar: CGRect?, showsBack: Bool) {
        guard let bar else { return nil }
        let count = showsBack ? 2.0 : 1.0
        // The first button sits in a square of the bar's own width at its top, as the system's does.
        let first = max(Self.size, Double(bar.width)) / 2
        guard Double(bar.width) >= Self.size, Double(bar.height) >= first + (count - 1) * Self.pitch + Self.size / 2 else { return nil }
        let top = CGPoint(x: bar.midX, y: bar.minY + first)
        back = showsBack ? top : nil
        paneButton = showsBack ? CGPoint(x: top.x, y: top.y + Self.pitch) : top
    }

    /// The pane button's frame.
    public var paneButtonFrame: CGRect {
        CGRect(x: Double(paneButton.x) - Self.size / 2, y: Double(paneButton.y) - Self.size / 2, width: Self.size, height: Self.size)
    }
}
