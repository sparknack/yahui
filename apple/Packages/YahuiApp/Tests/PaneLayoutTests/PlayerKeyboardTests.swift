#if os(macOS)
import AppKit
import AppState
import XCTest
@testable import ChatHost

/// A click in the player over a media tab gives it the keyboard, as a click in the page gives the page the keyboard:
/// ⌘W then closes the media tab (and Space is AVKit's). Before, AVKit's views took the click but not the keyboard, which
/// stayed where it was: ⌘W went on to the window's Close Tab and closed the tab of the panes, and Esc did nothing. The
/// click and the key go through the app's event queue, as a person's do.
///
/// An XCTest case: a press in AVKit's view may track the mouse in a loop of its own, which ends a Swift Testing run
/// (ToastPanelTests).
final class PlayerKeyboardTests: XCTestCase {
    final class Focusable: NSView { override var acceptsFirstResponder: Bool { true } }

    /// The events posted to the app's queue, sent on as its run loop sends them: until none comes for 0.2 s (a posted
    /// event reaches the queue through the run loop), at most for 3 s.
    @MainActor private func dispatch() {
        let app = NSApplication.shared
        let end = Date().addingTimeInterval(3)
        while Date() < end, let e = app.nextEvent(matching: .any, until: Date().addingTimeInterval(0.2), inMode: .default, dequeue: true) {
            app.sendEvent(e)
        }
    }

    @MainActor func testAClickInThePlayerGivesItTheKeyboard() async throws {
        let app = NSApplication.shared
        let (v, page, _, model) = await ViewerClientTests.mediaTab(ViewerClientTests.MediaFiles())
        let window = NSWindow(contentRect: NSRect(x: 200, y: 200, width: 800, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderFront(nil)
        let content = try XCTUnwrap(window.contentView)
        let host = ViewerHostView(frame: content.bounds)
        let elsewhere = Focusable(frame: NSRect(x: 0, y: 0, width: 20, height: 20))
        content.addSubview(host)
        content.addSubview(elsewhere)
        host.host(v)
        defer {
            host.host(nil)
            window.close()
            withExtendedLifetime(model) { v.closeAll() }
        }
        let player = try XCTUnwrap(host.playerView, "the page shows the media area: a player over it")
        XCTAssertFalse(player.isHidden)
        XCTAssertTrue(window.makeFirstResponder(elsewhere))

        // A click in the middle of the picture (AVKit's controls are at its bottom).
        let at = player.convert(NSPoint(x: player.bounds.midX, y: player.bounds.midY), to: nil)
        for (type, pressure) in [(NSEvent.EventType.leftMouseDown, Float(1)), (.leftMouseUp, 0)] {
            app.postEvent(try XCTUnwrap(NSEvent.mouseEvent(
                with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: pressure)), atStart: false)
        }
        dispatch()
        XCTAssertTrue((window.firstResponder as? NSView)?.isDescendant(of: player) == true,
                      "the player has the keyboard, not \(String(describing: window.firstResponder))")

        // ⌘W is then the viewer's: it closes the media tab.
        page.sent = []
        app.postEvent(try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, characters: "w", charactersIgnoringModifiers: "w", isARepeat: false,
            keyCode: 13)), atStart: false)
        dispatch()
        XCTAssertTrue(page.sent.contains("yahuiViewer.command(\"closeTab\")"), "⌘W reached the viewer: \(page.sent)")
    }
}
#endif
