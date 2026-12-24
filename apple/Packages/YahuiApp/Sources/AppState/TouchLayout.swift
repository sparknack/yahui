import Foundation

/// The pure rules of the multi-pane layout worked by touch (iPad, a foldable
/// iPhone laid flat): where a gap can be grabbed, the ratios a dragged gap
/// settles on, the fold threshold, a flick, the software keyboard over the
/// plates, and what a tap in a plate does. Sizes come from the caller (the
/// design tokens `touch-*`).
public enum TouchLayout {
    // MARK: - Gap hit areas

    /// The rectangles that grab `gap` (its 8 pt rect): `edge` wide along its
    /// whole length, `band` wide along `bandLength` centred on the grabber
    /// (the gap's middle). Both are centred on the gap's axis.
    public static func gapHitRects(_ gap: PaneGeometry.Rect, axis: SplitAxis, band: Double, bandLength: Double,
                                   edge: Double) -> [PaneGeometry.Rect] {
        if axis == .horizontal {
            // A left/right split: the gap runs down.
            let cx = gap.x + gap.width / 2, length = min(bandLength, gap.height)
            return [PaneGeometry.Rect(x: cx - edge / 2, y: gap.y, width: edge, height: gap.height),
                    PaneGeometry.Rect(x: cx - band / 2, y: gap.y + (gap.height - length) / 2, width: band, height: length)]
        }
        let cy = gap.y + gap.height / 2, length = min(bandLength, gap.width)
        return [PaneGeometry.Rect(x: gap.x, y: cy - edge / 2, width: gap.width, height: edge),
                PaneGeometry.Rect(x: gap.x + (gap.width - length) / 2, y: cy - band / 2, width: length, height: band)]
    }

    // MARK: - Snapping

    /// The ratios a dragged gap settles on.
    public static let snapRatios: [Double] = [1.0 / 3, 0.5, 2.0 / 3]

    /// One drag's snapping: a ratio within `catchDistance` points of a snap
    /// ratio is drawn at that ratio. Holding still for `releaseAfter` seconds
    /// while caught releases that snap point for a free value until the gap
    /// leaves its catch.
    public struct GapSnap: Equatable, Sendable {
        public let catchDistance: Double
        public let releaseAfter: TimeInterval
        /// The snap ratio the gap is caught at now.
        public private(set) var caught: Double?
        private var released: Double?
        private var lastMove: TimeInterval?

        public init(catchDistance: Double, releaseAfter: TimeInterval = 0.5) {
            self.catchDistance = catchDistance; self.releaseAfter = releaseAfter
        }

        /// The ratio to draw for the finger's `raw` ratio at `time` (seconds),
        /// in a split `extent` points long (its length less the gap).
        public mutating func apply(_ raw: Double, extent: Double, time: TimeInterval) -> Double {
            defer { lastMove = time }
            guard extent > 0, let s = TouchLayout.snapRatios.first(where: { abs(raw - $0) * extent <= catchDistance }) else {
                caught = nil; released = nil
                return raw
            }
            if released == s { caught = nil; return raw }
            if released != nil { released = nil }
            if caught == s, let last = lastMove, time - last >= releaseAfter {
                released = s; caught = nil
                return raw
            }
            caught = s
            return s
        }
    }

    // MARK: - Folding

    /// Folding happens below this size in cells at the pane's font (Pane
    /// folding): 44 × 10 on touch devices, 20 × 5 on the Mac.
    public struct FoldThreshold: Equatable, Sendable {
        public var cols: Int
        public var rows: Int
        public init(cols: Int, rows: Int) { self.cols = cols; self.rows = rows }
        public static let touch = FoldThreshold(cols: 44, rows: 10)
        public static let mac = FoldThreshold(cols: 20, rows: 5)
    }

    /// The cells a plate's content holds: the plate less its header, `side`
    /// at each side (`inset` when not given) and `inset` at the bottom. A chat
    /// counts its width in the same columns. Which panes fold is `PaneFit`.
    public static func cells(plate: PaneGeometry.Rect, header: Double, inset: Double, side: Double? = nil,
                             cellWidth: Double, cellHeight: Double) -> (cols: Int, rows: Int) {
        guard cellWidth > 0, cellHeight > 0 else { return (0, 0) }
        let side = side ?? inset
        return (Int(max(0, plate.width - 2 * side) / cellWidth), Int(max(0, plate.height - header - inset) / cellHeight))
    }

