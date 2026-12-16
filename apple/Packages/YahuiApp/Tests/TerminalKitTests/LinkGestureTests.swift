#if os(macOS)
import AppKit
import GhosttyKit
import TerminalSession
import Testing
@testable import TerminalKit

/// The Mac view's link gestures on `LinkSurface`'s row ("docs" at 0–3, the URL at 9–29, the path
/// at 36–45): ⌘ over a link shows it (Ghostty's hover, the pointing hand's rects), also while the
/// program reads the mouse and when ⌘ goes down without a move; a ⌘-click opens it through
/// `onLink` and reaches neither Ghostty nor the program; a plain click or a drag opens nothing.
@MainActor @Suite("Mac link gestures", .serialized)
struct LinkGestureTests {
    @MainActor final class Got {
        var links: [(TerminalLinkHit, LinkIntent)] = []
        var hovers: [String?] = []
        var mouse: [String] = []
    }

    /// The surface with its links, hovers and (rendered, the program reading the mouse) mouse reports recorded.
    private func surface(rendered: Bool = false) async throws -> (LinkSurface, Got) {
        let s = try await LinkSurface()
        let got = Got()
        s.view.onLink = { hit, text, intent in
            #expect(text == nil, "a gesture carries no menu's text")
            got.links.append((hit, intent))
        }
        s.view.onLinkHover = { got.hovers.append($0) }
        if rendered {
            s.view.inputRoute = .semantic
            s.view.mouseReporting = true
            s.view.onSemanticMouse = { got.mouse.append("\($0.action.rawValue) \($0.column),\($0.row)") }
        }
        return (s, got)
    }

    /// A mouse event at the middle of a cell (`dx` points to the right). The view has no window:
    /// window points are its own, from its bottom left.
    private func mouse(_ type: NSEvent.EventType, _ s: LinkSurface, _ col: Int, _ row: Int, _ flags: NSEvent.ModifierFlags = [],
                       dx: CGFloat = 0) -> NSEvent {
        let p = s.point(col, row)
        return NSEvent.mouseEvent(with: type, location: NSPoint(x: p.x + dx, y: s.view.frame.height - p.y), modifierFlags: flags,
                                  timestamp: 0, windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
    }

    private func flags(_ s: LinkSurface, _ flags: NSEvent.ModifierFlags, key: UInt16 = 0x37) -> NSEvent {
        NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0, context: nil,
                         characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: key)!
    }

    private func click(_ s: LinkSurface, _ col: Int, _ row: Int, _ f: NSEvent.ModifierFlags = []) {
        s.view.mouseDown(with: mouse(.leftMouseDown, s, col, row, f))
        s.view.mouseUp(with: mouse(.leftMouseUp, s, col, row, f))
    }

    private let docs = TerminalLinkHit(text: "https://example.com/a", osc8: true, start: ViewportCell(col: 0, row: 0),
                                       end: ViewportCell(col: 3, row: 0))

    @Test func aCommandClickOpensTheLinkOnTheRelease() async throws {
        let (s, got) = try await surface()
        defer { s.view.close() }
        s.view.mouseDown(with: mouse(.leftMouseDown, s, 1, 0, .command))
        #expect(got.links.isEmpty, "nothing opens on the press")
        s.view.mouseUp(with: mouse(.leftMouseUp, s, 2, 0, .command))
        #expect(got.links.map { $0.0 } == [docs] && got.links.map { $0.1 } == [.open])

        click(s, 15, 0, [.command, .shift])
        #expect(got.links.last?.0.text == "https://example.com/b", "⇧ is ignored")
        #expect(got.links.count == 2)
    }

    @Test func aPlainClickADragOrAnotherChordOpensNothing() async throws {
        let (s, got) = try await surface()
        defer { s.view.close() }
        click(s, 1, 0)
        click(s, 1, 0, [.command, .option])
        click(s, 10, 3, .command)
        #expect(got.links.isEmpty, "a plain click, ⌥⌘, ⌘ on a blank cell")

        // A drag of more than 4 pt cancels, even back on the link; a smaller one still opens.
        s.view.mouseDown(with: mouse(.leftMouseDown, s, 1, 0, .command))
        s.view.mouseDragged(with: mouse(.leftMouseDragged, s, 1, 0, .command, dx: 5))
        s.view.mouseUp(with: mouse(.leftMouseUp, s, 1, 0, .command))
        #expect(got.links.isEmpty)
        s.view.mouseDown(with: mouse(.leftMouseDown, s, 1, 0, .command))
        s.view.mouseDragged(with: mouse(.leftMouseDragged, s, 1, 0, .command, dx: 3))
        s.view.mouseUp(with: mouse(.leftMouseUp, s, 1, 0, .command))
        #expect(got.links.map { $0.0 } == [docs])

        // Released over another link: nothing.
        s.view.mouseDown(with: mouse(.leftMouseDown, s, 1, 0, .command))
        s.view.mouseUp(with: mouse(.leftMouseUp, s, 15, 0, .command))
        #expect(got.links.count == 1)
    }

