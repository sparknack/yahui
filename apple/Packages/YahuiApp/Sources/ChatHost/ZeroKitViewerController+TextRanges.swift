import CoreGraphics
import Foundation
import ZeroKitCore

/// The viewer's selectable text as one document for a host that selects by touch: the selectable texts of the view
/// drawn last (`selectionTexts`: one for a file, a unified diff or a Markdown preview, one per column of a split diff),
/// in order, one line feed between two of them (as copy joins them). A place's row is its text's index. Geometry comes
/// from the lines the last frame registered with `textSelection`, the registry the pointer's selection, the highlight
/// and copy use.
extension ZeroKitViewerCanvasController: ZeroKitTouchTextSource {
    private func block(_ l: ZeroKitTextLocation) -> Int? {
        guard let b = Int(l.row), b >= 0, b < selectionTexts.count else { return nil }
        return b
    }

    private func place(_ block: Int, _ offset: Int) -> ZeroKitTextLocation {
        ZeroKitTextLocation(row: String(block), offset: offset)
    }

    private func length(_ block: Int) -> Int { selectionTexts[block].text.length }

    private func ordered(_ a: ZeroKitTextLocation, _ b: ZeroKitTextLocation) -> (ZeroKitTextLocation, ZeroKitTextLocation) {
        compareText(a, b) == .orderedDescending ? (b, a) : (a, b)
    }

    var textStart: ZeroKitTextLocation? {
        selectionTexts.indices.first { length($0) > 0 }.map { place($0, 0) }
    }

    var textEnd: ZeroKitTextLocation? {
        selectionTexts.indices.last { length($0) > 0 }.map { place($0, length($0)) }
    }

    /// A place in no text comes before every other.
    func compareText(_ a: ZeroKitTextLocation, _ b: ZeroKitTextLocation) -> ComparisonResult {
        let ia = block(a) ?? -1, ib = block(b) ?? -1
        if ia != ib { return ia < ib ? .orderedAscending : .orderedDescending }
        if a.offset != b.offset { return a.offset < b.offset ? .orderedAscending : .orderedDescending }
        return .orderedSame
    }

    func textLocation(_ l: ZeroKitTextLocation, movedBy n: Int) -> ZeroKitTextLocation? {
        guard var i = block(l) else { return nil }
        var len = length(i)
        var off = min(max(l.offset, 0), len)
        var left = n
        if left >= 0 {
            while off + left > len {
                left -= len - off + 1
                repeat { i += 1 } while i < selectionTexts.count && length(i) == 0
                guard i < selectionTexts.count else { return nil }
                len = length(i)
                off = 0
            }
        } else {
            while off + left < 0 {
                left += off + 1
                repeat { i -= 1 } while i >= 0 && length(i) == 0
                guard i >= 0 else { return nil }
                len = length(i)
                off = len
            }
        }
        return place(i, off + left)
    }

