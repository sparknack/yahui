#if os(macOS)
import AppKit
import AppState
import Testing
@testable import ChatHost

/// Edit › Copy as Plain Text: right after the menu bar's Copy, ⌥⇧⌘C, sent along the responder chain
/// (no target), put back when SwiftUI built the menu again, never twice.
@MainActor @Suite struct ChatEditMenuTests {
    static func menuBar() -> (NSMenu, NSMenu) {
        let main = NSMenu(title: "Main")
        let app = NSMenuItem(title: "Yahui", action: nil, keyEquivalent: "")
        app.submenu = NSMenu(title: "Yahui")
        app.submenu?.addItem(NSMenuItem(title: "Quit Yahui", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"))
        let edit = NSMenu(title: "Edit")
        for (t, a, k) in [("Cut", #selector(NSText.cut(_:)), "x"), ("Copy", #selector(NSText.copy(_:)), "c"), ("Paste", #selector(NSText.paste(_:)), "v")] {
            edit.addItem(NSMenuItem(title: t, action: a, keyEquivalent: k))
        }
        let e = NSMenuItem(title: "Edit", action: nil, keyEquivalent: "")
        e.submenu = edit
        main.addItem(app)
        main.addItem(e)
        return (main, edit)
    }

    @Test func itFollowsCopyOnceWithItsShortcut() {
        let (main, edit) = Self.menuBar()
        #expect(ChatEditMenu.insert(into: main))
        #expect(edit.items.map(\.title) == ["Cut", "Copy", "Copy as Plain Text", "Paste"])
        let item = edit.items[2]
        #expect(item.action == #selector(ChatWKWebView.copyAsPlainText(_:)))
        #expect(item.target == nil, "the responder chain: enabled only where a chat page answers it")
        #expect(item.keyEquivalent == "c" && item.keyEquivalentModifierMask == [.option, .shift, .command])
        #expect(ChatEditMenu.insert(into: main))
        #expect(edit.items.filter { $0.identifier == ChatEditMenu.identifier }.count == 1)
        // The menu built again (SwiftUI): the item comes back.
        edit.removeItem(item)
        #expect(ChatEditMenu.insert(into: main))
        #expect(edit.items.map(\.title) == ["Cut", "Copy", "Copy as Plain Text", "Paste"])
    }

    @Test func noCopyNoItem() {
        let main = NSMenu(title: "Main")
        #expect(!ChatEditMenu.insert(into: main))
        #expect(!ChatEditMenu.insert(into: nil))
    }

    /// ⌥⇧⌘C is no registry command's default or alias.
    @Test func theShortcutIsFree() {
        #expect(!ShortcutCommand.allCases.contains { $0.defaultChord == ChatEditMenu.shortcut || $0.aliases.contains(ChatEditMenu.shortcut) })
        #expect(!KeyChord.systemReserved.contains(ChatEditMenu.shortcut))
    }
}
#endif
