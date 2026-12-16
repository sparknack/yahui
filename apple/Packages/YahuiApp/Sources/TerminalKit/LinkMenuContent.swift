import TerminalSession

/// What a touch link menu is built for (`TerminalSurfaceView.linkMenu`), which shows nothing of the link before
/// its one resolution arrived. Known when the menu opens (`now`: without a resolver, no session, the row's text;
/// a resolution that reads nothing): the menu is the link's, titled with its text. On its way (`later`): the menu
/// holds one uncached deferred element, so the system shows its loading row; its provider (`provide`) completes
/// once with the link when the resolution arrives (a section titled with the resolved text, then its items). A
/// menu dismissed before the answer takes nothing from it.
public enum LinkMenuContent: Equatable, Sendable {
    case now(TerminalMenuLink)
    case later(TerminalLinkResolution)

    /// The menu of `hit`, resolved by `resolver` (one resolution per menu).
    @MainActor public init(_ hit: TerminalLinkHit, resolver: TerminalLinkResolver?) {
        guard let resolver else {
            self = .now(TerminalMenuLink(hit: hit, text: hit.text))
            return
        }
        let r = resolver(hit)
        if let text = r.now {
            self = .now(TerminalMenuLink(hit: hit, text: text, resolution: r))
        } else {
            self = .later(r)
        }
    }

    /// The deferred element's provider for a resolution on its way: `completion` gets the link once its text arrived.
    @MainActor public static func provide(_ resolution: TerminalLinkResolution, _ completion: @escaping @MainActor (TerminalMenuLink) -> Void) {
        Task { @MainActor in
            let text = await resolution.text
            completion(TerminalMenuLink(hit: resolution.hit, text: text, resolution: resolution))
        }
    }
}
