import TerminalSession
import Testing
@testable import TerminalKit

/// The target a touch link menu shows: the pressed row's text at once, then its session's answer while the menu
/// is still shown for that link; an answer that comes late changes nothing.
@Suite("Link menu text")
struct LinkMenuTextTests {
    static let first = TerminalLinkHit(text: "https://example.com/aaaa", osc8: false, start: ViewportCell(col: 16, row: 2),
                                       end: ViewportCell(col: 39, row: 2))
    static let second = TerminalLinkHit(text: "aaaa/b.html", osc8: false, start: ViewportCell(col: 0, row: 3),
                                        end: ViewportCell(col: 10, row: 3))
    static let whole = "https://example.com/aaaaaaaa/b.html"

    @Test func theRowsTextThenTheAnswerForTheMenuShown() {
        var m = LinkMenuText()
        m.open(Self.first)
        #expect(m.hit == Self.first && m.text == Self.first.text && m.text(for: Self.first) == Self.first.text, "the row's text at once")
        let changed = m.resolved(Self.whole, for: Self.first)
        #expect(changed, "the menu changes")
        #expect(m.text == Self.whole && m.text(for: Self.first) == Self.whole && m.hit == Self.first, "the pressed cells stay")
        let again = m.resolved(Self.whole, for: Self.first)
        #expect(!again, "the same answer again: nothing to change")
    }

    @Test func anAnswerEqualToTheRowsTextChangesNothing() {
        var m = LinkMenuText()
        m.open(Self.second)
        let changed = m.resolved(Self.second.text, for: Self.second)
        #expect(!changed && m.text == Self.second.text)
    }

    @Test func aLateAnswerChangesNothing() {
        var m = LinkMenuText()
        m.open(Self.first)
        m.close()
        let afterClose = m.resolved(Self.whole, for: Self.first)
        #expect(!afterClose && m.hit == nil && m.text == nil, "the menu went away")

        m.open(Self.second)
        let forAnother = m.resolved(Self.whole, for: Self.first)
        #expect(!forAnother && m.text == Self.second.text && m.text(for: Self.first) == Self.first.text,
                "a menu opened on another link since")
        let own = m.resolved("https://example.com/aaaa/b.html", for: Self.second)
        #expect(own && m.text(for: Self.second) == "https://example.com/aaaa/b.html", "its own answer still counts")
    }
}
