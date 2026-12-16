#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI
import TerminalKit
import Testing
@testable import PaneLayout

/// The plate's capsule (a held gap's badge, the link pill) and what the link pill shows.
@Suite("Link pill") @MainActor
struct LinkPillTests {
    /// The RGBA bytes `view` draws in a theme at scale 2, with its size.
    private func pixels(_ view: some View, dark: Bool) throws -> (Int, Int, [UInt8]) {
        let theme = Theme.system(for: dark ? .dark : .light)
        let renderer = ImageRenderer(content: view.environment(\.theme, theme).environment(\.colorScheme, theme.appearance.colorScheme))
        renderer.scale = 2
        let image = try #require(renderer.cgImage)
        let w = image.width, h = image.height
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        let space = try #require(CGColorSpace(name: CGColorSpace.sRGB))
        bytes.withUnsafeMutableBytes { raw in
            let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            ctx?.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        return (w, h, bytes)
    }

    /// The capsule draws what the held gap's badge drew before it was shared: the canvas ink on the
    /// text colour at 75 %, 10 pt and 4 pt around the text, in both themes.
    @Test func thePlateCapsuleKeepsTheBadgesLook() throws {
        struct Before: View {
            @Environment(\.theme) private var theme
            var body: some View {
                Text("120 × 40")
                    .font(.yahui(.macCaption).monospacedDigit())
                    .foregroundStyle(theme.color(.nativeCanvas))
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .background(Capsule().fill(theme.color(.nativeText).opacity(0.75)))
                    .allowsHitTesting(false)
            }
        }
        let now = Text("120 × 40").font(.yahui(.macCaption).monospacedDigit()).plateCapsule()
        for dark in [false, true] {
            let a = try pixels(Before(), dark: dark), b = try pixels(now, dark: dark)
            #expect(a.0 == b.0 && a.1 == b.1, "size, dark \(dark)")
            #expect(a.2 == b.2, "pixels, dark \(dark)")
            #expect(a.2.contains { $0 != 0 }, "something was drawn")
        }
    }

    /// The pill shows the target as text, hidden characters spelled out; ⇄ before a forwarded link;
    /// a link Yahui does not open dimmed. A path looks like a web link.
    @Test func thePillShowsTheTargetByItsKind() {
        /// "⇄ " before a forwarded link's text, " (dimmed)" after a refused one's; `forwards`: whether
        /// the link would go through a forward.
        func look(_ raw: String, forwards: Bool = false) -> String {
            let c = LinkPillContent(raw, target: LinkRules.classify(raw) { _ in forwards })
            return (c.forwarded ? "⇄ " : "") + c.text + (c.refused ? " (dimmed)" : "")
        }
        #expect(look("https://example.com/a") == "https://example.com/a")
        #expect(look("http://localhost:8765/x", forwards: true) == "⇄ http://localhost:8765/x")
        #expect(look("ssh://example") == "ssh://example (dimmed)")
        #expect(look("https://example.com/\u{202E}gpj.exe") == "https://example.com/⟨U+202E⟩gpj.exe (dimmed)")
        #expect(look("./x/y.rs:3") == "./x/y.rs:3")
    }

    /// A long target (a plain link the terminal wrapped, joined) stays one line within the pill's width and loses its
    /// middle: a change deep in the middle draws the same pixels, a change at its start or at its end does not.
    @Test func aLongTargetLosesItsMiddle() throws {
        let model = AppModel(storage: MemoryStorage())
        /// The pill of `text` at most 200 pt wide on a 400 × 60 plate: its pixels and the box it draws in (pixels).
        func pill(_ text: String) throws -> (bytes: [UInt8], box: CGRect) {
            let hover = TerminalLinkHover()
            hover.text = text
            let (w, h, bytes) = try pixels(LinkPill(hover: hover, model: model, machineId: "m1", maxWidth: 200).frame(width: 400, height: 60),
                                           dark: false)
            var x0 = w, y0 = h, x1 = -1, y1 = -1
            for y in 0..<h { for x in 0..<w where bytes[(y * w + x) * 4 + 3] != 0 { x0 = min(x0, x); x1 = max(x1, x); y0 = min(y0, y); y1 = max(y1, y) } }
            return (bytes, x1 < 0 ? .zero : CGRect(x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1))
        }
        /// The largest difference in one channel between two drawings of the plate. Two renders of the same text may
        /// differ by 1 at the capsule's edge; a changed character differs by far more.
        func farthest(_ x: [UInt8], _ y: [UInt8]) -> Int { zip(x, y).map { abs(Int($0) - Int($1)) }.max() ?? 0 }
        let middle = String(repeating: "a", count: 100)
        let long = "https://example.com/" + middle + "/end.html"
        let a = try pill(long)
        let short = try pill("https://example.com/a")
        #expect(a.box.width <= 400 && a.box.width > short.box.width, "within the pill's width: \(a.box), short \(short.box)")
        #expect(a.box.height == short.box.height, "one line: \(a.box), short \(short.box)")
        let deep = try pill("https://example.com/" + String(repeating: "a", count: 50) + "b" + String(repeating: "a", count: 49) + "/end.html")
        #expect(farthest(deep.bytes, a.bytes) <= 2, "the middle is not drawn")
        let start = try pill("https://fxample.com/" + middle + "/end.html")
        #expect(farthest(start.bytes, a.bytes) > 64, "the start is drawn")
        let end = try pill("https://example.com/" + middle + "/end.htmz")
        #expect(farthest(end.bytes, a.bytes) > 64, "the end is drawn")
    }

    /// A long target's cut falls in its path: the scheme and the whole host are drawn, up to the host's last
    /// character, on one line.
    @Test func aLongTargetKeepsItsHost() throws {
        let model = AppModel(storage: MemoryStorage())
        func pill(_ text: String) throws -> (bytes: [UInt8], height: Int) {
            let hover = TerminalLinkHover()
            hover.text = text
            let (w, h, bytes) = try pixels(LinkPill(hover: hover, model: model, machineId: "m1", maxWidth: 300).frame(width: 400, height: 60),
                                           dark: false)
            var y0 = h, y1 = -1
            for y in 0..<h { for x in 0..<w where bytes[(y * w + x) * 4 + 3] != 0 { y0 = min(y0, y); y1 = max(y1, y) } }
            return (bytes, y1 - y0 + 1)
        }
        func farthest(_ x: [UInt8], _ y: [UInt8]) -> Int { zip(x, y).map { abs(Int($0) - Int($1)) }.max() ?? 0 }
        let path = "/" + String(repeating: "a", count: 120) + "/end.html"
        let a = try pill("https://docs.example.com.example.net" + path)
        let b = try pill("https://docs.example.com.example.nez" + path)
        let short = try pill("https://example.com/a")
        #expect(farthest(a.bytes, b.bytes) > 64, "the host's last character is drawn")
        #expect(a.height == short.height, "one line")
    }
}
#endif
