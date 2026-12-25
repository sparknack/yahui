import Foundation
import Observation

/// A keyboard shortcut: one key and modifiers. `key` is one lowercase
/// character or a `Special` name. Foundation only (MacUI maps it to
/// SwiftUI's `KeyboardShortcut`).
public struct KeyChord: Hashable, Codable, Sendable {
    public struct Modifiers: OptionSet, Hashable, Codable, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let control = Modifiers(rawValue: 1 << 0)
        public static let option = Modifiers(rawValue: 1 << 1)
        public static let shift = Modifiers(rawValue: 1 << 2)
        public static let command = Modifiers(rawValue: 1 << 3)
    }

    public enum Special: String, CaseIterable, Sendable {
        case upArrow, downArrow, leftArrow, rightArrow, escape, delete, deleteForward
        case home, end, pageUp, pageDown, tab, space, `return`, f2

        public var glyph: String {
            switch self {
            case .upArrow: "↑"
            case .downArrow: "↓"
            case .leftArrow: "←"
            case .rightArrow: "→"
            case .escape: "⎋"
            case .delete: "⌫"
            case .deleteForward: "⌦"
            case .home: "↖"
            case .end: "↘"
            case .pageUp: "⇞"
            case .pageDown: "⇟"
            case .tab: "⇥"
            case .space: "Space"
            case .return: "↩"
            case .f2: "F2"
            }
        }

        /// macOS virtual key codes (Carbon `kVK_*`).
        public init?(keyCode: UInt16) {
            switch keyCode {
            case 126: self = .upArrow
            case 125: self = .downArrow
            case 123: self = .leftArrow
            case 124: self = .rightArrow
            case 53: self = .escape
            case 51: self = .delete
            case 117: self = .deleteForward
            case 115: self = .home
            case 119: self = .end
            case 116: self = .pageUp
            case 121: self = .pageDown
            case 48: self = .tab
            case 49: self = .space
            case 36, 76: self = .return
            case 120: self = .f2
            default: return nil
            }
        }
    }

    public let key: String
    public let modifiers: Modifiers

    public init(_ key: String, _ modifiers: Modifiers = []) {
        self.key = Special(rawValue: key) == nil ? key.lowercased() : key
        self.modifiers = modifiers
    }

    public init(_ special: Special, _ modifiers: Modifiers = []) { self.init(special.rawValue, modifiers) }

    public var special: Special? { Special(rawValue: key) }

    /// Menu glyphs in Apple's order: ⌃⌥⇧⌘ then the key.
    public var display: String {
        var text = ""
        if modifiers.contains(.control) { text += "⌃" }
        if modifiers.contains(.option) { text += "⌥" }
        if modifiers.contains(.shift) { text += "⇧" }
        if modifiers.contains(.command) { text += "⌘" }
        return text + (special?.glyph ?? key.uppercased())
    }

    /// `display` and its shorter forms for a narrow place, widest first: the full chord, then without ⌃, then also
    /// without ⇧, then also without ⌥. ⌘ and the key always stay.
    public var compactDisplays: [String] {
        let glyphs: [(Modifiers, String)] = [(.control, "⌃"), (.option, "⌥"), (.shift, "⇧"), (.command, "⌘")]
        let tail = special?.glyph ?? key.uppercased()
        var kept = modifiers
        var forms = [display]
        for drop in [Modifiers.control, .shift, .option] where kept.contains(drop) {
            kept.remove(drop)
            forms.append(glyphs.filter { kept.contains($0.0) }.map(\.1).joined() + tail)
        }
        return forms
    }

    /// A shortcut a user may record: it needs ⌘, ⌃ or ⌥ unless it is a function key
    /// (a bare or ⇧-only key would steal typing). ⌥ alone is allowed
    /// (⌥/ for a split): a bound ⌥ chord runs its command wherever the keyboard
    /// is, the composer and terminals included, and types nothing
    /// (`ShortcutAliases`); unbound ⌥ chords keep typing (composer) or go to the
    /// program as Meta (terminal).
    public var recordable: Bool { !modifiers.isDisjoint(with: [.command, .control, .option]) || special == .f2 }

    /// A chord AppKit's menus do not reliably take from a focused text view,
    /// web view or terminal (⌥ without ⌘): the app's key monitor runs it.
    public var runsBeforeViews: Bool { modifiers.contains(.option) && !modifiers.contains(.command) }

    /// Keys a focused terminal consumes (interrupt, word and line jumps).
    public static let terminalReserved: Set<KeyChord> = [
        KeyChord("c", [.control]),
        KeyChord(.leftArrow, [.option]), KeyChord(.rightArrow, [.option]),
        KeyChord(.leftArrow, [.command]), KeyChord(.rightArrow, [.command])
    ]

    public var isTerminalReserved: Bool { Self.terminalReserved.contains(self) }

    /// Keys of macOS's own app and window menu items (Quit, Hide, Hide
    /// Others, Minimize): a command of the app must not take them.
    public static let systemReserved: Set<KeyChord> = [
        KeyChord("q", [.command]), KeyChord("h", [.command]), KeyChord("h", [.option, .command]), KeyChord("m", [.command])
    ]

    public var isSystemReserved: Bool { Self.systemReserved.contains(self) }
}