    /// `inner` lies within `outer` (half a point of rounding allowed).
    public static func contains(_ outer: PaneGeometry.Rect, _ inner: PaneGeometry.Rect) -> Bool {
        inner.x >= outer.x - 0.5 && inner.y >= outer.y - 0.5 && inner.maxX <= outer.maxX + 0.5 && inner.maxY <= outer.maxY + 0.5
    }

    // MARK: - Flick

    /// A drag of a gap that ends as a flick (fast, short) folds the side it
    /// was flicked toward: `.first` (left or up) or `.second` (right or down);
    /// nil for an ordinary drag. `translation` and `velocity` are along the
    /// split's axis (points, points per second).
    public static func flick(translation: Double, velocity: Double, minVelocity: Double = 800,
                             maxTranslation: Double = 80) -> SplitStep? {
        guard abs(velocity) >= minVelocity, abs(translation) <= maxTranslation,
              translation == 0 || (translation > 0) == (velocity > 0) else { return nil }
        return velocity > 0 ? .second : .first
    }

    // MARK: - The software keyboard

    /// A plate over a docked software keyboard whose top edge is at
    /// `keyboardTop` (the grid's space): the plate ends `gap` above it. Its
    /// content is either resized to what is left (`resizes`: the focused
    /// plate's chat) or keeps its size and is clipped from the top, so its
    /// newest lines stay in view (every other plate, and terminals, which the
    /// keyboard never resizes in Herdr). A plate whose header would not fit
    /// above the keyboard stays as it is, under it.
    public struct KeyboardFit: Equatable, Sendable {
        /// The plate's drawn height.
        public var height: Double
        /// Points of content clipped off its top.
        public var clipTop: Double
    }

    public static func keyboardFit(plate: PaneGeometry.Rect, keyboardTop: Double?, gap: Double, header: Double,
                                   resizes: Bool) -> KeyboardFit {
        guard let keyboardTop else { return KeyboardFit(height: plate.height, clipTop: 0) }
        let bottom = keyboardTop - gap
        guard plate.maxY > bottom, plate.y + header <= bottom else { return KeyboardFit(height: plate.height, clipTop: 0) }
        let height = bottom - plate.y
        return KeyboardFit(height: height, clipTop: resizes ? 0 : plate.height - height)
    }

    /// Where a plate is drawn over a docked keyboard (`keyboardPlates`): from `y` (the grid's space),
    /// `height` high, `clipTop` points of its content clipped off the top (a terminal keeps its size and
    /// shows whole rows, `terminalRows`; other content is laid out in what is left, `ContentRoom`). A `hidden` plate had no
    /// room: drawn out of view and not touchable. `under`: the points of the plate's bottom the keyboard lies over (a
    /// plate whose content insets itself for the keyboard keeps its height).
    public struct LiftedPlate: Equatable, Sendable {
        public var y: Double
        public var height: Double
        public var clipTop: Double
        public var hidden: Bool
        public var under: Double

        public init(y: Double, height: Double, clipTop: Double, hidden: Bool, under: Double = 0) {
            self.y = y; self.height = height; self.clipTop = clipTop; self.hidden = hidden; self.under = under
        }
    }

