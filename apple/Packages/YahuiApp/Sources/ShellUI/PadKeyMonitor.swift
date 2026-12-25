#if os(iOS)
import AppState
import PaneLayout
import UIKit

/// The iPad's shortcuts, run by the app itself: every command the menu bar shows with a shortcut
/// (`ShortcutCommand.padShortcuts`), matched on the key presses as the application receives them, before any
/// view sees them, as the Mac's key monitor does. The system's menu bar showed the Pane menu's ⌥⌘ arrows
/// enabled and never ran them; key commands of the application's own, the same keys, ran from some views and
/// not from a terminal or a chat page holding the keyboard (asked whether they could run, never sent). A press
/// whose command is enabled runs it through the menu bar's dispatch (`Shell.perform`) on the window shown
/// (`target`), and neither the press nor its release reaches a view; any other press goes on as it came. The
/// menu bar still lists the shortcuts.
@MainActor public enum PadKeyMonitor {
    /// The window whose shortcuts run: set by the iPad's window while it is shown. The iPhone's layout
    /// sets none, so it has no shortcuts.
    public static var target: ShellMenuTarget? { didSet { _ = installed } }

    /// The keys (HID usages) whose press ran a command, until they are released.
    private static var taken: Set<Int> = []

    /// A list key of a text field that lists what it finds under it (the home's search field in the sidebar).
    public typealias FieldKey = SearchFieldKey
    /// Set while such a field has the keyboard: ↓ ↑ Return Esc without modifiers, and ⌘. as Esc, are offered to it
    /// before the shortcuts (not while an input method composes in it); true takes the press.
    public static var fieldKeys: (@MainActor (FieldKey) -> Bool)?

