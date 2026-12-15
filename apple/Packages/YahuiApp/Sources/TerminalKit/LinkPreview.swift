import CoreGraphics
import TerminalSession

/// Where a link's cells are in its terminal view: what the touch link menu lifts (the link, not the
/// whole terminal).
public enum LinkPreview {
    /// One rectangle per row from `start` to `end` (the link's first and last cell, both included, in
    /// reading order) on a grid `cols` wide with cells of `cell` points, in the view's points from its
    /// top left: the first row from the start's column, the last row to the end's, the rows between
    /// whole. Empty when the end comes before the start.
    public static func rects(start: ViewportCell, end: ViewportCell, cols: Int, cell: CGSize) -> [CGRect] {
        guard cols > 0, start.row >= 0, end.row > start.row || (end.row == start.row && end.col >= start.col) else { return [] }
        return (start.row...end.row).map { row in
            let first = min(max(0, row == start.row ? start.col : 0), cols - 1)
            let last = max(first, min(row == end.row ? end.col : cols - 1, cols - 1))
            return CGRect(x: CGFloat(first) * cell.width, y: CGFloat(row) * cell.height,
                          width: CGFloat(last - first + 1) * cell.width, height: cell.height)
        }
    }
}
