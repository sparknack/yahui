#if os(iOS)
import AppState
import DesignSystem
import GhosttyKit
import TerminalSession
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
/// Links (`link(at:)`): a long press on one, or a secondary click, shows its
/// menu, titled with the target once its session resolved it (the system's
/// loading row until then: `LinkMenuContent`), the link's cells lifted
/// (`UIContextMenuInteraction`); a long press elsewhere keeps the edit menu.
/// A tap never opens a link. With an iPad's pointer and ⌘ held (`LinkMods`),
/// Ghostty underlines the link under the pointer and reports it
/// (`onLinkHover`), and a ⌘-click opens it.
///
/// Threads (see `GhosttySurfaceCore`): UI calls on the main thread;
/// `feed`, `prepareRepaint` and `setGrid` run on `ioQueue`.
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
    /// Asked when a touch lands here while this view does not have the
    /// keyboard: true makes the tap only focus its pane (`onFocusTap`): no
    /// keyboard, nothing sent to the program (an iPad plate's first tap).
    public var tapFocusesOnly: (() -> Bool)?
    public var onFocusTap: (() -> Void)?
    /// Asked when a long press begins while this view does not have the
    /// keyboard: true makes it only focus its pane (`onFocusTap`): no
    /// keyboard, no edit menu (a long press on an unfocused iPad plate).
    public var pressFocusesOnly: (() -> Bool)?
    /// The touch now in progress only focuses (`tapFocusesOnly` when it began).
    private var focusOnlyTouch = false
    /// The terminal's machine and the app, for the link menu (`TerminalLinkOwner`); set by the pane's host.
    public var linkOwner: TerminalLinkOwner?
    /// A link's long press and its secondary click: the link menu. Elsewhere it declines (the long
    /// press shows the edit menu).
    private(set) lazy var linkMenuInteraction = UIContextMenuInteraction(delegate: self)
    /// The link whose menu is shown or being lifted (its cells are the preview).
    private(set) var menuLink: TerminalLinkHit?
    /// iPad pointer: where it is over the view (nil: not over it), and whether Ghostty has it in link mode.
    private var hoverPoint: CGPoint?
    private var hoverLinkMode = false
    /// The ⌘-click on a link the pointer's primary button made (`linkClicked`), and what lets it begin.
    private var linkClickHit: TerminalLinkHit?
    private lazy var linkClickGate = LinkClickGate(view: self)
    /// The key bar's modifiers as the last terminal left them when the keyboard
    /// moved on: the next terminal to take the keyboard takes them (latched
    /// and locked modifiers stay when focus and keyboard move together).
    private static var handedKeyBar: (state: TerminalKeyBarState, at: Date)?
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
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped(_:)))
        addGestureRecognizer(tap)
        let pan = UIPanGestureRecognizer(target: self, action: #selector(panned(_:)))
        pan.maximumNumberOfTouches = 1
        addGestureRecognizer(pan)
        addInteraction(UIEditMenuInteraction(delegate: nil))
        addGestureRecognizer(UILongPressGestureRecognizer(target: self, action: #selector(longPressed(_:))))
        addInteraction(linkMenuInteraction)
        addGestureRecognizer(UIHoverGestureRecognizer(target: self, action: #selector(hovered(_:))))
        // A ⌘-click on a link opens it; any other tap or click goes on as a tap.
        let linkClick = UITapGestureRecognizer(target: self, action: #selector(linkClicked(_:)))
        linkClick.buttonMaskRequired = .primary
        linkClick.delegate = linkClickGate
        addGestureRecognizer(linkClick)
        tap.require(toFail: linkClick)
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
        if ok {
            // The previous terminal resigned inside `super`: its modifiers come along.
            if let h = Self.handedKeyBar, Date().timeIntervalSince(h.at) < 1 { keyBar = h.state }
            Self.handedKeyBar = nil
            setSurfaceFocus(true); onFocusChange?(true)
        }
        return ok
    }

    @discardableResult
    public override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        if ok {
            Self.handedKeyBar = keyBar == TerminalKeyBarState() ? nil : (keyBar, Date())
            if !marked.isEmpty { unmarkText() }
            setSurfaceFocus(false)
            onFocusChange?(false)
        }
        return ok
    }

    /// The key bar above the software keyboard (design: Terminal keys); with
    /// a floating keyboard its keys are in the keyboard's shortcuts area instead.
    public override var inputAccessoryView: UIView? { keyboardFloating ? nil : bar }

    /// The software keyboard floats (iPad; the key bar sees its frame): the
    /// base row's keys go to the keyboard's shortcuts area (`inputAssistantItem`).
    var keyboardFloating = false {
        didSet {
            guard keyboardFloating != oldValue else { return }
            applyShortcutKeys()
            if isFirstResponder { reloadInputViews() }
        }
    }

    /// The shortcuts area's own groups (undo, redo, paste), put back when the keyboard docks again.
    private var systemShortcuts: (leading: [UIBarButtonItemGroup], trailing: [UIBarButtonItemGroup])?

    private func applyShortcutKeys() {
        let item = inputAssistantItem
        if systemShortcuts == nil { systemShortcuts = (item.leadingBarButtonGroups, item.trailingBarButtonGroups) }
        guard keyboardFloating else {
            item.leadingBarButtonGroups = systemShortcuts?.leading ?? []
            item.trailingBarButtonGroups = systemShortcuts?.trailing ?? []
            return
        }
        let groups = TerminalKeyBarLayout(pad: true).groups.map { keys in
            UIBarButtonItemGroup(barButtonItems: keys.compactMap(shortcutItem), representativeItem: nil)
        }
        // esc ⇥ and the modifiers lead; the symbols and arrows trail.
        item.leadingBarButtonGroups = Array(groups.prefix(2))
        item.trailingBarButtonGroups = Array(groups.dropFirst(2))
    }

    private func shortcutItem(_ key: TerminalKeyBarLayout.Item) -> UIBarButtonItem? {
        switch key {
        case let .key(title, k, _):
            let b = UIBarButtonItem(title: title, primaryAction: UIAction(title: title) { [weak self] _ in self?.sendBarKey(k) })
            b.accessibilityIdentifier = "terminal.shortcut.\(k.name ?? k.character ?? title)"
            return b
        case let .mod(m):
            let title = TerminalKeyBarState.symbol(m)
            let b = UIBarButtonItem(title: title, primaryAction: UIAction(title: title) { [weak self] _ in self?.tapBarModifier(m) })
            b.accessibilityIdentifier = "terminal.shortcut.mod.\(m.rawValue)"
            return b
        case .separator:
            return nil
        }
    }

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
        modifierPresses(presses, down: true)
        if !rest.isEmpty { super.pressesBegan(rest, with: event) }
    }

    public override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var rest = Set<UIPress>()
        for press in presses {
            if let key = press.key, pressedKeys.removeValue(forKey: key.keyCode.rawValue) != nil { continue }
            rest.insert(press)
        }
        modifierPresses(presses, down: false)
        if !rest.isEmpty { super.pressesEnded(rest, with: event) }
    }

    public override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        for press in presses { if let key = press.key { pressedKeys.removeValue(forKey: key.keyCode.rawValue) } }
        modifierPresses(presses, down: false)
        super.pressesCancelled(presses, with: event)
    }

    /// A modifier key went down or up: the pointer's link mode follows with the pointer still
    /// (`pointerMods`). The key's own flag is added or taken away: the flags a press carries are
    /// the ones held with it.
    private func modifierPresses(_ presses: Set<UIPress>, down: Bool) {
        for press in presses {
            guard let key = press.key, let own = Self.modifierFlag(key.keyCode) else { continue }
            pointerMods(down ? key.modifierFlags.union(own) : key.modifierFlags.subtracting(own))
        }
    }

    static func modifierFlag(_ code: UIKeyboardHIDUsage) -> UIKeyModifierFlags? {
        switch code {
        case .keyboardLeftGUI, .keyboardRightGUI: .command
        case .keyboardLeftShift, .keyboardRightShift: .shift
        case .keyboardLeftControl, .keyboardRightControl: .control
        case .keyboardLeftAlt, .keyboardRightAlt: .alternate
        default: nil
        }
    }

    /// Ghostty's modifiers for the ones held.
    static func ghosttyMods(_ f: UIKeyModifierFlags) -> ghostty_input_mods_e {
        var m: TerminalKeys.Mods = []
        if f.contains(.shift) { m.insert(.shift) }
        if f.contains(.control) { m.insert(.control) }
        if f.contains(.alternate) { m.insert(.alt) }
        if f.contains(.command) { m.insert(.command) }
        return ghostty_input_mods_e(m.ghostty | (f.contains(.alphaShift) ? GHOSTTY_MODS_CAPS.rawValue : 0))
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

    public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        focusOnlyTouch = !isFirstResponder && (tapFocusesOnly?() ?? false)
        super.touchesBegan(touches, with: event)
    }

    @objc private func tapped(_ g: UITapGestureRecognizer) {
        if focusOnlyTouch {
            focusOnlyTouch = false
            onFocusTap?()
            return
        }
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
        // On a link the press is its menu's (`linkMenuInteraction`): no edit menu, no keyboard.
        if link(at: g.location(in: self)) != nil { return }
        if !isFirstResponder, pressFocusesOnly?() == true {
            focusOnlyTouch = false
            onFocusTap?()
            return
        }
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
        guard let t = selectionText() else { return }
        YahuiPasteboard.copy(t)
        core.noteUserCopy(t)
    }

    private func cell(at p: CGPoint) -> (col: UInt16, row: UInt16)? {
        guard let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return nil }
        let sc = scale
        let col = max(0, min(z.cols - 1, Int(p.x * sc) / z.cellWidthPx))
        let row = max(0, min(z.rows - 1, Int(p.y * sc) / z.cellHeightPx))
        return (UInt16(col), UInt16(row))
    }

    // MARK: - Links: the iPad pointer

    @objc private func hovered(_ g: UIHoverGestureRecognizer) {
        switch g.state {
        case .began, .changed: hoverPoint = g.location(in: self)
        default: hoverPoint = nil
        }
        pointerMods(g.modifierFlags)
    }

    /// The link at the pointer's place, whatever modifiers are held; nil while no pointer is over the view.
    public var pointerLink: TerminalLinkHit? { hoverPoint.flatMap { link(at: $0) } }

    /// The pointer's link mode with the modifiers held now (`LinkMods`: ⌘ without ⌃ and ⌥). In it,
    /// Ghostty gets the pointer's place with link mode's modifiers: it underlines the link there and
    /// reports it (`onLinkHover`, the plate's pill). Out of it (⌘ up, the pointer gone) the new
    /// modifiers clear the link. Outside link mode Ghostty gets no pointer places, so a hover sends
    /// the program nothing.
    private func pointerMods(_ flags: UIKeyModifierFlags) {
        guard let s = surface else { return }
        let real = Self.ghosttyMods(flags)
        if let p = hoverPoint, LinkMods.linkMode(real) {
            let mods = LinkMods.forGhostty(real: real, captured: ghostty_surface_mouse_captured(s))
            ghostty_surface_mouse_pos(s, p.x, p.y, mods)
            // ⌘ pressed with the pointer still: Ghostty ignores a mouse_pos at its last place.
            if !hoverLinkMode { core.modsChanged(mods) }
            hoverLinkMode = true
        } else if hoverLinkMode {
            hoverLinkMode = false
            core.modsChanged(hoverPoint == nil ? GHOSTTY_MODS_NONE : real)
        }
    }

    /// The link a ⌘-click of the pointer's primary button is on (`LinkClickGate`), else nil: the
    /// click goes on as a tap.
    fileprivate func linkClickBegins(_ g: UIGestureRecognizer) -> Bool {
        linkClickHit = nil
        guard LinkMods.linkMode(Self.ghosttyMods(g.modifierFlags)), let hit = link(at: g.location(in: self)) else { return false }
        linkClickHit = hit
        return true
    }

    /// A ⌘-click on a link: opened (the program does not see the click), the pane focused as by a click.
    @objc private func linkClicked(_ g: UITapGestureRecognizer) {
        guard let hit = linkClickHit else { return }
        linkClickHit = nil
        onLink?(hit, nil, .open)
        if focusOnlyTouch {
            focusOnlyTouch = false
            onFocusTap?()
        } else if !isFirstResponder {
            becomeFirstResponder()
        }
    }

    // MARK: - Links: the menu

    /// The link's menu (`LinkMenuContent`): nothing of the link until its one resolution arrived. Known at once:
    /// titled with its text (`LinkRules.title`: the scheme and host whole), its items below. On its way: one
    /// uncached deferred element (the system's loading row) that completes with the link's section, titled
    /// with the resolved text, its items below.
    func linkMenu(_ content: LinkMenuContent) -> UIMenu {
        switch content {
        case .now(let link):
            return UIMenu(title: LinkRules.title(link.text), children: linkItems(link))
        case .later(let resolution):
            return UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] completion in
                MainActor.assumeIsolated {
                    LinkMenuContent.provide(resolution) { link in
                        guard let self else { return completion([]) }
                        completion([UIMenu(title: LinkRules.title(link.text), options: .displayInline, children: self.linkItems(link))])
                    }
                }
            }])
        }
    }

    /// A link's items for its text (`LinkRules.menu`): Copy Link Address first, then the open item; a forwarded
    /// link has "Only available inside Yahui" after its open item, Copy Forwarded Address, and Stop Forwarding
    /// while its forward exists. Copy and the open items go to the session with the link (`onLink`: its
    /// resolution and the text shown), which acts on exactly that resolution's text.
    private func linkItems(_ link: TerminalMenuLink) -> [UIMenuElement] {
        let raw = link.text, hit = link.hit
        let model = linkOwner?.model
        let machineId = linkOwner?.machineId ?? ""
        let target = LinkRules.classify(raw) { model?.forwards.plan($0, machineId: machineId) != nil }
        let forwardId = model?.forwards.plan(raw, machineId: machineId)?.remotePort
            .flatMap { model?.forwards.forward(machineId: machineId, remotePort: $0)?.id }
        func action(_ item: LinkMenuItem, _ symbol: String, _ run: @escaping () -> Void) -> UIAction {
            UIAction(title: item.title, image: UIImage(systemName: symbol)) { _ in run() }
        }
        var items: [UIMenuElement] = []
        for item in LinkRules.menu(target, forwardExists: forwardId != nil) {
            switch item {
            case .copyAddress:
                items.append(action(item, CopyIcon.symbol) { [weak self] in self?.onLink?(hit, link, .copy) })
            case .openLink, .openFile, .openThroughForward:
                let symbol = item == .openLink ? "safari" : item == .openFile ? "doc" : "arrow.left.arrow.right"
                items.append(action(item, symbol) { [weak self] in self?.onLink?(hit, link, .open) })
                // A forward lives in the app: Safari can't reach it.
                if item == .openThroughForward {
                    items.append(UIAction(title: L10n.t("forward.onlyInYahui"), image: UIImage(systemName: "info.circle"),
                                          attributes: .disabled) { _ in })
                }
            case .copyForwarded:
                items.append(action(item, CopyIcon.symbol) {
                    Task { @MainActor in
                        if let u = await model?.forwards.forwardedAddress(raw, machineId: machineId) { UIPasteboard.general.string = u }
                    }
                })
            case .stopForwarding:
                items.append(action(item, "stop.circle") { if let forwardId { model?.forwards.stop(forwardId) } })
            }
        }
        return items
    }

    /// The link's cells as the menu's preview: the link lifts, on the terminal's background, not the
    /// whole terminal.
    fileprivate func linkPreview() -> UITargetedPreview? {
        guard let hit = menuLink, window != nil, let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return nil }
        let sc = scale
        let rects = LinkPreview.rects(start: hit.start, end: hit.end, cols: z.cols,
                                      cell: CGSize(width: CGFloat(z.cellWidthPx) / sc, height: CGFloat(z.cellHeightPx) / sc))
        guard !rects.isEmpty else { return nil }
        let parameters = UIPreviewParameters(textLineRects: rects.map { NSValue(cgRect: $0) })
        if let bg = terminalBackground { parameters.backgroundColor = bg }
        return UITargetedPreview(view: self, parameters: parameters)
    }

    /// Ghostty's `background` (the theme's terminal background, which the text is drawn for; the view
    /// itself is transparent over its pane).
    private var terminalBackground: UIColor? {
        var c = ghostty_config_color_s()
        let key = "background"
        guard ghostty_config_get(runtime.config, &c, key, UInt(key.utf8.count)) else { return nil }
        return UIColor(red: CGFloat(c.r) / 255, green: CGFloat(c.g) / 255, blue: CGFloat(c.b) / 255, alpha: 1)
    }

    // MARK: - UITextInput state (the document is only the marked text)

    public weak var inputDelegate: UITextInputDelegate?
    public lazy var tokenizer: UITextInputTokenizer = UITextInputStringTokenizer(textInput: self)
    public var markedTextStyle: [NSAttributedString.Key: Any]?

    /// The current preedit text (marked text).
    public var preeditText: String { marked }
}

