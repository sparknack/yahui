import TerminalSession

/// The link a terminal's link menu is built for (the Mac's right-click menu, the touch link menu): the
/// hit under the click or the press, the text it stands for (its session's resolution's answer: a plain
/// link the terminal wrapped is its whole text), which the menu shows, and that resolution (nil: the view
/// has no session; the text is the row's). The menu's actions carry it (`TerminalSurfaceHosting.onLink`).
public struct TerminalMenuLink: Equatable, Sendable {
    public let hit: TerminalLinkHit
    public let text: String
    public let resolution: TerminalLinkResolution?

    public init(hit: TerminalLinkHit, text: String, resolution: TerminalLinkResolution? = nil) {
        self.hit = hit
        self.text = text
        self.resolution = resolution
    }
}

/// When a Mac terminal's right-click menu opens. Its link items are those of what opening or copying
/// the link uses, and a menu is never changed while it is open, so over a link it opens once the
/// session resolved the link (`TerminalLinkResolution`: at once when there is nothing to read, else
/// within its own deadline). Away from a link, or without a resolver (no session), it opens at once
/// with the row's text. A newer right click replaces the request waited for, and a cancel (a click, a
/// key press or a scroll, the view leaving its window, unbound or hidden) drops it: their answers
/// open nothing.
public struct LinkMenuWait: Equatable, Sendable {
    public enum Step: Equatable, Sendable {
        /// Open the menu now, for this link (nil: no link under the click).
        case open(TerminalMenuLink?)
        /// Resolve `hit`; the answer for `request` opens the menu (`answered`).
        case resolve(TerminalLinkHit, request: Int)
    }

    private struct Pending: Equatable, Sendable {
        let request: Int
        let hit: TerminalLinkHit
    }

    private var pending: Pending?
    private var requests = 0

    public init() {}

    /// A menu waits for its link's answer.
    public var isWaiting: Bool { pending != nil }

    /// A right click that opens the menu, on `hit` (nil: no link under it); `resolves`: the view has a resolver.
    public mutating func click(_ hit: TerminalLinkHit?, resolves: Bool) -> Step {
        pending = nil
        guard let hit, resolves else { return .open(hit.map { TerminalMenuLink(hit: $0, text: $0.text) }) }
        requests += 1
        pending = Pending(request: requests, hit: hit)
        return .resolve(hit, request: requests)
    }

    /// The session's answer for `request`: the link to open the menu for, or nil when that request was
    /// replaced or cancelled.
    public mutating func answered(_ request: Int, text: String) -> TerminalMenuLink? {
        guard let p = pending, p.request == request else { return nil }
        pending = nil
        return TerminalMenuLink(hit: p.hit, text: text)
    }

    /// The menu waited for opens nothing.
    public mutating func cancel() {
        pending = nil
    }
}
