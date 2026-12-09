#if os(macOS)
import AppKit
import AppState
import Testing
@testable import ChatHost

/// The keyboard follows the focused pane (after a split by shortcut the new pane was
/// drawn focused while typing still went to the old pane, whose terminal kept the first responder: a
/// pane's claim took the keyboard only from nothing).
@MainActor @Suite struct KeyboardFollowsFocusTests {
    final class PaneView: NSView, PaneKeyboardView { override var acceptsFirstResponder: Bool { true } }
    final class Field: NSView { override var acceptsFirstResponder: Bool { true } }

    @Test func theFocusedPaneTakesItFromNothingOrAnotherPaneOnly() {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        let old = PaneView(), new = PaneView(), field = Field()
        let pageInner = Field()  // a view inside a chat page (WebKit's own)
        let page = PaneView()
        page.addSubview(pageInner)
        for v in [old, new, field, page] { w.contentView?.addSubview(v) }

        w.makeFirstResponder(nil)
        #expect(KeyboardHandoff.holder(of: w, for: new) == .nothing)
        w.makeFirstResponder(old)
        #expect(KeyboardHandoff.holder(of: w, for: new) == .otherPane, "the split's old pane holds it")
        #expect(KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, for: new)))
        w.makeFirstResponder(pageInner)
        #expect(KeyboardHandoff.holder(of: w, for: new) == .otherPane, "inside another pane's chat page")
        #expect(KeyboardHandoff.holder(of: w, for: page) == .thisPane)
        #expect(!KeyboardHandoff.focusedPaneTakes(from: .thisPane))
        w.makeFirstResponder(field)
        #expect(KeyboardHandoff.holder(of: w, for: new) == .elsewhere, "a text field, the sidebar, the viewer")
        #expect(!KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, for: new)))
    }

    /// A chat pane that takes the keyboard from another pane (⌥⌘←, Back) gives it to its composer, not the
    /// page's body (typing went nowhere). The page is not loaded here: the composer's focus
    /// is kept for when it is ready.
    @Test func aChatPaneTakingTheKeyboardGivesItToTheComposer() async {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        let other = PaneView()
        let c = ChatWebController(machineId: "m", paneId: "p", model: AppModel(storage: MemoryStorage()))
        let host = ChatHostView()
        w.contentView?.addSubview(other)
        w.contentView?.addSubview(host)
        host.host(c.webView)
        w.makeFirstResponder(other)
        ChatPaneContent.claim(host, c, focused: true, terminalId: nil, stillWants: { true })
        for _ in 0..<20 where w.firstResponder !== c.webView { try? await Task.sleep(nanoseconds: 20_000_000) }
        #expect(w.firstResponder === c.webView)
        #expect(c.composerFocusPending, "the composer takes it once the page is ready")
    }
}
#endif
