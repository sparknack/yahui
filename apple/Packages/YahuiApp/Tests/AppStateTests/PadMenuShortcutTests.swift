import Testing
@testable import AppState

/// The iPad's menu bar is the Mac's command registry (`ShellCommands`) inside
/// the iPadOS main menu. UIKit raises an exception (the app ends at launch)
/// when two items share a shortcut, so no default shortcut may repeat one of
/// ours or one of the system's items that stay in the menu.
@Suite("iPad menu shortcuts")
struct PadMenuShortcutTests {
    /// The iPadOS main menu's own items with a shortcut that our groups do not
    /// replace. New Window (⌘N) and Settings (⌘,) are left out: the menu bar
    /// replaces those groups with its own New Workspace and Settings.
    static let system: [KeyChord: String] = [
        KeyChord("h", [.command]): "Hide",
        KeyChord("q", [.command]): "Quit",
        KeyChord("z", [.command]): "Undo",
        KeyChord("z", [.shift, .command]): "Redo",
        KeyChord("x", [.command]): "Cut",
        KeyChord("c", [.command]): "Copy",
        KeyChord("v", [.command]): "Paste",
        KeyChord("a", [.command]): "Select All",
        KeyChord("f", [.command]): "Find",
        KeyChord("g", [.command]): "Find Next",
        KeyChord("g", [.shift, .command]): "Find Previous",
        KeyChord("b", [.command]): "Bold",
        KeyChord("i", [.command]): "Italic",
        KeyChord("u", [.command]): "Underline",
        KeyChord("s", [.control, .command]): "Show Sidebar",
        KeyChord("f", [.control, .command]): "Enter Full Screen",
        KeyChord("m", [.command]): "Minimize",
        KeyChord(.space, [.control, .command]): "Emoji & Symbols",
        KeyChord("/", [.shift, .command]): "Help",
    ]

    /// The commands the iPad's menu bar carries with their default shortcuts.
    static var padCommands: [(ShortcutCommand, KeyChord)] {
        ShortcutCommand.allCases.compactMap { c in
            guard !ShortcutCommand.systemOnPad.contains(c), c != .settings, let chord = c.defaultChord else { return nil }
            return (c, chord)
        }
    }

    @Test func noTwoCommandsShareADefaultShortcut() {
        var seen: [KeyChord: ShortcutCommand] = [:]
        for (c, chord) in Self.padCommands {
            #expect(seen[chord] == nil, "\(c) and \(seen[chord].map { "\($0)" } ?? "") share a shortcut")
            seen[chord] = c
        }
    }

    @Test func noCommandRepeatsASystemItem() {
        for (c, chord) in Self.padCommands {
            #expect(Self.system[chord] == nil, "\(c) repeats the system's \(Self.system[chord] ?? "")")
        }
    }

    /// The failure seen at launch: Show/Hide Sidebar on ⌃⌘S beside the split view's own item.
    @Test func showSidebarIsTheSystems() {
        #expect(ShortcutCommand.systemOnPad.contains(.toggleSidebar))
        #expect(Self.system[ShortcutCommand.toggleSidebar.defaultChord!] != nil)
    }

