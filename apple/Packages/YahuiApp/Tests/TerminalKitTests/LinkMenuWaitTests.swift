import TerminalSession
import Testing
@testable import TerminalKit

/// When a Mac terminal's right-click menu opens: away from a link or without a resolver at once with the
/// row's text; over a link once the session answered, for that click only.
@Suite("Link menu wait")
struct LinkMenuWaitTests {
    static let second = TerminalLinkHit(text: "aaaaaaaaaa/b/c.html", osc8: false, start: ViewportCell(col: 0, row: 3),
                                        end: ViewportCell(col: 18, row: 3))
    static let other = TerminalLinkHit(text: "https://example.com/b", osc8: false, start: ViewportCell(col: 4, row: 6),
                                       end: ViewportCell(col: 24, row: 6))
    static let whole = "https://example.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/b/c.html"

    @Test func noLinkOrNoResolverOpensAtOnceWithTheRowsText() {
        var w = LinkMenuWait()
        #expect(w.click(nil, resolves: true) == .open(nil) && !w.isWaiting, "not on a link")
        #expect(w.click(Self.second, resolves: false) == .open(TerminalMenuLink(hit: Self.second, text: Self.second.text)) && !w.isWaiting,
                "no session to ask")
    }

    @Test func overALinkTheAnswerOpensTheMenuOnce() {
        var w = LinkMenuWait()
        guard case .resolve(let hit, let request) = w.click(Self.second, resolves: true) else {
            Issue.record("the menu opened before the answer")
            return
        }
        #expect(hit == Self.second && w.isWaiting)
        let opened = w.answered(request, text: Self.whole)
        #expect(opened == TerminalMenuLink(hit: Self.second, text: Self.whole) && !w.isWaiting)
        let again = w.answered(request, text: Self.whole)
        #expect(again == nil, "one menu per click")
    }

    @Test func aNewerClickReplacesTheRequestWaitedFor() {
        var w = LinkMenuWait()
        guard case .resolve(_, let first) = w.click(Self.second, resolves: true),
              case .resolve(_, let second) = w.click(Self.other, resolves: true) else {
            Issue.record("a menu opened before its answer")
            return
        }
        let late = w.answered(first, text: Self.whole)
        #expect(late == nil && w.isWaiting, "the older answer opens nothing")
        let own = w.answered(second, text: Self.other.text)
        #expect(own == TerminalMenuLink(hit: Self.other, text: Self.other.text))

        // Also a click away from a link (its menu opens at once).
        guard case .resolve(_, let third) = w.click(Self.second, resolves: true) else {
            Issue.record("the menu opened before the answer")
            return
        }
        #expect(w.click(nil, resolves: true) == .open(nil))
        let replaced = w.answered(third, text: Self.whole)
        #expect(replaced == nil)
    }

    @Test func aCancelledRequestOpensNothing() {
        var w = LinkMenuWait()
        guard case .resolve(_, let request) = w.click(Self.second, resolves: true) else {
            Issue.record("the menu opened before the answer")
            return
        }
        w.cancel()
        let late = w.answered(request, text: Self.whole)
        #expect(late == nil && !w.isWaiting)
    }
}
