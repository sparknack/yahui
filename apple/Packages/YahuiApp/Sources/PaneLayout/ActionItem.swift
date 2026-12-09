#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import SwiftUI

extension KeyChord {
    /// SwiftUI's shortcut for this chord (F2 is AppKit's function-key character).
    public var keyboardShortcut: KeyboardShortcut {
        KeyboardShortcut(keyEquivalent, modifiers: eventModifiers)
    }

    public var keyEquivalent: KeyEquivalent {
        switch special {
        case .upArrow: .upArrow
        case .downArrow: .downArrow
        case .leftArrow: .leftArrow
        case .rightArrow: .rightArrow
        case .escape: .escape
        case .delete: .delete
        case .deleteForward: .deleteForward
        case .home: .home
        case .end: .end
        case .pageUp: .pageUp
        case .pageDown: .pageDown
        case .tab: .tab
        case .space: .space
        case .return: .return
        #if os(macOS)
        case .f2: KeyEquivalent(Character(UnicodeScalar(UInt32(NSF2FunctionKey))!))
        #else
        case .f2: KeyEquivalent(Character(UnicodeScalar(UInt32(0xF705))!))
        #endif
        case nil: KeyEquivalent(Character(key))
        }
    }

    var eventModifiers: EventModifiers {
        var r: EventModifiers = []
        if modifiers.contains(.control) { r.insert(.control) }
        if modifiers.contains(.option) { r.insert(.option) }
        if modifiers.contains(.shift) { r.insert(.shift) }
        if modifiers.contains(.command) { r.insert(.command) }
        return r
    }

    #if os(macOS)
    /// The chord an AppKit key event makes (Settings › Shortcuts recording, aliases).
    public init?(event: NSEvent) {
        var m: Modifiers = []
        let f = event.modifierFlags
        if f.contains(.control) { m.insert(.control) }
        if f.contains(.option) { m.insert(.option) }
        if f.contains(.shift) { m.insert(.shift) }
        if f.contains(.command) { m.insert(.command) }
        if let s = Special(keyCode: event.keyCode) {
            self.init(s, m)
        } else if let c = event.characters(byApplyingModifiers: []), c.count == 1,
                  let scalar = c.unicodeScalars.first, !CharacterSet.controlCharacters.contains(scalar) {
            self.init(c, m)
        } else {
            return nil
        }
    }
    #endif
}

/// One menu entry from the shared registry (menu bar, context menus and
/// Settings › Shortcuts show the same title and shortcut): hidden when the
/// runtime lacks the capability, disabled with the reason as its help tag
/// for transient reasons.
public struct ActionItem: View {
    let title: String
    let availability: Availability
    let shortcut: KeyChord?
    let role: ButtonRole?
    let action: () -> Void

    public init(_ title: String, _ availability: Availability, shortcut: KeyChord? = nil, role: ButtonRole? = nil,
                action: @escaping () -> Void) {
        self.title = title; self.availability = availability; self.shortcut = shortcut; self.role = role; self.action = action
    }

    /// A registry command: its title and the user's shortcut.
    public init(_ command: ShortcutCommand, _ store: ShortcutStore, _ availability: Availability, title: String? = nil,
                role: ButtonRole? = nil, action: @escaping () -> Void) {
        self.init(title ?? command.title, availability, shortcut: store.chord(command), role: role, action: action)
    }

    public var body: some View {
        if !availability.isHidden {
            Button(title, role: role) {
                DebugFrames.shared.event("action \(title)")
                action()
            }
                .disabled(!availability.isEnabled)
                .help(availability.reason ?? "")
                .modifier(OptionalShortcut(chord: shortcut))
        }
    }
}

struct OptionalShortcut: ViewModifier {
    let chord: KeyChord?
    func body(content: Content) -> some View {
        if let chord { content.keyboardShortcut(chord.keyboardShortcut) } else { content }
    }
}
