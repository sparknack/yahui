import CoreGraphics
import Foundation

/// What the in-pane picture viewer's toolbar shows for the width it has. Every control is drawn whole on one line,
/// and room is given up in a fixed order as the toolbar narrows:
/// 1. the name truncates in the middle, down to its minimum (about six characters and the ellipsis);
/// 2. the text buttons become their icons, all at once;
/// 3. the zoom readout leaves;
/// 4. the controls leave into one "…" menu that lists them, in `leaveOrder`;
/// 5. the counter ("2 / 5") leaves;
/// 6. the name truncates below its minimum, and leaves when it would be shorter than `nameFloor`.
/// Close always stays. The result depends only on the widths passed in, so a pane dragged narrower and wider passes
/// through the same states in both directions.
public enum ZeroKitMediaToolbarFit {
    /// One control: its width drawn as text and as its icon (equal for a control that is only an icon).
    public struct Control: Equatable, Sendable {
        public let id: String
        public let text: CGFloat
        public let icon: CGFloat
        public init(id: String, text: CGFloat, icon: CGFloat) {
            self.id = id
            self.text = text
            self.icon = icon
        }
    }

    /// The widths of the pieces that are not controls, measured as drawn.
    public struct Pieces: Equatable, Sendable {
        /// The name whole, and at its minimum (equal when the name is that short already).
        public var name: CGFloat
        public var nameMinimum: CGFloat
        /// The counter; 0 when there is none (one item).
        public var counter: CGFloat
        public var readout: CGFloat
        public var close: CGFloat
        public var more: CGFloat
        /// The line between the zoom controls and the actions.
        public var divider: CGFloat
        /// The least room between the name and the controls.
        public var gap: CGFloat
        /// The gap between two pieces.
        public var spacing: CGFloat
        public init(name: CGFloat, nameMinimum: CGFloat, counter: CGFloat, readout: CGFloat, close: CGFloat,
                    more: CGFloat, divider: CGFloat, gap: CGFloat, spacing: CGFloat) {
            self.name = name
            self.nameMinimum = nameMinimum
            self.counter = counter
            self.readout = readout
            self.close = close
            self.more = more
            self.divider = divider
            self.gap = gap
            self.spacing = spacing
        }
    }

    public struct Fit: Equatable, Sendable {
        /// The width the name gets; 0: the name is not shown.
        public var name: CGFloat
        public var counter: Bool
        /// The text buttons are drawn as their icons.
        public var icons: Bool
        public var readout: Bool
        /// The controls shown, in row order.
        public var shown: [String]
        /// The controls listed by "…", in row order.
        public var left: [String]
        public var more: Bool { !left.isEmpty }
    }

    /// The name's least width once everything else has given up its room: under it the name leaves.
    public static let nameFloor: CGFloat = 16

    /// - Parameters:
    ///   - zoom: the zoom controls in row order (the readout lies among them).
    ///   - actions: the controls after the divider, in row order.
    ///   - leaveOrder: the ids in the order they leave into "…"; ids not named never leave.
    ///   - pieces: the other pieces' widths.
    ///   - available: the toolbar's width inside its insets.
    public static func fit(zoom: [Control], actions: [Control], leaveOrder: [String], pieces p: Pieces,
                           available: CGFloat) -> Fit {
        let controls = zoom + actions
        var f = Fit(name: p.name, counter: p.counter > 0, icons: false, readout: true,
                    shown: controls.map(\.id), left: [])

        /// Everything but the name.
        func rest(_ f: Fit) -> CGFloat {
            var widths: [CGFloat] = []
            if f.counter { widths.append(p.counter) }
            widths.append(p.gap)
            let zoomShown = zoom.filter { f.shown.contains($0.id) }
            let actionsShown = actions.filter { f.shown.contains($0.id) }
            widths += zoomShown.map { f.icons ? $0.icon : $0.text }
            if f.readout { widths.append(p.readout) }
            if (!zoomShown.isEmpty || f.readout) && !actionsShown.isEmpty { widths.append(p.divider) }
            widths += actionsShown.map { f.icons ? $0.icon : $0.text }
            if f.more { widths.append(p.more) }
            widths.append(p.close)
            return widths.reduce(0, +) + p.spacing * CGFloat(widths.count - 1)
        }
        /// The name's room beside the rest (its spacing taken).
        func room(_ f: Fit) -> CGFloat { available - rest(f) - p.spacing }
        /// The name gets what it needs, at least its minimum: nil when even that does not fit.
        func named(_ f: Fit) -> Fit? {
            let r = room(f)
            guard r >= p.nameMinimum else { return nil }
            var g = f
            g.name = min(p.name, r)
            return g
        }

        // 1. The name truncates down to its minimum.
        if let g = named(f) { return g }
        // 2. The text buttons become their icons.
        f.icons = true
        if let g = named(f) { return g }
        // 3. The readout leaves.
        f.readout = false
        if let g = named(f) { return g }
        // 4. The controls leave into "…".
        for id in leaveOrder where f.shown.contains(id) {
            f.shown.removeAll { $0 == id }
            f.left = controls.map(\.id).filter { f.left.contains($0) || $0 == id }
            if let g = named(f) { return g }
        }
        // 5. The counter leaves.
        if f.counter {
            f.counter = false
            if let g = named(f) { return g }
        }
        // 6. The name truncates below its minimum, then leaves.
        let r = room(f)
        f.name = r >= Self.nameFloor ? min(p.name, r) : 0
        return f
    }

    /// The text the name is measured with at its minimum: its first three and last three characters around the
    /// ellipsis; nil when the name is that short already.
    public static func minimumName(_ name: String) -> String? {
        name.count > 7 ? String(name.prefix(3)) + "…" + String(name.suffix(3)) : nil
    }
}
