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
        /// Folded to its header line (`rect` is the line).
        public var folded = false

        public init(id: String, rect: Rect, folded: Bool = false) {
            self.id = id; self.rect = rect; self.folded = folded
        }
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
        /// Yahui's own display, not one of Herdr's ratios (the fold of a
        /// foldable screen, a left/right split drawn stacked): drawn, never dragged.
        public var fixed = false
    }

    /// A foldable screen's fold where it divides the space the plates are laid out in (the device partly open):
    /// a strip the screen bends along, which no plate lies in when a split can be drawn on it instead.
    public struct Crease: Equatable, Sendable {
        /// The sides it divides: `.horizontal` left and right (the fold stands upright), `.vertical` above and below.
        public var axis: SplitAxis
        /// The strip's middle along that axis, and how wide the strip is.
        public var at: Double
        public var width: Double

        public init(axis: SplitAxis = .horizontal, at: Double, width: Double = 0) {
            self.axis = axis; self.at = at; self.width = width
        }

        /// The least share of a split each side keeps for the split to be drawn on the fold.
        public static let least = 0.2

        /// The same fold in a space whose origin is at `x`, `y` of this one.
        public func from(x: Double, y: Double) -> Crease {
            Crease(axis: axis, at: at - (axis == .horizontal ? x : y), width: width)
        }
    }

    /// The plate area: the whole pane area less the edge inset.
    public static func plateArea(_ width: Double, _ height: Double, gap: Double) -> Rect {
        Rect(x: gap, y: gap, width: max(0, width - 2 * gap), height: max(0, height - 2 * gap))
    }

    /// Every pane's rectangle in depth-first order, and every split's gap.
    /// `ratio` may override a split's ratio (a drag preview).
    ///
    /// `folded` panes take one header line (`line` high) each, across the
    /// width of their split (Pane folding). In a run of splits along one axis
    /// (a column of three panes is two top/bottom splits) that holds a wholly
    /// folded side, each folded pane is a line in Herdr's order and the shown
    /// sides share the rest in their Herdr ratios; a left/right run puts the
    /// lines of folded sides before its first shown side above the shown sides,
    /// the others below. Such a run has no gap to drag. Herdr's ratios are not
    /// changed.
    ///
    /// `stacked`: left/right splits (by path) drawn top/bottom, too narrow for
    /// their sides (`PaneFit`); their gaps are `fixed`. Herdr gives both sides
    /// of a left/right split all of its rows, so drawn heights follow the rows
    /// each side needs (`heightShare`): a stacked split's two panes get half the
    /// height each, and a top/bottom split one of whose sides holds a stacked
    /// split gives that side more than Herdr's ratio (its gap is then `fixed`
    /// too). Every shown terminal can then fill its plate at one tab size
    /// (`viewSize`).
    ///
    /// `crease`: a foldable screen's fold where it divides this space (`Crease`). A split drawn along
    /// it that the fold crosses, leaving each side `Crease.least` of the split or more, is drawn with its
    /// gap on the fold, as wide as the fold's strip (Yahui's display, not Herdr's ratio), and that gap is
    /// `fixed`. A split it crosses nearer an edge, and a pane, lie across it.
    public static func layout(_ tree: LayoutTree, width: Double, height: Double, gap: Double,
                              folded: Set<String> = [], line: Double = 0, stacked: Set<[SplitStep]> = [],
                              crease: Crease? = nil,
                              ratio: ([SplitStep], Double) -> Double = { $1 }) -> (panes: [Plate], gaps: [Gap]) {
        var panes: [Plate] = []
        var gaps: [Gap] = []
        /// Folded lines stacked from the top of `r`.
        func lines(_ ids: [String], _ r: Rect) {
            var y = r.y
            for id in ids {
                panes.append(Plate(id: id, rect: Rect(x: r.x, y: y, width: r.width, height: line), folded: true))
                y += line + gap
            }
        }
        func axis(of node: LayoutTree, _ path: [SplitStep]) -> SplitAxis? {
            guard case let .split(a, _, _, _) = node else { return nil }
            return stacked.contains(path) ? .vertical : a
        }
        /// The height `node` needs, in parts of the rows Herdr gives it: a pane needs its rows; a top/bottom
        /// split its sides' at its ratio; a left/right split side by side its taller side's, stacked both sides'.
        func demand(_ node: LayoutTree, _ path: [SplitStep]) -> Double {
            guard case let .split(a, r, first, second) = node else { return 1 }
            let d1 = demand(first, path + [.first]), d2 = demand(second, path + [.second])
            if stacked.contains(path) { return d1 + d2 }
            if a == .horizontal { return max(d1, d2) }
            let q = ratio(path, r)
            return q * d1 + (1 - q) * d2
        }
        /// The first side's share of a split drawn top/bottom: Herdr's ratio, unless a stacked split below
        /// makes the sides need other heights (then `fixed`: Yahui's display).
        func heightShare(_ node: LayoutTree, _ path: [SplitStep]) -> (ratio: Double, fixed: Bool) {
            guard case let .split(_, r, first, second) = node else { return (0.5, false) }
            let q = ratio(path, r)
            guard !stacked.isEmpty else { return (q, false) }
            let d1 = demand(first, path + [.first]), d2 = demand(second, path + [.second])
            if stacked.contains(path) { return (d1 / (d1 + d2), true) }
            let w1 = q * d1, w2 = (1 - q) * d2
            guard abs(d1 - d2) > 1e-9, w1 + w2 > 0 else { return (q, false) }
            return (w1 / (w1 + w2), true)
        }
        /// The sides of the run of `along` splits from `node`, with their shares of it.
        func run(_ node: LayoutTree, _ path: [SplitStep], _ share: Double, along: SplitAxis)
            -> [(node: LayoutTree, path: [SplitStep], share: Double)] {
            guard case let .split(_, r, first, second) = node, axis(of: node, path) == along else { return [(node, path, share)] }
            let q = along == .vertical ? heightShare(node, path).ratio : ratio(path, r)
            return run(first, path + [.first], share * q, along: along) + run(second, path + [.second], share * (1 - q), along: along)
        }
        func isFolded(_ node: LayoutTree) -> Bool { node.paneIds.allSatisfy(folded.contains) }
        /// A run with a wholly folded side: lines for the folded sides, the rest shared by the shown ones.
        func foldedRun(_ sides: [(node: LayoutTree, path: [SplitStep], share: Double)], along: SplitAxis, _ r: Rect) {
            let shown = sides.filter { !isFolded($0.node) }
            guard !shown.isEmpty else { lines(sides.flatMap(\.node.paneIds), r); return }
            let total = shown.reduce(0) { $0 + $1.share }
            func share(_ s: Double) -> Double { total > 0 ? s / total : 1 / Double(shown.count) }
            if along == .vertical {
                let count = sides.reduce(0) { $0 + (isFolded($1.node) ? $1.node.paneIds.count : 1) }
                let lineCount = Double(count - shown.count)
                let rest = max(0, r.height - lineCount * line - Double(count - 1) * gap)
                var y = r.y
                for s in sides {
                    if isFolded(s.node) {
                        lines(s.node.paneIds, Rect(x: r.x, y: y, width: r.width, height: 0))
                        y += Double(s.node.paneIds.count) * (line + gap)
                    } else {
                        let h = rest * share(s.share)
                        visit(s.node, Rect(x: r.x, y: y, width: r.width, height: h), s.path)
                        y += h + gap
                    }
                }
                return
            }
            // Depth-first order in `panes`, whatever the position.
            let firstShown = sides.firstIndex { !isFolded($0.node) } ?? 0
            let above = sides[..<firstShown].reduce(0) { $0 + $1.node.paneIds.count }
            let below = sides[firstShown...].reduce(0) { $0 + (isFolded($1.node) ? $1.node.paneIds.count : 0) }
            let top = Double(above) * (line + gap), bottom = Double(below) * (line + gap)
            let h = max(0, r.height - top - bottom)
            let rest = max(0, r.width - Double(shown.count - 1) * gap)
            var x = r.x, aboveY = r.y, belowY = r.y + top + h + gap
            for (i, s) in sides.enumerated() {
                if isFolded(s.node) {
                    let ids = s.node.paneIds
                    if i < firstShown {
                        lines(ids, Rect(x: r.x, y: aboveY, width: r.width, height: 0)); aboveY += Double(ids.count) * (line + gap)
                    } else {
                        lines(ids, Rect(x: r.x, y: belowY, width: r.width, height: 0)); belowY += Double(ids.count) * (line + gap)
                    }
                } else {
                    let w = rest * share(s.share)
                    visit(s.node, Rect(x: x, y: r.y + top, width: w, height: h), s.path)
                    x += w + gap
                }
            }
        }
        func visit(_ node: LayoutTree, _ r: Rect, _ path: [SplitStep]) {
            switch node {
            case .pane(let id):
                if folded.contains(id) { lines([id], r) } else { panes.append(Plate(id: id, rect: r)) }
            case let .split(_, catalogRatio, first, second):
                let along = axis(of: node, path) ?? .horizontal
                if !folded.isEmpty {
                    let sides = run(node, path, 1, along: along)
                    if sides.contains(where: { isFolded($0.node) }) { foldedRun(sides, along: along, r); return }
                }
                let horizontal = along == .horizontal
                var between = gap
                var extent = max(0, (horizontal ? r.width : r.height) - gap)
                let share = horizontal ? (ratio: ratio(path, catalogRatio), fixed: false) : heightShare(node, path)
                var q = share.ratio
                var fixed = share.fixed
                if let crease, crease.axis == along {
                    let strip = max(gap, crease.width)
                    let rest = (horizontal ? r.width : r.height) - strip
                    let a = crease.at - strip / 2 - (horizontal ? r.x : r.y)
                    if rest > 0, a >= rest * Crease.least, a <= rest * (1 - Crease.least) {
                        q = a / rest; fixed = true
                        between = strip; extent = rest
                    }
                }
                let a = extent * q, b = extent - a
                var fa = r, fb = r, g = r
                if horizontal {
                    fa.width = a
                    g.x = r.x + a; g.width = between
                    fb.x = r.x + a + between; fb.width = b
                } else {
                    fa.height = a
                    g.y = r.y + a; g.height = between
                    fb.y = r.y + a + between; fb.height = b
                }
                gaps.append(Gap(path: path, axis: along, rect: g, frame: r, ratio: q, fixed: fixed))
                visit(first, fa, path + [.first])
                visit(second, fb, path + [.second])
            }
        }
        visit(tree, plateArea(width, height, gap: gap), [])
        return (panes, gaps)
    }

    /// The gaps beside folded sides, which `layout` does not give: for each split one side of which
    /// `folded` holds wholly, none of it `pinned` (folded by hand), the band between that side's header
    /// lines and the other side as `plates` draws them (`layout`'s panes), across both: a `fixed` gap of
    /// the split's `path`, axis and ratio (`frame`: the two sides). None when a side is not drawn (a pane
    /// shown alone) or the two are not one above the other.
    public static func foldedGaps(_ tree: LayoutTree, plates: [Plate], folded: Set<String>, pinned: Set<String> = []) -> [Gap] {
        let rects = Dictionary(plates.map { ($0.id, $0.rect) }, uniquingKeysWith: { a, _ in a })
        func union(_ ids: [String]) -> Rect? {
            let rs = ids.compactMap { rects[$0] }
            guard let x = rs.map(\.x).min(), let y = rs.map(\.y).min(), let mx = rs.map(\.maxX).max(), let my = rs.map(\.maxY).max()
            else { return nil }
            return Rect(x: x, y: y, width: mx - x, height: my - y)
        }
        var out: [Gap] = []
        func visit(_ node: LayoutTree, _ path: [SplitStep]) {
            guard case let .split(axis, ratio, first, second) = node else { return }
            let a = first.paneIds, b = second.paneIds
            let aFolded = a.allSatisfy(folded.contains), bFolded = b.allSatisfy(folded.contains)
            if aFolded != bFolded, pinned.isDisjoint(with: aFolded ? a : b), let ra = union(a), let rb = union(b) {
                let pair: (top: Rect, bottom: Rect)? = ra.maxY <= rb.y ? (ra, rb) : rb.maxY <= ra.y ? (rb, ra) : nil
                if let top = pair?.top, let bottom = pair?.bottom, bottom.y > top.maxY {
                    let x = min(top.x, bottom.x), maxX = max(top.maxX, bottom.maxX)
                    out.append(Gap(path: path, axis: axis, rect: Rect(x: x, y: top.maxY, width: maxX - x, height: bottom.y - top.maxY),
                                   frame: Rect(x: x, y: top.y, width: maxX - x, height: bottom.maxY - top.y), ratio: ratio, fixed: true))
                }
            }
            visit(first, path + [.first])
            visit(second, path + [.second])
        }
        visit(tree, [])
        return out
    }

    /// A maximized pane takes effect only in a layout with more than one pane.
    public static func effectiveMaximized(_ ids: [String], _ maximized: String?) -> String? {
        guard ids.count > 1, let maximized, ids.contains(maximized) else { return nil }
        return maximized
    }

    /// The visible plates: a maximized pane alone at the plate area, otherwise
    /// every pane (folded ones as their lines: `layout`).
    public static func visiblePlates(_ tree: LayoutTree, maximized: String?, width: Double, height: Double, gap: Double,
                                     folded: Set<String> = [], line: Double = 0, stacked: Set<[SplitStep]> = [],
                                     crease: Crease? = nil,
                                     ratio: ([SplitStep], Double) -> Double = { $1 }) -> (panes: [Plate], gaps: [Gap]) {
        guard let zoomed = effectiveMaximized(tree.paneIds, maximized) else {
            return layout(tree, width: width, height: height, gap: gap, folded: folded, line: line, stacked: stacked,
                          crease: crease, ratio: ratio)
        }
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

    /// The largest tab size a view reports.
    public static let maxCols = 500, maxRows = 300

    /// The tab size to report for a view: the largest size at which every
    /// shown pane's terminal (the size Herdr's layout gives it, `cellSizes`)
    /// fits the content of the plate the grid draws it in (the plate less its
    /// header, `side` at each side, `inset` at the bottom; `TouchLayout.cells`).
    /// The plates are drawn as the grid draws them: folded panes as lines
    /// (they constrain nothing), `stacked` splits top/bottom, a split the fold
    /// crosses on the `crease`. Where the grid draws the panes as Herdr has them this
    /// is the plate area in cells less the gaps; where it draws them otherwise
    /// the size is larger, so each terminal still fills its plate (both sides
    /// of a stacked split as wide as the split, a pane beside a folded one as
    /// tall as both). A pane's columns depend only on the tab's columns and its
    /// rows only on the tab's rows: each is the largest that fits (they only
    /// grow with the tab's), at most `maxCols` × `maxRows`.
    public static func viewSize(_ tree: LayoutTree?, areaWidth: Double, areaHeight: Double, gap: Double,
                                header: Double, inset: Double = 0, side: Double? = nil, cellWidth: Double, cellHeight: Double,
                                folded: Set<String> = [], stacked: Set<[SplitStep]> = [],
                                crease: Crease? = nil) -> (cols: Int, rows: Int) {
        guard cellWidth > 0, cellHeight > 0 else { return (80, 24) }
        let area = plateArea(areaWidth, areaHeight, gap: gap)
        let whole = TouchLayout.cells(plate: area, header: header, inset: inset, side: side, cellWidth: cellWidth, cellHeight: cellHeight)
        let plate = (cols: min(maxCols, max(2, whole.cols)), rows: min(maxRows, max(2, whole.rows)))
        guard let tree else { return plate }
        let fit = layout(tree, width: areaWidth, height: areaHeight, gap: gap, folded: folded, line: header, stacked: stacked,
                         crease: crease).panes.filter { !$0.folded }.map { p in
            (id: p.id, cells: TouchLayout.cells(plate: p.rect, header: header, inset: inset, side: side,
                                                cellWidth: cellWidth, cellHeight: cellHeight))
        }
        guard !fit.isEmpty else { return plate }
        /// The largest n in 2...limit where `fits(n)` (true for every smaller n too); 2 when none.
        func largest(_ limit: Int, _ fits: (Int) -> Bool) -> Int {
            guard fits(2) else { return 2 }
            var lo = 2, hi = limit
            while lo < hi {
                let mid = (lo + hi + 1) / 2
                if fits(mid) { lo = mid } else { hi = mid - 1 }
            }
            return lo
        }
        let cols = largest(maxCols) { c in
            let s = cellSizes(tree, cols: c, rows: 2)
            return fit.allSatisfy { f in (s[f.id]?.cols ?? 0) <= f.cells.cols }
        }
        let rows = largest(maxRows) { r in
            let s = cellSizes(tree, cols: 2, rows: r)
            return fit.allSatisfy { f in (s[f.id]?.rows ?? 0) <= f.cells.rows }
        }
        return (cols, rows)
    }

    /// Each shown pane's own size in cells, for a view that sizes each terminal
    /// (`terminal_sizes`): the content of the plate the grid draws it in, with
    /// `viewSize`'s parameters (`TouchLayout.cells`: the plate less its header,
    /// `side` at each side, `inset` at the bottom), 2...`maxCols` × 2...`maxRows`.
    /// Folded panes are not listed (they keep their size). A `maximized` pane (`visiblePlates`) is listed alone,
    /// at the plate area; the panes hidden behind it keep their sizes.
    public static func paneCells(_ tree: LayoutTree, areaWidth: Double, areaHeight: Double, gap: Double,
                                 header: Double, inset: Double = 0, side: Double? = nil, cellWidth: Double, cellHeight: Double,
                                 folded: Set<String> = [], stacked: Set<[SplitStep]> = [],
                                 crease: Crease? = nil, maximized: String? = nil) -> [String: TerminalCells] {
        guard cellWidth > 0, cellHeight > 0 else { return [:] }
        var out: [String: TerminalCells] = [:]
        for p in visiblePlates(tree, maximized: maximized, width: areaWidth, height: areaHeight, gap: gap, folded: folded,
                               line: header, stacked: stacked, crease: crease).panes where !p.folded {
            let c = TouchLayout.cells(plate: p.rect, header: header, inset: inset, side: side, cellWidth: cellWidth, cellHeight: cellHeight)
            out[p.id] = TerminalCells(cols: min(maxCols, max(2, c.cols)), rows: min(maxRows, max(2, c.rows)))
        }
        return out
    }
}
