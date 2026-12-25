import Foundation

/// Pane folding: how much of a tab's split tree a pane area shows at a
/// readable size. Panes that do not fit fold to their header line, and
/// left/right splits too narrow for their sides are drawn top/bottom. Drawn by
/// `PaneGeometry.layout(folded:stacked:)`; Herdr's tree and ratios are not
/// changed.
public struct PaneFit: Equatable, Sendable {
    /// Panes shown as their header line.
    public var folded: Set<String>
    /// Left/right splits (by path) drawn top/bottom.
    public var stacked: Set<[SplitStep]>

    public init(folded: Set<String> = [], stacked: Set<[SplitStep]> = []) {
        self.folded = folded; self.stacked = stacked
    }

    public static let none = PaneFit()

    /// The room past the threshold a folded pane needs to open again, and a
    /// stacked split to go back side by side, so resizing never flickers.
    public static let unfoldCols = 4
    public static let unfoldRows = 2

    /// The fit of `tree` in a pane area `width` × `height` (points). Every
    /// shown pane's content (its plate less the `line` high header, `side` at
    /// each side and `inset` at the bottom) gets at least `threshold` cells:
    ///
    /// 1. From the top of the tree, a left/right split whose sides do not both
    ///    get the threshold's columns at their Herdr ratios is drawn top/bottom.
    /// 2. Panes are shown in this order while every shown pane keeps the
    ///    threshold: the focused pane (always shown), the most recently used
    ///    (`recent`, most recent first), the rest in Herdr's order. The others
    ///    fold. `pinned` panes (folded by hand) stay folded.
    ///
    /// What was folded or stacked in `previous` needs the threshold plus
    /// `unfoldCols` columns and `unfoldRows` rows to come back. No cell size,
    /// no area or a single pane: only the pinned panes fold.
    ///
    /// `crease`: a fold that divides the area (`PaneGeometry.Crease`). Each side of it is a screen of its own, so
    /// the threshold never asks for more than one side holds: two columns divided by the fold stay side by side,
    /// one on each side, however narrow the sides are.
    public static func fit(_ tree: LayoutTree, width: Double, height: Double, gap: Double, line: Double, inset: Double,
                           side: Double? = nil, cellWidth: Double, cellHeight: Double, threshold: TouchLayout.FoldThreshold,
                           focused: String?, recent: [String] = [], pinned: Set<String> = [], previous: PaneFit? = nil,
                           crease: PaneGeometry.Crease? = nil, ratio: ([SplitStep], Double) -> Double = { $1 }) -> PaneFit {
        let ids = tree.paneIds
        let focus = focused.flatMap { ids.contains($0) ? $0 : nil } ?? ids.first
        let pins = pinned.intersection(ids).subtracting([focus].compactMap { $0 })
        guard ids.count > 1, cellWidth > 0, cellHeight > 0, width > 0, height > 0 else { return PaneFit(folded: pins) }
        let previous = previous ?? .none
        func layout(_ folded: Set<String>, _ stacked: Set<[SplitStep]>) -> (panes: [PaneGeometry.Plate], gaps: [PaneGeometry.Gap]) {
            PaneGeometry.layout(tree, width: width, height: height, gap: gap, folded: folded, line: line, stacked: stacked,
                                crease: crease, ratio: ratio)
        }
        func cells(_ r: PaneGeometry.Rect) -> (cols: Int, rows: Int) {
            TouchLayout.cells(plate: r, header: line, inset: inset, side: side, cellWidth: cellWidth, cellHeight: cellHeight)
        }

        // What one side of a dividing fold holds: the most the threshold asks for.
        var most = (cols: Int.max, rows: Int.max)
        if let crease {
            let area = PaneGeometry.plateArea(width, height, gap: gap)
            let strip = max(gap, crease.width), across = crease.axis == .horizontal
            let (start, length) = across ? (area.x, area.width) : (area.y, area.height)
            let a = crease.at - strip / 2 - start, rest = length - strip
            if rest > 0, a >= rest * PaneGeometry.Crease.least, a <= rest * (1 - PaneGeometry.Crease.least) {
                var side = area
                if across { side.width = min(a, rest - a); most.cols = cells(side).cols }
                else { side.height = min(a, rest - a); most.rows = cells(side).rows }
            }
        }

        // 1. Left/right splits too narrow for their sides, from the top: deciding one changes the widths below it.
        var stacked: Set<[SplitStep]> = []
        var decided: Set<[SplitStep]> = []
        while let g = layout([], stacked).gaps
            .filter({ !decided.contains($0.path) && tree.split(at: $0.path)?.axis == .horizontal })
            .min(by: { $0.path.count < $1.path.count }) {
            decided.insert(g.path)
            let need = min(most.cols, threshold.cols + (previous.stacked.contains(g.path) ? unfoldCols : 0))
            let first = PaneGeometry.Rect(x: g.frame.x, y: g.frame.y, width: g.rect.x - g.frame.x, height: g.frame.height)
            let second = PaneGeometry.Rect(x: g.rect.maxX, y: g.frame.y, width: g.frame.maxX - g.rect.maxX, height: g.frame.height)
            if min(cells(first).cols, cells(second).cols) < need { stacked.insert(g.path) }
        }

        // 2. Folds.
        var order: [String] = []
        for id in [focus].compactMap({ $0 }) + recent + ids where ids.contains(id) && !order.contains(id) { order.append(id) }
        var shown: Set<String> = [order[0]]
        for id in order.dropFirst() where !pins.contains(id) {
            let reopens = previous.folded.contains(id)
            let cols = min(most.cols, threshold.cols + (reopens ? unfoldCols : 0))
            let rows = min(most.rows, threshold.rows + (reopens ? unfoldRows : 0))
            let next = shown.union([id])
            let fits = layout(Set(ids).subtracting(next), stacked).panes.allSatisfy { p in
                p.folded || { let c = cells(p.rect); return c.cols >= cols && c.rows >= rows }()
            }
            if fits { shown = next }
        }
        return PaneFit(folded: Set(ids).subtracting(shown), stacked: stacked)
    }

    /// The pane to focus once the gap of the split at `path` is let go at `to` (it was at `from`): a drag
    /// folds the side that shrinks, never the side that grows. The focused pane stays unless it is on the
    /// side that shrinks and the fit at `to` with it focused (`fit`) folds a pane of the side that grows
    /// that `before` (the fit at the drag's start) shows; then the side that grows gets the focus: its
    /// most recently used pane (`recent`) that `before` shows, else the first in Herdr's order. The fit of
    /// the focus returned is the one the release draws and the one that names the plates that fold.
    public static func focusAfterDrag(_ tree: LayoutTree, path: [SplitStep], from: Double, to: Double, focused: String?,
                                      recent: [String] = [], before: PaneFit, fit: (String?) -> PaneFit) -> String? {
        guard let focused, abs(to - from) > 1e-9, case let .split(_, _, first, second)? = tree.node(at: path) else { return focused }
        let (shrinks, grows) = to < from ? (first.paneIds, second.paneIds) : (second.paneIds, first.paneIds)
        guard shrinks.contains(focused) else { return focused }
        let open = grows.filter { !before.folded.contains($0) }
        guard open.contains(where: fit(focused).folded.contains) else { return focused }
        return recent.first(where: open.contains) ?? open.first ?? focused
    }
}