extension KeyChord {
    /// The chord of a key pressed on a hardware keyboard (iPadOS `UIKey`): a named key by its USB HID usage,
    /// any other by what it types without modifiers; nil for a key that types nothing (a modifier alone).
    public init?(hidUsage: Int, characters: String, modifiers: Modifiers) {
        if let s = Special(hidUsage: hidUsage) { self.init(s, modifiers); return }
        guard !characters.isEmpty else { return nil }
        self.init(characters, modifiers)
    }
}

extension KeyChord.Special {
    /// USB HID keyboard usages (iPadOS `UIKeyboardHIDUsage`).
    public init?(hidUsage: Int) {
        switch hidUsage {
        case 0x52: self = .upArrow
        case 0x51: self = .downArrow
        case 0x50: self = .leftArrow
        case 0x4F: self = .rightArrow
        case 0x29: self = .escape
        case 0x2A: self = .delete
        case 0x4C: self = .deleteForward
        case 0x4A: self = .home
        case 0x4D: self = .end
        case 0x4B: self = .pageUp
        case 0x4E: self = .pageDown
        case 0x2B: self = .tab
        case 0x2C: self = .space
        case 0x28, 0x58: self = .return
        case 0x3B: self = .f2
        default: return nil
        }
    }
}

/// What a key press does to a Settings › Shortcuts field that is recording:
/// every press is the field's (no menu item or app shortcut sees it).
public enum ShortcutRecordingOutcome: Equatable, Sendable {
    /// The pressed chord becomes the binding (if the registry allows it).
    case record(KeyChord)
    /// Delete: no shortcut.
    case clear
    /// Escape: recording ends, the binding stays.
    case cancel
    /// A key that makes no chord: recording goes on.
    case ignore

    public init(_ chord: KeyChord?) {
        guard let chord else { self = .ignore; return }
        if chord.modifiers.isEmpty, chord.special == .escape { self = .cancel; return }
        if chord.modifiers.isEmpty, chord.special == .delete || chord.special == .deleteForward { self = .clear; return }
        self = .record(chord)
    }
}

/// The menu a command lives in.
public enum MenuGroup: String, CaseIterable, Sendable {
    case app, file, workspace, tab, pane, view, window
}

/// Every product command with a menu entry: the menu
/// bar, the context menus and Settings › Shortcuts all read this one list.
public enum ShortcutCommand: String, CaseIterable, Codable, Sendable {
    // File
    case newWorkspace, newTab, newWorktree, openWorktree, closeTab, closePane, closeWindow
    // Workspace
    case renameWorkspace, moveWorkspaceUp, moveWorkspaceDown, copyPath, revealInFinder, removeWorktree, closeWorkspace
    // Tab
    case renameTab, moveTabLeft, moveTabRight, toggleMuteTab, closeOtherTabs
    // Pane
    case splitRight, splitDown, renamePane, toggleMaximize
    case focusLeft, focusRight, focusUp, focusDown, swapLeft, swapRight, swapUp, swapDown
    case copyHerdrAddress, copyWorkingDirectory, toggleChatTerminal, toggleComposer, toggleMutePane
    // View
    case search, toggleSidebar, toggleInspector, goBack, goForward
    case increasePaneTextSize, decreasePaneTextSize, resetPaneTextSize
    // Window
    case nextTab, previousTab, nextWorkspace, previousWorkspace
    case tab1, tab2, tab3, tab4, tab5, tab6, tab7, tab8, tab9
    case workspace1, workspace2, workspace3, workspace4, workspace5, workspace6, workspace7, workspace8, workspace9
    case networkDebug
    // App
    case settings