    /// The plates over a docked keyboard whose top edge is at `keyboardTop` (the grid's space): they are
    /// drawn in the room above it (down to `gap` above it), from the grid's top, never above it. Only tops
    /// and heights change; widths, sizes in cells and what Herdr is told do not. The focused plate keeps its
    /// height, or at least half the room; every other plate of its column keeps at least its header line
    /// where the room allows, above or below it; plates side by side share their row's height; a column
    /// without the focused plate keeps its proportions. A plate left less than its header line is hidden.
    /// A plate of `overlaid` (content that insets itself for the keyboard: a chat drawn on a canvas, which a
    /// change of size would lay out and draw again) that reaches the room's foot keeps its height instead of
    /// being shortened: it is drawn from the same top, and the keyboard lies over its bottom (`under`).
    /// Nil keyboard, or one covering no plate: each plate as it is.
    public static func keyboardPlates(_ plates: [PaneGeometry.Plate], focused: String?, keyboardTop: Double?, gap: Double,
                                      header: Double, overlaid: Set<String> = []) -> [String: LiftedPlate] {
        var out: [String: LiftedPlate] = [:]
        for p in plates { out[p.id] = LiftedPlate(y: p.rect.y, height: p.rect.height, clipTop: 0, hidden: false) }
        guard let keyboardTop, let top = plates.map(\.rect.y).min(), let bottom = plates.map(\.rect.maxY).max(),
              keyboardTop - gap < bottom else { return out }
        let room = max(0, keyboardTop - gap - top)
        let holdsFocus = { (ps: [PaneGeometry.Plate]) in ps.contains { $0.id == focused } }
        func least(_ p: PaneGeometry.Plate) -> Double {
            p.id == focused ? min(p.rect.height, max(header, room / 2)) : min(p.rect.height, header)
        }
        func least(_ ps: [PaneGeometry.Plate]) -> Double {
            guard ps.count > 1, let c = split(ps) else { return ps.first.map(least) ?? 0 }
            return c.stacked ? least(c.first) + c.gap + least(c.second) : max(least(c.first), least(c.second))
        }
        func place(_ ps: [PaneGeometry.Plate], at y: Double, height: Double) {
            guard ps.count > 1, let c = split(ps) else {
                for p in ps {
                    let h = min(height, p.rect.height)
                    out[p.id] = h < min(header, p.rect.height)
                        ? LiftedPlate(y: y, height: p.rect.height, clipTop: 0, hidden: true)
                        : LiftedPlate(y: y, height: h, clipTop: p.rect.height - h, hidden: false)
                }
                return
            }
            guard c.stacked else {
                place(c.first, at: y, height: height)
                place(c.second, at: y, height: height)
                return
            }
            let room = max(0, height - c.gap)
            let (h1, h2) = (extent(c.first), extent(c.second))
            let (m1, m2) = (least(c.first), least(c.second))
            // The focused plate's side keeps its height down to what leaves the other side its least.
            let first: Double
            if holdsFocus(c.second) {
                first = room - min(h2, max(m2, room - m1), room)
            } else if holdsFocus(c.first) {
                first = min(h1, max(m1, room - m2), room)
            } else if room >= m1 + m2 {
                first = min(max(h1 + h2 > 0 ? room * h1 / (h1 + h2) : 0, m1), room - m2)
            } else {
                // Too little room for both: the upper side first.
                first = min(m1, room)
            }
            if first < header {
                // No room for the upper side: hidden, its gap given to the lower one.
                place(c.first, at: y, height: 0)
                place(c.second, at: y, height: height)
                return
            }
            place(c.first, at: y, height: first)
            place(c.second, at: y + first + c.gap, height: room - first)
        }
        place(plates, at: top, height: room)
        // Nothing is placed below a plate that reaches the room's foot: one that insets itself keeps its height there.
        for p in plates where overlaid.contains(p.id) {
            guard let d = out[p.id], !d.hidden, d.height < p.rect.height, d.y + d.height >= keyboardTop - gap - 0.5 else { continue }
            out[p.id] = LiftedPlate(y: d.y, height: p.rect.height, clipTop: 0, hidden: false,
                                    under: max(0, d.y + p.rect.height - keyboardTop))
        }
        return out
    }

    /// `plates` parted by a line no plate crosses: one across (the plates above it and those below,
    /// `stacked`, the space between them `gap`), else one down (side by side). The plates of a split tree
    /// always have one; nil for a single plate.
    static func split(_ plates: [PaneGeometry.Plate]) -> (first: [PaneGeometry.Plate], second: [PaneGeometry.Plate], stacked: Bool,
                                                          gap: Double)? {
        for stacked in [true, false] {
            let lo = { (p: PaneGeometry.Plate) in stacked ? p.rect.y : p.rect.x }
            let hi = { (p: PaneGeometry.Plate) in stacked ? p.rect.maxY : p.rect.maxX }
            let sorted = plates.sorted { lo($0) < lo($1) }
            var reach = -Double.infinity
            for (i, p) in sorted.enumerated() {
                if i > 0, lo(p) >= reach - 0.5 {
                    return (Array(sorted[..<i]), Array(sorted[i...]), stacked, max(0, lo(p) - reach))
                }
                reach = max(reach, hi(p))
            }
        }
        return nil
    }

    /// The height `plates` span.
    private static func extent(_ plates: [PaneGeometry.Plate]) -> Double {
        guard let top = plates.map(\.rect.y).min(), let bottom = plates.map(\.rect.maxY).max() else { return 0 }
        return bottom - top
    }

