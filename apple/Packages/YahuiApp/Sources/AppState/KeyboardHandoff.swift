import Foundation

// The keyboard across a pane's switch between its terminal and its chat. A pane opens
// as a terminal; once Yahui recognises the agent in it, the pane shows the chat. If the keyboard was in
// THAT pane's terminal, it moves to the chat's composer (caret in it, typing goes there at once); if it
// was anywhere else (another pane, the sidebar, a text field, another window, the file viewer), it stays.
// The same for a manual terminal → chat switch, and chat → terminal moves it to the terminal.
//
// Keys: what was typed before the switch went to the terminal (it is not replayed into the composer);
// what arrives after it goes to the composer (the page takes a key that finds nothing focused into the
// composer, so the moment between the terminal leaving and the composer's focus loses nothing).
// iPhone: the software keyboard is never raised by the switch itself; when it was up for that pane's
// terminal it stays up, now for the composer. iPad with a hardware keyboard: as on the Mac.

/// Which pane's terminal or chat held the keyboard last, and whether it still does.
@MainActor public enum KeyboardHandoff {
    public struct Mark: Equatable, Sendable {
        public var id: String
        public var held: Bool
        public var at: Date
    }

    /// The terminal that holds (or last held) the keyboard.
    public private(set) static var terminal: Mark?
    /// The chat page (its pane key, `machine/pane`) that holds (or last held) the keyboard.
    public private(set) static var chat: Mark?

    /// A view that was removed while it held the keyboard released it this long ago at most: the switch's
    /// own removal (the view of the other mode appears in the same update).
    public nonisolated static let removalWindow: TimeInterval = 1.5

    public static func terminalFocus(_ terminalId: String, _ focused: Bool, now: Date = Date()) {
        terminal = Mark(id: terminalId, held: focused, at: now)
        if focused, chat?.held == true { chat?.held = false }
    }

    public static func chatFocus(_ paneKey: String, _ focused: Bool, now: Date = Date()) {
        chat = Mark(id: paneKey, held: focused, at: now)
        if focused, terminal?.held == true { terminal?.held = false }
    }

    /// After the pane switched to its chat: whether the keyboard goes to its composer. `terminalId`: the
    /// pane's terminal; `nothingHoldsNow`: no other view holds the keyboard now (the window's first
    /// responder is the window itself, or the iPhone's keyboard is down for anything else).
    public static func toComposer(terminalId: String?, nothingHoldsNow: Bool, now: Date = Date()) -> Bool {
        decide(last: terminal, id: terminalId, nothingHoldsNow: nothingHoldsNow, now: now)
    }

    /// After the pane switched to its terminal: whether the keyboard goes to the terminal.
    public static func toTerminal(paneKey: String, nothingHoldsNow: Bool, now: Date = Date()) -> Bool {
        decide(last: chat, id: paneKey, nothingHoldsNow: nothingHoldsNow, now: now)
    }

    /// The rule: the switched pane's other view held the keyboard (still, or lost it by being removed just
    /// now), and nothing else took it since.
    public nonisolated static func decide(last: Mark?, id: String?, nothingHoldsNow: Bool, now: Date,
                                          window: TimeInterval = removalWindow) -> Bool {
        guard let last, let id, last.id == id, nothingHoldsNow else { return false }
        return last.held || now.timeIntervalSince(last.at) <= window
    }

    /// For tests.
    public static func reset() { terminal = nil; chat = nil }
}

// The keyboard follows the focused pane (after a split by shortcut the new pane was
// drawn focused while typing still went to the old one). Whatever moves the focused pane (a split, a new
// tab, Back / Forward, ⌥⌘arrows, a closed neighbour), its view takes the keyboard as soon as it is in the
// window: from nothing, or from another pane's view. Never from a text field, the sidebar or the viewer.

/// A view that holds a pane's keyboard: its terminal or its chat page.
@MainActor public protocol PaneKeyboardView: AnyObject {}

extension KeyboardHandoff {
    /// What holds the window's keyboard, seen from the focused pane's view.
    public enum Holder: Sendable, Equatable {
        /// The window itself (or nothing).
        case nothing
        /// The focused pane's own view.
        case thisPane
        /// Another pane's terminal or chat page.
        case otherPane
        /// A text field, the sidebar, the viewer, another window's view.
        case elsewhere
    }

    /// Whether the focused pane's view takes the keyboard from `holder`.
    public nonisolated static func focusedPaneTakes(from holder: Holder) -> Bool {
        holder == .nothing || holder == .otherPane
    }
}
