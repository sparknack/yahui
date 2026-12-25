import Foundation

/// Where a tab's column (PhoneUI `TabColumn`) stands at its tab bar item. A bar along the bottom: over the item's
/// centre, moved in only as far as it must to stay inside the screen by the bar's own margin. A bar the system
/// stands on a side of the screen: beside the item, in the content, at the item's height, moved up or down only
/// as far as it must to stay inside the content (`Item`, `center` along the bar either way).
public enum TabColumnPlace {
    /// A tab bar item as the bar has it: its frame and its bar's, in the window.
    public struct Item: Equatable, Sendable {
        public var frame: CGRect
        public var bar: CGRect

        public init(frame: CGRect, bar: CGRect) {
            self.frame = frame
            self.bar = bar
        }

        /// The bar stands on a side of the screen (taller than wide), its items one over the other.
        public var onSide: Bool { bar.height > bar.width }
    }

    /// The room a column keeps to the content's top and bottom beside a bar on a side.
    public static let sideMargin = 8.0

    /// iOS 26's floating tab bar: its capsule's margin from the screen's edges, the detached Settings circle and
    /// the gap before it.
    public static let barMargin = 21.0
    static let circle = 62.0
    static let gap = 12.0

    /// Until the tab bar is read: the item's centre in iOS 26's bar, `slot` of the capsule from the leading margin
    /// to the detached Settings circle, in a screen `width` wide.
    public static func tabCenter(width: Double, slot: Double) -> Double {
        barMargin + (width - barMargin * 2 - circle - gap) * slot
    }

    /// The centre of a column `width` wide over the item centred at `item`, in a container `container` wide (both
    /// from its leading edge): the item's centre when the column fits there with `margin` to each edge, else as
    /// near it as fits; a column wider than the room between the margins is centred in the container.
    public static func center(item: Double, width: Double, container: Double, margin: Double) -> Double {
        let lowest = margin + width / 2, highest = container - margin - width / 2
        guard lowest <= highest else { return container / 2 }
        return min(max(item, lowest), highest)
    }
}
