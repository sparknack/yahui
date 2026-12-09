#if os(iOS)
import GhosttyKit
import UIKit

/// One terminal drawn by Ghostty and fed by the host (manual IO): the
/// iPhone/iPad counterpart of the Mac's AppKit `TerminalSurfaceView`, with
/// the same host API (`TerminalSurfaceHosting`: feed, reset, grid pin,
/// reads) and the same input routes.
///
/// Ghostty's Metal renderer adds its IOSurface layer as a sublayer of this
/// view's layer (UIKit layers are not replaceable); the view keeps that
/// layer's frame and scale equal to its own (`layoutSubviews`).
///
/// Input: the software keyboard (`UIKeyInput`, and `UITextInput` for marked
/// text: pinyin and other input methods show their preedit in the
/// terminal), hardware keys (`pressesBegan`: named keys and modifier
/// chords; plain text comes through `insertText`), the key bar
/// (`inputAccessoryView`, `TerminalKeyBarView`), paste from the edit menu
/// or ⌘V, one-finger pan for scrollback (stream views: Ghostty's own
/// scrollback; rendered views: the wheel goes to the backend, as on the Mac).
///
/// Threads (see `GhosttySurfaceCore`): UI calls on the main thread;
/// `feed`, `resetTerminal` and `setGrid` run on `ioQueue`.
public final class TerminalSurfaceView: UIView, TerminalSurfaceHosting {
    public let core: GhosttySurfaceCore
    public var inputRoute: TerminalInputRoute = .encode
    public var onSemanticKey: ((TerminalSemanticKey) -> Void)?
    /// Called on the main thread when the view becomes or stops being the first responder.
    public var onFocusChange: ((Bool) -> Void)?
    /// Called on the main thread after the view's own grid changed.
    public var onViewGridChange: ((_ cols: Int, _ rows: Int) -> Void)?
    /// A copy (⌘C, the edit menu's Copy) of the local selection: true when
    /// the host took it (it fills the pasteboard itself); false copies
    /// Ghostty's text of the selection.
    public var copySelection: (() -> Bool)?
    /// Rendered views: the program enabled mouse reporting; taps go out as
    /// semantic clicks instead of focusing only.
    public var mouseReporting = false
    public var onSemanticMouse: ((TerminalMouseEvent) -> Void)?
    /// The key bar's sticky modifiers; `onKeyBarChange` after every change
    /// (the host shows the pending combination, design: Terminal keys).
    public private(set) var keyBar = TerminalKeyBarState() {
        didSet { if keyBar != oldValue { onKeyBarChange?(keyBar) } }
    }
    public var onKeyBarChange: ((TerminalKeyBarState) -> Void)?
    /// Whether Ghostty draws this surface focused (its focused cursor).
    public private(set) var surfaceFocused = true
    /// Diagnostics for checks: the last key sent ("Enter", "⌃c", ...).
    public private(set) var lastKey = ""
    public private(set) var lastSemanticMouse = ""

    private let runtime: GhosttyRuntime
    private var lastGrid: (Int, Int) = (0, 0)
    /// The input method's marked text (preedit) and its selection.
    private var marked = ""
    private var markedSelection = NSRange(location: 0, length: 0)
    /// Hardware keys whose press this view sent (their release follows).
    private var pressedKeys: [Int: (TerminalKeys.Key, TerminalKeys.Mods)] = [:]
    private var scrollRemainder: CGFloat = 0
    private lazy var bar = TerminalKeyBarView(surface: self)