    public var menu: MenuGroup {
        switch self {
        case .newWorkspace, .newTab, .newWorktree, .openWorktree, .closeTab, .closePane, .closeWindow: .file
        case .renameWorkspace, .moveWorkspaceUp, .moveWorkspaceDown, .copyPath, .revealInFinder, .removeWorktree, .closeWorkspace: .workspace
        case .renameTab, .moveTabLeft, .moveTabRight, .toggleMuteTab, .closeOtherTabs: .tab
        case .splitRight, .splitDown, .renamePane, .toggleMaximize, .focusLeft, .focusRight, .focusUp, .focusDown,
             .swapLeft, .swapRight, .swapUp, .swapDown, .copyHerdrAddress, .copyWorkingDirectory, .toggleChatTerminal, .toggleComposer,
             .toggleMutePane: .pane
        case .search, .toggleSidebar, .toggleInspector, .goBack, .goForward,
             .increasePaneTextSize, .decreasePaneTextSize, .resetPaneTextSize: .view
        case .settings: .app
        default: .window
        }
    }

    /// The menu title (dynamic titles such as Show/Hide Sidebar are the menu's own).
    public var title: String { L10n.t("command.\(rawValue)") }

    /// The 1-based index of Tab N / Workspace N.
    public var number: Int? {
        let raw = rawValue
        for prefix in ["tab", "workspace"] where raw.hasPrefix(prefix) {
            if let n = Int(raw.dropFirst(prefix.count)) { return n }
        }
        return nil
    }

    public static func tab(_ n: Int) -> ShortcutCommand? { ShortcutCommand(rawValue: "tab\(n)") }
    public static func workspace(_ n: Int) -> ShortcutCommand? { ShortcutCommand(rawValue: "workspace\(n)") }

    /// The default shortcut, following macOS conventions.
    public var defaultChord: KeyChord? {
        switch self {
        case .newWorkspace: KeyChord("n", [.command])
        case .newTab: KeyChord("t", [.command])
        case .newWorktree: KeyChord("n", [.option, .command])
        case .openWorktree: KeyChord("o", [.option, .command])
        case .closeTab: KeyChord("w", [.command])
        case .closePane: KeyChord("w", [.shift, .command])
        case .closeWindow: KeyChord("w", [.control, .option, .command])
        case .renameWorkspace: KeyChord(.f2, [.shift])
        case .renameTab: KeyChord(.f2)
        case .renamePane: KeyChord(.f2, [.option])
        case .splitRight: KeyChord("d", [.command])
        case .splitDown: KeyChord("d", [.shift, .command])
        case .toggleMaximize: KeyChord(.return, [.shift, .command])
        case .focusLeft: KeyChord(.leftArrow, [.option, .command])
        case .focusRight: KeyChord(.rightArrow, [.option, .command])
        case .focusUp: KeyChord(.upArrow, [.option, .command])
        case .focusDown: KeyChord(.downArrow, [.option, .command])
        case .swapLeft: KeyChord(.leftArrow, [.option, .shift, .command])
        case .swapRight: KeyChord(.rightArrow, [.option, .shift, .command])
        case .swapUp: KeyChord(.upArrow, [.option, .shift, .command])
        case .swapDown: KeyChord(.downArrow, [.option, .shift, .command])
        case .nextTab: KeyChord("]", [.shift, .command])
        case .previousTab: KeyChord("[", [.shift, .command])
        case .nextWorkspace: KeyChord("]", [.option, .command])
        case .previousWorkspace: KeyChord("[", [.option, .command])
        case .search: KeyChord("f", [.shift, .command])
        case .toggleSidebar: KeyChord("s", [.control, .command])
        case .toggleInspector: KeyChord("i", [.control, .command])
        case .toggleChatTerminal: KeyChord("t", [.control, .command])
        // E for editor, next to ⌃⌘T: no command, alias or macOS menu has it.
        case .toggleComposer: KeyChord("e", [.control, .command])
        // M for mute; ⇧ widens it from the pane to the tab.
        case .toggleMutePane: KeyChord("m", [.control, .command])
        case .toggleMuteTab: KeyChord("m", [.control, .shift, .command])
        // ⌘C copies a selection; ⇧ copies where the pane is instead.
        case .copyHerdrAddress: KeyChord("c", [.shift, .command])
        case .goBack: KeyChord(.leftArrow, [.control, .command])
        case .goForward: KeyChord(.rightArrow, [.control, .command])
        case .increasePaneTextSize: KeyChord("=", [.command])
        case .decreasePaneTextSize: KeyChord("-", [.command])
        case .resetPaneTextSize: KeyChord("0", [.command])
        case .settings: KeyChord(",", [.command])
        case .networkDebug: KeyChord("n", [.option, .shift, .command])
        default:
            if let n = number, rawValue.hasPrefix("tab") { KeyChord("\(n)", [.command]) }
            else if let n = number { KeyChord("\(n)", [.control]) }
            else { nil }
        }
    }

