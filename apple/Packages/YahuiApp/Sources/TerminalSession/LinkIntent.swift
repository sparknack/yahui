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

/// A link's one resolution by its session (`TabTerminalSession.resolveLink`): the text the link stands for
/// (a plain link the terminal wrapped is its whole text), and the cells drawn under that text. Known at once
/// when finding it reads nothing (`now`: an OSC 8 hyperlink, a plain link that touches no row's edge, a view
/// that does not read), else once the terminal's two reads answer or their deadline passes (`text`; the hit's
/// own text when a read is refused or late). Nothing shows a link's text before its resolution arrived, and an
/// action on the link names the resolution it showed or waited for.
public struct TerminalLinkResolution: Equatable, Sendable {
    public let hit: TerminalLinkHit
    let found: Found

    enum Found: Equatable, Sendable {
        case now(LinkFound)
        case later(Task<LinkFound, Never>)
    }

    init(hit: TerminalLinkHit, found: Found) {
        self.hit = hit
        self.found = found
    }

    /// A resolution of a surface without a session's reads: `text`, known at once.
    public init(hit: TerminalLinkHit, text: String) {
        self.init(hit: hit, found: .now(LinkFound(joined: WrappedLink.Joined(link: text), cells: [])))
    }

    /// A resolution whose text `later` gives (tests).
    public init(hit: TerminalLinkHit, later: Task<String, Never>) {
        self.init(hit: hit, found: .later(Task { LinkFound(joined: WrappedLink.Joined(link: await later.value), cells: []) }))
    }

    /// The text, when it was known at once; nil while it is on its way.
    public var now: String? {
        if case .now(let f) = found { return f.joined.text }
        return nil
    }

    /// The text, once it arrived.
    public var text: String { get async { await value.joined.text } }

    var value: LinkFound {
        get async {
            switch found {
            case .now(let f): f
            case .later(let t): await t.value
            }
        }
    }
}

/// What a resolution found: the link's text around its hit, and the cells drawn under it (`WrappedLink.cells`):
/// the hit's when it was resolved, the rows around it when the reads answered.
struct LinkFound: Equatable, Sendable {
    let joined: WrappedLink.Joined
    let cells: [String?]
}

/// A surface's link acted on, on the main actor: its resolution (the one whose text was shown for it, or that
/// the action waited for; nil: none was made), the text shown for it (the pill's, a menu's; nil: nothing was
/// shown) and what to do with it. The text the resolution found is opened or copied while the cells under it
/// are still the ones it was read from, and when a text was shown, only if it is that text
/// (`TabTerminalSession.link`). → Whether it was opened or copied. Set on a surface by its session
/// (`TerminalSurface.setLinkHandler`).
public typealias TerminalLinkHandler = @MainActor (TerminalLinkHit, TerminalLinkResolution?, String?, LinkIntent) async -> Bool

/// A surface's link resolved, on the main actor (`TerminalLinkResolution`): what opening it would open. Set on
/// a surface by its session (`TerminalSurface.setLinkResolver`).
public typealias TerminalLinkResolver = @MainActor (TerminalLinkHit) -> TerminalLinkResolution