    /// The program reads the mouse (rendered view): ⌘ over a link and a ⌘-click on it are the link's;
    /// without ⌘, and with ⌘ off a link, the program gets them as today.
    @Test func theProgramDoesNotSeeTheLinksGestures() async throws {
        let (s, got) = try await surface(rendered: true)
        defer { s.view.close() }
        s.view.mouseMoved(with: mouse(.mouseMoved, s, 15, 0, .command))
        await LinkSurface.drainMain()
        #expect(got.hovers == ["https://example.com/b"] && s.view.linkPointer)
        click(s, 15, 0, .command)
        #expect(got.links.map { $0.0.text } == ["https://example.com/b"])
        #expect(got.mouse.isEmpty, "the program saw \(got.mouse)")

        s.view.mouseMoved(with: mouse(.mouseMoved, s, 16, 0))
        click(s, 16, 0)
        click(s, 10, 3, .command)
        #expect(got.mouse == ["move 16,0", "down 16,0", "up 16,0", "down 10,3", "up 10,3"])
        #expect(got.links.count == 1)
    }

    /// ⌘ going down with the pointer resting on a link shows it (rendered views send Ghostty no keys);
    /// going up ends it.
    @Test func commandDownWithoutAMoveShowsTheLink() async throws {
        let (s, got) = try await surface()
        defer { s.view.close() }
        s.view.inputRoute = .semantic
        s.view.mouseMoved(with: mouse(.mouseMoved, s, 1, 0))
        await LinkSurface.drainMain()
        #expect(got.hovers.isEmpty && !s.view.linkPointer && s.view.linkCursorRects.isEmpty)

        s.view.flagsChanged(with: flags(s, .command))
        await LinkSurface.drainMain()
        #expect(got.hovers == ["https://example.com/a"] && s.view.linkPointer)
        #expect(s.view.linkCursorRects.count == 1, "the pointing hand over the link's one row")

        s.view.flagsChanged(with: flags(s, []))
        await LinkSurface.drainMain()
        #expect(got.hovers == ["https://example.com/a", nil] && !s.view.linkPointer && s.view.linkCursorRects.isEmpty)
    }

    /// While the program holds the mouse (Ghostty's own mouse tracking, a stream view), ⌘ alone shows the link.
    @Test func commandShowsTheLinkWhileTheProgramHoldsTheMouse() async throws {
        let (s, got) = try await surface()
        defer { s.view.close() }
        await s.feed("\u{1b}[?1000h\u{1b}[?1003h")
        #expect(ghostty_surface_mouse_captured(s.view.surface!))
        s.view.mouseMoved(with: mouse(.mouseMoved, s, 40, 0, .command))
        await LinkSurface.drainMain()
        #expect(got.hovers == ["./x/y.rs:3"] && s.view.linkPointer)
        click(s, 40, 0, .command)
        #expect(got.links.map { $0.0.text } == ["./x/y.rs:3"])
    }

    /// The pointer leaving the view ends the link under it.
    @Test func leavingTheViewEndsTheLink() async throws {
        let (s, got) = try await surface()
        defer { s.view.close() }
        s.view.mouseMoved(with: mouse(.mouseMoved, s, 1, 0, .command))
        await LinkSurface.drainMain()
        #expect(got.hovers == ["https://example.com/a"])
        let exit = NSEvent.enterExitEvent(with: .mouseExited, location: NSPoint(x: -5, y: -5), modifierFlags: .command, timestamp: 0,
                                          windowNumber: 0, context: nil, eventNumber: 0, trackingNumber: 0, userData: nil)!
        s.view.mouseExited(with: exit)
        await LinkSurface.drainMain()
        #expect(got.hovers == ["https://example.com/a", nil] && !s.view.linkPointer && s.view.linkCursorRects.isEmpty)
    }

    /// The link under a right-click, whatever modifiers are held; none outside the view.
    @Test func theLinkUnderAnEvent() async throws {
        let (s, _) = try await surface()
        defer { s.view.close() }
        #expect(s.view.linkUnder(mouse(.rightMouseDown, s, 2, 0)) == docs)
        #expect(s.view.linkUnder(mouse(.rightMouseDown, s, 10, 3)) == nil)
        let outside = NSEvent.mouseEvent(with: .rightMouseDown, location: NSPoint(x: -3, y: 5), modifierFlags: [], timestamp: 0,
                                         windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        #expect(s.view.linkUnder(outside) == nil)
    }
}
#endif