    /// Commands the iPad's menu bar leaves to the system, which already has an
    /// item for them on the same shortcut: Show Sidebar (⌃⌘S) is the split
    /// view's own. UIKit raises an exception when two items share a shortcut.
    public static let systemOnPad: Set<ShortcutCommand> = [.toggleSidebar]

    /// The iPad's shortcuts, on the user's chords (`chord`): every command with one except those left to the
    /// system. Its menu bar shows them; the app runs them itself from the key presses (ShellUI `PadKeyMonitor`).
    public static func padShortcuts(_ chord: (ShortcutCommand) -> KeyChord?) -> [(command: ShortcutCommand, chord: KeyChord)] {
        allCases.compactMap { c in
            guard !systemOnPad.contains(c), let k = chord(c) else { return nil }
            return (c, k)
        }
    }

    /// The iPad shortcut `pressed` is, on the user's chords (`chord`), matched as the Mac's key monitor does
    /// (`isRun(by:shortcut:)`).
    public static func padShortcut(_ pressed: KeyChord, _ chord: (ShortcutCommand) -> KeyChord?) -> ShortcutCommand? {
        padShortcuts(chord).first { $0.command.isRun(by: pressed, shortcut: $0.chord) }?.command
    }

    /// Whether a key pressed as `pressed` runs this command, whose shortcut is `shortcut` (the user's): the
    /// shortcut itself, or, while Increase Text Size keeps its default, one of its other keys (`aliases`: ⇧⌘= and
    /// ⌘+, what ⌘+ is on keyboard layouts with + on a shifted key and with + on a key of its own).
    public func isRun(by pressed: KeyChord, shortcut: KeyChord?) -> Bool {
        shortcut == pressed || (self == .increasePaneTextSize && shortcut == defaultChord && aliases.contains(pressed))
    }

    /// Extra fixed shortcuts handled outside the menu (⌃⇥ / ⌃⇧⇥ for tabs).
    public var aliases: [KeyChord] {
        switch self {
        case .nextTab: [KeyChord(.tab, [.control])]
        case .previousTab: [KeyChord(.tab, [.control, .shift])]
        case .increasePaneTextSize: [KeyChord("=", [.command, .shift]), KeyChord("+", [.command])]
        default: []
        }
    }
}

/// The shortcut registry: defaults plus the user's changes (persisted),
/// conflicts, Restore Defaults and undo snapshots for Settings › Shortcuts.
@MainActor @Observable public final class ShortcutStore {
    /// User changes: a chord, or nil for "no shortcut".
    public private(set) var overrides: [ShortcutCommand: KeyChord?] = [:]
    @ObservationIgnored private let storage: PreferenceStorage

    struct Saved: Codable { var entries: [String: KeyChord?] }

    public init(storage: PreferenceStorage) {
        self.storage = storage
        if let s = storage.load(Saved.self, forKey: PreferenceKey.shortcuts) {
            for (k, v) in s.entries { if let c = ShortcutCommand(rawValue: k) { overrides[c] = v } }
        }
    }

    public func chord(_ command: ShortcutCommand) -> KeyChord? {
        if let o = overrides[command] { return o }
        return command.defaultChord
    }

    /// ⌥ held inverts Settings › Agents for a create, unless ⌥ is part of `pressed`, the key that
    /// runs the create, and that key is a command's shortcut (⌥/ for Split Down). ⌥ added to a
    /// create's own shortcut (⌥⌘T, which no command has) is the inversion. `pressed`: nil for a click.
    public func optionInvertsAgentChoice(optionHeld: Bool, pressed: KeyChord?) -> Bool {
        guard optionHeld else { return false }
        guard let pressed, pressed.modifiers.contains(.option) else { return true }
        return !ShortcutCommand.allCases.contains { chord($0) == pressed }
    }