    public init(runtime: GhosttyRuntime, frame: CGRect = CGRect(x: 0, y: 0, width: 800, height: 600), label: String = "terminal") {
        self.runtime = runtime
        self.core = GhosttySurfaceCore(label: label)
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        clipsToBounds = true
        isAccessibilityElement = true
        accessibilityTraits = [.allowsDirectInteraction]
        accessibilityLabel = "terminal"
        accessibilityIdentifier = "terminal.surface"
        core.create(runtime: runtime, view: Unmanaged.passUnretained(self).toOpaque(), scale: Double(GhosttyRuntime.screenScale))
        // Focused only while first responder (the drawn focus and the keyboard agree).
        setSurfaceFocus(false)
        pushSize()
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped(_:))))
        let pan = UIPanGestureRecognizer(target: self, action: #selector(panned(_:)))
        pan.maximumNumberOfTouches = 1
        addGestureRecognizer(pan)
        addInteraction(UIEditMenuInteraction(delegate: nil))
        addGestureRecognizer(UILongPressGestureRecognizer(target: self, action: #selector(longPressed(_:))))
        runtime.register(self)
    }

    required init?(coder: NSCoder) { fatalError("not supported") }

    /// Stops the surface. Call after the last `feed` (the queue is drained first).
    public func close() { core.close() }

    public typealias Size = TerminalGridSize

    // MARK: - Accessibility (and the UI tests' reads)

    /// The visible screen, read back through Ghostty.
    public override var accessibilityValue: String? { get { screenText() } set {} }
    /// The view's grid ("grid 50x40").
    public override var accessibilityHint: String? {
        get { viewSize().map { "grid \($0.cols)x\($0.rows)" } }
        set {}
    }

    // MARK: - Size

    private var scale: CGFloat { window?.screen.scale ?? GhosttyRuntime.screenScale }

    public override func layoutSubviews() {
        super.layoutSubviews()
        pushSize()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        pushSize()
    }

    private func pushSize() {
        guard let s = surface else { return }
        let sc = scale
        // Ghostty's layer is a sublayer here: keep it at the view's bounds and scale.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for l in layer.sublayers ?? [] {
            l.frame = bounds
            l.contentsScale = sc
        }
        CATransaction.commit()
        ghostty_surface_set_content_scale(s, sc, sc)
        ghostty_surface_set_size(s, UInt32(max(bounds.width * sc, 1)), UInt32(max(bounds.height * sc, 1)))
        if let z = viewSize(), (z.cols, z.rows) != lastGrid {
            lastGrid = (z.cols, z.rows)
            onViewGridChange?(z.cols, z.rows)
        }
    }

    /// The view size in points that holds exactly `cols` x `rows` (for letterboxing).
    public func points(forCols cols: Int, rows: Int) -> CGSize? {
        guard let z = viewSize(), z.cellWidthPx > 0 else { return nil }
        let sc = scale
        return CGSize(width: CGFloat(cols * z.cellWidthPx) / sc, height: CGFloat(rows * z.cellHeightPx) / sc)
    }

    /// Size of an area in cells with this surface's cell size.
    public func cells(forPoints size: CGSize) -> (cols: Int, rows: Int)? {
        guard let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return nil }
        let sc = scale
        return (Int(size.width * sc) / z.cellWidthPx, Int(size.height * sc) / z.cellHeightPx)
    }

    // MARK: - Focus and the keyboard

    public override var canBecomeFirstResponder: Bool { surface != nil }

    private func setSurfaceFocus(_ focused: Bool) {
        surfaceFocused = focused
        if let s = surface { ghostty_surface_set_focus(s, focused) }
    }

    @discardableResult
    public override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok { setSurfaceFocus(true); onFocusChange?(true) }
        return ok
    }

    @discardableResult
    public override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        if ok {
            if !marked.isEmpty { unmarkText() }
            setSurfaceFocus(false)
            onFocusChange?(false)
        }
        return ok
    }

    /// The key bar above the software keyboard (design: Terminal keys).
    public override var inputAccessoryView: UIView? { bar }

    // MARK: - Keys (shared encoding: TerminalKeys)

    /// Sends one key press and its release: through Ghostty's encoder (stream
    /// views) or as a semantic key (rendered views).
    public func sendKey(_ key: TerminalKeys.Key, mods: TerminalKeys.Mods, isRepeat: Bool = false) {
        guard surface != nil else { return }
        lastKey = Self.describe(key, mods)
        switch inputRoute {
        case .encode:
            core.encodeKey(key, mods: mods, action: isRepeat ? GHOSTTY_ACTION_REPEAT : GHOSTTY_ACTION_PRESS)
            core.encodeKey(key, mods: mods, action: GHOSTTY_ACTION_RELEASE)
        case .semantic:
            onSemanticKey?(.key(TerminalKeys.semanticEvent(key, mods, isRepeat: isRepeat)))
            onSemanticKey?(.key(TerminalKeys.semanticEvent(key, mods, release: true)))
        }
    }

    static func describe(_ key: TerminalKeys.Key, _ mods: TerminalKeys.Mods) -> String {
        TerminalKeyBarState.order.filter { mods.contains($0) }.map(TerminalKeyBarState.symbol).joined()
            + (key.name ?? key.character ?? "")
    }

    /// A key of the key bar: it takes the latched and locked modifiers.
    public func sendBarKey(_ key: TerminalKeys.Key, isRepeat: Bool = false) {
        let mods = keyBar.consume()
        sendKey(key, mods: mods, isRepeat: isRepeat)
    }

    /// A modifier of the key bar was tapped.
    public func tapBarModifier(_ m: TerminalKeys.Mods) { keyBar.tap(m) }

    /// Text from the keyboard (or dictation): one character is a key (it
    /// takes the key bar's modifiers); more is committed text.
    func typed(_ text: String) {
        guard !text.isEmpty else { return }
        let mods = keyBar.consume()
        if text.count == 1 || text == "\n" {
            sendKey(.character(text), mods: mods)
            return
        }
        lastKey = "text"
        switch inputRoute {
        case .encode: core.encodeText(text)
        case .semantic: onSemanticKey?(.text(text))
        }
    }

    /// Paste (edit menu, ⌘V): bracketed by Ghostty or the backend when the program asked.
    public func pasteText(_ text: String) {
        guard !text.isEmpty else { return }
        lastKey = "paste"
        switch inputRoute {
        case .encode: core.paste(text)
        case .semantic: onSemanticKey?(.paste(text))
        }
    }

    public override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var rest = Set<UIPress>()
        for press in presses {
            guard let key = press.key, marked.isEmpty, handlePress(key) else { rest.insert(press); continue }
        }
        if !rest.isEmpty { super.pressesBegan(rest, with: event) }
    }

    public override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var rest = Set<UIPress>()
        for press in presses {
            if let key = press.key, pressedKeys.removeValue(forKey: key.keyCode.rawValue) != nil { continue }
            rest.insert(press)
        }
        if !rest.isEmpty { super.pressesEnded(rest, with: event) }
    }

    public override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        for press in presses { if let key = press.key { pressedKeys.removeValue(forKey: key.keyCode.rawValue) } }
        super.pressesCancelled(presses, with: event)
    }

    /// A hardware key: named keys and chords with ⌃ or ⌥ go out here; ⌘V
    /// pastes, ⌘C copies a selection, other ⌘ chords stay the app's; plain
    /// characters come through `insertText` (input methods see them first).
    private func handlePress(_ key: UIKey) -> Bool {
        var mods = keyBar.active
        let f = key.modifierFlags
        if f.contains(.shift) { mods.insert(.shift) }
        if f.contains(.control) { mods.insert(.control) }
        if f.contains(.alternate) { mods.insert(.alt) }
        if f.contains(.command) { mods.insert(.command) }
        let usage = key.keyCode.rawValue
        // Settings › Terminal › "Use Option as Meta key" off: Option composes the
        // layout's character (through insertText), as on the Mac.
        if !runtime.optionAsAlt, f.contains(.alternate), !mods.contains(.control), !mods.contains(.command),
           TerminalKeys.namedKey(hidUsage: usage) == nil {
            return false
        }
        if mods.contains(.command) {
            let c = key.charactersIgnoringModifiers.lowercased()
            if c == "v" { if let t = UIPasteboard.general.string { pasteText(t) }; return true }
            if c == "c", selectionText() != nil { copySelectionText(); return true }
            return false
        }
        let k: TerminalKeys.Key
        if let name = TerminalKeys.namedKey(hidUsage: usage), let named = TerminalKeys.Key.named(name) {
            k = named
        } else if !mods.isDisjoint(with: [.control, .alt]), !key.charactersIgnoringModifiers.isEmpty {
            k = .character(key.charactersIgnoringModifiers)
        } else {
            return false
        }
        keyBar.consume()
        pressedKeys[usage] = (k, mods)
        sendKey(k, mods: mods)
        return true
    }

    // MARK: - Touch: focus, scrollback, edit menu

    @objc private func tapped(_ g: UITapGestureRecognizer) {
        if inputRoute == .semantic, mouseReporting, let onSemanticMouse, let c = cell(at: g.location(in: self)) {
            for action in [TerminalMouseEvent.Action.down, .up] {
                onSemanticMouse(TerminalMouseEvent(action: action, button: 0, column: c.col, row: c.row, modifiers: 0, lines: nil))
            }
            lastSemanticMouse = "click 0 \(c.col),\(c.row)"
        }
        if !isFirstResponder { becomeFirstResponder() }
    }

    /// One line per 16 points (the Mac's precise-scrolling rule).
    @objc private func panned(_ g: UIPanGestureRecognizer) {
        let dy = g.translation(in: self).y
        g.setTranslation(.zero, in: self)
        if g.state == .began { scrollRemainder = 0 }
        guard let s = surface else { return }
        if inputRoute == .semantic, onSemanticMouse != nil {
            scrollRemainder += dy / 16
            let n = Int(scrollRemainder)
            scrollRemainder -= CGFloat(n)
            guard n != 0, let c = cell(at: g.location(in: self)) else { return }
            lastSemanticMouse = "\(n > 0 ? "wheelUp" : "wheelDown") \(abs(n))"
            onSemanticMouse?(TerminalMouseEvent(action: n > 0 ? .wheelUp : .wheelDown, button: nil, column: c.col, row: c.row,
                                                modifiers: 0, lines: UInt16(min(20, abs(n)))))
            return
        }
        // Precision scrolling in points, as a trackpad on the Mac.
        ghostty_surface_mouse_scroll(s, 0, dy * 2, 1)
    }

    @objc private func longPressed(_ g: UILongPressGestureRecognizer) {
        guard g.state == .began, let menu = interactions.compactMap({ $0 as? UIEditMenuInteraction }).first else { return }
        if !isFirstResponder { becomeFirstResponder() }
        menu.presentEditMenu(with: UIEditMenuConfiguration(identifier: nil, sourcePoint: g.location(in: self)))
    }

    public override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)) { return UIPasteboard.general.hasStrings }
        if action == #selector(copy(_:)) { return selectionText() != nil }
        return false
    }

    public override func paste(_ sender: Any?) {
        if let t = UIPasteboard.general.string { pasteText(t) }
    }

    public override func copy(_ sender: Any?) { copySelectionText() }

    private func copySelectionText() {
        if copySelection?() == true { return }
        if let t = selectionText() { UIPasteboard.general.string = t }
    }

    private func cell(at p: CGPoint) -> (col: UInt16, row: UInt16)? {
        guard let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return nil }
        let sc = scale
        let col = max(0, min(z.cols - 1, Int(p.x * sc) / z.cellWidthPx))
        let row = max(0, min(z.rows - 1, Int(p.y * sc) / z.cellHeightPx))
        return (UInt16(col), UInt16(row))
    }

    // MARK: - UITextInput state (the document is only the marked text)

    public weak var inputDelegate: UITextInputDelegate?
    public lazy var tokenizer: UITextInputTokenizer = UITextInputStringTokenizer(textInput: self)
    public var markedTextStyle: [NSAttributedString.Key: Any]?

    /// The current preedit text (marked text).
    public var preeditText: String { marked }
}

