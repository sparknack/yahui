import AppState
import Testing
@testable import ShellUI

/// A hardware keyboard's press in a search field that lists its hits: the list keys without modifiers, ⌘. as Esc.
@Suite("Search field keys")
struct SearchFieldKeyTests {
    @Test func theListKeys() {
        #expect(SearchFieldKey(hidUsage: 0x52, characters: "", modifiers: []) == .up)
        #expect(SearchFieldKey(hidUsage: 0x51, characters: "", modifiers: []) == .down)
        #expect(SearchFieldKey(hidUsage: 0x28, characters: "\r", modifiers: []) == .enter)
        #expect(SearchFieldKey(hidUsage: 0x58, characters: "\r", modifiers: []) == .enter, "the keypad's Enter")
        #expect(SearchFieldKey(hidUsage: 0x29, characters: "\u{1b}", modifiers: []) == .escape)
    }

    @Test func commandPeriodIsEscape() {
        #expect(SearchFieldKey(hidUsage: 0x37, characters: ".", modifiers: [.command]) == .escape)
        #expect(SearchFieldKey(hidUsage: 0x37, characters: ".", modifiers: []) == nil, "a typed period is the field's")
        #expect(SearchFieldKey(hidUsage: 0x37, characters: ".", modifiers: [.command, .shift]) == nil)
    }

    @Test func modifiedListKeysAreNot() {
        #expect(SearchFieldKey(hidUsage: 0x51, characters: "", modifiers: [.command]) == nil, "⌘↓ stays a shortcut")
        #expect(SearchFieldKey(hidUsage: 0x28, characters: "\r", modifiers: [.shift]) == nil)
        #expect(SearchFieldKey(hidUsage: 0x04, characters: "a", modifiers: []) == nil)
    }
}
