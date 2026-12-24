#if os(iOS)
import UIKit
import ZeroKitCore
import ZeroKitIOS

/// A place in the conversation's text for the system's text interaction.
final class ZeroKitTouchTextPosition: UITextPosition {
    let location: ZeroKitTextLocation

    init(_ location: ZeroKitTextLocation) {
        self.location = location
    }

    override var description: String { location.description }
}

final class ZeroKitTouchTextRange: UITextRange {
    let from: ZeroKitTouchTextPosition
    let to: ZeroKitTouchTextPosition

    init(_ from: ZeroKitTouchTextPosition, _ to: ZeroKitTouchTextPosition) {
        self.from = from
        self.to = to
    }

    override var start: UITextPosition { from }
    override var end: UITextPosition { to }
    override var isEmpty: Bool { from.location == to.location }
}

final class ZeroKitTouchSelectionRect: UITextSelectionRect {
    private let r: ZeroKitTextRangeRect
    private let shift: CGVector

    init(_ r: ZeroKitTextRangeRect, shift: CGVector) {
        self.r = r
        self.shift = shift
    }

    override var rect: CGRect { r.rect.offsetBy(dx: shift.dx, dy: shift.dy) }
    override var writingDirection: NSWritingDirection { .leftToRight }
    override var containsStart: Bool { r.containsStart }
    override var containsEnd: Bool { r.containsEnd }
    override var isVertical: Bool { false }
}

/// The system's highlight of the selection, replaced by nothing: the canvas draws the highlight with the text. The
/// rects the system gives it are those of the range it shows, which while a handle is dragged is ahead of
/// `selectedTextRange` (the system sets that only once the finger lifts): they go to the text view
/// (`systemShows`), whose selection the canvas draws.
final class ZeroKitTouchNoHighlightView: UIView, UITextSelectionHighlightView {
    weak var text: ZeroKitTouchTextView?
    var selectionRects: [UITextSelectionRect] = [] {
        didSet { text?.systemShows(selectionRects) }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
}

/// The conversation's text for the system's text interaction, which selects it by touch (the long press, the double
/// tap, the handles, the loupe and the edit menu): a view that draws nothing, in the conversation's scroll view and as
/// large as its content, so its coordinates are the content's and what the system draws in it scrolls with the
/// content. Its text, order and geometry are its source's (`ZeroKitTouchTextSource`: the chat's or the file viewer's);
/// its selection is the source's touch selection, which the canvas highlights (the system's highlight is replaced by
/// nothing, its handles, loupe and menu stay) and copy reads. It is read-only: it takes no text, and as first responder (for
/// the edit menu and the copy key of a hardware keyboard) it shows no keyboard. A field that takes typing (the message
/// box, a find bar) keeps first responder: while one has the keyboard, the text is first responder only in its own
/// reading (`besideField`), which the system's selection asks, so a selection leaves the keyboard, the field's focus
/// and its text where they are, and the content does not move under the finger; typing goes to the field and ends the
/// selection. Losing first responder (a field taking it, a tap that puts the keyboard away) selects nothing.
final class ZeroKitTouchTextView: UIView, UITextInput, UITextInteractionDelegate {
    /// The text: the chat's or the file viewer's.
    weak var source: (any ZeroKitTouchTextSource)? {
        didSet {
            guard oldValue !== source else { return }
            oldValue?.clearTouchSelection()
            seenGeneration = source?.touchSelectionGeneration ?? 0
            lastRects = []
            showsOwnRange = false
        }
    }
    /// The chat whose text this is (nil: none, or the file viewer's text).
    var chat: ZeroKitChatController? {
        get { source as? ZeroKitChatController }
        set { source = newValue }
    }
    /// The canvas, whose last scene's hit regions are the controls.
    weak var canvas: ZeroKitIOSCanvasView?
    /// The host's touch handling, which knows the finger that came down last.
    weak var touches: (any ZeroKitTouchFingers)?
    weak var inputDelegate: UITextInputDelegate?
    lazy var tokenizer: UITextInputTokenizer = UITextInputStringTokenizer(textInput: self)
    var markedTextStyle: [NSAttributedString.Key: Any]?

