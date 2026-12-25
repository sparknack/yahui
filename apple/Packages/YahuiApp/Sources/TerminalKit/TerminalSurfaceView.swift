#if os(macOS)
import AppKit
import AppState
import Carbon
import DesignSystem
import GhosttyKit
import TerminalSession

/// The current keyboard input source (an input method switching it takes the key).
enum KeyboardLayoutID {
    static func current() -> String? {
        guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let ptr = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return nil }
        return Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
    }
}

/// One terminal drawn by Ghostty and fed by the host (manual IO).
///
/// Threads (see `GhosttySurfaceCore`): UI calls on the main thread;
/// `feed`, `prepareRepaint` and `setGrid` run on this view's serial `ioQueue`,
/// never on the main thread. `onWrite` is called on Ghostty's threads: copy and
/// return, never call back into the view synchronously.
public final class TerminalSurfaceView: NSView, NSTextInputClient, TerminalSurfaceHosting, PaneKeyboardView {
    /// The surface, its IO queue and the host data calls (shared with the UIKit view).
    public let core: GhosttySurfaceCore
    public var inputRoute: TerminalInputRoute = .encode
    public var onSemanticKey: ((TerminalSemanticKey) -> Void)?
    /// Called on the main thread when the view becomes or stops being the first responder.
    public var onFocusChange: ((Bool) -> Void)?
    /// Called on the main thread after the view's own grid changed
    /// (`ghostty_surface_size`, from the view's pixel size).
    public var onViewGridChange: ((_ cols: Int, _ rows: Int) -> Void)?
    /// A copy (⌘C, Edit › Copy) of the local selection: true when the host
    /// took it (it fills the pasteboard itself); false leaves it to Ghostty.
    public var copySelection: (() -> Bool)?
    /// A local selection was made or changed (the mouse released it, a
    /// binding such as select-all set it): the host notes what was drawn.
    public var onSelectionMade: (() -> Void)?
    private let runtime: GhosttyRuntime
    private var markedText = NSMutableAttributedString()
    private var keyTextAccumulator: [String]?
    private var lastGrid: (Int, Int) = (0, 0)
    private var trackingArea: NSTrackingArea?

    public init(runtime: GhosttyRuntime, frame: NSRect = NSRect(x: 0, y: 0, width: 800, height: 600), label: String = "terminal") {
        self.runtime = runtime
        self.core = GhosttySurfaceCore(label: label)
        super.init(frame: frame)

        core.create(runtime: runtime, view: Unmanaged.passUnretained(self).toOpaque(),
                    scale: Double(NSScreen.main?.backingScaleFactor ?? 2))
        // Ghostty starts a surface focused (it draws the focused cursor); here a
        // surface is focused only while it is the first responder, so the drawn
        // focus and the keyboard focus always agree.
        setSurfaceFocus(false)
        updateTrackingAreas()
        runtime.register(self)
    }

    required init?(coder: NSCoder) { fatalError("not supported") }

    /// Stops the surface. Call after the last `feed` (the queue is drained first).
    public func close() { core.close() }

    public typealias Size = TerminalGridSize

