#if os(macOS)
import AppKit
import AppState
import Testing
@testable import ShellUI

/// The Test Run window's keys: the menu bar's shortcuts it swallows, and the shells' aliases.
@Suite("Test Run keys") @MainActor
struct TestRunKeysTests {
    private func item(_ title: String, _ key: String, _ mods: NSEvent.ModifierFlags) -> NSMenuItem {
        let i = NSMenuItem(title: title, action: nil, keyEquivalent: key)
        i.keyEquivalentModifierMask = mods
        return i
    }

    /// A menu bar like the app's: the File menu's New Tab and Close Tab, Edit's Undo / Redo, a nested Tab submenu.
    private func menuBar() -> NSMenu {
        let bar = NSMenu()
        let file = NSMenu(title: "File")
        file.addItem(item("New Tab", "t", .command))
        file.addItem(item("Close Tab", "w", .command))
        file.addItem(item("Close Window", "w", [.control, .option, .command]))
        let edit = NSMenu(title: "Edit")
        edit.addItem(item("Undo", "z", .command))
        edit.addItem(item("Redo", "Z", .command))
        edit.addItem(item("Copy", "c", .command))
        let window = NSMenu(title: "Window")
        let tabs = NSMenu(title: "Tab")
        tabs.addItem(item("Tab 1", "1", .command))
        let tabsItem = NSMenuItem(title: "Tab", action: nil, keyEquivalent: "")
        tabsItem.submenu = tabs
        window.addItem(tabsItem)
        window.addItem(item("Split Right", "/", .option))
        window.addItem(NSMenuItem(title: "No shortcut", action: nil, keyEquivalent: ""))
        for m in [file, edit, window] {
            let top = NSMenuItem(title: m.title, action: nil, keyEquivalent: "")
            top.submenu = m
            bar.addItem(top)
        }
        return bar
    }

    @Test func menuChordsIncludeSubmenus() {
        let chords = TestRunKeyGuard.chords(in: menuBar())
        #expect(chords == [KeyChord("t", [.command]), KeyChord("w", [.command]), KeyChord("w", [.control, .option, .command]),
                           KeyChord("z", [.command]), KeyChord("z", [.shift, .command]), KeyChord("c", [.command]),
                           KeyChord("1", [.command]), KeyChord("/", [.option])])
    }

    @Test func swallowedFromTheMenuBar() {
        let chords = TestRunKeyGuard.chords(in: menuBar())
        let swallowed = chords.filter { TestRunKeys.swallows($0, menu: chords) }
        #expect(swallowed == [KeyChord("t", [.command]), KeyChord("w", [.control, .option, .command]), KeyChord("1", [.command]),
                              KeyChord("/", [.option])])
    }

    /// The main shell's ⌃⇥ aliases switched its tabs while the Test Run window was key. Windows are
    /// told apart as objects: SwiftUI names the main window itself (`main-AppWindow-1`).
    @Test func aliasesActOnTheirOwnWindow() {
        func window(_ id: String) -> NSWindow {
            let w = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
            w.identifier = NSUserInterfaceItemIdentifier(id)
            return w
        }
        let main = window("main-AppWindow-1"), testRun = window("yahui-testrun"), settings = window("settings")
        let shells = [main, testRun]
        func takes(_ key: NSWindow?, _ own: NSWindow, main isMain: Bool) -> Bool {
            ShortcutAliases.takes(keyWindow: key, own: own, isMain: isMain, shellWindows: shells)
        }
        #expect(takes(main, main, main: true))
        #expect(!takes(testRun, main, main: true))
        // The main shell keeps the app's other windows (Settings, no window).
        #expect(takes(settings, main, main: true))
        #expect(takes(nil, main, main: true))
        #expect(takes(testRun, testRun, main: false))
        #expect(!takes(main, testRun, main: false))
        #expect(!takes(settings, testRun, main: false))
        #expect(!takes(nil, testRun, main: false))
        // Another window carrying the main window's name is not the main window.
        #expect(!takes(window("main-AppWindow-1"), testRun, main: false))
    }
}
#endif
