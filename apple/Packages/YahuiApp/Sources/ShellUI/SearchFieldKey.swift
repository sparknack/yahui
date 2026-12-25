import AppState

/// A list key of a text field that lists what it finds under it (the home's search field in the iPad's sidebar),
/// from a hardware keyboard's press: ↓ ↑ Return Esc without modifiers, and ⌘. as Esc too (the system's own Esc, for
/// keyboards without one; dialogs take it the same way).
public enum SearchFieldKey: Sendable, Equatable {
    case up, down, enter, escape

    /// The key a press is: its HID usage (keyboard page), its characters without modifiers, its modifiers.
    public init?(hidUsage: Int, characters: String, modifiers: KeyChord.Modifiers) {
        if modifiers == [.command], characters == "." { self = .escape; return }
        guard modifiers.isEmpty else { return nil }
        switch hidUsage {
        case 0x52: self = .up
        case 0x51: self = .down
        case 0x28, 0x58: self = .enter
        case 0x29: self = .escape
        default: return nil
        }
    }
}
