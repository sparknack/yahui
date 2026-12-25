import Testing
@testable import AppState

/// Copy Herdr Address is a registry command of the Pane menu on ⇧⌘C, so the menu bar and Settings › Shortcuts list it
/// and the user may change it. No other command or alias, macOS or iPadOS menu item has the chord, a focused terminal
/// leaves it to the menu, and the iPad runs it from its keyboard.
@Suite("Copy Herdr Address shortcut") @MainActor
struct CopyHerdrAddressShortcutTests {
    @Test func itIsRegisteredOnShiftCommandCAndNothingElseIs() {
        let k = KeyChord("c", [.shift, .command])
        let c = ShortcutCommand.copyHerdrAddress
        #expect(c.menu == .pane && c.title == "Copy Herdr Address" && c.symbol == MenuSymbol.copyHerdrAddress)
        #expect(c.defaultChord == k && k.display == "⇧⌘C")
        #expect(ShortcutCommand.allCases.filter { $0.defaultChord == k || $0.aliases.contains(k) } == [c])
        let s = ShortcutStore(storage: MemoryStorage())
        #expect(s.chord(c) == k && s.conflict(for: c) == nil && s.conflicts().isEmpty)
        #expect(!k.isSystemReserved && !k.isTerminalReserved && k.recordable && !k.runsBeforeViews)
        #expect(PadMenuShortcutTests.system[k] == nil, "an iPadOS menu item's")
        #expect(ShortcutCommand.padShortcut(k) { $0.defaultChord } == c)
        #expect(PaneMenuContent.commands.contains(c), "the pane menus offer it")
    }
}
