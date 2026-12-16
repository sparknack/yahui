#if os(macOS)
import AppKit
import GhosttyKit
import TerminalSession
import Testing
@testable import TerminalKit

/// A session's surface passes the view's links to its session and keeps the hovered link for its
/// plate's pill, only while it is bound and shown.
@MainActor @Suite("Hosted surface links")
struct HostedSurfaceLinkTests {
    @MainActor final class Got { var links: [(TerminalLinkHit, String?, LinkIntent)] = [] }

    /// A hosted surface whose view shows `LinkSurface.row`.
    private func surface() async throws -> HostedSurface {
        let s = HostedSurface(terminalId: "x1", mode: .rendered, runtime: try GhosttyRuntime(configText: GhosttyRuntime.defaultConfig))
        s.view.setFrameSize(NSSize(width: 1600, height: 400))
        await withCheckedContinuation { c in s.view.feed(Data(LinkSurface.row.utf8)) { @Sendable in c.resume() } }
        return s
    }

    /// The middle of a cell in the view's points from its top left (as `LinkSurface.point`).
    private func point(_ s: HostedSurface, _ col: Int, _ row: Int) -> CGPoint {
        let z = s.view.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        return CGPoint(x: (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale,
                       y: (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale)
    }

    private func hover(_ s: HostedSurface, _ col: Int, _ row: Int) async {
        let p = point(s, col, row)
        ghostty_surface_mouse_pos(s.view.surface!, p.x, p.y, GHOSTTY_MODS_SUPER)
        await LinkSurface.drainMain()
    }

    @Test func theViewsLinksGoToTheSession() async throws {
        let s = try await surface()
        defer { s.close() }
        let got = Got()
        s.setLinkHandler { hit, _, shown, intent in
            got.links.append((hit, shown, intent))
            return true
        }
        let hit = try #require(s.view.link(at: point(s, 1, 0)))
        s.view.onLink?(hit, nil, .open)
        s.view.onLink?(hit, nil, .copy)
        for _ in 0..<500 where got.links.count < 2 { try? await Task.sleep(for: .milliseconds(2)) }
        #expect(got.links.map(\.0) == [hit, hit] && got.links.map(\.2) == [.open, .copy])
        #expect(got.links.map(\.1) == [nil, nil], "no pill: nothing shown")
        #expect(hit.text == "https://example.com/a")
        s.setLinkHandler(nil)
        #expect(s.view.onLink == nil)
        s.setLinkHandler { _, _, _, _ in true }
        s.release()
        #expect(s.view.onLink == nil, "a surface without a session sends no links")
    }

    /// The link under the pointer with ⌘ held is the pill's; off the link, hidden or released, none.
    @Test func theHoveredLinkIsThePills() async throws {
        let s = try await surface()
        defer { s.close() }
        #expect(s.linkHover.text == nil)
        await hover(s, 1, 0)
        #expect(s.linkHover.text == "https://example.com/a")
        await hover(s, 40, 0)
        #expect(s.linkHover.text == "./x/y.rs:3")
        await hover(s, 10, 3)
        #expect(s.linkHover.text == nil, "off the link")

        await hover(s, 15, 0)
        #expect(s.linkHover.text == "https://example.com/b")
        s.setHidden(true)
        #expect(s.linkHover.text == nil, "hidden")
        s.setHidden(false)

        await hover(s, 1, 0)
        #expect(s.linkHover.text == "https://example.com/a")
        s.release()
        #expect(s.linkHover.text == nil, "released")
    }
}
#endif