// MARK: - Software keyboard and input methods

/// A position in the marked text.
final class TerminalTextPosition: UITextPosition {
    let offset: Int
    init(_ offset: Int) { self.offset = offset }
}

final class TerminalTextRange: UITextRange {
    let lower: Int, upper: Int
    init(_ lower: Int, _ upper: Int) { self.lower = min(lower, upper); self.upper = max(lower, upper) }
    override var start: UITextPosition { TerminalTextPosition(lower) }
    override var end: UITextPosition { TerminalTextPosition(upper) }
    override var isEmpty: Bool { lower == upper }
}

extension TerminalSurfaceView: UITextInput {
    // Traits: a terminal wants every key as typed.
    public var autocorrectionType: UITextAutocorrectionType { get { .no } set {} }
    public var autocapitalizationType: UITextAutocapitalizationType { get { .none } set {} }
    public var spellCheckingType: UITextSpellCheckingType { get { .no } set {} }
    public var smartQuotesType: UITextSmartQuotesType { get { .no } set {} }
    public var smartDashesType: UITextSmartDashesType { get { .no } set {} }
    public var smartInsertDeleteType: UITextSmartInsertDeleteType { get { .no } set {} }
    public var inlinePredictionType: UITextInlinePredictionType { get { .no } set {} }
    public var keyboardType: UIKeyboardType { get { .default } set {} }
    public var returnKeyType: UIReturnKeyType { get { .default } set {} }

