#if os(macOS)
import AppKit
import AppState
import Testing
@testable import TerminalKit

/// The user's copies of a terminal's selection reach its plate (`HostedSurface.copies`): Copy on select at the end of
/// a drag, Edit › Copy and ⌘C with a selection. A program's clipboard write (OSC 52) goes to the pasteboard but is not
/// one, and neither is a copy with nothing selected.
@MainActor @Suite("Terminal copies", .serialized)
struct TerminalCopiesTests {
    static let frame = "\u{1b}[2J\u{1b}[1;1Hhello world"

    /// Runs `body` with Yahui's pasteboard a private one (Ghostty's writes reach it on the main queue, where a task's
    /// own pasteboard does not follow), and returns what it holds after.
    private func onTestPasteboard(_ body: () async throws -> Void) async rethrows -> String? {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        YahuiPasteboard.testName = board.name.rawValue
        defer { YahuiPasteboard.testName = nil }
        try await body()
        return board.string(forType: .string)
    }

    /// One runtime per Copy on select setting, kept for the whole process as the app keeps its one: a runtime is never
    /// freed (Ghostty's wakeups hold it unretained), and one freed with its test crashed a later test in its tick.
    private static var runtimes: [Bool: GhosttyRuntime] = [:]

    private func runtime(copyOnSelect: Bool) throws -> GhosttyRuntime {
        if let r = Self.runtimes[copyOnSelect] { return r }
        let config = GhosttyRuntime.defaultConfig.replacingOccurrences(
            of: "copy-on-select = none", with: "copy-on-select = \(copyOnSelect ? "clipboard" : "none")")
        let r = try GhosttyRuntime(configText: config)
        Self.runtimes[copyOnSelect] = r
        return r
    }

    /// A rendered surface without a session on a 20 × 4 grid showing `frame` (its copies are Ghostty's own).
    private func surface(copyOnSelect: Bool) async throws -> Surface {
        let runtime = try runtime(copyOnSelect: copyOnSelect)
        let s = HostedSurface(terminalId: "c1", mode: .rendered, runtime: runtime)
        s.view.setFrameSize(NSSize(width: 1600, height: 400))
        s.pinGrid(cols: 20, rows: 4)
        await withCheckedContinuation { c in s.view.feed(Data(Self.frame.utf8)) { @Sendable in c.resume() } }
        return Surface(hosted: s, runtime: runtime)
    }

    @MainActor struct Surface {
        let hosted: HostedSurface
        let runtime: GhosttyRuntime
        var view: TerminalSurfaceView { hosted.view }
        var copies: TerminalCopies { hosted.copies }
    }

    private func at(_ s: Surface, _ col: Int, _ row: Int) -> NSPoint {
        let z = s.view.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let x = (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale, y = (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale
        return NSPoint(x: x, y: s.view.frame.height - y)
    }

    private func mouse(_ type: NSEvent.EventType, _ s: Surface, _ col: Int, _ row: Int) -> NSEvent {
        NSEvent.mouseEvent(with: type, location: at(s, col, row), modifierFlags: [], timestamp: 0, windowNumber: 0,
                           context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
    }

    /// A drag along `row` from the middle of column `from` to the middle of column `to`, released there: the selection
    /// ends at the cell before `to` (a cell is taken once the pointer passes its middle).
    private func drag(_ s: Surface, from: Int, to: Int, row: Int = 0) async {
        s.view.mouseDown(with: mouse(.leftMouseDown, s, from, row))
        for c in [from + 1, to] { s.view.mouseDragged(with: mouse(.leftMouseDragged, s, c, row)) }
        s.view.mouseUp(with: mouse(.leftMouseUp, s, to, row))
        await drain(s)
    }

    /// Ghostty's work is done: the IO queue ran, the app ticked, and the main queue's hops ran.
    private func drain(_ s: Surface) async {
        s.view.flushIO()
        for _ in 0..<3 {
            s.runtime.tick()
            await LinkSurface.drainMain()
        }
    }

    @Test func copyOnSelectIsTheUsersCopy() async throws {
        let s = try await surface(copyOnSelect: true)
        let board = await onTestPasteboard {
            await drag(s, from: 0, to: 5)
        }
        #expect(board == "hello")
        #expect(s.copies.count == 1 && s.copies.text == "hello")
        let again = await onTestPasteboard {
            await drag(s, from: 6, to: 11)
        }
        #expect(again == "world")
        #expect(s.copies.count == 2 && s.copies.text == "world", "a second copy: the count goes on")
    }

    @Test func aSelectionOfBlankCellsCopiesNoCharactersAndShowsNoPill() async throws {
        let s = try await surface(copyOnSelect: true)
        _ = await onTestPasteboard {
            await drag(s, from: 0, to: 5, row: 2)
        }
        #expect(s.copies.count == 0, "no characters copied: no pill")
    }

    @Test func editCopyWithASelectionIsTheUsersCopyAndWithoutNone() async throws {
        let s = try await surface(copyOnSelect: false)
        let none = await onTestPasteboard {
            s.view.copy(nil)
            await drain(s)
        }
        #expect(none == nil && s.copies.count == 0, "nothing selected: no copy")
        let board = await onTestPasteboard {
            await drag(s, from: 0, to: 5)
            #expect(s.copies.count == 0, "Copy on select off: the selection alone copies nothing")
            s.view.copy(nil)
            await drain(s)
        }
        #expect(board == "hello")
        #expect(s.copies.count == 1 && s.copies.text == "hello")
    }

    @Test func aProgramsClipboardWriteIsNotTheUsersCopy() async throws {
        let s = try await surface(copyOnSelect: true)
        let board = await onTestPasteboard {
            await withCheckedContinuation { c in s.view.feed(Data("\u{1b}]52;c;aGVsbG8=\u{07}".utf8)) { @Sendable in c.resume() } }
            await drain(s)
        }
        #expect(board == "hello", "the program's write reached the pasteboard")
        #expect(s.copies.count == 0)
    }
}
#endif