    func textDistance(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> Int {
        let (lo, hi) = ordered(a, b)
        let sign = lo == a ? 1 : -1
        guard let il = block(lo), let ih = block(hi) else { return 0 }
        if il == ih { return sign * (hi.offset - lo.offset) }
        var d = length(il) - lo.offset
        for i in (il + 1)..<ih where length(i) > 0 { d += 1 + length(i) }
        return sign * (d + 1 + hi.offset)
    }

    func documentText(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> String {
        let (lo, hi) = ordered(a, b)
        guard let il = block(lo), let ih = block(hi) else { return "" }
        var out = ""
        for i in il...ih {
            let text = selectionTexts[i].text
            guard text.length > 0 else { continue }
            if i != il { out += "\n" }
            let s = i == il ? min(max(lo.offset, 0), text.length) : 0
            let e = i == ih ? min(max(hi.offset, 0), text.length) : text.length
            if e > s { out += text.substring(with: NSRange(location: s, length: e - s)) }
        }
        return out
    }

    /// On a line, the character boundary under `pt`; on blank space, the nearest line's.
    func textLocation(atViewPoint pt: CGPoint) -> ZeroKitTextLocation? {
        guard let atlas = lastAtlas, let target = textSelection.nearestTextPoint(to: pt) else { return nil }
        for line in textSelection.lines where line.rectPt.insetBy(dx: -4, dy: -2).contains(target) {
            guard let start = line.blockUTF16Start, line.blockIndex >= 0, line.blockIndex < selectionTexts.count else { continue }
            let idx = atlas.characterIndex(in: line.text, atXPt: target.x - line.rectPt.minX, role: line.role, sizePt: line.sizePt)
            return place(line.blockIndex, start + idx)
        }
        return nil
    }

    /// The parts of the drawn lines the range covers, within the view (as the canvas highlights them).
    func textRects(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> [ZeroKitTextRangeRect] {
        let (lo, hi) = ordered(a, b)
        guard lo != hi, let atlas = lastAtlas, let il = block(lo), let ih = block(hi) else { return [] }
        let view = CGRect(origin: .zero, size: lastViewportPt)
        var out: [ZeroKitTextRangeRect] = []
        for line in textSelection.lines {
            guard let start = line.blockUTF16Start, line.blockIndex >= il, line.blockIndex <= ih else { continue }
            let i = line.blockIndex
            let len = (line.text as NSString).length
            let end = start + len
            if i == il && end <= lo.offset { continue }
            if i == ih && start >= hi.offset { continue }
            let s = i == il ? max(0, min(len, lo.offset - start)) : 0
            let e = i == ih ? max(0, min(len, hi.offset - start)) : len
            guard e > s else { continue }
            let x0 = atlas.xOffset(in: line.text, utf16Index: s, role: line.role, sizePt: line.sizePt)
            let x1 = atlas.xOffset(in: line.text, utf16Index: e, role: line.role, sizePt: line.sizePt)
            let rect = CGRect(x: line.rectPt.minX + min(x0, x1), y: line.rectPt.minY,
                              width: max(4, abs(x1 - x0)), height: line.rectPt.height).intersection(view)
            guard !rect.isNull, !rect.isEmpty else { continue }
            out.append(ZeroKitTextRangeRect(rect: rect,
                                            containsStart: i == il && lo.offset >= start && lo.offset < end,
                                            containsEnd: i == ih && hi.offset > start && hi.offset <= end))
        }
        return out
    }

    func caretRect(at l: ZeroKitTextLocation) -> CGRect? {
        guard let atlas = lastAtlas, let b = block(l) else { return nil }
        var found: SelectableLine?
        for line in textSelection.lines where line.blockIndex == b {
            guard let start = line.blockUTF16Start else { continue }
            let end = start + (line.text as NSString).length
            if l.offset >= start && l.offset < end { found = line; break }
            if l.offset == end && found == nil { found = line }
        }
        guard let line = found, let start = line.blockUTF16Start else { return nil }
        let x = atlas.xOffset(in: line.text, utf16Index: l.offset - start, role: line.role, sizePt: line.sizePt)
        return CGRect(x: line.rectPt.minX + x - 1, y: line.rectPt.minY, width: 2, height: line.rectPt.height)
    }

    // MARK: The touch selection

    /// Selects from `a` to `b` (either order; an empty range selects nothing), in `textSelection` too, which the canvas
    /// highlights and copy reads.
    func setTouchSelection(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) {
        let (lo, hi) = ordered(a, b)
        guard lo != hi, let il = block(lo), let ih = block(hi) else {
            clearTouchSelection()
            return
        }
        let next = ZeroKitTouchSelection(start: lo, end: hi, text: documentText(from: lo, to: hi))
        if next != touchSelection {
            touchSelection = next
            touchSelectionGeneration &+= 1
        }
        textSelection.anchor = TextSelectionAnchor(blockIndex: il, utf16Offset: lo.offset)
        textSelection.head = TextSelectionAnchor(blockIndex: ih, utf16Offset: hi.offset)
        textSelection.isDragging = false
        requestRender(immediateWake: true)
    }

    func clearTouchSelection() {
        guard touchSelection != nil || textSelection.hasSelection else { return }
        dropTouchSelection()
        textSelection.clear()
        requestRender(immediateWake: true)
    }

    /// Forgets the touch selection (`textSelection` is the caller's).
    func dropTouchSelection() {
        guard touchSelection != nil else { return }
        touchSelection = nil
        touchSelectionGeneration &+= 1
    }

    /// The selected text, as the Mac's copy gives it.
    func copyTouchSelection(asShortcut: Bool) {
        copyReadOnlySelection()
    }
}