    /// Esc, ⌘. and Return while a text field has the keyboard need not reach `sendEvent`: the keyboard takes them first
    /// (a search field cancels its search on Esc, text and keyboard gone at once; Return came as neither a press nor
    /// the field's submit), after asking the responder chain for key commands with priority over the system's
    /// behaviour. The application, the end of every chain, answers with these while a field takes list keys and no
    /// input method composes in it (then the keys are the input method's).
    private static let fieldCommands: [UIKeyCommand] = [
        (UIKeyCommand.inputEscape, UIKeyModifierFlags()), (".", .command), ("\r", UIKeyModifierFlags()),
    ].map { input, flags in
        let c = UIKeyCommand(input: input, modifierFlags: flags, action: #selector(UIApplication.yahuiFieldKey(_:)))
        c.wantsPriorityOverSystemBehavior = true
        return c
    }
    fileprivate static var appKeyCommands: [UIKeyCommand] { fieldKeys == nil || composing ? [] : fieldCommands }

    fileprivate static func fieldCommand(_ c: UIKeyCommand) {
        guard let take = fieldKeys, !composing else { return }
        _ = take(c.input == "\r" ? .enter : .escape)
    }

    /// Whether `event` stops here: the press of an enabled shortcut (its command run), or its release.
    static func take(_ event: UIPressesEvent) -> Bool {
        var took = false
        for press in event.allPresses {
            guard let key = press.key else { continue }
            let usage = key.keyCode.rawValue
            switch press.phase {
            case .began:
                if let take = fieldKeys, let f = fieldKey(key), !composing, take(f) {
                    taken.insert(usage)
                    took = true
                    continue
                }
                guard let c = command(key) else { continue }
                run(c)
                taken.insert(usage)
                took = true
            case .ended, .cancelled:
                if taken.remove(usage) != nil { took = true }
            default:
                break
            }
        }
        return took
    }

    /// The enabled shortcut `key` is, on the user's chords; Settings… is the menu bar's own item.
    private static func command(_ key: UIKey) -> ShortcutCommand? {
        guard let target, !ShortcutRecording.shared.isRecording,
              let pressed = KeyChord(hidUsage: key.keyCode.rawValue, characters: key.charactersIgnoringModifiers,
                                     modifiers: modifiers(key.modifierFlags)) else { return nil }
        let model = target.shell.model
        guard let c = ShortcutCommand.padShortcut(pressed, { model.shortcuts.chord($0) }) else { return nil }
        return c == .settings || target.shell.entry(c).availability.isEnabled ? c : nil
    }

    private static func fieldKey(_ key: UIKey) -> FieldKey? {
        FieldKey(hidUsage: key.keyCode.rawValue, characters: key.charactersIgnoringModifiers, modifiers: modifiers(key.modifierFlags))
    }

    /// The view with the keyboard has an input method's marked text: the keys are the input method's.
    private static var composing: Bool {
        found = nil
        UIApplication.shared.sendAction(#selector(UIResponder.yahuiReportFirstResponder(_:)), to: nil, from: nil, for: nil)
        defer { found = nil }
        return (found as? UITextInput)?.markedTextRange != nil
    }

    /// The first responder, as it answers `yahuiReportFirstResponder` (an action sent to no target goes to it).
    fileprivate static weak var found: UIResponder?

    private static func run(_ c: ShortcutCommand) {
        guard let target else { return }
        if c == .settings { target.openSettings(); return }
        let ran = target.shell.perform(c)
        DebugFrames.shared.event("shortcut \(target.shell.model.shortcuts.chord(c)?.display ?? "") \(c.rawValue) \(ran ? "ran" : "disabled") (key monitor)")
    }

    static func modifiers(_ flags: UIKeyModifierFlags) -> KeyChord.Modifiers {
        var m: KeyChord.Modifiers = []
        if flags.contains(.control) { m.insert(.control) }
        if flags.contains(.alternate) { m.insert(.option) }
        if flags.contains(.shift) { m.insert(.shift) }
        if flags.contains(.command) { m.insert(.command) }
        return m
    }

    /// Puts the monitor in the application's event dispatch, once. The App lifecycle creates SwiftUI's own
    /// `UIApplication` subclass and ignores Info.plist's `NSPrincipalClass`, so `UIApplication`'s
    /// `sendEvent(_:)` is exchanged for the one below, and that subclass's key commands get the field's ones added.
    private static let installed: Void = {
        let cls: AnyClass = UIApplication.self
        guard let o = class_getInstanceMethod(cls, #selector(UIApplication.sendEvent(_:))),
              let r = class_getInstanceMethod(cls, #selector(UIApplication.yahuiSendEvent(_:))) else { return }
        method_exchangeImplementations(o, r)
        let sub: AnyClass = type(of: UIApplication.shared)
        let sel = #selector(getter: UIResponder.keyCommands)
        guard let m = class_getInstanceMethod(sub, sel) else { return }
        typealias Getter = @convention(c) (AnyObject, Selector) -> NSArray?
        let theirs = unsafeBitCast(class_getMethodImplementation(sub, sel), to: Getter.self)
        let getter: @convention(block) (AnyObject) -> NSArray? = { app in
            let mine = MainActor.assumeIsolated { PadKeyMonitor.appKeyCommands }
            return (((theirs(app, sel) as? [UIKeyCommand]) ?? []) + mine) as NSArray
        }
        let imp = imp_implementationWithBlock(getter)
        // The subclass's own getter when it has none of its own (it inherits UIResponder's), else replaced.
        if !class_addMethod(sub, sel, imp, method_getTypeEncoding(m)) { method_setImplementation(m, imp) }
    }()
}

extension UIResponder {
    @objc fileprivate func yahuiReportFirstResponder(_ sender: Any?) { PadKeyMonitor.found = self }
}

extension UIApplication {
    @objc fileprivate func yahuiFieldKey(_ sender: UIKeyCommand) { PadKeyMonitor.fieldCommand(sender) }

    /// After the exchange, `sendEvent(_:)`: a shortcut's key press stops at the monitor. (Here `yahuiSendEvent`
    /// names the original.)
    @objc fileprivate func yahuiSendEvent(_ event: UIEvent) {
        if let presses = event as? UIPressesEvent, PadKeyMonitor.take(presses) { return }
        self.yahuiSendEvent(event)
    }
}
#endif