    /// Size of the whole pane area in cells for a given pixel size (for
    /// `resize` of a tab view): uses this surface's cell size.
    public func cells(forPoints size: CGSize) -> (cols: Int, rows: Int)? {
        guard let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return nil }
        let px = convertToBacking(NSRect(origin: .zero, size: size)).size
        return (Int(px.width) / z.cellWidthPx, Int(px.height) / z.cellHeightPx)
    }

    /// The view size in points that holds exactly `cols` x `rows` (for letterboxing).
    public func points(forCols cols: Int, rows: Int) -> CGSize? {
        guard let z = viewSize(), z.cellWidthPx > 0 else { return nil }
        let px = NSRect(x: 0, y: 0, width: cols * z.cellWidthPx, height: rows * z.cellHeightPx)
        return convertFromBacking(px).size
    }

    // MARK: - NSView

    public override var acceptsFirstResponder: Bool { true }

    /// Whether Ghostty draws this surface focused (its focused cursor).
    public private(set) var surfaceFocused = true

    private func setSurfaceFocus(_ focused: Bool) {
        surfaceFocused = focused
        if let s = surface { ghostty_surface_set_focus(s, focused) }
    }

    // Accessibility: the terminal is the focused element while it is the first
    // responder (without it, accessibility reported a SwiftUI ancestor as
    // focused, and tools that insert text there, input automation among them,
    // lost the text while keys reached the terminal). Text is not inserted
    // through accessibility: such tools fall back to typing keys.
    public override func isAccessibilityElement() -> Bool { true }
    public override func accessibilityRole() -> NSAccessibility.Role? { .textArea }
    public override func accessibilityRoleDescription() -> String? { "terminal" }
    public override func isAccessibilityFocused() -> Bool { window?.firstResponder === self }
    public override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        if selector == #selector(NSView.setAccessibilitySelectedText(_:))
            || selector == #selector(NSView.setAccessibilityValue(_:)) { return false }
        return super.isAccessibilitySelectorAllowed(selector)
    }

    public override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok { NSAccessibility.post(element: self, notification: .focusedUIElementChanged) }
        if ok { setSurfaceFocus(true) }
        if ok { onFocusChange?(true) }
        return ok
    }

    public override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        if ok { setSurfaceFocus(false) }
        if ok { onFocusChange?(false) }
        return ok
    }

    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        pushSize()
    }

    public override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        if let window {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer?.contentsScale = window.backingScaleFactor
            CATransaction.commit()
        }
        guard let s = surface else { return }
        let fb = convertToBacking(frame)
        if frame.width > 0, frame.height > 0 {
            ghostty_surface_set_content_scale(s, fb.width / frame.width, fb.height / frame.height)
        }
        pushSize()
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A context menu waiting for its link opens in no window but the one it was asked in.
        cancelLinkMenu()
        viewDidChangeBackingProperties()
        if let s = surface, let screen = window?.screen,
           let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? UInt32 {
            ghostty_surface_set_display_id(s, id)
        }
    }

    private func pushSize() {
        guard let s = surface else { return }
        let px = convertToBacking(NSRect(origin: .zero, size: frame.size)).size
        ghostty_surface_set_size(s, UInt32(max(px.width, 1)), UInt32(max(px.height, 1)))
        if let z = viewSize(), (z.cols, z.rows) != lastGrid {
            lastGrid = (z.cols, z.rows)
            onViewGridChange?(z.cols, z.rows)
        }
    }

    // MARK: - Keys (parity with upstream Ghostty's SurfaceView_AppKit)

    static func mods(_ flags: NSEvent.ModifierFlags) -> ghostty_input_mods_e {
        var m: UInt32 = GHOSTTY_MODS_NONE.rawValue
        if flags.contains(.shift) { m |= GHOSTTY_MODS_SHIFT.rawValue }
        if flags.contains(.control) { m |= GHOSTTY_MODS_CTRL.rawValue }
        if flags.contains(.option) { m |= GHOSTTY_MODS_ALT.rawValue }
        if flags.contains(.command) { m |= GHOSTTY_MODS_SUPER.rawValue }
        if flags.contains(.capsLock) { m |= GHOSTTY_MODS_CAPS.rawValue }
        // Sided modifiers (Kitty reports left/right).
        let raw = flags.rawValue
        if raw & UInt(NX_DEVICERSHIFTKEYMASK) != 0 { m |= GHOSTTY_MODS_SHIFT_RIGHT.rawValue }
        if raw & UInt(NX_DEVICERCTLKEYMASK) != 0 { m |= GHOSTTY_MODS_CTRL_RIGHT.rawValue }
        if raw & UInt(NX_DEVICERALTKEYMASK) != 0 { m |= GHOSTTY_MODS_ALT_RIGHT.rawValue }
        if raw & UInt(NX_DEVICERCMDKEYMASK) != 0 { m |= GHOSTTY_MODS_SUPER_RIGHT.rawValue }
        return ghostty_input_mods_e(m)
    }

    /// The modifiers that take part in text translation: Ghostty applies
    /// `macos-option-as-alt` (option then is Alt, not a composing key).
    private func translationMods(_ event: NSEvent) -> NSEvent.ModifierFlags {
        guard let s = surface else { return event.modifierFlags }
        let g = ghostty_surface_key_translation_mods(s, Self.mods(event.modifierFlags)).rawValue
        // Hidden device bits matter for dead keys: only flip the four flags.
        var m = event.modifierFlags
        let pairs: [(NSEvent.ModifierFlags, UInt32)] = [(.shift, GHOSTTY_MODS_SHIFT.rawValue), (.control, GHOSTTY_MODS_CTRL.rawValue),
                                                        (.option, GHOSTTY_MODS_ALT.rawValue), (.command, GHOSTTY_MODS_SUPER.rawValue)]
        for (flag, bit) in pairs {
            if g & bit != 0 { m.insert(flag) } else { m.remove(flag) }
        }
        return m
    }

    /// The event AppKit translates: the original one when the modifiers are
    /// unchanged (Korean input needs the very same object), else a copy.
    private func translationEvent(_ event: NSEvent, _ mods: NSEvent.ModifierFlags) -> NSEvent {
        guard mods != event.modifierFlags else { return event }
        return NSEvent.keyEvent(with: event.type, location: event.locationInWindow, modifierFlags: mods,
                                timestamp: event.timestamp, windowNumber: event.windowNumber, context: nil,
                                characters: event.characters(byApplyingModifiers: mods) ?? "",
                                charactersIgnoringModifiers: event.charactersIgnoringModifiers ?? "",
                                isARepeat: event.isARepeat, keyCode: event.keyCode) ?? event
    }

    /// The unshifted codepoint: the key with no modifiers; control characters
    /// and function keys (private use) report none, so Ghostty encodes them
    /// from the key code. Only key events carry characters (flagsChanged does not).
    static func unshiftedCodepoint(_ event: NSEvent) -> UInt32 {
        guard event.type == .keyDown || event.type == .keyUp,
              let chars = event.characters(byApplyingModifiers: []), let c = chars.unicodeScalars.first,
              chars.unicodeScalars.count == 1 else { return 0 }
        if c.value < 0x20 || c.value == 0x7F || (c.value >= 0xF700 && c.value <= 0xF8FF) { return 0 }
        return c.value
    }

    private func keyEvent(_ action: ghostty_input_action_e, _ event: NSEvent,
                          translationMods: NSEvent.ModifierFlags? = nil) -> ghostty_input_key_s {
        var k = ghostty_input_key_s()
        k.action = action
        k.keycode = UInt32(event.keyCode)
        k.mods = Self.mods(event.modifierFlags)
        // Control and command never translate text; assume everything else did.
        k.consumed_mods = Self.mods((translationMods ?? event.modifierFlags).subtracting([.control, .command]))
        k.composing = false
        k.text = nil
        k.unshifted_codepoint = Self.unshiftedCodepoint(event)
        return k
    }

    /// Text for Ghostty's encoder (upstream's ghosttyCharacters): a control
    /// character without control, no function-key private-use characters.
    static func keyText(_ event: NSEvent) -> String? {
        guard let chars = event.characters else { return nil }
        if chars.count == 1, let sc = chars.unicodeScalars.first {
            if sc.value < 0x20 { return event.characters(byApplyingModifiers: event.modifierFlags.subtracting(.control)) }
            if sc.value >= 0xF700 && sc.value <= 0xF8FF { return nil }
        }
        return chars
    }

    /// Text that may go with a key event: never one starting with an ASCII control character.
    static func eventText(_ text: String?) -> String? {
        guard let text, let first = text.unicodeScalars.first, first.value >= 0x20, first.value != 0x7F else { return nil }
        return text
    }

    /// A lone control character an input method accumulated while composing belongs to it.
    static func suppressComposingControl(_ text: String?, composing: Bool) -> Bool {
        guard composing, let text, text.unicodeScalars.count == 1, let s = text.unicodeScalars.first else { return false }
        return s.value < 0x20
    }

    @discardableResult
    private func sendKey(_ action: ghostty_input_action_e, _ event: NSEvent, translation: NSEvent? = nil, text: String?,
                         composing: Bool = false) -> Bool {
        guard let s = surface else { return false }
        var k = keyEvent(action, event, translationMods: translation?.modifierFlags)
        k.composing = composing
        if let text = Self.eventText(text) {
            return text.withCString { p in
                k.text = p
                return core.userInput { ghostty_surface_key(s, k) }
            }
        }
        return core.userInput { ghostty_surface_key(s, k) }
    }

    /// Committed input-method text with no key behind it.
    private func sendCommitted(_ action: ghostty_input_action_e, _ text: String) {
        guard let s = surface else { return }
        text.withCString { p in
            var k = ghostty_input_key_s()
            k.action = action
            k.keycode = 0
            k.mods = GHOSTTY_MODS_NONE
            k.consumed_mods = GHOSTTY_MODS_NONE
            k.text = p
            k.composing = false
            _ = ghostty_surface_key(s, k)
        }
    }

    private func isBinding(_ event: NSEvent) -> Bool {
        guard let s = surface else { return false }
        return ghostty_surface_key_is_binding(s, keyEvent(GHOSTTY_ACTION_PRESS, event), nil)
    }

    /// Keys a focused terminal keeps even when the user gave one to a menu
    /// command (Settings › Shortcuts warns that it then works only outside
    /// terminal panes): ⌃C, ⌥←/→, ⌘←/→. Set by the app.
    nonisolated(unsafe) public static var reservesKey: ((NSEvent) -> Bool)?

    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard event.type == .keyDown, window?.firstResponder === self else { return false }
        if Self.reservesKey?(event) == true, Self.menuOwns(event, NSApp.mainMenu) {
            keyDown(with: event)
            return true
        }
        // Command shortcuts: Ghostty's own bindings (copy, paste, select all);
        // everything else belongs to the app's menus.
        if event.modifierFlags.contains(.command) {
            // Explicit paste reads the host clipboard. Ghostty's clipboard
            // read callback is unavailable to programs in either input mode.
            if event.charactersIgnoringModifiers?.lowercased() == "v",
               event.modifierFlags.intersection([.command, .control, .option, .shift]) == .command {
                paste(nil)
                return true
            }
            // A chord one of the app's own menu items carries (⌘T, ⌘N, ⌘W, …) goes to
            // the menu even when Ghostty binds it too: Ghostty's tab and window
            // actions mean nothing in this app, and taking the key made ⌘T a no-op
            // whenever a terminal had focus.
            if Self.menuOwns(event, NSApp.mainMenu) { return false }
            if Self.isCopyChord(event), hasLocalSelection, copySelection?() == true { return true }
            if isBinding(event) {
                let handled = sendKey(GHOSTTY_ACTION_PRESS, event, text: nil)
                if hasLocalSelection { onSelectionMade?() }
                return handled
            }
            return false
        }
        return false
    }

    /// ⌘C and nothing else.
    static func isCopyChord(_ event: NSEvent) -> Bool {
        event.charactersIgnoringModifiers?.lowercased() == "c"
            && event.modifierFlags.intersection([.command, .control, .option, .shift]) == .command
    }

    /// Edit › Copy: the host's copy, else Ghostty's `copy_to_clipboard`.
    @objc public func copy(_ sender: Any?) {
        guard hasLocalSelection else { return }
        if copySelection?() == true { return }
        guard let s = surface else { return }
        let action = "copy_to_clipboard"
        _ = core.userInput { ghostty_surface_binding_action(s, action, UInt(action.utf8.count)) }
    }

    /// Edit › Paste and ⌘V use the same route as the iOS terminal.
    @objc public func paste(_ sender: Any?) {
        guard let text = NSPasteboard.yahui.string(forType: .string), !text.isEmpty else { return }
        switch inputRoute {
        case .encode: core.paste(text)
        case .semantic: onSemanticKey?(.paste(text))
        }
    }

    /// Standard editing actions: their menu items stay Ghostty's (copy, paste, select all).
    private static let editingActions: Set<Selector> = [
        #selector(NSText.copy(_:)), #selector(NSText.paste(_:)), #selector(NSText.cut(_:)),
        #selector(NSText.selectAll(_:)), #selector(NSText.delete(_:)),
        Selector(("undo:")), Selector(("redo:")), Selector(("pasteAsPlainText:")),
    ]

    /// Whether an app menu item (at any depth) has this event's key equivalent.
    static func menuOwns(_ event: NSEvent, _ menu: NSMenu?) -> Bool {
        guard let menu, let key = event.charactersIgnoringModifiers?.lowercased(), !key.isEmpty else { return false }
        let relevant: NSEvent.ModifierFlags = [.command, .control, .option, .shift]
        let mods = event.modifierFlags.intersection(relevant)
        for item in menu.items {
            if let sub = item.submenu {
                if menuOwns(event, sub) { return true }
                continue
            }
            guard !item.keyEquivalent.isEmpty else { continue }
            if let action = item.action, editingActions.contains(action) { continue }
            var itemMods = item.keyEquivalentModifierMask.intersection(relevant)
            var itemKey = item.keyEquivalent
            // An uppercase key equivalent implies Shift.
            if itemKey != itemKey.lowercased() { itemMods.insert(.shift); itemKey = itemKey.lowercased() }
            if itemKey == key, itemMods == mods { return true }
        }
        return false
    }

    /// The timestamp (system uptime, seconds) of the last key press, for latency measurements.
    public private(set) var lastKeyDownTimestamp: TimeInterval = 0
    /// Keys whose press went out as a semantic event (their release follows).
    private var semanticPressed: Set<UInt16> = []

    public override func keyDown(with event: NSEvent) {
        lastKeyDownTimestamp = event.timestamp
        guard surface != nil else { interpretKeyEvents([event]); return }
        let tmods = translationMods(event)
        let tevent = translationEvent(event, tmods)
        let action = event.isARepeat ? GHOSTTY_ACTION_REPEAT : GHOSTTY_ACTION_PRESS
        let hadMarked = markedText.length > 0
        let layoutBefore = hadMarked ? nil : KeyboardLayoutID.current()
        keyTextAccumulator = []
        defer { keyTextAccumulator = nil }
        interpretKeyEvents([tevent])
        // The key switched the input source: an input method took it.
        if !hadMarked, layoutBefore != KeyboardLayoutID.current() { return }
        syncPreedit(clearIfNeeded: hadMarked)
        let composing = markedText.length > 0 || hadMarked
        let committed = (keyTextAccumulator ?? []).filter { !Self.suppressComposingControl($0, composing: composing) }

        switch inputRoute {
        case .encode:
            if hadMarked, !(keyTextAccumulator ?? []).isEmpty {
                for t in committed { sendCommitted(action, t) }
                if Self.replaysAfterCommit(tevent) { sendKey(action, event, translation: tevent, text: nil) }
            } else if !committed.isEmpty {
                for t in committed { sendKey(action, event, translation: tevent, text: t) }
            } else if !Self.suppressComposingControl(event.characters, composing: composing) {
                sendKey(action, event, translation: tevent, text: Self.keyText(tevent), composing: composing)
            }
        case .semantic:
            if isBinding(event) { sendKey(GHOSTTY_ACTION_PRESS, event, text: nil); return }
            // Typing ends a local selection, as Ghostty does for keys it sends itself.
            clearLocalSelection(nil)
            if composing {
                // Dead keys and input methods: only their committed text goes out.
                for t in committed { onSemanticKey?(.text(t)) }
                if hadMarked, !(keyTextAccumulator ?? []).isEmpty, Self.replaysAfterCommit(tevent), let named = Self.namedKey(event.keyCode) {
                    onSemanticKey?(.key(semanticKey(named, event, tmods, text: nil)))
                }
                return
            }
            if let named = Self.namedKey(event.keyCode) {
                semanticPressed.insert(event.keyCode)
                onSemanticKey?(.key(semanticKey(named, event, tmods, text: nil)))
            } else if event.modifierFlags.contains(.control) || (tmods.contains(.option) == false && event.modifierFlags.contains(.option)),
                      let shifted = event.characters(byApplyingModifiers: event.modifierFlags.intersection(.shift)),
                      case let base = event.modifierFlags.contains(.control) ? shifted.lowercased() : shifted,
                      base.count == 1 {
                // Control, or option as Alt: the layout's base character with the modifier bits.
                semanticPressed.insert(event.keyCode)
                onSemanticKey?(.key(semanticKey(base, event, tmods, text: committed.first)))
            } else if committed.count == 1, committed[0].count == 1 {
                // A character the layout produced (option-composed included): the
                // character is the key, shift and option are consumed by it.
                semanticPressed.insert(event.keyCode)
                onSemanticKey?(.key(semanticKey(committed[0], event, tmods, text: committed[0])))
            } else if let chars = event.characters, chars.count == 1, committed.isEmpty, Self.eventText(chars) != nil {
                // Synthesized events (automation) carry their text but keyCode 0.
                semanticPressed.insert(event.keyCode)
                onSemanticKey?(.key(semanticKey(chars, event, tmods, text: chars)))
            } else {
                for t in committed { onSemanticKey?(.text(t)) }
            }
        }
    }

    /// A semantic key with the Kitty details the backend encodes (phase,
    /// repeat, shifted key, generated text, physical key).
    private func semanticKey(_ name: String, _ event: NSEvent, _ tmods: NSEvent.ModifierFlags, text: String?,
                             release: Bool = false) -> TerminalKeyEvent {
        // Modifiers the character consumed are not reported again: shift for
        // characters, option when it composed (not when it is Alt).
        var flags = event.modifierFlags
        let character = Self.namedKey(event.keyCode) == nil
        if character { flags.remove(.shift) }
        if character && tmods.contains(.option) && text != nil { flags.remove(.option) }
        var shifted: UInt32?
        if event.modifierFlags.contains(.shift), event.type == .keyDown || event.type == .keyUp,
           let s = event.characters(byApplyingModifiers: .shift)?.unicodeScalars.first,
           s.value != Self.unshiftedCodepoint(event), s.value >= 0x20 {
            shifted = s.value
        }
        return TerminalKeyEvent(name: name, modifiers: Self.semanticMods(flags), release: release, isRepeat: event.isARepeat,
                                shiftedCodepoint: shifted, text: text.flatMap(Self.eventText), physicalKey: UInt32(event.keyCode))
    }

    public override func keyUp(with event: NSEvent) {
        switch inputRoute {
        case .encode:
            sendKey(GHOSTTY_ACTION_RELEASE, event, text: nil)
        case .semantic:
            guard semanticPressed.remove(event.keyCode) != nil else { return }
            let name = Self.namedKey(event.keyCode)
                ?? event.characters(byApplyingModifiers: [])?.lowercased()
            guard let name, !name.isEmpty else { return }
            onSemanticKey?(.key(semanticKey(name, event, translationMods(event), text: nil, release: true)))
        }
    }

    /// Modifier-only presses and releases (Kitty's report-all-keys mode).
    /// Stream views: Ghostty encodes them. Rendered views: the protocol has
    /// no modifier key names, so they are not sent. In both, the link under
    /// the pointer follows ⌘ at once, without a move (`linkModsChanged`).
    public override func flagsChanged(with event: NSEvent) {
        defer { linkModsChanged(event.modifierFlags) }
        guard inputRoute == .encode else { return }
        let bit: UInt32
        switch event.keyCode {
        case 0x39: bit = GHOSTTY_MODS_CAPS.rawValue
        case 0x38, 0x3C: bit = GHOSTTY_MODS_SHIFT.rawValue
        case 0x3B, 0x3E: bit = GHOSTTY_MODS_CTRL.rawValue
        case 0x3A, 0x3D: bit = GHOSTTY_MODS_ALT.rawValue
        case 0x37, 0x36: bit = GHOSTTY_MODS_SUPER.rawValue
        default: return
        }
        if hasMarkedText() { return }
        var action = GHOSTTY_ACTION_RELEASE
        if Self.mods(event.modifierFlags).rawValue & bit != 0 {
            // Pressed, unless it is the other side's key that changed.
            let raw = event.modifierFlags.rawValue
            let sidePressed: Bool = switch event.keyCode {
            case 0x3C: raw & UInt(NX_DEVICERSHIFTKEYMASK) != 0
            case 0x3E: raw & UInt(NX_DEVICERCTLKEYMASK) != 0
            case 0x3D: raw & UInt(NX_DEVICERALTKEYMASK) != 0
            case 0x36: raw & UInt(NX_DEVICERCMDKEYMASK) != 0
            default: true
            }
            if sidePressed { action = GHOSTTY_ACTION_PRESS }
        }
        sendKey(action, event, text: nil)
    }

    /// Keys an input method's commit should not swallow (upstream's replay rule).
    static func replaysAfterCommit(_ event: NSEvent) -> Bool {
        switch event.keyCode {
        case 125, 124, 126: return true
        case 123: return !event.modifierFlags.isDisjoint(with: [.shift, .control, .option, .command])
        default: return false
        }
    }

    static func semanticMods(_ f: NSEvent.ModifierFlags) -> UInt8 {
        var m: UInt8 = 0
        if f.contains(.shift) { m |= 1 }
        if f.contains(.control) { m |= 2 }
        if f.contains(.option) { m |= 4 }
        if f.contains(.command) { m |= 8 }
        return m
    }

    /// Herdr key names for macOS virtual key codes.
    static func namedKey(_ code: UInt16) -> String? {
        switch code {
        case 36, 76: return "Enter"
        case 53: return "Esc"
        case 48: return "Tab"
        case 51: return "Backspace"
        case 117: return "Delete"
        case 123: return "Left"
        case 124: return "Right"
        case 125: return "Down"
        case 126: return "Up"
        case 115: return "Home"
        case 119: return "End"
        case 116: return "PageUp"
        case 121: return "PageDown"
        case 114: return "Insert"
        case 122: return "F1"
        case 120: return "F2"
        case 99: return "F3"
        case 118: return "F4"
        case 96: return "F5"
        case 97: return "F6"
        case 98: return "F7"
        case 100: return "F8"
        case 101: return "F9"
        case 109: return "F10"
        case 103: return "F11"
        case 111: return "F12"
        default: return nil
        }
    }

    // MARK: - Mouse (local selection, or the program's reports)

    /// Rendered views: the program enabled mouse reporting; clicks, drags,
    /// moves and the wheel go out as semantic events instead of selecting.
    public var mouseReporting = false
    /// A semantic mouse event (rendered views while `mouseReporting`).
    public var onSemanticMouse: ((TerminalMouseEvent) -> Void)?
    private var buttonsDown: Set<UInt8> = []

    public override func updateTrackingAreas() {
        if let t = trackingArea { removeTrackingArea(t) }
        let t = NSTrackingArea(rect: bounds, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                               owner: self, userInfo: nil)
        addTrackingArea(t)
        trackingArea = t
        super.updateTrackingAreas()
    }

    /// Rendered views: buttons, drags and moves go to the program while it
    /// reports the mouse (Shift keeps the local selection, as in xterm).
    private func reportsSemantically(_ event: NSEvent) -> Bool {
        inputRoute == .semantic && mouseReporting && onSemanticMouse != nil && !event.modifierFlags.contains(.shift)
    }

    /// Rendered views: the wheel always goes to the backend. The rendered
    /// frames are the visible screen only (the scrollback is the backend's),
    /// so a local scroll has nothing to show; Herdr scrolls its own history,
    /// reports the wheel to a program that asked for it, or turns it into
    /// arrow keys on an alternate screen (its wheel routing).
    private var wheelIsSemantic: Bool { inputRoute == .semantic && onSemanticMouse != nil }
    /// Precise (trackpad) scrolling below one line, carried to the next event.
    private var wheelRemainder: (x: CGFloat, y: CGFloat) = (0, 0)

    /// The cell under the pointer (0-based, top-left origin).
    private func cell(_ event: NSEvent) -> (col: UInt16, row: UInt16)? {
        guard let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return nil }
        let p = convert(event.locationInWindow, from: nil)
        let px = convertToBacking(NSPoint(x: p.x, y: frame.height - p.y))
        let col = max(0, min(z.cols - 1, Int(px.x) / z.cellWidthPx))
        let row = max(0, min(z.rows - 1, Int(abs(px.y)) / z.cellHeightPx))
        return (UInt16(col), UInt16(row))
    }

    /// The last semantic mouse event sent (diagnostics: "action button col,row").
    public private(set) var lastSemanticMouse = ""

    private func semanticMouse(_ action: TerminalMouseEvent.Action, _ event: NSEvent, button: UInt8? = nil, lines: UInt16? = nil) {
        guard let c = cell(event) else { return }
        lastSemanticMouse = "\(action.rawValue) \(button.map(String.init) ?? "-") \(c.col),\(c.row)"
        onSemanticMouse?(TerminalMouseEvent(action: action, button: button, column: c.col, row: c.row,
                                            modifiers: Self.semanticMods(event.modifierFlags), lines: lines))
    }

    /// The pointer to Ghostty, with the modifiers of `LinkMods`: with ⌘ held Ghostty underlines and
    /// reports the link under it and asks for the pointing hand.
    private func mousePos(_ event: NSEvent) {
        guard let s = surface else { return }
        let p = topLeft(event)
        pointerPoint = p
        ghostty_surface_mouse_pos(s, p.x, p.y, pointerMods(event.modifierFlags))
        updateLinkCursor()
    }

    private func button(_ event: NSEvent, _ state: ghostty_input_mouse_state_e, _ b: ghostty_input_mouse_button_e, _ index: UInt8) {
        // A release whose press went out semantically goes out too, whatever the modes are now.
        if reportsSemantically(event) || (state == GHOSTTY_MOUSE_RELEASE && buttonsDown.contains(index)) {
            if state == GHOSTTY_MOUSE_PRESS { buttonsDown.insert(index); clearLocalSelection(event) }
            else { buttonsDown.remove(index) }
            semanticMouse(state == GHOSTTY_MOUSE_PRESS ? .down : .up, event, button: index)
            return
        }
        guard let s = surface else { return }
        mousePos(event)
        _ = core.userInput { ghostty_surface_mouse_button(s, state, b, Self.mods(event.modifierFlags)) }
        if state == GHOSTTY_MOUSE_RELEASE, b == GHOSTTY_MOUSE_LEFT, hasLocalSelection { onSelectionMade?() }
    }

    /// Ends the local selection (one made with Shift while the program has
    /// the mouse) when input goes to the program semantically: Ghostty clears
    /// it on clicks and keys it handles itself, but these never reach it. A
    /// plain click handed to Ghostty does exactly that (a single click with
    /// a selection clears it; copy-on-select acts only on a selection).
    private func clearLocalSelection(_ event: NSEvent?) {
        guard let s = surface, ghostty_surface_has_selection(s) else { return }
        if let event {
            let p = convert(event.locationInWindow, from: nil)
            ghostty_surface_mouse_pos(s, p.x, frame.height - p.y, GHOSTTY_MODS_NONE)
        }
        _ = ghostty_surface_mouse_button(s, GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_LEFT, GHOSTTY_MODS_NONE)
        _ = ghostty_surface_mouse_button(s, GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_LEFT, GHOSTTY_MODS_NONE)
    }

    /// The local selection (diagnostics and checks).
    public var hasLocalSelection: Bool { surface.map { ghostty_surface_has_selection($0) } ?? false }

    public override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        // ⌘ on a link: the press is the link's (neither Ghostty nor the program sees it); it opens on the release.
        if LinkMods.linkMode(Self.mods(event.modifierFlags)), let hit = link(at: topLeft(event)) {
            linkPress = LinkPress(hit: hit, at: event.locationInWindow)
            return
        }
        button(event, GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_LEFT, 0)
    }

    public override func mouseUp(with event: NSEvent) {
        if let press = linkPress {
            linkPress = nil
            // Released over the same link, and no drag cancelled it.
            if let hit = press.hit, link(at: topLeft(event)) == hit { onLink?(hit, nil, .open) }
            return
        }
        button(event, GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_LEFT, 0)
    }

    /// Stream views: the program asked for the mouse (Ghostty reports the
    /// right button to it); ⇧ always opens the menu, as on rendered views.
    private func encodesRightButton(_ event: NSEvent) -> Bool {
        guard inputRoute == .encode, !event.modifierFlags.contains(.shift), let s = surface else { return false }
        return ghostty_surface_mouse_captured(s)
    }

    /// The pane's menu (`PaneContextMenu`) is the hosting view's, and it opens
    /// for that view: opened for this one, a text input view, AppKit added
    /// AutoFill to it at display time (the pane menu has no such item). A
    /// `TerminalMenuHost` builds it for the link under the click.
    private func hostMenu(for event: NSEvent, link: TerminalMenuLink?) -> (NSMenu, NSView)? {
        var v = superview
        while let s = v {
            if let h = s as? TerminalMenuHost {
                if let m = h.terminalMenu(for: event, link: link) { return (m, s) }
            } else if let m = s.menu(for: event) {
                return (m, s)
            }
            if s === window?.contentView { break }
            v = s.superview
        }
        return nil
    }

    public override func rightMouseDown(with event: NSEvent) {
        // Without reporting, the right button opens the pane's context menu; over a link, once its
        // session resolved it (`LinkMenuWait`).
        guard reportsSemantically(event) || encodesRightButton(event) else {
            let resolve = linkResolver
            switch menuWait.click(linkUnder(event), resolves: resolve != nil) {
            case .open(let link):
                watchMenuWait()
                if !popUpMenu(for: event, link: link, now: true) { super.rightMouseDown(with: event) }
            case .resolve(let hit, let request):
                if let resolve { awaitMenuLink(resolve(hit), request, event) }
            }
            return
        }
        button(event, GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_RIGHT, 2)
    }

    public override func rightMouseUp(with event: NSEvent) {
        guard reportsSemantically(event) || buttonsDown.contains(2) || encodesRightButton(event) else { super.rightMouseUp(with: event); return }
        button(event, GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_RIGHT, 2)
    }

    public override func otherMouseDown(with event: NSEvent) {
        guard event.buttonNumber == 2 else { return }
        button(event, GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_MIDDLE, 1)
    }

    public override func otherMouseUp(with event: NSEvent) {
        guard event.buttonNumber == 2 else { return }
        button(event, GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_MIDDLE, 1)
    }

    public override func mouseMoved(with event: NSEvent) {
        // ⌘ held: the pointer is Ghostty's (the link under it), also while the program reads the mouse.
        if !LinkMods.linkMode(Self.mods(event.modifierFlags)), reportsSemantically(event) { semanticMouse(.move, event); return }
        mousePos(event)
    }

    /// The pointer left the view: Ghostty ends the link under it (upstream's -1, -1).
    public override func mouseExited(with event: NSEvent) {
        guard NSEvent.pressedMouseButtons == 0, let s = surface else { return }
        pointerPoint = nil
        ghostty_surface_mouse_pos(s, -1, -1, pointerMods(event.modifierFlags))
        updateLinkCursor()
    }

    public override func mouseDragged(with event: NSEvent) {
        if let press = linkPress {
            // A drag of more than 4 pt cancels the link's click; Ghostty, which saw no press, keeps showing links.
            if press.hit != nil, hypot(event.locationInWindow.x - press.at.x, event.locationInWindow.y - press.at.y) > 4 {
                linkPress?.hit = nil
            }
            mousePos(event)
            return
        }
        if buttonsDown.contains(0) { semanticMouse(.drag, event, button: 0); return }
        mousePos(event)
    }

    public override func rightMouseDragged(with event: NSEvent) {
        if buttonsDown.contains(2) { semanticMouse(.drag, event, button: 2); return }
        mousePos(event)
    }

    public override func otherMouseDragged(with event: NSEvent) {
        if buttonsDown.contains(1) { semanticMouse(.drag, event, button: 1); return }
        mousePos(event)
    }

    /// Wheel lines of one scroll event: a notch is a line; a precise (trackpad)
    /// scroll is one line per 16 points, the rest carried to the next event.
    public static func wheelLines(_ delta: CGFloat, precise: Bool, remainder: inout CGFloat) -> Int {
        guard precise else { remainder = 0; return delta == 0 ? 0 : (delta > 0 ? 1 : -1) * max(1, Int(abs(delta).rounded())) }
        if (remainder > 0) != (delta > 0) { remainder = 0 }
        remainder += delta / 16
        let whole = Int(remainder)  // toward zero
        remainder -= CGFloat(whole)
        return whole
    }

    public override func scrollWheel(with event: NSEvent) {
        if wheelIsSemantic {
            let precise = event.hasPreciseScrollingDeltas
            let dy = event.scrollingDeltaY, dx = event.scrollingDeltaX
            if abs(dy) >= abs(dx) {
                let n = Self.wheelLines(dy, precise: precise, remainder: &wheelRemainder.y)
                if n != 0 { semanticMouse(n > 0 ? .wheelUp : .wheelDown, event, lines: UInt16(min(20, abs(n)))) }
            } else {
                let n = Self.wheelLines(dx, precise: precise, remainder: &wheelRemainder.x)
                if n != 0 { semanticMouse(n > 0 ? .wheelLeft : .wheelRight, event, lines: UInt16(min(20, abs(n)))) }
            }
            return
        }
        guard let s = surface else { return }
        var x = event.scrollingDeltaX, y = event.scrollingDeltaY
        if event.hasPreciseScrollingDeltas { x *= 2; y *= 2 }
        // Scroll mods: bit 0 = precision.
        ghostty_surface_mouse_scroll(s, x, y, event.hasPreciseScrollingDeltas ? 1 : 0)
    }

    // MARK: - Links (⌘ over a link, ⌘-click; `LinkMods`)

    /// A left press on a link in link mode: the link it opens on the release (nil once a drag cancelled it).
    private struct LinkPress {
        var hit: TerminalLinkHit?
        let at: NSPoint
    }
    private var linkPress: LinkPress?
    /// Where the pointer last went to Ghostty (points from the top left); nil: it left the view.
    private var pointerPoint: CGPoint?
    /// The cells of the link Ghostty shows the pointing hand over (view rects, one per row).
    public private(set) var linkCursorRects: [NSRect] = []

    /// An event's point in the view, from its top left (as Ghostty takes it).
    private func topLeft(_ event: NSEvent) -> CGPoint {
        let p = convert(event.locationInWindow, from: nil)
        return CGPoint(x: p.x, y: frame.height - p.y)
    }

    /// The modifiers Ghostty gets with the pointer (`LinkMods`).
    private func pointerMods(_ flags: NSEvent.ModifierFlags) -> ghostty_input_mods_e {
        let real = Self.mods(flags)
        guard LinkMods.linkMode(real), let s = surface else { return real }
        return LinkMods.forGhostty(real: real, captured: ghostty_surface_mouse_captured(s))
    }

    /// The link under an event's point (a right-click's), whatever modifiers are held; nil outside the view.
    public func linkUnder(_ event: NSEvent) -> TerminalLinkHit? {
        let p = convert(event.locationInWindow, from: nil)
        guard bounds.contains(p) else { return nil }
        return link(at: CGPoint(x: p.x, y: frame.height - p.y))
    }

    /// The link at the pointer's last point, whatever modifiers are held; nil while the pointer is outside the view.
    public var pointerLink: TerminalLinkHit? { pointerPoint.flatMap { link(at: $0) } }

    /// The right click whose menu waits for its link (`LinkMenuWait`).
    private var menuWait = LinkMenuWait()
    /// Installed while a menu waits: a click, a key press or a scroll anywhere in the app cancels it.
    private var menuWaitMonitor: Any?

    /// The right-clicked link's resolution (`resolution`, the session's); its answer opens the menu, built for
    /// it, while that click is still the one waited for. The menu opens from the run loop, as an event's handler
    /// opens one: a menu's tracking loop run inside this main-queue job would not run the main queue (CFRunLoop
    /// does not service it from a loop nested in its callout), so the main actor would wait until the menu closed.
    private func awaitMenuLink(_ resolution: TerminalLinkResolution, _ request: Int, _ event: NSEvent) {
        watchMenuWait()
        nonisolated(unsafe) let e = event
        Task { @MainActor [weak self] in
            let text = await resolution.text
            guard self != nil else { return }
            RunLoop.main.perform(inModes: [.default]) { [weak self] in
                MainActor.assumeIsolated {
                    guard let self, let link = self.menuWait.answered(request, text: text) else { return }
                    self.watchMenuWait()
                    self.popUpMenu(for: e, link: TerminalMenuLink(hit: link.hit, text: link.text, resolution: resolution), now: false)
                }
            }
        }
    }

    /// The menu waiting for its link opens nothing (a click, a key press or a scroll, the view leaving
    /// its window, its host unbinding or hiding it).
    public func cancelLinkMenu() {
        menuWait.cancel()
        watchMenuWait()
    }

    private func watchMenuWait() {
        if menuWait.isWaiting, menuWaitMonitor == nil {
            menuWaitMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown, .keyDown,
                                                                          .scrollWheel]) { [weak self] event in
                MainActor.assumeIsolated { self?.cancelLinkMenu() }
                return event
            }
        } else if !menuWait.isWaiting, let m = menuWaitMonitor {
            NSEvent.removeMonitor(m)
            menuWaitMonitor = nil
        }
    }

    /// Opens the pane's context menu for a right click (`hostMenu`), for the link under it. `now`: in
    /// the click's handler, with its event (`NSMenu.popUpContextMenu`, documented for the mouse-down
    /// handler); later, once the link is resolved, at the click's place in the host
    /// (`popUp(positioning:at:in:)`, which takes a location instead of an event). False: no view above
    /// has a menu.
    @discardableResult
    private func popUpMenu(for event: NSEvent, link: TerminalMenuLink?, now: Bool) -> Bool {
        guard let (menu, host) = hostMenu(for: event, link: link) else { return false }
        ContextMenuTidy.apply(menu)
        if now {
            NSMenu.popUpContextMenu(menu, with: event, for: host)
        } else {
            _ = menu.popUp(positioning: nil, at: host.convert(event.locationInWindow, from: nil), in: host)
        }
        return true
    }

    /// The modifiers changed: Ghostty looks again for the link under the pointer, where the pointer is
    /// now (moves the program took left Ghostty's point behind).
    private func linkModsChanged(_ flags: NSEvent.ModifierFlags) {
        guard let s = surface else { return }
        let mods = pointerMods(flags)
        if let w = window {
            let p = convert(w.mouseLocationOutsideOfEventStream, from: nil)
            if bounds.contains(p) {
                pointerPoint = CGPoint(x: p.x, y: frame.height - p.y)
                ghostty_surface_mouse_pos(s, p.x, frame.height - p.y, mods)
            }
        }
        modsChanged(mods)
        updateLinkCursor()
    }

    /// The pointing hand while Ghostty asks for it (`linkPointer`), over the link's cells.
    private func updateLinkCursor() {
        var rects: [NSRect] = []
        if linkPointer, let p = pointerPoint, let hit = link(at: p) { rects = cellRects(hit) }
        guard rects != linkCursorRects else { return }
        linkCursorRects = rects
        window?.invalidateCursorRects(for: self)
    }

    public override func resetCursorRects() {
        super.resetCursorRects()
        for r in linkCursorRects { addCursorRect(r, cursor: .pointingHand) }
    }

    /// A link's cells as view rects, one per row: its first row from its first cell, its last row
    /// to its last cell, rows between whole.
    func cellRects(_ hit: TerminalLinkHit) -> [NSRect] {
        guard let z = viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0, hit.end.row >= hit.start.row else { return [] }
        let cell = convertFromBacking(NSSize(width: z.cellWidthPx, height: z.cellHeightPx))
        return (hit.start.row...hit.end.row).map { row in
            let x0 = row == hit.start.row ? CGFloat(hit.start.col) * cell.width : 0
            let x1 = row == hit.end.row ? CGFloat(hit.end.col + 1) * cell.width : bounds.width
            return NSRect(x: x0, y: frame.height - CGFloat(row + 1) * cell.height, width: max(0, x1 - x0), height: cell.height)
        }
    }

    // MARK: - NSTextInputClient (IME)

    /// The current preedit text (marked text).
    public var preeditText: String { markedText.string }

    public func hasMarkedText() -> Bool { markedText.length > 0 }

    public func markedRange() -> NSRange {
        markedText.length > 0 ? NSRange(location: 0, length: markedText.length) : NSRange(location: NSNotFound, length: 0)
    }

    public func selectedRange() -> NSRange { NSRange(location: NSNotFound, length: 0) }

    public func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        switch string {
        case let v as NSAttributedString: markedText = NSMutableAttributedString(attributedString: v)
        case let v as String: markedText = NSMutableAttributedString(string: v)
        default: return
        }
        if keyTextAccumulator == nil { syncPreedit() }
    }

    public func unmarkText() {
        if markedText.length > 0 {
            markedText.mutableString.setString("")
            syncPreedit()
        }
    }

    public func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }

    public func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? { nil }

    public func characterIndex(for point: NSPoint) -> Int { 0 }

    public func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        guard let s = surface else { return .zero }
        var x: Double = 0, y: Double = 0, w: Double = 0, h: Double = 0
        ghostty_surface_ime_point(s, &x, &y, &w, &h)
        let viewRect = NSRect(x: x, y: frame.height - y, width: w, height: max(h, 1))
        guard let window else { return viewRect }
        return window.convertToScreen(convert(viewRect, to: nil))
    }

    public func insertText(_ string: Any, replacementRange: NSRange) {
        let chars: String
        switch string {
        case let v as NSAttributedString: chars = v.string
        case let v as String: chars = v
        default: return
        }
        unmarkText()
        if keyTextAccumulator != nil {
            keyTextAccumulator?.append(chars)
            return
        }
        // Outside keyDown (an IME commit, or a direct call): send as committed text.
        switch inputRoute {
        case .encode:
            guard let s = surface else { return }
            chars.withCString { p in
                var k = ghostty_input_key_s()
                k.action = GHOSTTY_ACTION_PRESS
                k.text = p
                _ = ghostty_surface_key(s, k)
            }
        case .semantic:
            onSemanticKey?(.text(chars))
        }
    }

    public override func doCommand(by selector: Selector) {
        // Keys like Enter or arrows reach here through interpretKeyEvents;
        // keyDown handles them, so nothing to do.
    }

    private func syncPreedit(clearIfNeeded: Bool = true) {
        guard let s = surface else { return }
        if markedText.length > 0 {
            let str = markedText.string
            str.withCString { p in ghostty_surface_preedit(s, p, UInt(str.utf8.count)) }
        } else if clearIfNeeded {
            ghostty_surface_preedit(s, nil, 0)
        }
    }
}

extension TerminalSurfaceView: NSMenuItemValidation {
    /// Edit › Copy is enabled while there is a local selection.
    public func validateMenuItem(_ item: NSMenuItem) -> Bool {
        if item.action == #selector(copy(_:)) { return hasLocalSelection }
        return true
    }
}

/// A view above a terminal view that has the terminal's context menu (the pane's host): built for a
/// right click, with the link under it, if any, and the text that link stands for.
@MainActor public protocol TerminalMenuHost: AnyObject {
    func terminalMenu(for event: NSEvent, link: TerminalMenuLink?) -> NSMenu?
}
#endif