    /// A plate's content in the room under its header (its bottom inset included), whatever the content is:
    /// laid out in that room and clipped to it. Content that does not fit is not drawn and takes no touches,
    /// so a plate given only its header line shows its header alone; it comes back as it was once it fits.
    /// The focused plate's content is drawn whenever there is room, its bottom part in view (a chat's
    /// message box above the keyboard). What the content needs is learnt from its layout: laid out in a
    /// room, it comes out taller than the room only when it does not fit there.
    public struct ContentRoom: Equatable, Sendable {
        /// The least height the content was seen to need (0: it fitted every room seen so far).
        public private(set) var least: Double = 0

        public init() {}

        /// The content came out `height` tall laid out in `room`.
        public mutating func measured(_ height: Double, in room: Double) {
            least = height > room + 0.5 ? height : min(least, height)
        }

        public func shown(in room: Double, focused: Bool) -> Bool {
            room > 0 && (focused || least <= room + 0.5)
        }
    }

    /// What a terminal shows of its grid in a room shorter than the grid (a plate over the keyboard, or a
    /// grid larger than its plate): `rows`, the grid's rows shown, whole; `topInset`, the room left above
    /// them, less than a row, empty.
    public struct TerminalRows: Equatable, Sendable {
        public var rows: Range<Int>
        public var topInset: Double

        public init(rows: Range<Int>, topInset: Double) { self.rows = rows; self.topInset = topInset }
    }

    /// The rows of a terminal of `rows` rows `cell` high shown in `room`: as many whole rows as fit, the last
    /// one the cursor's row (`cursorRow`, nil while the cursor is hidden: the grid's last row), or lower while
    /// the rows down to the cursor's do not fill the room. A shell whose prompt is near the top (just started,
    /// cleared) shows its prompt and the rows under it; a full screen shows its bottom part. Never a part of a
    /// row: what is left of the room is empty, above the rows. Nil when the grid fits the room.
    public static func terminalRows(room: Double, cell: Double, cursorRow: Int?, rows: Int) -> TerminalRows? {
        guard cell > 0, rows > 0, Double(rows) * cell > room + 0.5 else { return nil }
        let count = min(rows, Int(max(0, room + 0.5) / cell))
        let last = min(rows - 1, max(count - 1, cursorRow ?? rows - 1))
        return TerminalRows(rows: (last + 1 - count)..<(last + 1), topInset: max(0, room - Double(count) * cell))
    }

    // MARK: - Taps

    /// A tap on a plate's terminal: whether it raises the keyboard (and
    /// reaches the program). The first tap in an unfocused plate only focuses
    /// it; with the keyboard already up, focus and keyboard move together.
    public static func tapRaisesKeyboard(plateFocused: Bool, keyboardUp: Bool) -> Bool {
        plateFocused || keyboardUp
    }

    /// A swipe down on the focused plate's content takes the docked keyboard
    /// down once the finger, moving down, reaches the keyboard's top edge
    /// (`keyboardTop`), as in Messages. Until then the swipe only scrolls the
    /// content, so terminal and transcript scrolling are never taken over.
    /// `start` is where the drag began, `y` where the finger is, `velocityY`
    /// its speed down (points per second), all in one space.
    public static func swipeTakesKeyboardDown(start: (x: Double, y: Double), y: Double, velocityY: Double,
                                              content: PaneGeometry.Rect, keyboardTop: Double?) -> Bool {
        guard let keyboardTop, velocityY > 0, y >= keyboardTop else { return false }
        return start.x >= content.x && start.x <= content.maxX && start.y >= content.y && start.y <= content.maxY
    }
}

extension LayoutTree {
    /// The subtree at `path` (`first`/`second` steps from the root).
    public func node(at path: [SplitStep]) -> LayoutTree? {
        guard let step = path.first else { return self }
        guard case let .split(_, _, first, second) = self else { return nil }
        return (step == .first ? first : second).node(at: Array(path.dropFirst()))
    }

    /// The tree with the split at `path` set to `ratio`.
    public func setting(ratio: Double, at path: [SplitStep]) -> LayoutTree {
        guard case let .split(axis, r, first, second) = self else { return self }
        guard let step = path.first else { return .split(axis, ratio: ratio, first: first, second: second) }
        let rest = Array(path.dropFirst())
        return step == .first
            ? .split(axis, ratio: r, first: first.setting(ratio: ratio, at: rest), second: second)
            : .split(axis, ratio: r, first: first, second: second.setting(ratio: ratio, at: rest))
    }
}
