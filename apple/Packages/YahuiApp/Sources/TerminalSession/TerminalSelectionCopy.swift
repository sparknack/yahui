import AppState
import Foundation

/// Asks the view for a selection's text as the terminal holds it; nil: copy
/// the drawn text. Set on a surface by its session (`setSelectionReader`).
public typealias TerminalSelectionReader = @MainActor (TerminalSelectionRequest) async -> String?

/// What Ghostty says about a surface's selection (`ghostty_surface_read_selection`).
public struct TerminalSelectionSnapshot: Equatable, Sendable {
    /// Ghostty's own text of the selection (the drawn cells, a newline at every row end).
    public var text: String
    /// False when Ghostty found no part of the selection in the viewport (`tl_px_x` -1).
    public var inViewport: Bool
    /// `row × cols + col` of the first selected cell over the viewport.
    public var offsetStart: Int
    /// The last selected cell is `offsetStart + offsetLen` (included).
    public var offsetLen: Int

    public init(text: String, inViewport: Bool, offsetStart: Int, offsetLen: Int) {
        self.text = text; self.inViewport = inViewport; self.offsetStart = offsetStart; self.offsetLen = offsetLen
    }
}

/// One cell of the viewport (column, row from the top).
public struct ViewportCell: Equatable, Sendable {
    public var col: Int
    public var row: Int

    public init(col: Int, row: Int) { self.col = col; self.row = row }
}

/// How a copy from a rendered surface gets its text.
public enum TerminalCopyPlan: Equatable, Sendable {
    /// Ghostty's own text of the selection.
    case drawn(String)
    /// Ask the view; on no answer use `fallback` (Ghostty's text).
    case ask(TerminalSelectionRequest, fallback: String)

    /// The first and last selected cells (both included) from Ghostty's
    /// linear offsets over a `cols` × `rows` viewport. Ghostty computes
    /// `offset_start = tl.y·cols + tl.x` and `offset_len = (br.y·cols + br.x)
    /// − offset_start` with `br` the last selected cell (Surface.zig
    /// `dumpTextLocked`), so the end is included. nil when the offsets do
    /// not fit the grid.
    public static func cells(offsetStart: Int, offsetLen: Int, cols: Int, rows: Int) -> (start: ViewportCell, end: ViewportCell)? {
        guard cols > 0, rows > 0, offsetStart >= 0, offsetLen >= 0 else { return nil }
        let end = offsetStart + offsetLen
        guard end < cols * rows else { return nil }
        return (ViewportCell(col: offsetStart % cols, row: offsetStart / cols),
                ViewportCell(col: end % cols, row: end / cols))
    }

    /// The plan for a copy: ask the view when it reads selections, the frame
    /// facts give a `topRow`, and the selection lies whole on screen as one
    /// linear run of cells; else Ghostty's own text.
    ///
    /// `viewportText(start, end)` reads the drawn text of the linear run
    /// between two viewport cells. Ghostty clamps a selection that reaches
    /// past the viewport to the viewport's corners, and a rectangle
    /// selection has the same corners as a linear one: when the run's text
    /// is not the selection's text, the cells do not name the selection and
    /// the drawn text is copied.
    public static func plan(_ snap: TerminalSelectionSnapshot, cols: Int, rows: Int, facts: TerminalFrameFacts?,
                            readable: Bool, viewportText: (ViewportCell, ViewportCell) -> String?) -> TerminalCopyPlan {
        guard readable, snap.inViewport, let topRow = facts?.topRow,
              let run = cells(offsetStart: snap.offsetStart, offsetLen: snap.offsetLen, cols: cols, rows: rows),
              viewportText(run.start, run.end) == snap.text
        else { return .drawn(snap.text) }
        let (start, end) = run
        let request = TerminalSelectionRequest(
            anchor: TerminalCellPoint(row: topRow + UInt64(start.row), col: UInt16(clamping: start.col)),
            cursor: TerminalCellPoint(row: topRow + UInt64(end.row), col: UInt16(clamping: end.col)),
            contentRevision: facts?.contentRevision)
        return .ask(request, fallback: snap.text)
    }
}
