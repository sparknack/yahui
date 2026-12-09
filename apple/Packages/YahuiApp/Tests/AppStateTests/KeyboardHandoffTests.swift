import Foundation
import Testing
@testable import AppState

// The keyboard across a pane's switch between its terminal and its chat.
@MainActor @Suite(.serialized) struct KeyboardHandoffTests {
    let t0 = Date(timeIntervalSince1970: 1_000_000)

    @Test func theComposerTakesItOnlyFromThatPanesTerminal() {
        KeyboardHandoff.reset()
        // The pane's terminal holds the keyboard; the switch removes it (it resigns) and the chat appears.
        KeyboardHandoff.terminalFocus("term-1", true, now: t0)
        KeyboardHandoff.terminalFocus("term-1", false, now: t0.addingTimeInterval(0.01))
        #expect(KeyboardHandoff.toComposer(terminalId: "term-1", nothingHoldsNow: true, now: t0.addingTimeInterval(0.05)))
        // Still holding (the chat appeared before the terminal left).
        KeyboardHandoff.terminalFocus("term-1", true, now: t0)
        #expect(KeyboardHandoff.toComposer(terminalId: "term-1", nothingHoldsNow: true, now: t0.addingTimeInterval(5)))
        // Another pane's terminal held it: not this pane's composer.
        #expect(!KeyboardHandoff.toComposer(terminalId: "term-2", nothingHoldsNow: true, now: t0.addingTimeInterval(0.05)))
        // Something else holds it now (the sidebar, a text field, the viewer, another pane): never stolen.
        #expect(!KeyboardHandoff.toComposer(terminalId: "term-1", nothingHoldsNow: false, now: t0.addingTimeInterval(0.05)))
        // The terminal lost it long before the switch (the user went elsewhere and nothing holds it now).
        KeyboardHandoff.terminalFocus("term-1", false, now: t0)
        #expect(!KeyboardHandoff.toComposer(terminalId: "term-1", nothingHoldsNow: true, now: t0.addingTimeInterval(10)))
        // The chat's page took it since: the terminal's mark is no longer held.
        KeyboardHandoff.terminalFocus("term-1", true, now: t0)
        KeyboardHandoff.chatFocus("m/p2", true, now: t0.addingTimeInterval(1))
        #expect(KeyboardHandoff.terminal?.held == false)
        #expect(!KeyboardHandoff.toComposer(terminalId: "term-1", nothingHoldsNow: true, now: t0.addingTimeInterval(3)))
    }

    @Test func theTerminalTakesItBackFromThatPanesChat() {
        KeyboardHandoff.reset()
        KeyboardHandoff.chatFocus("m/p1", true, now: t0)
        KeyboardHandoff.chatFocus("m/p1", false, now: t0.addingTimeInterval(0.02))
        #expect(KeyboardHandoff.toTerminal(paneKey: "m/p1", nothingHoldsNow: true, now: t0.addingTimeInterval(0.1)))
        #expect(!KeyboardHandoff.toTerminal(paneKey: "m/p9", nothingHoldsNow: true, now: t0.addingTimeInterval(0.1)))
        #expect(!KeyboardHandoff.toTerminal(paneKey: "m/p1", nothingHoldsNow: false, now: t0.addingTimeInterval(0.1)))
        KeyboardHandoff.reset()
        #expect(!KeyboardHandoff.toComposer(terminalId: nil, nothingHoldsNow: true))
    }
}
