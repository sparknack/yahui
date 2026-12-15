import TerminalSession

/// The target a touch link menu shows (its title, and the text its items stand for): the pressed
/// row's link at once, then what its session resolved it to (a plain link the terminal wrapped is
/// its whole text) while the menu is still shown for that link. An answer that comes after the menu
/// went away, or after a menu opened on another link, changes nothing.
public struct LinkMenuText: Equatable, Sendable {
    /// The link whose menu is shown or being lifted (its cells are the preview); nil: none.
    public private(set) var hit: TerminalLinkHit?
    /// What the menu shows for it.
    public private(set) var text: String?

    public init() {}

    /// A menu opened on `hit`: its row's text.
    public mutating func open(_ hit: TerminalLinkHit) {
        self.hit = hit
        text = hit.text
    }

    /// The session's answer for `hit`: true when the menu shown changes (it is still `hit`'s and the
    /// answer is another text).
    public mutating func resolved(_ answer: String, for hit: TerminalLinkHit) -> Bool {
        guard self.hit == hit, answer != text else { return false }
        text = answer
        return true
    }

    /// The menu went away.
    public mutating func close() {
        hit = nil
        text = nil
    }

    /// What the menu of `hit` shows: the answer when it came for this menu, else the row's text.
    public func text(for hit: TerminalLinkHit) -> String {
        self.hit == hit ? text ?? hit.text : hit.text
    }
}
