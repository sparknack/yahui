#if os(macOS)
import AppKit
import Testing
@testable import ShellUI

/// Where the keyboard goes back when the search palette closes (`Shell.keyboardOwner`).
@Suite("Search keyboard return") @MainActor
struct SearchKeyboardReturnTests {
    /// A window with two text fields: `a` stands for the sidebar's search field, `b` for the palette's.
    private func window() -> (NSWindow, NSTextField, NSTextField) {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        let a = NSTextField(frame: NSRect(x: 10, y: 10, width: 200, height: 24))
        let b = NSTextField(frame: NSRect(x: 10, y: 60, width: 200, height: 24))
        w.contentView?.addSubview(a)
        w.contentView?.addSubview(b)
        return (w, a, b)
    }

    private func edited(_ w: NSWindow) -> NSTextField? {
        guard let editor = w.firstResponder as? NSTextView, editor.isFieldEditor else { return nil }
        return editor.delegate as? NSTextField
    }

    /// The field being edited is the place to come back to, not the field editor that the palette's field takes over.
    /// Before: the field editor was kept; once the palette's field had it, it was out of the window and the keyboard
    /// went to the panes.
    @Test func aFieldBeingEditedGetsTheKeyboardBack() {
        let (w, a, b) = window()
        #expect(w.makeFirstResponder(a))
        #expect(edited(w) === a)
        let back = Shell.keyboardOwner(w.firstResponder)
        #expect(back === a)
        #expect(w.makeFirstResponder(b))
        #expect(edited(w) === b)
        #expect(w.makeFirstResponder(back))
        #expect(edited(w) === a)
    }

    @Test func anyOtherResponderIsItself() {
        let (w, _, _) = window()
        let v = NSView()
        #expect(Shell.keyboardOwner(v) === v)
        #expect(Shell.keyboardOwner(w) === w)
        #expect(Shell.keyboardOwner(nil) == nil)
    }
}
#endif
