#if os(macOS)
import AppKit
import AppState
@testable import ChatHost
import Foundation
import Testing
@testable import ShellUI

/// The keyboard follows a pane focus moved by a command (⌥⌘arrows) on the Mac, for every kind of pane. Two native
/// chats side by side: the focus moved to the other one while the keyboard was in a message box left the keyboard in
/// that box, so typing went to the chat the focus had left.
@Suite("The keyboard follows the pane focus", .serialized) @MainActor
struct PaneKeyboardFollowsFocusTests {
    /// A terminal's view (a pane's keyboard view).
    final class Terminal: NSView, PaneKeyboardView { override var acceptsFirstResponder: Bool { true } }

    @Test func aFocusMovedByCommandTakesTheKeyboardIntoTheNativeChat() async throws {
        _ = NSApplication.shared
        let runtime = try #require(ShellWindowSuites.SidebarListTests.runtime, "a Ghostty runtime for the shell")
        let model = AppModel(storage: MemoryStorage())
        // Machine A's tab t1: p1 on the left, p2 on the right, both bound to a conversation.
        model.attach(ChatOnlyTabViewTests.Stub())
        for _ in 0..<100 where model.catalog.catalog("A") == nil { try? await Task.sleep(for: .seconds(0.05)) }
        try #require(model.catalog.catalog("A") != nil, "the catalog arrived")
        model.select(rowId: "workspace:w1")
        model.focusArea = .panes
        model.window.focusPane("p1", in: "t1")
        try #require(model.displayedTab?.id == "t1")
        try #require(model.paneMode("A", "p2") == .chat && model.chatRenderer("A", "p2") == .zerokit, "both panes show the native chat")
        let shell = Shell(model: model, runtime: runtime)
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1000, height: 800), styleMask: [.titled], backing: .buffered, defer: true)
        shell.window = w
        defer { ZeroKitChatRegistry.shared.remove(model: model) }

        // Each pane's message box at the bottom of its half.
        func box(_ paneId: String, x: CGFloat) -> NSTextView {
            let c = ZeroKitChatRegistry.shared.controller(machineId: "A", paneId: paneId, model: model)
            let scroll = NSScrollView(frame: NSRect(x: x, y: 20, width: 480, height: 80))
            let tv = ZeroKitComposerTextView.ZeroKitInputTextView(frame: scroll.bounds)
            tv.string = "a draft in \(paneId)"
            scroll.documentView = tv
            w.contentView?.addSubview(scroll)
            c.composerTextView = tv
            return tv
        }
        let left = box("p1", x: 0), right = box("p2", x: 510)
        let terminal = Terminal(frame: NSRect(x: 0, y: 400, width: 480, height: 300))
        let outside = NSTextField(frame: NSRect(x: 0, y: 760, width: 200, height: 24))
        let inRight = NSTextField(frame: NSRect(x: 520, y: 60, width: 200, height: 24))
        for v in [terminal, outside, inRight] { w.contentView?.addSubview(v) }
        func editing(_ f: NSTextField) -> Bool { (w.firstResponder as? NSText)?.delegate === f }
        // ⌥⌘arrow: the window's focused pane moves; the shell follows it as the window does (`focusKey`).
        func move(_ d: PaneDirection) {
            model.focusPane(d)
            shell.syncFocusedTerminal()
        }

        // Chat to chat, both ways; each box's caret stays where it was (a click in the middle of the left draft).
        left.setSelectedRange(NSRange(location: 4, length: 0))
        right.setSelectedRange(NSRange(location: (right.string as NSString).length, length: 0))
        #expect(w.makeFirstResponder(left))
        move(.right)
        #expect(shell.focusedPaneId == "p2")
        #expect(w.firstResponder === right, "the focused chat's box has the keyboard")
        #expect(right.selectedRange() == NSRange(location: (right.string as NSString).length, length: 0), "at the draft's end")
        move(.left)
        #expect(w.firstResponder === left)
        #expect(left.selectedRange() == NSRange(location: 4, length: 0), "where the click put it")

        // Terminal to chat.
        #expect(w.makeFirstResponder(terminal))
        move(.right)
        #expect(w.firstResponder === right, "from a terminal")

        // Chat to terminal: the terminal's view claims the keyboard from a native chat's box (`SurfaceContainerView`).
        #expect(KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, for: terminal)))

        // A text field outside the panes keeps it.
        #expect(w.makeFirstResponder(outside) && editing(outside))
        move(.left)
        #expect(editing(outside), "a text field outside the panes keeps the keyboard")

        // What of the pane held it keeps it: a field drawn in the right chat.
        #expect(w.makeFirstResponder(inRight) && editing(inRight))
        move(.right)
        #expect(editing(inRight), "the pane's own field keeps the keyboard")

        // A click or tap in the other pane's content moved the focus: the view under it took the keyboard or put it
        // away itself, and the keyboard does not follow that move.
        move(.left)
        #expect(w.makeFirstResponder(left))
        model.window.focusPane("p2", in: "t1", inPane: true)
        shell.syncFocusedTerminal()
        #expect(shell.focusedPaneId == "p2")
        #expect(w.firstResponder === left, "a move by a tap in the pane is not followed")
        // A move by a command after it is.
        move(.left)
        move(.right)
        #expect(w.firstResponder === right, "a move by a command after it is followed")
    }
}
#endif