// MARK: - Links

/// Whose links a terminal view shows, for its link menu: the app (its forwards) and the terminal's
/// machine, where a loopback address is forwarded from (`LinkRules.classify`).
public struct TerminalLinkOwner {
    public weak var model: AppModel?
    public var machineId: String

    public init(model: AppModel, machineId: String) {
        self.model = model
        self.machineId = machineId
    }
}

/// A link's long press, or a secondary click on it, shows its menu; anywhere else the interaction
/// declines (nil), so the long press goes on to the edit menu as before.
extension TerminalSurfaceView: UIContextMenuInteractionDelegate {
    public func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                       configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        guard let hit = link(at: location) else { return nil }
        menuLink = hit
        let content = LinkMenuContent(hit, resolver: linkResolver)
        let configuration = UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [weak self] _ in
            self?.linkMenu(content)
        }
        // Top to bottom as listed (Copy Link Address first), also when the menu opens above the finger.
        configuration.preferredMenuElementOrder = .fixed
        return configuration
    }

    public func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                       highlightPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        linkPreview()
    }

    public func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                       dismissalPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        linkPreview()
    }

    /// The menu of a link in an unfocused iPad plate focuses the plate, without the keyboard.
    public func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willDisplayMenuFor configuration: UIContextMenuConfiguration,
                                       animator: (any UIContextMenuInteractionAnimating)?) {
        guard !isFirstResponder, pressFocusesOnly?() == true else { return }
        focusOnlyTouch = false
        onFocusTap?()
    }

    public func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willEndFor configuration: UIContextMenuConfiguration,
                                       animator: (any UIContextMenuInteractionAnimating)?) {
        guard let animator else { menuLink = nil; return }
        // Not the link of a menu opened while this one was going away.
        let ending = menuLink
        animator.addCompletion { [weak self] in if self?.menuLink == ending { self?.menuLink = nil } }
    }
}

/// Lets the link click (`TerminalSurfaceView.linkClicked`) begin only for a click of a pointer
/// (not a finger: a tap never opens a link) with ⌘ held on a link; the view's tap waits for it to fail.
final class LinkClickGate: NSObject, UIGestureRecognizerDelegate {
    private weak var view: TerminalSurfaceView?
    private var pointer = false

    init(view: TerminalSurfaceView) { self.view = view }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        pointer = touch.type == .indirectPointer
        return true
    }

    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        guard pointer, let view else { return false }
        return view.linkClickBegins(g)
    }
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
