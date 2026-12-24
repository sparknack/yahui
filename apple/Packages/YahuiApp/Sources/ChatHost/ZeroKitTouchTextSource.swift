import CoreGraphics
import Foundation
import ZeroKitCore

/// A touch selection: `start` before `end`, and the text between them when it was made.
struct ZeroKitTouchSelection: Equatable {
    let start: ZeroKitTextLocation
    let end: ZeroKitTextLocation
    let text: String
}

/// Selectable text as one document for the touch text view (`ZeroKitTouchTextView`), which selects it by touch: its
/// places, their order and the text between them; the geometry of the lines the last frame drew, in the canvas's
/// points; and the touch selection, which the canvas highlights and copy reads. The chat and the file viewer give it,
/// so selection by touch is the same in both.
@MainActor protocol ZeroKitTouchTextSource: AnyObject {
    /// The first and the last place of the text (nil: there is no text).
    var textStart: ZeroKitTextLocation? { get }
    var textEnd: ZeroKitTextLocation? { get }
    func compareText(_ a: ZeroKitTextLocation, _ b: ZeroKitTextLocation) -> ComparisonResult
    /// The place `n` UTF-16 units after `l` (before it for a negative `n`); nil past either end.
    func textLocation(_ l: ZeroKitTextLocation, movedBy n: Int) -> ZeroKitTextLocation?
    func textDistance(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> Int
    func documentText(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> String
    /// Where a press at `pt` (canvas points) lands in the text; nil when no line is drawn.
    func textLocation(atViewPoint pt: CGPoint) -> ZeroKitTextLocation?
    /// The drawn lines' parts of the range, in canvas points.
    func textRects(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation) -> [ZeroKitTextRangeRect]
    func caretRect(at l: ZeroKitTextLocation) -> CGRect?
    /// How far right and down of the canvas's point the content's point is, as the last frame drew the content.
    var drawnContentOffset: CGVector { get }
    var textSelection: NativeTextSelection { get }

    var touchSelection: ZeroKitTouchSelection? { get }
    /// Counts the touch selection's changes.
    var touchSelectionGeneration: Int { get }
    func setTouchSelection(from a: ZeroKitTextLocation, to b: ZeroKitTextLocation)
    func clearTouchSelection()
    /// Copies the touch selection. `asShortcut`: by the copy key of a hardware keyboard, not the edit menu.
    func copyTouchSelection(asShortcut: Bool)
}

extension ZeroKitChatController: ZeroKitTouchTextSource {
    var drawnContentOffset: CGVector { CGVector(dx: 0, dy: CGFloat(lastDrawnScrollOffset)) }

    /// Copies as the Mac copies the same range. The copy shortcut alternates the format on the same selection
    /// (`copyReadOnlySelection`); the edit menu's Copy copies in the setting's format.
    func copyTouchSelection(asShortcut: Bool) {
        resolveTouchSelection()
        if asShortcut {
            _ = copyReadOnlySelection()
        } else {
            _ = copySelection(markdown: copiesMarkdown)
        }
    }
}