    public var hasText: Bool { true }

    public func insertText(_ text: String) {
        if !marked.isEmpty {
            marked = ""
            core.preedit(nil)
        }
        typed(text)
    }

    public func deleteBackward() {
        if !marked.isEmpty { return }
        sendKey(.named("Backspace")!, mods: keyBar.consume())
    }

    public func text(in range: UITextRange) -> String? {
        guard let r = range as? TerminalTextRange else { return nil }
        let chars = Array(marked.utf16)
        let lo = max(0, min(r.lower, chars.count)), hi = max(lo, min(r.upper, chars.count))
        return String(utf16CodeUnits: Array(chars[lo..<hi]), count: hi - lo)
    }

    public func replace(_ range: UITextRange, withText text: String) { insertText(text) }

    public var selectedTextRange: UITextRange? {
        get {
            let l = markedSelection.location
            return TerminalTextRange(l, l + markedSelection.length)
        }
        set {}
    }

    public var markedTextRange: UITextRange? { marked.isEmpty ? nil : TerminalTextRange(0, marked.utf16.count) }

    public func setMarkedText(_ markedText: String?, selectedRange: NSRange) {
        marked = markedText ?? ""
        markedSelection = selectedRange
        core.preedit(marked)
    }

    public func unmarkText() {
        // The input method commits what it marked.
        let t = marked
        marked = ""
        core.preedit(nil)
        if !t.isEmpty { typed(t) }
    }

