#if os(macOS)
import AppKit
import GhosttyKit
import TerminalSession
import Testing
@testable import TerminalKit

/// The link at a point of a surface (`link(at:)`, Ghostty's
/// `ghostty_surface_link_at`) and the hover reports that reach the view.
@MainActor @Suite("Surface links")
struct SurfaceLinkTests {
    /// The row of `LinkSurface`: "docs" (OSC 8) at 0–3, the URL at 9–29, its
    /// full stop at 30, the path at 36–45.
    @Test func theLinkAtACellIsTheOneItsTextMakes() async throws {
        let s = try await LinkSurface()
        defer { s.view.close() }
        #expect(s.view.link(at: s.point(1, 0)) == TerminalLinkHit(
            text: "https://example.com/a", osc8: true, start: ViewportCell(col: 0, row: 0), end: ViewportCell(col: 3, row: 0)))
        #expect(s.view.link(at: s.point(15, 0)) == TerminalLinkHit(
            text: "https://example.com/b", osc8: false, start: ViewportCell(col: 9, row: 0), end: ViewportCell(col: 29, row: 0)))
        #expect(s.view.link(at: s.point(30, 0)) == nil, "the full stop after the URL")
        #expect(s.view.link(at: s.point(40, 0)) == TerminalLinkHit(
            text: "./x/y.rs:3", osc8: false, start: ViewportCell(col: 36, row: 0), end: ViewportCell(col: 45, row: 0)))
        #expect(s.view.link(at: s.point(4, 0)) == nil, "the blank between two links")
        #expect(s.view.link(at: s.point(10, 3)) == nil, "an empty row")
    }

    /// An OSC 8 link that the terminal wraps is one run of cells over two rows.
    @Test func aWrappedHyperlinkIsOneRun() async throws {
        let s = try await LinkSurface()
        defer { s.view.close() }
        let label = String(repeating: "w", count: LinkSurface.cols + 4)
        await s.feed("\r\n\u{1b}]8;;https://example.com/w\u{1b}\\\(label)\u{1b}]8;;\u{1b}\\")
        let hit = try #require(s.view.link(at: s.point(2, 2)))
        #expect(hit == TerminalLinkHit(text: "https://example.com/w", osc8: true,
                                       start: ViewportCell(col: 0, row: 1), end: ViewportCell(col: 3, row: 2)))
    }

    /// `link-url = false` turns the plain links off, `link-osc8 = false` the hyperlinks.
    @Test func theConfigTurnsEachKindOff() async throws {
        let s = try await LinkSurface(config: GhosttyRuntime.defaultConfig + "\nlink-url = false\n")
        defer { s.view.close() }
        #expect(s.view.link(at: s.point(15, 0)) == nil)
        #expect(s.view.link(at: s.point(40, 0)) == nil)
        #expect(s.view.link(at: s.point(1, 0))?.osc8 == true)
        s.runtime.updateConfig(GhosttyRuntime.defaultConfig + "\nlink-osc8 = false\n")
        #expect(s.view.link(at: s.point(1, 0)) == nil)
        #expect(s.view.link(at: s.point(15, 0))?.text == "https://example.com/b")
    }

    /// With ⌘ held over a link, Ghostty reports the link (`onLinkHover`, after
    /// its call returned) and asks for the pointing hand (`linkPointer`, at
    /// once); off the link, or with ⌘ up, both end. ⌘ going down without a
    /// move reaches Ghostty through `modsChanged`.
    @Test func hoverWithCommandReachesTheView() async throws {
        let s = try await LinkSurface()
        defer { s.view.close() }
        var hovers: [String?] = []
        s.view.onLinkHover = { hovers.append($0) }

        s.move(to: s.point(1, 0), GHOSTTY_MODS_NONE)
        await LinkSurface.drainMain()
        #expect(hovers.isEmpty && !s.view.linkPointer, "no link without ⌘")

        s.view.modsChanged(GHOSTTY_MODS_SUPER)
        #expect(s.view.linkPointer)
        await LinkSurface.drainMain()
        #expect(hovers == ["https://example.com/a"])

        s.move(to: s.point(10, 3), GHOSTTY_MODS_SUPER)
        #expect(!s.view.linkPointer)
        await LinkSurface.drainMain()
        #expect(hovers == ["https://example.com/a", nil])

        s.move(to: s.point(15, 0), GHOSTTY_MODS_SUPER)
        await LinkSurface.drainMain()
        #expect(hovers.last == "https://example.com/b")
        #expect(s.view.linkPointer)

        s.view.modsChanged(GHOSTTY_MODS_NONE)
        await LinkSurface.drainMain()
        #expect(hovers.last == .some(nil))
        #expect(!s.view.linkPointer)
    }
}
#endif
