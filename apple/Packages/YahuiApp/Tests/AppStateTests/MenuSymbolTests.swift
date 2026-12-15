import Testing
@testable import AppState
#if canImport(AppKit)
import AppKit
#endif

/// The touch menus show each item's SF Symbol: every command has one, and every name is a
/// system symbol (a misspelt name draws nothing).
@Suite("Menu symbols")
struct MenuSymbolTests {
    /// The commands the pane, tab and workspace menus offer on the iPad and iPhone.
    static let touchMenuCommands: [ShortcutCommand] = [
        // Pane
        .splitRight, .splitDown, .renamePane, .toggleMaximize, .toggleChatTerminal, .toggleComposer, .toggleMutePane,
        .copyWorkingDirectory, .closePane, .closePaneEndTerminal,
        // Tab
        .newTab, .renameTab, .moveTabLeft, .moveTabRight, .toggleMuteTab, .closeTab, .closeOtherTabs,
        // Workspace
        .newWorkspace, .renameWorkspace, .moveWorkspaceUp, .moveWorkspaceDown, .newWorktree, .openWorktree,
        .copyPath, .removeWorktree, .closeWorkspace
    ]

    @Test func touchMenuCommandsHaveSymbols() {
        for c in Self.touchMenuCommands { #expect(!c.symbol.isEmpty, "\(c)") }
    }

    @Test func requestedSymbols() {
        #expect(ShortcutCommand.splitRight.symbol == "rectangle.split.2x1")
        #expect(ShortcutCommand.splitDown.symbol == "rectangle.split.1x2")
        #expect(ShortcutCommand.renamePane.symbol == "pencil")
        #expect(ShortcutCommand.closePane.symbol == "xmark")
        #expect(ShortcutCommand.closeWorkspace.symbol == "xmark.circle")
        #expect(ShortcutCommand.tab3.symbol == "3.square")
        #expect(ShortcutCommand.workspace9.symbol == "9.circle")
        // Mute shows the glyph a muted pane or tab draws; Unmute the plain bell.
        #expect(ShortcutCommand.toggleMutePane.symbol == "bell.slash")
        #expect(ShortcutCommand.toggleMuteTab.symbol == "bell.slash")
        #expect(MenuSymbol.unmute == "bell" && MenuSymbol.all.contains(MenuSymbol.unmute))
    }

    #if canImport(AppKit)
    @Test func everySymbolExists() {
        let names = ShortcutCommand.allCases.map(\.symbol) + MenuSymbol.all
        for name in names {
            #expect(NSImage(systemSymbolName: name, accessibilityDescription: nil) != nil, "\(name)")
        }
    }
    #endif
}
