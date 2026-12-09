import Foundation
import GhosttyKit

/// Keys that do not come from a platform key event: the iPhone/iPad key bar,
/// software keyboard text, and hardware keys on iOS (HID usages). Ghostty's
/// key codes are the macOS virtual key codes on macOS and iOS alike
/// (Ghostty's `input/keycodes.zig`), so every key is described by its Mac
/// key code; rendered views get the same Herdr key names as on the Mac.
public enum TerminalKeys {
    /// Modifiers, in crossterm's bits (the semantic protocol's).
    public struct Mods: OptionSet, Hashable, Sendable {
        public let rawValue: UInt8
        public init(rawValue: UInt8) { self.rawValue = rawValue }
        public static let shift = Mods(rawValue: 1)
        public static let control = Mods(rawValue: 2)
        public static let alt = Mods(rawValue: 4)
        public static let command = Mods(rawValue: 8)

        var ghostty: UInt32 {
            var m = GHOSTTY_MODS_NONE.rawValue
            if contains(.shift) { m |= GHOSTTY_MODS_SHIFT.rawValue }
            if contains(.control) { m |= GHOSTTY_MODS_CTRL.rawValue }
            if contains(.alt) { m |= GHOSTTY_MODS_ALT.rawValue }
            if contains(.command) { m |= GHOSTTY_MODS_SUPER.rawValue }
            return m
        }
    }

    /// One key: a Herdr key name ("Enter", "Left", "F5") or a character.
    public struct Key: Equatable, Sendable {
        /// The Herdr name of a named key (nil for a character).
        public var name: String?
        /// The character the key types (nil for a named key).
        public var character: String?
        /// The macOS virtual key code (0 when the character has no key on a US layout).
        public var macKeyCode: UInt32
        /// The key's character without modifiers (0 for named keys).
        public var unshiftedCodepoint: UInt32

        public static func named(_ name: String) -> Key? {
            guard let code = namedCodes[name] else { return nil }
            return Key(name: name, character: nil, macKeyCode: code, unshiftedCodepoint: 0)
        }

        /// A typed character (software keyboard, key bar symbols).
        public static func character(_ c: String) -> Key {
            if c == "\n" || c == "\r" { return .named("Enter")! }
            if c == "\t" { return .named("Tab")! }
            let lower = c.lowercased()
            let base = shiftedBase[c] ?? lower
            let code = characterCodes[base]
            let unshifted = code == nil ? (c.unicodeScalars.first?.value ?? 0) : (base.unicodeScalars.first?.value ?? 0)
            return Key(name: nil, character: c, macKeyCode: code ?? 0, unshiftedCodepoint: c.unicodeScalars.count == 1 ? unshifted : 0)
        }
    }

    /// Herdr key names and their macOS key codes (the Mac view's `namedKey`, reversed).
    static let namedCodes: [String: UInt32] = [
        "Enter": 36, "Esc": 53, "Tab": 48, "Backspace": 51, "Delete": 117,
        "Left": 123, "Right": 124, "Down": 125, "Up": 126,
        "Home": 115, "End": 119, "PageUp": 116, "PageDown": 121, "Insert": 114,
        "F1": 122, "F2": 120, "F3": 99, "F4": 118, "F5": 96, "F6": 97, "F7": 98, "F8": 100,
        "F9": 101, "F10": 109, "F11": 103, "F12": 111,
    ]

