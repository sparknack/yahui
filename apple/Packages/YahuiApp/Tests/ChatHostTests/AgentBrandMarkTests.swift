#if os(macOS)
import AppKit
import DesignSystem
import SwiftUI
import Testing
@testable import ChatHost
@testable import ProviderMarks

/// The agents' brand marks (`AgentBrandIcon`): which keep their own colours and versions, and which follow the
/// appearance as a template.
@Suite("Agent brand marks") @MainActor
struct AgentBrandMarkTests {
    struct Pixels {
        let w: Int, h: Int, px: [UInt8]
        func at(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int, a: Int) {
            let i = (y * w + x) * 4
            return (Int(px[i]), Int(px[i + 1]), Int(px[i + 2]), Int(px[i + 3]))
        }
        /// Opaque pixels whose blue clearly outweighs their red.
        var blue: Int {
            (0..<(w * h)).filter { i in px[i * 4 + 3] > 200 && Int(px[i * 4 + 2]) - Int(px[i * 4]) > 60 }.count
        }
    }

    /// `view` drawn at `scale` pixels per point in the appearance: its sRGB pixels, premultiplied.
    static func pixels(_ view: some View, dark: Bool, scale: CGFloat = 4) throws -> Pixels {
        let theme = Theme.system(for: dark ? .dark : .light)
        let r = ImageRenderer(content: view.environment(\.theme, theme).environment(\.colorScheme, dark ? .dark : .light))
        r.scale = scale
        let image = try #require(r.cgImage)
        let w = image.width, h = image.height
        var px = [UInt8](repeating: 0, count: w * h * 4)
        let space = try #require(CGColorSpace(name: CGColorSpace.sRGB))
        px.withUnsafeMutableBytes { buf in
            let ctx = CGContext(data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            ctx?.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        return Pixels(w: w, h: h, px: px)
    }

    @Test func codexHasItsOwnLightAndDarkVersionsAndIsAPlate() {
        let codex = AgentBrandIcon.Brand.codex
        #expect(!codex.isMonochrome, "drawn in its own colours, never as a template")
        #expect(codex.darkResourceName != nil, "a version for dark appearance")
        #expect(codex.darkResourceName != codex.resourceName)
        #expect(AgentBrandIcon.hasMark("codex"))
        #expect(AgentBrandIcon.isPlate("codex"), "an app icon on its own plate")
        #expect(!AgentBrandIcon.isPlate("claude") && !AgentBrandIcon.isPlate("omp") && !AgentBrandIcon.isPlate(nil))
        #expect(AgentBrandIcon.Brand.pi.isMonochrome, "Pi stays a template")
    }

    /// The blue cloud in both appearances; the plate white in light and black in dark (each version's own plate).
    @Test func codexIsDrawnInItsOwnColoursOnTheAppearancesPlate() throws {
        for dark in [false, true] {
            let p = try Self.pixels(AgentBrandIcon(kind: "codex", size: 16), dark: dark)
            #expect(p.blue > p.w * p.h / 5, "the blue cloud (\(dark ? "dark" : "light")): \(p.blue) of \(p.w * p.h)")
            // Left of the cloud, halfway down: the plate.
            let plate = p.at(p.w / 12, p.h / 2)
            let luma = (plate.r + plate.g + plate.b) / 3
            #expect(plate.a > 240, "the plate is opaque: \(plate)")
            if dark { #expect(luma < 70, "the dark version's black plate: \(plate)") } else { #expect(luma > 200, "the light version's white plate: \(plate)") }
        }
    }

    /// The chat page's mark: Codex's two versions as pictures (the page shows the one for its theme), not a mask.
    @Test func thePageDrawsCodexsVersionsAsPictures() {
        let html = ChatMeta.markHtml("codex", display: "Codex")
        #expect(html.contains("class=\"mk-light\"") && html.contains("class=\"mk-dark\""), "both versions, each shown in its theme")
        #expect(!html.contains("mask"), "not a mask in the text colour")
        #expect(html.components(separatedBy: "src=\"data:image/png;base64,").count == 3, "both as data: URLs")
    }
}
#endif
