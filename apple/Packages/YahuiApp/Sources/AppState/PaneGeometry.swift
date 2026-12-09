import Foundation

/// Pane plate geometry, ported from the old app's `ChatUI/PaneGeometry.swift`
/// (the same formula, evaluated directly instead of as affine CSS terms):
/// plates are inset by one gap from every edge of the pane area and
/// separated by one gap; a split gives `ratio` of its extent less one gap to
/// `first`. The gaps are the dividers: dragging one sets its split's ratio.
public enum PaneGeometry {
    public struct Rect: Equatable, Sendable {
        public var x, y, width, height: Double
        public init(x: Double, y: Double, width: Double, height: Double) {
            self.x = x; self.y = y; self.width = width; self.height = height
        }
        public var maxX: Double { x + width }
        public var maxY: Double { y + height }
    }

    /// One pane's plate.
    public struct Plate: Equatable, Sendable, Identifiable {
        public var id: String
        public var rect: Rect
    }

    /// The divider between the two sides of one split.
    public struct Gap: Equatable, Sendable {
        /// From the layout root to this split.
        public var path: [SplitStep]
        public var axis: SplitAxis
        /// The gap itself (the drag handle).
        public var rect: Rect
        /// The split's whole frame (for turning a drag position into a ratio).
        public var frame: Rect
        public var ratio: Double

        /// A drag of this gap starting with the pointer at `pointer` (x for
        /// horizontal, y for vertical splits, in any space that does not move
        /// with the gap): the ratio follows the pointer point for point.
        public func drag(from pointer: Double, gap: Double) -> DividerDrag {
            let extent = (axis == .horizontal ? frame.width : frame.height) - gap
            return DividerDrag(value: ratio, pointer: pointer, scale: extent > 0 ? 1 / extent : 0, range: 0.05...0.95)
        }
    }

    /// The plate area: the whole pane area less the edge inset.
    public static func plateArea(_ width: Double, _ height: Double, gap: Double) -> Rect {
        Rect(x: gap, y: gap, width: max(0, width - 2 * gap), height: max(0, height - 2 * gap))
    }

    /// Every pane's rectangle in depth-first order, and every split's gap.
    /// `ratio` may override a split's ratio (a drag preview).
    public static func layout(_ tree: LayoutTree, width: Double, height: Double, gap: Double,
                              ratio: ([SplitStep], Double) -> Double = { $1 }) -> (panes: [Plate], gaps: [Gap]) {
        var panes: [Plate] = []
        var gaps: [Gap] = []
        func visit(_ node: LayoutTree, _ r: Rect, _ path: [SplitStep]) {
            switch node {
            case .pane(let id):
                panes.append(Plate(id: id, rect: r))
            case let .split(axis, catalogRatio, first, second):
                let ratio = ratio(path, catalogRatio)
                let horizontal = axis == .horizontal
                let extent = max(0, (horizontal ? r.width : r.height) - gap)
                let a = extent * ratio, b = extent - a
                var fa = r, fb = r, g = r
                if horizontal {
                    fa.width = a
                    g.x = r.x + a; g.width = gap
                    fb.x = r.x + a + gap; fb.width = b
                } else {
                    fa.height = a
                    g.y = r.y + a; g.height = gap
                    fb.y = r.y + a + gap; fb.height = b
                }
                gaps.append(Gap(path: path, axis: axis, rect: g, frame: r, ratio: ratio))
                visit(first, fa, path + [.first])
                visit(second, fb, path + [.second])
            }
        }
        visit(tree, plateArea(width, height, gap: gap), [])
        return (panes, gaps)
    }

    /// A maximized pane takes effect only in a layout with more than one pane.
    public static func effectiveMaximized(_ ids: [String], _ maximized: String?) -> String? {
        guard ids.count > 1, let maximized, ids.contains(maximized) else { return nil }
        return maximized
    }

    /// The visible plates: a maximized pane alone at the plate area, otherwise every pane.
    public static func visiblePlates(_ tree: LayoutTree, maximized: String?, width: Double, height: Double, gap: Double,
                                     ratio: ([SplitStep], Double) -> Double = { $1 }) -> (panes: [Plate], gaps: [Gap]) {
        let all = layout(tree, width: width, height: height, gap: gap, ratio: ratio)
        guard let zoomed = effectiveMaximized(all.panes.map(\.id), maximized) else { return all }
        return ([Plate(id: zoomed, rect: plateArea(width, height, gap: gap))], [])
    }

    // MARK: - Cells

    /// Member sizes by herdr-core's rule (architecture §11.3): every split
    /// keeps one cell for the divider, the first side gets round(available ×
    /// ratio), both sides at least one cell.
    public static func cellSizes(_ tree: LayoutTree, cols: Int, rows: Int) -> [String: (cols: Int, rows: Int)] {
        var out: [String: (cols: Int, rows: Int)] = [:]
        func visit(_ node: LayoutTree, _ c: Int, _ r: Int) {
            switch node {
            case .pane(let id):
                out[id] = (c, r)
            case let .split(axis, ratio, first, second):
                let total = axis == .horizontal ? c : r
                let available = max(2, total - 1)
                let a = min(available - 1, max(1, Int((Double(available) * ratio).rounded())))
                let b = max(1, available - a)
                if axis == .horizontal { visit(first, a, r); visit(second, b, r) } else { visit(first, c, a); visit(second, c, b) }
            }
        }
        visit(tree, cols, rows)
        return out
    }

    /// The tab size to report for a view: the plate area in cells, made
    /// smaller until the size every pane gets from the layout fits the
    /// content area of its plate (plates lose their header, `inset` at the
    /// sides and bottom, and the gaps).
    public static func viewSize(_ tree: LayoutTree?, areaWidth: Double, areaHeight: Double, gap: Double,
                                header: Double, inset: Double = 0, cellWidth: Double, cellHeight: Double) -> (cols: Int, rows: Int) {
        guard cellWidth > 0, cellHeight > 0 else { return (80, 24) }
        let area = plateArea(areaWidth, areaHeight, gap: gap)
        var cols = Int((area.width - 2 * inset) / cellWidth), rows = Int((area.height - header - inset) / cellHeight)
        cols = min(500, max(2, cols)); rows = min(300, max(2, rows))
        guard let tree else { return (cols, rows) }
        let plates = layout(tree, width: areaWidth, height: areaHeight, gap: gap).panes
        let fit = Dictionary(plates.map { ($0.id, (cols: Int(max(0, $0.rect.width - 2 * inset) / cellWidth),
                                                   rows: Int(max(0, $0.rect.height - header - inset) / cellHeight))) },
                             uniquingKeysWith: { a, _ in a })
        for _ in 0..<800 {
            let sizes = cellSizes(tree, cols: cols, rows: rows)
            var wide = false, tall = false
            for (id, s) in sizes {
                guard let f = fit[id] else { continue }
                if s.cols > f.cols { wide = true }
                if s.rows > f.rows { tall = true }
            }
            if !wide && !tall { break }
            if wide && cols > 2 { cols -= 1 }
            if tall && rows > 2 { rows -= 1 }
            if (!wide || cols == 2) && (!tall || rows == 2) { break }
        }
        return (cols, rows)
    }
}