    /// Characters of a US ANSI layout and their macOS key codes.
    static let characterCodes: [String: UInt32] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12,
        "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23,
        "=": 24, "9": 25, "7": 26, "-": 27, "8": 28, "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34,
        "p": 35, "l": 37, "j": 38, "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46,
        ".": 47, " ": 49, "`": 50,
    ]

    /// Shifted characters of a US layout and their unshifted key.
    static let shiftedBase: [String: String] = [
        "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8", "(": "9", ")": "0",
        "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";", "\"": "'", "<": ",", ">": ".", "?": "/", "~": "`",
    ]

    /// A hardware key on iOS by its HID usage (`UIKey.keyCode.rawValue`):
    /// the named keys; characters come from the key's own characters.
    public static func namedKey(hidUsage u: Int) -> String? {
        switch u {
        case 0x28, 0x58: return "Enter"
        case 0x29: return "Esc"
        case 0x2A: return "Backspace"
        case 0x2B: return "Tab"
        case 0x3A...0x45: return "F\(u - 0x3A + 1)"
        case 0x49: return "Insert"
        case 0x4A: return "Home"
        case 0x4B: return "PageUp"
        case 0x4C: return "Delete"
        case 0x4D: return "End"
        case 0x4E: return "PageDown"
        case 0x4F: return "Right"
        case 0x50: return "Left"
        case 0x51: return "Down"
        case 0x52: return "Up"
        default: return nil
        }
    }

    /// The semantic event (rendered views) for a key with modifiers, by the
    /// Mac view's rules: a named key keeps every modifier; a character is the
    /// key and consumes shift; with control or Alt it is the layout's base
    /// character with the modifier bits and no text.
    public static func semanticEvent(_ key: Key, _ mods: Mods, release: Bool = false, isRepeat: Bool = false) -> TerminalKeyEvent {
        if let name = key.name {
            return TerminalKeyEvent(name: name, modifiers: mods.rawValue, release: release, isRepeat: isRepeat,
                                    shiftedCodepoint: nil, text: nil, physicalKey: key.macKeyCode)
        }
        let c = key.character ?? ""
        var m = mods
        m.remove(.shift)
        if !mods.isDisjoint(with: [.control, .alt, .command]) {
            let base = mods.contains(.control) ? c.lowercased() : c
            return TerminalKeyEvent(name: base, modifiers: m.rawValue, release: release, isRepeat: isRepeat,
                                    shiftedCodepoint: nil, text: nil, physicalKey: key.macKeyCode)
        }
        let shifted: UInt32? = mods.contains(.shift) ? c.unicodeScalars.first.map(\.value) : nil
        return TerminalKeyEvent(name: c, modifiers: m.rawValue, release: release, isRepeat: isRepeat,
                                shiftedCodepoint: shifted == key.unshiftedCodepoint ? nil : shifted,
                                text: release ? nil : c, physicalKey: key.macKeyCode)
    }
}

/// The design's sticky modifiers of the terminal key bar (Input › Terminal
/// keys): tap to latch for the next key, tap again to lock until tapped
/// off; any number combine. Platform-neutral so it is tested anywhere.
public struct TerminalKeyBarState: Equatable, Sendable {
    public enum Hold: Equatable, Sendable { case off, latched, locked }
    public private(set) var holds: [TerminalKeys.Mods: Hold] = [:]

    public init() {}

    /// Modifiers in the bar's order.
    public static let order: [TerminalKeys.Mods] = [.control, .alt, .command, .shift]

    public static func symbol(_ m: TerminalKeys.Mods) -> String {
        switch m {
        case .control: return "⌃"
        case .alt: return "⌥"
        case .command: return "⌘"
        default: return "⇧"
        }
    }

    public func hold(_ m: TerminalKeys.Mods) -> Hold { holds[m] ?? .off }

    /// A tap on a modifier: off → latched → locked → off.
    public mutating func tap(_ m: TerminalKeys.Mods) {
        switch hold(m) {
        case .off: holds[m] = .latched
        case .latched: holds[m] = .locked
        case .locked: holds[m] = nil
        }
    }

    /// The modifiers a key gets now.
    public var active: TerminalKeys.Mods {
        holds.reduce(into: TerminalKeys.Mods()) { r, e in if e.value != .off { r.insert(e.key) } }
    }

    /// A key was sent: latched modifiers release, locked ones stay. Returns
    /// the modifiers the key had.
    @discardableResult
    public mutating func consume() -> TerminalKeys.Mods {
        let m = active
        holds = holds.filter { $0.value == .locked }
        return m
    }

    public mutating func clear() { holds = [:] }

    /// The glass capsule's text: "⌥ locked · ⌘ + next key" (nil with no modifier).
    public var caption: String? {
        let locked = Self.order.filter { hold($0) == .locked }.map(Self.symbol).joined()
        let latched = Self.order.filter { hold($0) == .latched }.map(Self.symbol).joined()
        var parts: [String] = []
        if !locked.isEmpty { parts.append("\(locked) locked") }
        if !latched.isEmpty { parts.append("\(latched) + next key") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}