    public var beginningOfDocument: UITextPosition { TerminalTextPosition(0) }
    public var endOfDocument: UITextPosition { TerminalTextPosition(marked.utf16.count) }

    public func textRange(from fromPosition: UITextPosition, to toPosition: UITextPosition) -> UITextRange? {
        guard let a = fromPosition as? TerminalTextPosition, let b = toPosition as? TerminalTextPosition else { return nil }
        return TerminalTextRange(a.offset, b.offset)
    }

    public func position(from position: UITextPosition, offset: Int) -> UITextPosition? {
        guard let p = position as? TerminalTextPosition else { return nil }
        let o = p.offset + offset
        return (0...marked.utf16.count).contains(o) ? TerminalTextPosition(o) : nil
    }

    public func position(from position: UITextPosition, in direction: UITextLayoutDirection, offset: Int) -> UITextPosition? {
        let signed = (direction == .left || direction == .up) ? -offset : offset
        return self.position(from: position, offset: signed)
    }

    public func compare(_ position: UITextPosition, to other: UITextPosition) -> ComparisonResult {
        let a = (position as? TerminalTextPosition)?.offset ?? 0, b = (other as? TerminalTextPosition)?.offset ?? 0
        return a < b ? .orderedAscending : (a > b ? .orderedDescending : .orderedSame)
    }

    public func offset(from: UITextPosition, to toPosition: UITextPosition) -> Int {
        ((toPosition as? TerminalTextPosition)?.offset ?? 0) - ((from as? TerminalTextPosition)?.offset ?? 0)
    }

    public func position(within range: UITextRange, farthestIn direction: UITextLayoutDirection) -> UITextPosition? {
        (direction == .left || direction == .up) ? range.start : range.end
    }

    public func characterRange(byExtending position: UITextPosition, in direction: UITextLayoutDirection) -> UITextRange? {
        guard let p = position as? TerminalTextPosition else { return nil }
        return (direction == .left || direction == .up) ? TerminalTextRange(0, p.offset) : TerminalTextRange(p.offset, marked.utf16.count)
    }

    public func baseWritingDirection(for position: UITextPosition, in direction: UITextStorageDirection) -> NSWritingDirection { .leftToRight }
    public func setBaseWritingDirection(_ writingDirection: NSWritingDirection, for range: UITextRange) {}

    /// The cursor cell (Ghostty's IME point): candidates show next to it.
    public func firstRect(for range: UITextRange) -> CGRect { caretRect(for: range.start) }

    public func caretRect(for position: UITextPosition) -> CGRect {
        guard let s = surface else { return .zero }
        var x: Double = 0, y: Double = 0, w: Double = 0, h: Double = 0
        ghostty_surface_ime_point(s, &x, &y, &w, &h)
        return CGRect(x: x, y: y - h, width: max(w, 1), height: max(h, 1))
    }

    public func selectionRects(for range: UITextRange) -> [UITextSelectionRect] { [] }
    public func closestPosition(to point: CGPoint) -> UITextPosition? { endOfDocument }
    public func closestPosition(to point: CGPoint, within range: UITextRange) -> UITextPosition? { range.end }
    public func characterRange(at point: CGPoint) -> UITextRange? { nil }
}

#endif
