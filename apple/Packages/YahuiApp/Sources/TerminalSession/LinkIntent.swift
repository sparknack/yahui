import Foundation

/// What the user asked to do with a link of a terminal view.
public enum LinkIntent: Equatable, Sendable {
    /// Open it (a ⌘-click, the menu's Open Link, Open File or Open Through Forward).
    case open
    /// Copy its address (the menu's Copy Link Address).
    case copy
    /// Its menu at this point of the view (points from the top left); the view draws the menu.
    case menu(CGPoint)
}

/// A surface's link and what to do with it, on the main actor. Set on a surface by its session
/// (`TerminalSurface.setLinkHandler`).
public typealias TerminalLinkHandler = @MainActor (TerminalLinkHit, LinkIntent) -> Void

/// The text a surface's link stands for before it is opened, on the main actor: what opening it
/// would open (a plain link the terminal wrapped is its whole text). Set on a surface by its session
/// (`TerminalSurface.setLinkResolver`).
public typealias TerminalLinkResolver = @MainActor (TerminalLinkHit) async -> String
