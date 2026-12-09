import Testing
@testable import TerminalKit

/// The iPhone/iPad keys (key bar, software keyboard, HID keys) map to the
/// Mac's key codes and Herdr names, and the bar's modifiers are sticky as
/// the design says (Input › Terminal keys).
@Suite("Terminal keys")
struct TerminalKeysTests {
    @Test func namedKeysUseTheMacKeyCodes() {
        #expect(TerminalKeys.Key.named("Enter")?.macKeyCode == 36)
        #expect(TerminalKeys.Key.named("Esc")?.macKeyCode == 53)
        #expect(TerminalKeys.Key.named("Left")?.macKeyCode == 123)
        #expect(TerminalKeys.Key.named("F12")?.macKeyCode == 111)
        #expect(TerminalKeys.Key.named("Nope") == nil)
        #expect(TerminalKeys.Key.character("\n") == TerminalKeys.Key.named("Enter"))
    }

    @Test func charactersMapToTheirUSKey() {
        let c = TerminalKeys.Key.character("c")
        #expect(c.macKeyCode == 8 && c.unshiftedCodepoint == 0x63)
        let bang = TerminalKeys.Key.character("!")
        #expect(bang.macKeyCode == 18 && bang.unshiftedCodepoint == 0x31)
        let A = TerminalKeys.Key.character("A")
        #expect(A.macKeyCode == 0 && A.unshiftedCodepoint == 0x61)
        let han = TerminalKeys.Key.character("你")
        #expect(han.macKeyCode == 0 && han.character == "你")
    }

    @Test func hidUsages() {
        #expect(TerminalKeys.namedKey(hidUsage: 0x29) == "Esc")
        #expect(TerminalKeys.namedKey(hidUsage: 0x50) == "Left")
        #expect(TerminalKeys.namedKey(hidUsage: 0x3A) == "F1")
        #expect(TerminalKeys.namedKey(hidUsage: 0x45) == "F12")
        #expect(TerminalKeys.namedKey(hidUsage: 0x04) == nil)  // "a": comes as text
    }

    @Test func semanticEventsFollowTheMacRules() {
        let ctrlC = TerminalKeys.semanticEvent(.character("c"), [.control])
        #expect(ctrlC.name == "c" && ctrlC.modifiers == 2 && ctrlC.text == nil && ctrlC.physicalKey == 8)
        let shiftA = TerminalKeys.semanticEvent(.character("A"), [.shift])
        #expect(shiftA.name == "A" && shiftA.modifiers == 0 && shiftA.text == "A")
        let altLeft = TerminalKeys.semanticEvent(.named("Left")!, [.alt])
        #expect(altLeft.name == "Left" && altLeft.modifiers == 4 && altLeft.text == nil)
        let release = TerminalKeys.semanticEvent(.character("x"), [], release: true)
        #expect(release.release && release.text == nil)
    }

    @Test func modifiersLatchLockAndCombine() {
        var bar = TerminalKeyBarState()
        #expect(bar.caption == nil)
        bar.tap(.control)
        #expect(bar.hold(.control) == .latched)
        #expect(bar.caption == "⌃ + next key")
        bar.tap(.alt); bar.tap(.alt)
        #expect(bar.hold(.alt) == .locked)
        #expect(bar.caption == "⌥ locked · ⌃ + next key")
        #expect(bar.consume() == [.control, .alt])
        // The latched one released, the locked one stays.
        #expect(bar.active == [.alt])
        bar.tap(.alt)
        #expect(bar.active.isEmpty && bar.caption == nil)
    }
}