    private let interaction = UITextInteraction(for: .nonEditable)
    /// The system's display of the selection that the text interaction added (nil: none found).
    private(set) weak var display: UITextSelectionDisplayInteraction?
    /// Stands in for the keyboard while this view is first responder.
    private let noKeyboard = UIView(frame: .zero)
    /// The controller's selection change last seen, and the selection's rects as the system last had them.
    private var seenGeneration = 0
    private var lastRects: [ZeroKitTextRangeRect] = []
    private var lastShift: CGVector = .zero
    /// Where the held finger's points landed in the text (`closestPosition(to:)`).
    private var held = ZeroKitTouchHeldPoints<ZeroKitTextLocation>()
    #if DEBUG
    /// The text the last copy put on the pasteboard, and the lifts of the last finger seen (the UI tests' reading).
    var lastCopied: String?
    private(set) var liftsSeen = 0
    #endif

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        isAccessibilityElement = false
        interaction.textInput = self
        interaction.delegate = self
        addInteraction(interaction)
        // A long press on a link or an image: its menu (`ZeroKitTouchMenus`); elsewhere it selects.
        addInteraction(UIContextMenuInteraction(delegate: self))
        takeOverDisplay()
        for name in [UITextView.textDidChangeNotification, UITextField.textDidChangeNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(fieldTyped(_:)), name: name, object: nil)
        }
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardWillHide), name: UIResponder.keyboardWillHideNotification, object: nil)
    }

    /// The field's keyboard goes while the selection is beside it: the text takes first responder itself.
    @objc private func keyboardWillHide() {
        guard besideField else { return }
        besideField = false
        _ = super.becomeFirstResponder()
    }

    /// Typing in a field of this window (the message box, a find bar) ends the selection.
    @objc private func fieldTyped(_ note: Notification) {
        guard hasSelection, let field = note.object as? UIView, field !== self, field.window === window, let source else { return }
        source.clearTouchSelection()
    }

    /// Replaces the highlight of the system's display of the selection, once the text interaction has added it.
    private func takeOverDisplay() {
        guard display == nil, let found = interactions.lazy.compactMap({ $0 as? UITextSelectionDisplayInteraction }).first else { return }
        let highlight = ZeroKitTouchNoHighlightView(frame: .zero)
        highlight.text = self
        found.highlightView = highlight
        display = found
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        takeOverDisplay()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// The content is drawn at `drawnContentOffset`: a point of this view (the content's) is that much right of and
    /// lower than the canvas's point.
    var shift: CGVector { source?.drawnContentOffset ?? .zero }

    func canvasPoint(_ p: CGPoint) -> CGPoint { CGPoint(x: p.x - shift.dx, y: p.y - shift.dy) }

    private func pos(_ l: ZeroKitTextLocation?) -> ZeroKitTouchTextPosition? { l.map(ZeroKitTouchTextPosition.init) }

    private func loc(_ p: UITextPosition) -> ZeroKitTextLocation? { (p as? ZeroKitTouchTextPosition)?.location }

    var hasSelection: Bool { source?.touchSelection != nil }

    /// After each frame: a selection the controller changed (cleared, or its text changed) and geometry that moved
    /// (content shifted above it, its rows drawn or no longer drawn) are given to the system, which asks again.
    func controllerDidDraw() {
        guard let source else { return }
        if source.touchSelectionGeneration != seenGeneration {
            seenGeneration = source.touchSelectionGeneration
            showsOwnRange = false
            inputDelegate?.selectionWillChange(self)
            inputDelegate?.selectionDidChange(self)
            if source.touchSelection == nil && isFirstResponder { _ = resignFirstResponder() }
            invalidateSelectionGeometry()
            showHandles()
            return
        }
        guard let sel = source.touchSelection else { return }
        let rects = source.textRects(from: sel.start, to: sel.end)
        if rects != lastRects || shift != lastShift { invalidateSelectionGeometry() }
    }

    private func invalidateSelectionGeometry() {
        if let sel = source?.touchSelection, let source {
            lastRects = source.textRects(from: sel.start, to: sel.end)
        } else {
            lastRects = []
        }
        lastShift = shift
        if let display { display.setNeedsSelectionUpdate() } else { inputDelegate?.selectionDidChange(self) }
    }

    /// The system shows the selection's handles while the text is first responder; beside a field, while there is a
    /// selection.
    private func showHandles() {
        guard let display, besideField, display.isActivated != hasSelection else { return }
        display.isActivated = hasSelection
    }

    // MARK: Responder

    /// Where the last finger came down, in this view's points: the pans of the zones' scroll views in it begin only
    /// for a finger that came down inside them.
    private(set) var touchDown: CGPoint?

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        if let t = touches.first { touchDown = t.location(in: self) }
        super.touchesBegan(touches, with: event)
    }

    override var canBecomeFirstResponder: Bool { true }

    /// First responder in the text's own reading while a field that takes typing keeps it (`becomeFirstResponder`).
    private(set) var besideField = false

    override var isFirstResponder: Bool { besideField || super.isFirstResponder }

    /// From a field that takes typing (it has the keyboard), the text does not take first responder: the field keeps
    /// it, and the text is first responder beside it (`besideField`) until the selection ends.
    override func becomeFirstResponder() -> Bool {
        takeOverDisplay()
        if !isFirstResponder, let first = UIResponder.zeroKitFirstResponder, first !== self, first is UIKeyInput {
            besideField = true
            return true
        }
        return super.becomeFirstResponder()
    }
    override var inputView: UIView? { noKeyboard }

    override func resignFirstResponder() -> Bool {
        let resigned: Bool
        if besideField {
            besideField = false
            display?.isActivated = false
            resigned = true
        } else {
            resigned = super.resignFirstResponder()
        }
        if resigned, hasSelection {
            inputDelegate?.selectionWillChange(self)
            source?.clearTouchSelection()
            seenGeneration = source?.touchSelectionGeneration ?? 0
            showsOwnRange = false
            inputDelegate?.selectionDidChange(self)
            invalidateSelectionGeometry()
        }
        return resigned
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        switch action {
        case #selector(copy(_:)): return hasSelection
        case #selector(cut(_:)), #selector(paste(_:)), #selector(delete(_:)), #selector(selectAll(_:)): return false
        default: return super.canPerformAction(action, withSender: sender)
        }
    }

    /// The selection's edit menu, built through the responder chain: the chat's copy items after Copy
    /// (`ZeroKitTouchMenus`).
    override func buildMenu(with builder: any UIMenuBuilder) {
        super.buildMenu(with: builder)
        addCopyItems(to: builder)
    }

    /// Beside a field the responder chain is the field's: the selection's menu is Copy and the chat's copy items,
    /// acting on this text.
    func editMenu(for textRange: UITextRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
        guard besideField else { return nil }
        let copy = UIAction(title: "Copy") { [weak self] _ in self?.copy(nil) }
        return UIMenu(children: [copy] + (copyItemsGroup().map { [$0] } ?? []))
    }

    /// Copies the selection (`ZeroKitTouchTextSource.copyTouchSelection`). ⌘C on a hardware keyboard arrives with its
    /// key command as the sender and is the copy shortcut.
    override func copy(_ sender: Any?) {
        guard let source else { return }
        source.copyTouchSelection(asShortcut: sender is UIKeyCommand)
        #if DEBUG
        lastCopied = UIPasteboard.general.string
        #endif
    }

    // MARK: UITextInteractionDelegate

    /// A held finger (the long press, a handle's drag) is the system's, except on a link or an image while nothing is
    /// selected (its long press shows its menu). A lifted finger (a tap) is the chat's (`ZeroKitTouchChatAdapter`:
    /// controls act, the keyboard goes) while nothing is selected, and on a control that acts on a tap (a link, a
    /// button) also while text is selected; elsewhere it is the system's, which ends the selection.
    func interactionShouldBegin(_ interaction: UITextInteraction, at point: CGPoint) -> Bool {
        guard touches?.fingerLifted == true else { return hasSelection || menuTarget(at: point) == nil }
        guard hasSelection else { return false }
        guard let hit = canvas?.lastScene?.hitTest(pointPt: canvasPoint(point)) else { return true }
        return !ZeroKitTouchTargets.acts(hit.role)
    }

    func interactionWillBegin(_ interaction: UITextInteraction) {
        if !isFirstResponder { _ = becomeFirstResponder() }
    }

    /// The last finger on the chat lifted or was cancelled (a handle's drag ended): once the system's gestures have
    /// handled it, the canvas draws the range the system set, not one it showed while the finger moved
    /// (`systemShows`) and then did not set.
    func fingersLifted() {
        #if DEBUG
        liftsSeen += 1
        #endif
        DispatchQueue.main.async { [weak self] in
            self?.held.finger(down: false)
            self?.settleShownRange()
        }
    }

    /// The first finger came down on the chat.
    func fingerCameDown() {
        held.finger(down: true)
    }

    private func settleShownRange() {
        guard showsOwnRange, let source else { return }
        showsOwnRange = false
        inputDelegate?.selectionWillChange(self)
        if let r = systemRange { source.setTouchSelection(from: r.from, to: r.to) } else { source.clearTouchSelection() }
        seenGeneration = source.touchSelectionGeneration
        inputDelegate?.selectionDidChange(self)
        invalidateSelectionGeometry()
    }

    // MARK: UITextInput: the selection

    var selectedTextRange: UITextRange? {
        get {
            guard let sel = source?.touchSelection else { return nil }
            return ZeroKitTouchTextRange(ZeroKitTouchTextPosition(sel.start), ZeroKitTouchTextPosition(sel.end))
        }
        set {
            takeOverDisplay()
            guard let source else { return }
            if let r = newValue as? ZeroKitTouchTextRange, !r.isEmpty {
                source.setTouchSelection(from: r.from.location, to: r.to.location)
            } else {
                source.clearTouchSelection()
            }
            seenGeneration = source.touchSelectionGeneration
            showsOwnRange = false
            if let sel = source.touchSelection { lastRects = source.textRects(from: sel.start, to: sel.end) } else { lastRects = [] }
            lastShift = shift
            showHandles()
            // Nothing selected (the system's tap ended the selection): first responder goes, once the gesture is over.
            if source.touchSelection == nil, isFirstResponder {
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.source?.touchSelection == nil, self.isFirstResponder else { return }
                    _ = self.resignFirstResponder()
                }
            }
        }
    }

    /// The ranges the system last asked the rects of (`selectionRects(for:)`), with those rects.
    private var asked: [(from: ZeroKitTextLocation, to: ZeroKitTextLocation, rects: [CGRect])] = []
    /// The selection is one the system showed (`systemShows`), not one it set; the range it had before (nil: none).
    private var showsOwnRange = false
    private var systemRange: (from: ZeroKitTextLocation, to: ZeroKitTextLocation)?

    /// The system shows the selection over `rects` (given to its highlight, as copies of the rects of a range it asked
    /// for). The range they are the rects of, when it is other than the selection (as while a handle is dragged),
    /// becomes the selection, so the canvas draws the highlight where the handles are, frame by frame. The system is
    /// not told of it: it is the system's own range.
    func systemShows(_ rects: [UITextSelectionRect]) {
        let shown = rects.map(\.rect)
        func near(_ a: CGRect, _ b: CGRect) -> Bool {
            abs(a.minX - b.minX) < 0.5 && abs(a.minY - b.minY) < 0.5 && abs(a.maxX - b.maxX) < 0.5 && abs(a.maxY - b.maxY) < 0.5
        }
        guard let source, let first = shown.first, let last = shown.last,
              let r = asked.last(where: { near($0.rects[0], first) && near($0.rects[$0.rects.count - 1], last) }) else { return }
        let lo = source.compareText(r.from, r.to) == .orderedDescending ? r.to : r.from
        let hi = lo == r.from ? r.to : r.from
        guard lo != hi, source.touchSelection.map({ $0.start != lo || $0.end != hi }) ?? true else { return }
        if !showsOwnRange {
            systemRange = source.touchSelection.map { ($0.start, $0.end) }
            showsOwnRange = true
        }
        source.setTouchSelection(from: lo, to: hi)
        seenGeneration = source.touchSelectionGeneration
        if let sel = source.touchSelection { lastRects = source.textRects(from: sel.start, to: sel.end) } else { lastRects = [] }
        lastShift = shift
    }

    var markedTextRange: UITextRange? { nil }
    func setMarkedText(_ markedText: String?, selectedRange: NSRange) {}
    func unmarkText() {}

    // MARK: UITextInput: the text

    var isEditable: Bool { false }
    var hasText: Bool { source?.textStart != nil }
    func insertText(_ text: String) {}
    func deleteBackward() {}
    func replace(_ range: UITextRange, withText text: String) {}

    func text(in range: UITextRange) -> String? {
        guard let source, let a = loc(range.start), let b = loc(range.end) else { return nil }
        return source.documentText(from: a, to: b)
    }

    /// With no text, both ends are a place in no row.
    var beginningOfDocument: UITextPosition {
        ZeroKitTouchTextPosition(source?.textStart ?? ZeroKitTextLocation(row: "", offset: 0))
    }

    var endOfDocument: UITextPosition {
        ZeroKitTouchTextPosition(source?.textEnd ?? ZeroKitTextLocation(row: "", offset: 0))
    }

    func textRange(from fromPosition: UITextPosition, to toPosition: UITextPosition) -> UITextRange? {
        guard let a = fromPosition as? ZeroKitTouchTextPosition, let b = toPosition as? ZeroKitTouchTextPosition else { return nil }
        return source?.compareText(a.location, b.location) == .orderedDescending ? ZeroKitTouchTextRange(b, a) : ZeroKitTouchTextRange(a, b)
    }

    func position(from position: UITextPosition, offset: Int) -> UITextPosition? {
        guard let source, let l = loc(position) else { return nil }
        return pos(source.textLocation(l, movedBy: offset))
    }

    /// Left and right by characters; up and down by drawn lines (nil where no line is drawn).
    func position(from position: UITextPosition, in direction: UITextLayoutDirection, offset: Int) -> UITextPosition? {
        switch direction {
        case .left: return self.position(from: position, offset: -offset)
        case .right: return self.position(from: position, offset: offset)
        case .up, .down:
            let caret = caretRect(for: position)
            guard !caret.isNull else { return nil }
            let dy = caret.height * CGFloat(offset) * (direction == .up ? -1 : 1)
            return closestPosition(to: CGPoint(x: caret.midX, y: caret.midY + dy))
        @unknown default: return nil
        }
    }

    func compare(_ position: UITextPosition, to other: UITextPosition) -> ComparisonResult {
        guard let source, let a = loc(position), let b = loc(other) else { return .orderedSame }
        return source.compareText(a, b)
    }

    func offset(from: UITextPosition, to toPosition: UITextPosition) -> Int {
        guard let source, let a = loc(from), let b = loc(toPosition) else { return 0 }
        return source.textDistance(from: a, to: b)
    }

    func position(within range: UITextRange, farthestIn direction: UITextLayoutDirection) -> UITextPosition? {
        direction == .left || direction == .up ? range.start : range.end
    }

    func characterRange(byExtending position: UITextPosition, in direction: UITextLayoutDirection) -> UITextRange? {
        guard let other = self.position(from: position, in: direction, offset: 1) else { return nil }
        return textRange(from: position, to: other)
    }

    /// The text is laid out left to right.
    func baseWritingDirection(for position: UITextPosition, in direction: UITextStorageDirection) -> NSWritingDirection {
        .leftToRight
    }

    func setBaseWritingDirection(_ writingDirection: NSWritingDirection, for range: UITextRange) {}

    // MARK: UITextInput: geometry (this view's points: the content's)

    var textInputView: UIView { self }

    func firstRect(for range: UITextRange) -> CGRect {
        guard let source, let a = loc(range.start), let b = loc(range.end), let first = source.textRects(from: a, to: b).first else { return .null }
        return first.rect.offsetBy(dx: shift.dx, dy: shift.dy)
    }

    func caretRect(for position: UITextPosition) -> CGRect {
        guard let source, let l = loc(position), let r = source.caretRect(at: l) else { return .null }
        return r.offsetBy(dx: shift.dx, dy: shift.dy)
    }

    func selectionRects(for range: UITextRange) -> [UITextSelectionRect] {
        guard let source, let a = loc(range.start), let b = loc(range.end) else { return [] }
        let s = shift
        let rects = source.textRects(from: a, to: b).map { ZeroKitTouchSelectionRect($0, shift: s) }
        if !rects.isEmpty {
            asked.append((a, b, rects.map(\.rect)))
            if asked.count > 8 { asked.removeFirst(asked.count - 8) }
        }
        return rects
    }

    /// A point of the held finger lands where it landed while the finger was there (`ZeroKitTouchHeldPoints`).
    func closestPosition(to point: CGPoint) -> UITextPosition? {
        pos(held.place(atScreen: convert(point, to: nil)) { source?.textLocation(atViewPoint: canvasPoint(point)) })
    }

    func closestPosition(to point: CGPoint, within range: UITextRange) -> UITextPosition? {
        guard let p = closestPosition(to: point) else { return nil }
        if compare(p, to: range.start) == .orderedAscending { return range.start }
        if compare(p, to: range.end) == .orderedDescending { return range.end }
        return p
    }

    func characterRange(at point: CGPoint) -> UITextRange? {
        guard let p = closestPosition(to: point) else { return nil }
        if let next = position(from: p, offset: 1) { return textRange(from: p, to: next) }
        return textRange(from: p, to: p)
    }

    #if DEBUG
    /// The end of the highlight as the canvas draws it now (the selection's last rect: its right edge, its middle),
    /// window points; nil: none drawn.
    var highlightEnd: CGPoint? {
        guard let source, let sel = source.touchSelection, let last = source.textRects(from: sel.start, to: sel.end).last else { return nil }
        let w = convert(last.rect.offsetBy(dx: shift.dx, dy: shift.dy), to: nil)
        return CGPoint(x: w.maxX, y: w.midY)
    }

    /// The system's selection handles: direction and frame (window points).
    var handleFrames: [(dir: UInt, frame: CGRect)] {
        (display?.handleViews ?? []).filter { !$0.isHidden && $0.alpha > 0 && $0.window != nil }
            .map { ($0.direction.rawValue, $0.convert($0.bounds, to: nil)) }
    }

    /// The UI tests' reading: the selection, first responder, whether the system's highlight was replaced, the last
    /// copied text (base64), the selection's rects, the system's handles, the lifts seen and the
    /// first drawn line of each row (window points).
    var debugState: String {
        func f(_ r: CGRect) -> String {
            let w = convert(r.offsetBy(dx: shift.dx, dy: shift.dy), to: nil)
            return String(format: "%.1f,%.1f,%.1f,%.1f", w.minX, w.minY, w.width, w.height)
        }
        guard let source else { return "sel=none" }
        var firstLines: [String] = []
        var seen = Set<String>()
        for line in source.textSelection.lines where !seen.contains(line.blockID) {
            seen.insert(line.blockID)
            firstLines.append("\(line.blockID)@\(f(line.rectPt))")
        }
        let sel = source.touchSelection
        let rects = sel.map { source.textRects(from: $0.start, to: $0.end).map { f($0.rect) } } ?? []
        let copied = Data((lastCopied ?? "").utf8).base64EncodedString()
        let handles = handleFrames.map { String(format: "%.1f,%.1f,%.1f,%.1f", $0.frame.minX, $0.frame.minY, $0.frame.width, $0.frame.height) }
        let first = UIResponder.zeroKitFirstResponder.map { String(describing: type(of: $0)).filter { !" ,<>.".contains($0) } } ?? "none"
        return "sel=\(sel.map { "\($0.start)-\($0.end)" } ?? "none") fr=\(isFirstResponder ? 1 : 0) kfr=\(first) hl=\(display == nil ? 0 : 1) "
            + "copied=\(copied.isEmpty ? "-" : copied) selRects=\(rects.isEmpty ? "-" : rects.joined(separator: ";")) "
            + "handles=\(handles.isEmpty ? "-" : handles.joined(separator: ";")) lifts=\(liftsSeen) fl=\(firstLines.joined(separator: ";"))"
    }
    #endif
}

/// The host's touch handling as the text view needs it: whether the finger that came down last has lifted (its lift
/// is being recognised as a tap, not a held press).
@MainActor protocol ZeroKitTouchFingers: AnyObject {
    var fingerLifted: Bool { get }
}

extension ZeroKitTouchChatAdapter: ZeroKitTouchFingers {}

extension UIResponder {
    /// The app's first responder (nil: none), found by an action sent to it.
    static var zeroKitFirstResponder: UIResponder? {
        foundFirstResponder = nil
        UIApplication.shared.sendAction(#selector(zeroKitNoteFirstResponder), to: nil, from: nil, for: nil)
        return foundFirstResponder
    }

    private static weak var foundFirstResponder: UIResponder?

    @objc private func zeroKitNoteFirstResponder() { UIResponder.foundFirstResponder = self }
}
#endif