    /// The command already using `chord`, other than `command`.
    public func conflict(_ chord: KeyChord, for command: ShortcutCommand) -> ShortcutCommand? {
        ShortcutCommand.allCases.first { $0 != command && (self.chord($0) == chord || $0.aliases.contains(chord)) }
    }

    public enum AssignResult: Equatable, Sendable {
        case assigned
        /// Another command has it: confirm "Move ⌘D to Split Right?" and assign with `moving: true`.
        case conflict(ShortcutCommand)
        /// Recorded, with a warning: a focused terminal consumes it, so it works
        /// only outside terminal panes (settings-shortcuts).
        case assignedReserved
        /// Needs ⌘, ⌃ or ⌥.
        case notRecordable
        /// macOS's own menu uses it (⌘Q, ⌘H, ⌥⌘H, ⌘M).
        case systemReserved
    }

    /// Sets a command's shortcut (nil: none). With `moving`, the command
    /// that had the chord loses it.
    @discardableResult
    public func assign(_ chord: KeyChord?, to command: ShortcutCommand, moving: Bool = false) -> AssignResult {
        if let chord {
            if !chord.recordable && !chord.isTerminalReserved { return .notRecordable }
            if chord.isSystemReserved { return .systemReserved }
            if let other = conflict(chord, for: command) {
                guard moving, !other.aliases.contains(chord) else { return .conflict(other) }
                overrides[other] = .some(nil)
            }
        }
        overrides[command] = .some(chord)
        if chord == command.defaultChord { overrides[command] = nil }
        save()
        return chord?.isTerminalReserved == true ? .assignedReserved : .assigned
    }

    /// Back to the command's default shortcut (the row's ↺); the default's
    /// holder elsewhere is not touched (Restore Defaults resets everything).
    public func reset(_ command: ShortcutCommand) {
        overrides[command] = nil
        save()
    }

    /// The row differs from its default (shows ↺).
    public func isCustomized(_ command: ShortcutCommand) -> Bool { overrides[command] != nil }

    /// Another command sharing this command's shortcut (the row's inline warning).
    public func conflict(for command: ShortcutCommand) -> ShortcutCommand? {
        guard let c = chord(command) else { return nil }
        return conflict(c, for: command)
    }

    public func restoreDefaults() {
        overrides = [:]
        save()
    }

    /// For undo (⌘Z in Settings): the state before a change.
    public var snapshot: [ShortcutCommand: KeyChord?] { overrides }

    public func restore(_ snapshot: [ShortcutCommand: KeyChord?]) {
        overrides = snapshot
        save()
    }

    /// Every pair of commands sharing a chord (should be empty).
    public func conflicts() -> [(ShortcutCommand, ShortcutCommand)] {
        var seen: [KeyChord: ShortcutCommand] = [:]
        var out: [(ShortcutCommand, ShortcutCommand)] = []
        for c in ShortcutCommand.allCases {
            for k in [chord(c)].compactMap({ $0 }) + c.aliases {
                if let o = seen[k] { out.append((o, c)) } else { seen[k] = c }
            }
        }
        return out
    }

    private func save() {
        var entries: [String: KeyChord?] = [:]
        for (k, v) in overrides { entries[k.rawValue] = v }
        storage.save(Saved(entries: entries), forKey: PreferenceKey.shortcuts)
    }
}

extension ShortcutCommand {
    /// The creates whose shortcut with ⌥ added inverts Settings › Agents for once (a choice when it
    /// is Shell, a shell when it is Choose Agent), unless a command has that ⌥ chord itself.
    public static let invertsAgentChoice: [ShortcutCommand] = [.newTab, .splitRight, .splitDown, .newWorkspace]

    /// Commands whose shortcut the app's key monitor runs and takes whatever its modifiers, so
    /// the key never travels on: Back and Forward. Offered to the menu bar, the key ran the
    /// command (which moves the keyboard to another pane) and also went on to a view that does
    /// not take it, and macOS played its alert sound.
    public static let runFromKeyMonitor: Set<ShortcutCommand> = [
        .goBack, .goForward, .increasePaneTextSize, .decreasePaneTextSize, .resetPaneTextSize,
        // Search opens and closes wherever the keyboard is, its own field included.
        .search
    ]
}
