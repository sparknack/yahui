import CoreGraphics
import Foundation
import ZeroKitCore

/// A place in the conversation's selectable text that does not depend on layout: a row, by its identity, and a UTF-16
/// offset in that row's selectable text (`RowSelectionText`, the text the Mac's selection and copy offset into). Places
/// are ordered by their rows' order in the conversation, then by offset. Every row has its text whether it is laid out
/// or not; only the rows the last frame drew have geometry.
public struct ZeroKitTextLocation: Hashable, Sendable, CustomStringConvertible {
    public let row: String
    public let offset: Int

    public init(row: String, offset: Int) {
        self.row = row
        self.offset = offset
    }

    public var description: String { "\(row):\(offset)" }
}

/// One drawn line's part of a range of the text, in the canvas's points; `containsStart` and `containsEnd` mark the
/// lines the range starts and ends in.
public struct ZeroKitTextRangeRect: Equatable, Sendable {
    public let rect: CGRect
    public let containsStart: Bool
    public let containsEnd: Bool
}

/// The conversation's selectable text as one document, for a host that selects by touch: the rows' texts in order,
/// rows with no selectable text left out, one line feed between two rows (as plain copy joins them). Text and order
/// come from the rows; geometry comes from the lines the last frame registered with `textSelection`, the same
/// registry the Mac's pointer selection, its highlight and copy use.
extension ZeroKitChatController {
    /// The touch host's selection: both ends in rows with text.
    typealias TouchSelection = ZeroKitTouchSelection

    // MARK: Rows

    /// Row `id`'s index in the conversation now (nil: no such row).
    func rowIndex(ofRow id: String) -> Int? {
        if rowIndexByID == nil {
            var map: [String: Int] = [:]
            map.reserveCapacity(cachedRows.count)
            for (i, row) in cachedRows.enumerated() where map[row.id] == nil { map[row.id] = i }
            rowIndexByID = map
        }
        return rowIndexByID?[id]
    }

    /// The row a registered line belongs to now (its `blockID` is the row's id).
    func rowIndex(ofLine line: SelectableLine) -> Int? {
        rowIndex(ofRow: line.blockID)
    }

    /// The selectable text of row `index` (nil: no such row).
    func selectableText(atRow index: Int) -> NSString? {
        rowSelectionText(at: index).map { $0.text as NSString }
    }

    private func textLength(atRow index: Int) -> Int {
        selectableText(atRow: index)?.length ?? 0
    }

    /// The first place of the text (nil: no row has text).
    var textStart: ZeroKitTextLocation? {
        for i in cachedRows.indices where textLength(atRow: i) > 0 {
            return ZeroKitTextLocation(row: cachedRows[i].id, offset: 0)
        }
        return nil
    }

    /// The last place of the text (nil: no row has text).
    var textEnd: ZeroKitTextLocation? {
        for i in cachedRows.indices.reversed() {
            let n = textLength(atRow: i)
            if n > 0 { return ZeroKitTextLocation(row: cachedRows[i].id, offset: n) }
        }
        return nil
    }

    // MARK: Order and distance

    /// The order of two places. A place in a row that is gone comes before every other.
    func compareText(_ a: ZeroKitTextLocation, _ b: ZeroKitTextLocation) -> ComparisonResult {
        let ia = rowIndex(ofRow: a.row) ?? -1, ib = rowIndex(ofRow: b.row) ?? -1
        if ia != ib { return ia < ib ? .orderedAscending : .orderedDescending }
        if a.offset != b.offset { return a.offset < b.offset ? .orderedAscending : .orderedDescending }
        return .orderedSame
    }

    private func ordered(_ a: ZeroKitTextLocation, _ b: ZeroKitTextLocation) -> (ZeroKitTextLocation, ZeroKitTextLocation) {
        compareText(a, b) == .orderedDescending ? (b, a) : (a, b)
    }

    /// The place `n` UTF-16 units after `l` (before it for a negative `n`), the line feed between two rows counting
    /// one; nil past either end of the text or for a row that is gone.
    func textLocation(_ l: ZeroKitTextLocation, movedBy n: Int) -> ZeroKitTextLocation? {
        guard var i = rowIndex(ofRow: l.row) else { return nil }
        var len = textLength(atRow: i)
        var off = min(max(l.offset, 0), len)
        var left = n
        if left >= 0 {
            while off + left > len {
                left -= len - off + 1
                repeat { i += 1 } while i < cachedRows.count && textLength(atRow: i) == 0
                guard i < cachedRows.count else { return nil }
                len = textLength(atRow: i)
                off = 0
            }
        } else {
            while off + left < 0 {
                left += off + 1
                repeat { i -= 1 } while i >= 0 && textLength(atRow: i) == 0
                guard i >= 0 else { return nil }
                len = textLength(atRow: i)
                off = len
            }
        }
        return ZeroKitTextLocation(row: cachedRows[i].id, offset: off + left)
    }