    /// The app runs the iPad's shortcuts itself from the key presses (ShellUI `PadKeyMonitor`): among them the Pane
    /// menu's ⌥⌘ arrows, which the system's menu bar showed enabled and never ran. Show Sidebar stays the system's.
    @Test func padShortcutsHaveEveryMenuShortcut() {
        let list = ShortcutCommand.padShortcuts { $0.defaultChord }
        let s = Dictionary(uniqueKeysWithValues: list.map { ($0.command, $0.chord) })
        #expect(s.count == list.count, "one shortcut per command")
        #expect(s[.focusLeft] == KeyChord(.leftArrow, [.option, .command]))
        #expect(s[.focusRight] == KeyChord(.rightArrow, [.option, .command]))
        #expect(s[.focusUp] == KeyChord(.upArrow, [.option, .command]))
        #expect(s[.focusDown] == KeyChord(.downArrow, [.option, .command]))
        #expect(s[.swapLeft] == KeyChord(.leftArrow, [.option, .shift, .command]))
        #expect(s[.goBack] == KeyChord(.leftArrow, [.control, .command]))
        #expect(s[.toggleMaximize] == KeyChord(.return, [.shift, .command]))
        #expect(s[.toggleInspector] == KeyChord("i", [.control, .command]))
        #expect(s[.settings] == KeyChord(",", [.command]))
        #expect(s[.toggleSidebar] == nil, "the system's item")
        for (c, chord) in Self.padCommands { #expect(s[c] == chord, "\(c)") }
    }

    /// A shortcut changed in Settings › Shortcuts is the one that runs; one removed has none.
    @Test func padShortcutsFollowTheUsersChords() {
        let custom: [ShortcutCommand: KeyChord?] = [.focusLeft: KeyChord("h", [.control, .option]), .splitRight: nil]
        let s = Dictionary(uniqueKeysWithValues: ShortcutCommand.padShortcuts { c in custom[c] ?? c.defaultChord }.map { ($0.command, $0.chord) })
        #expect(s[.focusLeft] == KeyChord("h", [.control, .option]))
        #expect(s[.splitRight] == nil)
        #expect(s[.splitDown] == KeyChord("d", [.shift, .command]))
        let pressed = { (chord: KeyChord) in ShortcutCommand.padShortcut(chord) { c in custom[c] ?? c.defaultChord } }
        #expect(pressed(KeyChord("h", [.control, .option])) == .focusLeft)
        #expect(pressed(KeyChord(.leftArrow, [.option, .command])) == nil, "the old chord runs nothing")
        #expect(pressed(KeyChord("d", [.command])) == nil, "a removed shortcut runs nothing")
    }

    /// View › Increase, Decrease and Reset Text Size on the iPad, with the Mac's keys: ⌘=, ⌘−, ⌘0, and for Increase
    /// also ⇧⌘= and ⌘+ while it keeps ⌘= (the Mac's key monitor takes them too). A key as the iPad reports it: its
    /// HID usage, what it types without modifiers (unshifted in the simulator), the modifiers held.
    @Test func textSizeHasTheMacsKeys() throws {
        let s = Dictionary(uniqueKeysWithValues: ShortcutCommand.padShortcuts { $0.defaultChord }.map { ($0.command, $0.chord) })
        #expect(s[.increasePaneTextSize] == KeyChord("=", [.command]))
        #expect(s[.decreasePaneTextSize] == KeyChord("-", [.command]))
        #expect(s[.resetPaneTextSize] == KeyChord("0", [.command]))
        let pressed = { (usage: Int, typed: String, modifiers: KeyChord.Modifiers) throws -> ShortcutCommand? in
            let chord = try #require(KeyChord(hidUsage: usage, characters: typed, modifiers: modifiers))
            return ShortcutCommand.padShortcut(chord) { $0.defaultChord }
        }
        #expect(try pressed(0x2E, "=", [.command]) == .increasePaneTextSize, "⌘=")
        #expect(try pressed(0x2E, "=", [.shift, .command]) == .increasePaneTextSize, "⇧⌘=: ⌘+ where + is ⇧=")
        #expect(try pressed(0x57, "+", [.command]) == .increasePaneTextSize, "⌘+ on a key of its own")
        #expect(try pressed(0x2D, "-", [.command]) == .decreasePaneTextSize, "⌘−")
        #expect(try pressed(0x27, "0", [.command]) == .resetPaneTextSize, "⌘0")
        // Increase on a shortcut of the user's: only that one runs it.
        let custom = { (c: ShortcutCommand) in c == .increasePaneTextSize ? KeyChord("i", [.option, .command]) : c.defaultChord }
        #expect(ShortcutCommand.padShortcut(KeyChord("i", [.option, .command]), custom) == .increasePaneTextSize)
        #expect(ShortcutCommand.padShortcut(KeyChord("=", [.shift, .command]), custom) == nil)
        #expect(ShortcutCommand.padShortcut(KeyChord("+", [.command]), custom) == nil)
        #expect(ShortcutCommand.padShortcut(KeyChord("=", [.command]), custom) == nil)
    }

    /// USB HID usages of the named keys (iPadOS `UIKeyboardHIDUsage`).
    static let usages: [KeyChord.Special: Int] = [
        .upArrow: 0x52, .downArrow: 0x51, .leftArrow: 0x50, .rightArrow: 0x4F, .escape: 0x29, .delete: 0x2A,
        .deleteForward: 0x4C, .home: 0x4A, .end: 0x4D, .pageUp: 0x4B, .pageDown: 0x4E, .tab: 0x2B, .space: 0x2C,
        .return: 0x28, .f2: 0x3B,
    ]

    @Test func namedKeysByHIDUsage() {
        for s in KeyChord.Special.allCases {
            #expect(Self.usages[s].flatMap(KeyChord.Special.init(hidUsage:)) == s, "\(s)")
        }
        #expect(KeyChord.Special(hidUsage: 0x58) == .return, "the keypad's Enter")
        #expect(KeyChord.Special(hidUsage: 0x04) == nil, "A")
    }

    /// A key pressed (its HID usage, what it types without modifiers, the modifiers held) is its shortcut's chord:
    /// every shortcut of the iPad's menu bar runs from its keys.
    @Test func everyShortcutRunsFromItsKeys() throws {
        for (c, chord) in ShortcutCommand.padShortcuts({ $0.defaultChord }) {
            let usage = chord.special.flatMap { Self.usages[$0] } ?? 0x04
            let typed = chord.special == nil ? chord.key : "UIKeyInput"
            let pressed = try #require(KeyChord(hidUsage: usage, characters: typed, modifiers: chord.modifiers), "\(c)")
            #expect(ShortcutCommand.padShortcut(pressed) { $0.defaultChord } == c, "\(c) from \(chord.display)")
        }
        // ⌥⌘→ as UIKit reports it; ⇧⌘D with the letter as typed.
        #expect(ShortcutCommand.padShortcut(KeyChord(hidUsage: 0x4F, characters: "UIKeyInputRightArrow", modifiers: [.option, .command])!) { $0.defaultChord } == .focusRight)
        #expect(ShortcutCommand.padShortcut(KeyChord(hidUsage: 0x07, characters: "D", modifiers: [.shift, .command])!) { $0.defaultChord } == .splitDown)
        // A modifier alone types nothing; ⌘A is the system's Select All.
        #expect(KeyChord(hidUsage: 0xE3, characters: "", modifiers: [.command]) == nil)
        #expect(ShortcutCommand.padShortcut(KeyChord(hidUsage: 0x04, characters: "a", modifiers: [.command])!) { $0.defaultChord } == nil)
    }
}
