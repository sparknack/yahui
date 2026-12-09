import Foundation

extension PaneGeometry {
    /// The tab size an iPhone or iPad pane screen reports (it shows one pane
    /// at a time, full size): the whole tab area in cells, as the Mac reports
    /// it, made large enough that the shown pane's share of it fills the
    /// screen (`width` × `height` points; no plate headers, gaps or insets
    /// there). The server then arbitrates as for any viewer (Herdr's
    /// geometry controller; herdr-core: the last active viewer sets it).
    public static func phoneViewSize(_ tree: LayoutTree?, paneId: String, width: Double, height: Double,
                                     cellWidth: Double, cellHeight: Double) -> (cols: Int, rows: Int) {
        guard cellWidth > 0, cellHeight > 0 else { return (80, 24) }
        let want = (cols: max(2, Int(width / cellWidth)), rows: max(2, Int(height / cellHeight)))
        guard let tree, case .split = tree else { return (min(500, want.cols), min(300, want.rows)) }
        let unit = PaneMap.rects(tree, paneIds: [], gap: 0).first { $0.0 == paneId }?.1 ?? UnitRect(x: 0, y: 0, w: 1, h: 1)
        // The area the pane's fraction implies, then grown until the pane
        // gets at least the screen (the split's rounding and dividers).
        var cols = min(500, max(2, Int(Double(want.cols) / max(unit.w, 0.05))))
        var rows = min(300, max(2, Int(Double(want.rows) / max(unit.h, 0.05))))
        for _ in 0..<64 {
            guard let s = cellSizes(tree, cols: cols, rows: rows)[paneId] else { break }
            var grew = false
            if s.cols < want.cols, cols < 500 { cols += 1; grew = true }
            if s.rows < want.rows, rows < 300 { rows += 1; grew = true }
            if !grew { break }
        }
        return (cols, rows)
    }
}