    /// The UTF-16 units from `a` to `b` (negative when `b` comes first), the line feed between two rows counting one.
    func textDistance(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> Int {
        let (lo, hi) = ordered(a, b)
        let sign = lo == a ? 1 : -1
        guard let il = rowIndex(ofRow: lo.row), let ih = rowIndex(ofRow: hi.row) else { return 0 }
        if il == ih { return sign * (hi.offset - lo.offset) }
        var d = textLength(atRow: il) - lo.offset
        for i in (il + 1)..<ih {
            let n = textLength(atRow: i)
            if n > 0 { d += 1 + n }
        }
        return sign * (d + 1 + hi.offset)
    }

    /// The text from `a` to `b` as the document holds it: as many UTF-16 units as `textDistance` counts. Plain copy
    /// gives the same text, except that it leaves out a line feed at either end of the range.
    func documentText(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> String {
        let (lo, hi) = ordered(a, b)
        guard let il = rowIndex(ofRow: lo.row), let ih = rowIndex(ofRow: hi.row) else { return "" }
        var out = ""
        for i in il...ih {
            guard let text = selectableText(atRow: i), text.length > 0 else { continue }
            if i != il { out += "\n" }
            let s = i == il ? min(max(lo.offset, 0), text.length) : 0
            let e = i == ih ? min(max(hi.offset, 0), text.length) : text.length
            if e > s { out += text.substring(with: NSRange(location: s, length: e - s)) }
        }
        return out
    }

    // MARK: Geometry (the last frame's lines, in the canvas's points)

    /// Where a press at `pt` lands in the text, as the Mac's press does: on a line, the character boundary under it;
    /// on blank space, the nearest line's (`NativeTextSelection.nearestTextPoint`). Nil when no line is drawn.
    func textLocation(atViewPoint pt: CGPoint) -> ZeroKitTextLocation? {
        guard let atlas = lastAtlas, let target = textSelection.nearestTextPoint(to: pt) else { return nil }
        for line in textSelection.lines where line.rectPt.insetBy(dx: -4, dy: -2).contains(target) {
            guard let i = rowIndex(ofLine: line) else { continue }
            let idx = characterIndexInSelectableLine(line, atLocalXPt: target.x - line.rectPt.minX, atlas: atlas)
            return ZeroKitTextLocation(row: cachedRows[i].id, offset: (line.blockUTF16Start ?? 0) + idx)
        }
        return nil
    }

    /// The drawn lines' parts of the range from `a` to `b`, in registration order: the rects the canvas highlights
    /// for that range (`NativeTextSelection.selectionRects`), each within where its line's text shows
    /// (`clipSelectionRect`). Lines of rows the last frame did not draw have none, nor parts scrolled out of a block.
    func textRects(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> [ZeroKitTextRangeRect] {
        let (lo, hi) = ordered(a, b)
        guard lo != hi, let atlas = lastAtlas, let il = rowIndex(ofRow: lo.row), let ih = rowIndex(ofRow: hi.row) else { return [] }
        var out: [ZeroKitTextRangeRect] = []
        for line in textSelection.lines {
            guard let i = rowIndex(ofLine: line), i >= il, i <= ih else { continue }
            let start = line.blockUTF16Start ?? 0
            let len = (line.text as NSString).length
            let end = start + len
            if i == il && end <= lo.offset { continue }
            if i == ih && start >= hi.offset { continue }
            let s = i == il ? max(0, min(len, lo.offset - start)) : 0
            let e = i == ih ? max(0, min(len, hi.offset - start)) : len
            guard e > s else { continue }
            let x0 = xOffsetInSelectableLine(line, utf16Index: s, atlas: atlas)
            let x1 = xOffsetInSelectableLine(line, utf16Index: e, atlas: atlas)
            let rect = clipSelectionRect(CGRect(x: line.rectPt.minX + min(x0, x1), y: line.rectPt.minY,
                                                width: max(4, abs(x1 - x0)), height: line.rectPt.height))
            guard !rect.isNull else { continue }
            out.append(ZeroKitTextRangeRect(rect: rect,
                                            containsStart: i == il && lo.offset >= start && lo.offset < end,
                                            containsEnd: i == ih && hi.offset > start && hi.offset <= end))
        }
        return out
    }

    /// A caret at `l` on its drawn line, two points wide (nil: its row is not drawn).
    func caretRect(at l: ZeroKitTextLocation) -> CGRect? {
        guard let atlas = lastAtlas, let row = rowIndex(ofRow: l.row) else { return nil }
        var found: SelectableLine?
        for line in textSelection.lines where rowIndex(ofLine: line) == row {
            let start = line.blockUTF16Start ?? 0
            let end = start + (line.text as NSString).length
            if l.offset >= start && l.offset < end { found = line; break }
            if l.offset == end && found == nil { found = line }
        }
        guard let line = found else { return nil }
        let x = xOffsetInSelectableLine(line, utf16Index: l.offset - (line.blockUTF16Start ?? 0), atlas: atlas)
        return CGRect(x: line.rectPt.minX + x - 1, y: line.rectPt.minY, width: 2, height: line.rectPt.height)
    }

    /// The character boundary at `localX` (from the line's left edge) in a registered line, as the selection's own
    /// hit test finds it.
    func characterIndexInSelectableLine(_ line: SelectableLine, atLocalXPt localX: CGFloat, atlas: GlyphAtlas) -> Int {
        guard !line.runs.isEmpty else {
            return atlas.characterIndex(in: line.text, atXPt: localX, role: line.role, sizePt: line.sizePt)
        }
        var cursor = 0
        for (idx, run) in line.runs.enumerated() {
            if localX <= run.xOffsetPt + run.widthPt || idx == line.runs.count - 1 {
                let glyphX = max(0, localX - run.xOffsetPt - run.textInsetPt)
                return cursor + atlas.characterIndex(in: run.text, atXPt: glyphX, role: run.role, sizePt: run.sizePt)
            }
            cursor += (run.text as NSString).length
        }
        return cursor
    }

    // MARK: The touch selection

    /// Selects from `a` to `b` (either order; an empty range selects nothing). The same range is selected in
    /// `textSelection`, which the canvas highlights and the copy functions read.
    func setTouchSelection(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) {
        let (lo, hi) = ordered(a, b)
        guard lo != hi, rowIndex(ofRow: lo.row) != nil, rowIndex(ofRow: hi.row) != nil else {
            clearTouchSelection()
            return
        }
        let next = TouchSelection(start: lo, end: hi, text: documentText(from: lo, to: hi))
        if next != touchSelection {
            touchSelection = next
            touchSelectionGeneration &+= 1
            textSelectionDidChange()
        }
        touchSelectionCheckedRows = rowsGeneration
        resolveTouchSelection()
        requestRender(immediateWake: true)
    }

    /// Selects nothing.
    func clearTouchSelection() {
        guard touchSelection != nil || textSelection.hasSelection else { return }
        dropTouchSelection()
        textSelection.clear()
        textSelectionDidChange()
        requestRender(immediateWake: true)
    }

    /// Forgets the touch selection (the conversation was replaced; `textSelection` is cleared by the caller).
    func dropTouchSelection() {
        guard touchSelection != nil else { return }
        touchSelection = nil
        touchSelectionGeneration &+= 1
        textSelectionDidChange()
    }

    /// Puts the touch selection on the rows as they are now, by their ids: rows added or removed elsewhere, rows
    /// measured or laid out again, and the rows it spans leaving the drawn window keep it on the same characters.
    /// After a change of the rows it is cleared when one of its rows is gone or the text between its ends is no
    /// longer the text it selected (a streaming message that grows after it keeps it).
    func resolveTouchSelection() {
        guard let sel = touchSelection else { return }
        guard let ia = rowIndex(ofRow: sel.start.row), let ib = rowIndex(ofRow: sel.end.row) else {
            clearTouchSelection()
            return
        }
        if touchSelectionCheckedRows != rowsGeneration {
            guard documentText(from: sel.start, to: sel.end) == sel.text else {
                clearTouchSelection()
                return
            }
            touchSelectionCheckedRows = rowsGeneration
        }
        textSelection.anchor = TextSelectionAnchor(blockIndex: ia, utf16Offset: sel.start.offset)
        textSelection.head = TextSelectionAnchor(blockIndex: ib, utf16Offset: sel.end.offset)
    }
}
